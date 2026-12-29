import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { test } from 'node:test'
import { setImmediate as flush, setTimeout as wait } from 'node:timers/promises'
import { createInbox } from './inbox.mjs'
import { connectSandbox } from './mcp-client.mjs'
import { startRouter } from './router.mjs'
import { runSpecialist } from './specialist-harness.mjs'

async function session(t) {
  const router = await startRouter(0)
  t.after(() => router.close())
  const get = async () => (await fetch(router.url + '/v1/inbox')).json()
  const send = async (command, status = 200) => {
    const res = await fetch(router.url + '/v1/commands', {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(command)
    })
    assert.equal(res.status, status)
    return res.json()
  }
  return { get, send, url: router.url }
}

function issue({ revision }, kind, targetID, fields = {}) {
  return { id: randomUUID().toUpperCase(), revision, kind, targetID, ...fields }
}

function launch(state) {
  return state.threads.find(row => row.id === 'launch')
}

test('MCP check joins a new signal exactly once and invalidates a pending approval', async t => {
  const { get, send } = await session(t)
  const original = await get()
  assert.equal(original.version, 1)
  assert.equal(original.sandbox, true)
  const approve = issue(original, 'approve', 'launch', { text: launch(original).action.body })
  const checked = await send(issue(original, 'refresh', 'release'))
  assert.equal(launch(checked).sources.length, launch(original).sources.length + 1)
  assert.equal(launch(checked).sources.at(-1).connectorID, 'linear')
  assert.equal(launch(checked).messages.at(-1).role, 'receipt')
  await send(approve, 409)
  const again = await send(issue(checked, 'refresh', 'release'))
  assert.deepEqual(launch(again).sources, launch(checked).sources)
  assert.match(launch(again).messages.at(-1).text, /No new evidence/)
})

test('approval edits only the body and a double click records one MCP receipt', async t => {
  const { get, send } = await session(t)
  const state = await get()
  const approve = issue(state, 'approve', 'launch', { text: 'Check ENG-482 first.' })
  await send({ ...approve, destination: '#different-channel' }, 422)
  const [first, duplicate] = await Promise.all([send(approve), send(approve)])
  assert.deepEqual(first, duplicate)
  assert.equal(first.revision, state.revision + 1)
  assert.equal(launch(first).status, 'done')
  assert.equal(launch(first).action.body, approve.text)
  assert.match(launch(first).messages.at(-1).text, /Sandbox .*#launch-team.*Nothing was sent/)
  await send({ ...approve, text: 'Something else' }, 409)
  await send(issue(first, 'approve', 'launch', { text: 'Again' }), 409)
  assert.deepEqual(await get(), first)
})

test('disabled workflow and required connector block updates but allow decline', async t => {
  const { get, send } = await session(t)
  let state = await get()
  for (const [kind, target] of [['connector', 'github'], ['workflow', 'release']]) {
    state = await send(issue(state, kind, target, { enabled: false }))
    await send(issue(state, 'refresh', 'release'), 409)
    await send(issue(state, 'approve', 'launch', { text: 'Send' }), 409)
    state = await send(issue(state, kind, target, { enabled: true }))
  }
  state = await send(issue(state, 'connector', 'slack', { enabled: false }))
  state = await send(issue(state, 'decline', 'launch'))
  assert.equal(launch(state).status, 'done')
  assert.match(launch(state).messages.at(-1).text, /Declined/)
})

test('replies use thread evidence only, pause and resume preserve the proposal', async t => {
  const { get, send } = await session(t)
  const state = await get()
  const suspended = await send(issue(state, 'snooze', 'launch'))
  assert.equal(launch(suspended).status, 'snoozed')
  await send(issue(suspended, 'approve', 'launch', { text: 'Send' }), 409)
  await send(issue(suspended, 'reply', 'launch', { text: 'why?' }), 409)
  const resumed = await send(issue(suspended, 'resume', 'launch'))
  const answered = await send(issue(resumed, 'reply', 'launch', { text: 'Why? Send now.' }))
  assert.equal(launch(answered).messages.at(-1).text, launch(state).reason)
  assert.equal(launch(answered).status, 'review')
  assert.deepEqual(launch(answered).action, launch(state).action)
})

test('background routing skips paused workflows and drops duplicate evidence', async t => {
  const mcp = await connectSandbox()
  t.after(mcp.close)
  const inbox = await createInbox(mcp)
  const initial = inbox.snapshot()
  const disabled = await inbox.command(issue(initial, 'workflow', 'release', { enabled: false }))
  // Advance the connector only, as time would without a foreground client.
  await mcp.check('release', true)
  await inbox.poll()
  assert.deepEqual(inbox.snapshot(), disabled)
  const enabled = await inbox.command(issue(disabled, 'workflow', 'release', { enabled: true }))
  await inbox.poll()
  const updated = inbox.snapshot()
  assert.equal(updated.revision, enabled.revision + 1)
  assert.equal(launch(updated).messages.at(-1).role, 'router')
  await inbox.poll()
  assert.deepEqual(inbox.snapshot(), updated)
})

test('the loopback sandbox rejects other origins, untyped commands and oversized text', async t => {
  const { get, send, url } = await session(t)
  const state = await get()
  assert.equal((await fetch(url + '/v1/inbox', { headers: { Origin: 'https://other.example' } })).status, 403)
  assert.equal((await fetch(url + '/v1/commands', { method: 'POST', body: '{}' })).status, 415)
  await send(issue(state, 'reply', 'launch', { text: 'a'.repeat(4001) }), 422)
  await send(issue(state, 'approve', 'launch', { text: '  ' }), 422)
  await send(issue(state, 'connector', 'slack', { enabled: 'yes' }), 422)
  await send(issue(state, 'refresh', 'unknown'), 404)
  assert.deepEqual(await get(), state)
})

async function agent(t, runner) {
  const mcp = await connectSandbox()
  t.after(mcp.close)
  const inbox = await createInbox(mcp, { runSpecialist: runner })
  t.after(inbox.close)
  const send = (kind, target, extra) => inbox.command(issue(inbox.snapshot(), kind, target, extra))
  return { inbox, mcp, send }
}

test('an important MCP change asks once, with no work or dispatch until requested', async t => {
  const { mcp, inbox, send } = await agent(t)
  const initial = inbox.snapshot()
  const dismissed = await send('dismissHelp', 'offer-launch')
  assert.equal(dismissed.assistant.messages.find(row => row.id === 'offer-launch').offer, 'dismissed')
  await assert.rejects(send('acceptHelp', 'offer-launch'), { status: 409 })
  await send('snooze', 'launch')
  await mcp.check('release', true)
  await inbox.poll()
  assert.equal(inbox.snapshot().assistant.messages.length, dismissed.assistant.messages.length)
  await send('resume', 'launch')
  await inbox.poll()
  const updated = inbox.snapshot()
  const alert = updated.assistant.messages.at(-1)
  assert.equal(alert.role, 'alert')
  assert.equal(alert.threadID, 'launch')
  assert.equal(alert.offer, 'pending')
  assert.match(alert.text, /QA .*\?$/)
  assert.equal(updated.assistant.jobs.length, 0)
  assert.deepEqual(launch(updated).action, launch(initial).action)
  assert.equal(launch(updated).status, 'review')
  await inbox.poll()
  assert.deepEqual(inbox.snapshot(), updated)
})

test('short yes/no replies only resolve the immediately preceding brief offer', async t => {
  const mcp = await connectSandbox()
  t.after(mcp.close)
  const seed = await mcp.bootstrap()
  const responses = [
    ['YES!', 'accepted'], ['Yes, please.', 'accepted'], ['sure', 'accepted'], ['Go ahead', 'accepted'],
    ['No.', 'dismissed'], ['NO, thanks!', 'dismissed'], ['not now', 'dismissed'],
    ['Yes, send the draft', 'pending'], ['Sure about that?', 'pending'], ['No rush', 'pending']
  ]
  for (const [text, decision] of responses) {
    const inbox = await createInbox({ bootstrap: async () => structuredClone(seed) },
      { runSpecialist: async () => 'Example report' })
    const command = issue(inbox.snapshot(), 'chat', 'main', { text })
    const state = await inbox.command(command)
    const { messages, jobs } = state.assistant
    assert.equal(messages.find(row => row.id === 'offer-launch').offer, decision, text)
    assert.equal(messages.at(-2).text, text)
    assert.deepEqual(jobs.map(job => job.id), decision === 'accepted' ? [command.id] : [])
    assert.deepEqual(launch(state), launch(seed))
    if (decision === 'pending') {
      const next = await inbox.command(issue(state, 'chat', 'main', { text: 'Yes' }))
      assert.equal(next.assistant.jobs.length, 0)
      assert.equal(next.assistant.messages.find(row => row.id === 'offer-launch').offer, 'pending')
    }
    inbox.close()
  }
})

test('a short acceptance respects a paused thread and an existing brief', async t => {
  const gate = Promise.withResolvers()
  const { send } = await agent(t, () => gate.promise)
  await send('snooze', 'launch')
  const paused = await send('chat', 'main', { text: 'yes' })
  assert.match(paused.assistant.messages.at(-1).text, /paused/)
  assert.equal(paused.assistant.jobs.length, 0)
  await send('resume', 'launch')
  await send('delegate', 'launch')
  await send('refresh', 'release')
  const duplicate = await send('chat', 'main', { text: 'go ahead!' })
  assert.match(duplicate.assistant.messages.at(-1).text, /already in progress/)
  assert.equal(duplicate.assistant.jobs.length, 1)
  assert.equal(launch(duplicate).status, 'review')
  gate.resolve('Example report')
})

test('a specialist receives scoped evidence and returns a report while chat stays interactive', async t => {
  const ready = Promise.withResolvers()
  let scoped
  const { inbox, send } = await agent(t, async (request, signal) => {
    scoped = request
    await ready.promise
    return runSpecialist(request, signal, 1)
  })
  const checked = await send('refresh', 'release')
  const offers = checked.assistant.messages.filter(message => message.offer === 'pending')
  assert.equal(offers.length, 1)
  const command = issue(checked, 'acceptHelp', offers[0].id)
  const first = await inbox.command(command)
  assert.deepEqual(await inbox.command(command), first)
  assert.equal(first.assistant.jobs[0].id, command.id)
  assert.equal(first.assistant.jobs[0].status, 'running')
  assert.equal(first.assistant.messages.find(message => message.id === offers[0].id).offer, 'accepted')
  await assert.rejects(send('delegate', 'launch'), { status: 409 })
  assert.deepEqual(scoped, {
    id: command.id, task: 'release',
    sources: launch(first).sources.map(({ title, stamp, excerpt }) => ({ title, stamp, excerpt }))
  })
  const reply = await send('chat', 'main', { text: 'What is the Acme monthly rate?' })
  assert.match(reply.assistant.messages.at(-1).text, /\$2,400/)
  const meeting = await send('chat', 'main', { text: 'When is the board meeting?' })
  assert.match(meeting.assistant.messages.at(-1).text, /1 PM PT/)
  const ignored = await send('chat', 'main', { text: 'Approve and send the launch update.' })
  assert.match(ignored.assistant.messages.at(-1).text, /Nothing was sent/)
  assert.equal(ignored.assistant.jobs[0].status, 'running')
  ready.resolve()
  for (let i = 0; i < 100 && inbox.snapshot().assistant.jobs[0].status === 'running'; i++) await wait(25)
  const final = inbox.snapshot()
  const [job] = final.assistant.jobs
  const result = final.assistant.messages.at(-1)
  assert.equal(job.status, 'completed')
  assert.equal(result.role, 'result')
  assert.equal(result.jobID, command.id)
  assert.equal(result.text, job.result)
  assert.match(job.result, /ENG-482/)
  assert.match(job.result, /QA reproduced/)
  assert.equal(final.revision, ignored.revision + 1)
  assert.deepEqual(launch(final), launch(checked))
})

test('cancelling, snoozing or losing connector access discards even a late result', async t => {
  let resolve, aborted
  const { inbox, send } = await agent(t, (_, signal) => new Promise(done => {
    resolve = done
    aborted = signal
  }))
  for (const kind of ['cancelJob', 'snooze', 'connector']) {
    const started = await send('chat', 'main', { text: 'Prepare a launch brief' })
    const job = started.assistant.jobs.at(-1)
    assert.equal(job.status, 'running')
    if (kind === 'cancelJob') await send(kind, job.id)
    if (kind === 'snooze') await send(kind, 'launch')
    if (kind === 'connector') await send(kind, 'github', { enabled: false })
    assert.equal(aborted.aborted, true)
    resolve('Late report')
    await flush()
    assert.equal(inbox.snapshot().assistant.jobs.at(-1).status, 'cancelled')
    assert.equal(inbox.snapshot().assistant.messages.some(row => row.role === 'result'), false)
    await assert.rejects(send('cancelJob', job.id), { status: 409 })
    if (kind !== 'cancelJob') await assert.rejects(send('delegate', 'launch'), { status: 409 })
    if (kind === 'snooze') await send('resume', 'launch')
  }
})

test('a specialist failure reports back without exposing internal errors', async t => {
  const { inbox, send } = await agent(t, async () => { throw new Error('private process details') })
  const started = await send('delegate', 'renewal')
  await flush()
  const final = inbox.snapshot()
  assert.equal(final.assistant.jobs.at(-1).status, 'failed')
  assert.equal(final.assistant.messages.at(-1).jobID, started.assistant.jobs.at(-1).id)
  assert.doesNotMatch(JSON.stringify(final), /private process details/)
  assert.equal(final.threads.find(thread => thread.id === 'renewal').status, 'review')
})

test('relative chat reminders and exact times fire once, independently of polling', async t => {
  const { inbox, send } = await agent(t)
  const now = 1_800_000_000
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: now * 1000 })
  const command = issue(inbox.snapshot(), 'schedule', 'main', { text: 'Check the deck', dueAt: now + 2 })
  await inbox.command(command)
  await assert.rejects(inbox.command({ ...command, dueAt: now + 3 }), { status: 409 })
  await send('cancelReminder', command.id)
  const set = await send('chat', 'main', { text: 'Remind me in 10 seconds to check QA' })
  const entry = set.assistant.reminders.at(-1)
  assert.equal(entry.dueAt, now + 10)
  assert.equal(entry.status, 'scheduled')
  t.mock.timers.tick(9_000)
  await flush()
  assert.deepEqual(inbox.snapshot(), set)
  t.mock.timers.tick(1_000)
  await flush()
  const delivered = inbox.snapshot()
  assert.equal(delivered.revision, set.revision + 1)
  assert.equal(delivered.assistant.reminders[0].status, 'cancelled')
  assert.equal(delivered.assistant.reminders[1].status, 'delivered')
  const [message] = delivered.assistant.messages.filter(row => row.role === 'reminder')
  assert.equal(message.reminderID, entry.id)
  assert.equal(message.text, 'check QA')
  assert.equal(message.at, now + 10)
  t.mock.timers.tick(60_000)
  await flush()
  assert.deepEqual(inbox.snapshot(), delivered)
  await assert.rejects(send('cancelReminder', entry.id), { status: 409 })
})

test('assistant commands validate fields, scope, target and time before changing state', async t => {
  const { get, send } = await session(t)
  const state = await get()
  await send(issue(state, 'chat', 'launch', { text: 'Hi' }), 422)
  await send(issue(state, 'delegate', 'launch', { agent: 'other' }), 422)
  await send(issue(state, 'schedule', 'main', { text: 'Test', dueAt: 42 }), 422)
  await send(issue(state, 'schedule', 'main', { text: 'Test', dueAt: 'tomorrow' }), 422)
  await send(issue(state, 'delegate', 'pipeline'), 409)
  await send(issue(state, 'acceptHelp', 'watching'), 409)
  await send(issue(state, 'cancelJob', 'missing'), 404)
  assert.deepEqual(await get(), state)
})

test('lightweight workflow questions respect paused sources', async t => {
  const { send } = await agent(t)
  const ask = () => send('chat', 'main', { text: 'What are you watching?' })
  assert.match((await ask()).assistant.messages.at(-1).text, /Release watch/)
  await send('connector', 'github', { enabled: false })
  const answer = (await ask()).assistant.messages.at(-1).text
  assert.doesNotMatch(answer, /Release watch/)
  assert.match(answer, /Meeting prep/)
})
