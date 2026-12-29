import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { test } from 'node:test'
import { createInbox } from './inbox.mjs'
import { connectSandbox } from './mcp-client.mjs'
import { startRouter } from './router.mjs'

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
