import { test } from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { chmodSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { setTimeout as pause } from 'node:timers/promises'
import { openWorkspace } from './workspace.mjs'
import { startService } from './service.mjs'
import { openStore, publish } from './store.mjs'
import { applyCommand, initial } from './conversation.mjs'
import { modelRuntime } from './model-runtime.mjs'
import { providers } from './providers/index.mjs'

const first = 'proactive'
const keys = Object.fromEntries(providers.map(p => [p.id, { key: 'fake-for-tests-' + p.id }]))
const config = { defaultProvider: 'openai', dailyBudgetUSD: 1, maxOutputTokens: 512, providers: keys }
const result = (text = 'Cloud answer.') => ({ text, model: 'gpt-6-luna', inputTokens: 100, outputTokens: 20, cachedTokens: 10 })
const conflict = e => e.status === 409
const waitFor = async condition => {
  for (let i = 0; i < 200; i++) {
    const value = condition()
    if (value) return value
    await pause(10)
  }
  assert.fail('Timed out waiting for Router state')
}

function setup(t, { initial = config, respond = () => result() } = {}) {
  const directory = mkdtempSync(join(tmpdir(), 'model-check-'))
  const file = join(directory, 'models.json')
  const configure = data => publish(file, JSON.stringify(data))
  if (initial) configure(initial)
  let at = Date.UTC(2026, 11, 30, 16) / 1000
  const calls = [], errors = []
  const open = () => openWorkspace({ directory, clock: () => at,
    streamReply: async options => { calls.push(options); return respond(options) },
    onError: msg => errors.push(msg) })
  let router = open()
  t.after(async () => {
    router.close()
    await router.settled()
    rmSync(directory, { recursive: true })
    assert.deepEqual(errors, [])
  })
  const snapshot = () => router.snapshot()
  const bot = (id = first) => snapshot().bots.find(b => b.id === id)
  const cmd = (fields, requestID = randomUUID()) => router.command({
    requestID, workspaceID: snapshot().workspaceID, botID: first, ...fields
  })
  const say = (text, expectedProvider = 'openai', botID = first, key) =>
    cmd({ type: 'send', text, expectedProvider, botID }, key)
  const model = (provider, botID = first) =>
    cmd({ type: 'model', provider, botID, previousProvider: bot(botID).provider })
  const control = (key, id) => bot(id).controls.find(c => c.actions.some(a => a.key === key))
  const act = (row, action, botID = first) => cmd({ type: 'control', id: row.id, version: row.version, action, botID })
  return { directory, file, configure, calls, cmd, bot, say, model, act, control, snapshot,
    get router() { return router }, advance(seconds) { at += seconds },
    restart() { router.close(); router = open() },
    usage() { return snapshot().models.usage },
    done(id) { return waitFor(() => !control('stopReply', id)) } }
}

test('local default, masked configuration, server-only grants and a stale client never cause an upload', async t => {
  const f = setup(t, { initial: null })
  assert.equal(f.snapshot().models.defaultProvider, 'local')
  assert.equal(f.snapshot().models.providers.length, 6)
  f.cmd({ type: 'send', text: 'old client' })
  assert.throws(() => f.model('openai'), e => e.status === 400)
  assert.throws(() => f.cmd({ type: 'configure', key: 'never' }), e => e.status === 400)
  const before = f.snapshot().revision
  f.configure(config)
  assert.ok(f.snapshot().revision > before)
  assert.throws(() => f.cmd({ type: 'send', text: 'old client' }), conflict)
  assert.throws(() => f.say('not intended for OpenAI', 'qwen'), conflict)
  assert.equal(JSON.stringify(f.snapshot()).includes('fake-for-tests'), false)
  f.configure({ ...config, endpoint: 'https://other.invalid' })
  assert.ok(f.snapshot().models.issue)
  f.configure(config)
  chmodSync(f.file, 0o644)
  assert.ok(f.snapshot().models.issue)
  f.say('keep this on the Mac', 'local')
  assert.match(f.bot().messages.at(-1).text, /Nothing was sent/)
  assert.equal(f.calls.length, 0)
})

test('one durable request, uncommitted stream, follow-on turn, per-bot queue and usage settlement', async t => {
  const gate = Promise.withResolvers()
  const f = setup(t, { respond: async ({ onText }) => {
    onText('First part')
    await gate.promise
    return result('First part and last part.')
  } })
  const id = randomUUID()
  const other = f.cmd({ type: 'create', name: 'Sales' }).selectedID
  f.say('Write a pitch.', 'openai', first, id)
  f.say('Write a pitch.', 'openai', first, id)
  await waitFor(() => f.router.streams().replies[0]?.text === 'First part')
  assert.ok(f.usage().reservedUSD > 0)
  assert.equal(JSON.stringify(f.snapshot()).includes('First part'), false)
  f.say('Make it shorter.')
  f.say('Remember that Maya owns Atlas.')
  f.say('Who owns Atlas?')
  assert.match(f.bot().messages.at(-1).text, /Maya/)
  assert.equal(f.calls.length, 1)
  f.say('Different work', 'openai', other)
  await waitFor(() => f.calls.length === 2)
  assert.equal(f.calls[1].messages.length, 1)
  gate.resolve()
  await Promise.all([f.done(), f.done(other)])
  assert.equal(f.calls.length, 3)
  assert.deepEqual(f.bot().messages.filter(m => m.modelInfo).map(m => m.inReplyToText), ['Write a pitch.', 'Make it shorter.'])
  assert.deepEqual(f.calls[2].messages.map(m => m.content), ['Write a pitch.', 'First part and last part.', 'Make it shorter.'])
  assert.equal(f.bot().messages.at(-1).modelInfo.firstTokenMs >= 0, true)
  assert.equal(f.usage().inputTokens, 300)
  assert.equal(f.usage().outputTokens, 60)
  assert.ok(Math.abs(f.usage().costUSD - 0.0000573) < 0.00000001)
  assert.equal(f.usage().reservedUSD, 0)
  f.restart()
  f.say('Write a pitch.', 'openai', first, id)
  assert.equal(f.calls.length, 3)
  assert.equal(f.usage().requests, 3)
  assert.equal(readFileSync(join(f.directory, 'workspace.sqlite')).includes('fake-for-tests'), false)
})

test('each configured provider receives only the new prompt after switching, including switch back', async t => {
  const f = setup(t)
  f.say('Remember that SecretProject belongs to Pat.')
  for (const id of [...providers.map(p => p.id), 'openai']) {
    f.model(id)
    f.say('Draft a welcome message for ' + id, id)
    await f.done()
    const call = f.calls.at(-1)
    assert.equal(call.provider, id)
    assert.equal(call.key, keys[id].key)
    assert.equal(call.messages.length, 1)
    assert.doesNotMatch(JSON.stringify(call.messages), /SecretProject/)
  }
  assert.throws(() => f.cmd({ type: 'model', provider: 'local', previousProvider: 'inherit' }), conflict)
  f.model('local')
  f.say('Local mode', 'local')
  assert.equal(f.calls.length, 7)
})

test('local office intents survive natural wording, keep original text and consume no tokens', async t => {
  const f = setup(t)
  const text = 'Could you remind me to call Legal in 10 minutes?'
  f.say(text)
  assert.equal(f.bot().messages.at(-2).text, text)
  assert.equal(f.bot().followUps[0].title, 'call Legal')
  assert.equal(f.bot().followUps[0].due - f.bot().followUps[0].createdAt, 600)
  f.say('20分钟后提醒我确认日程')
  assert.equal(f.bot().followUps[1].title, '确认日程')
  f.say('We’re still waiting on Finance.')
  assert.equal(f.bot().followUps[2].state, 'offered')
  f.say('Remember that Maya owns Atlas.')
  f.say('Can you put together a short brief for Atlas?')
  await waitFor(() => f.bot().messages.some(m => m.receipt))
  f.say('What are you working on?')
  f.say('What are you watching?')
  f.say('What are my reminders?')
  f.say('Who owns Atlas?')
  assert.equal(f.usage().requests, 0)
  f.say('Draft a message about the decision.')
  await f.done()
  assert.deepEqual(f.calls[0].messages.map(m => m.content), ['Draft a message about the decision.'])
})

test('a model suggestion needs explicit consent and cannot manufacture a topic or issue arbitrary commands', async t => {
  const f = setup(t, { respond: ({ messages }) => {
    const last = messages.at(-1).content
    if (last.includes('Friday')) return result('[[followup:call Pat]]')
    if (last.includes('watch')) return result('Watch Atlas')
    return result('[[brief:Atlas]]')
  } })
  f.say('Remember that Maya owns Atlas.')
  f.say('I need the latest details for Atlas ahead of the meeting.')
  await f.done()
  const offer = f.control('approveBrief')
  assert.ok(offer)
  assert.equal(f.bot().messages.some(m => m.receipt), false)
  const other = f.cmd({ type: 'create', name: 'Separate' }).selectedID
  assert.throws(() => f.act(offer, 'approveBrief', other), conflict)
  f.act(offer, 'approveBrief')
  assert.throws(() => f.act(offer, 'approveBrief'), conflict)
  await waitFor(() => f.bot().messages.some(m => m.receipt))
  f.say('I need to call Pat before Friday.')
  await f.done()
  const item = f.bot().followUps.at(-1)
  assert.equal(item.state, 'offered')
  assert.equal(item.due, null)
  f.cmd({ type: 'act', id: item.id, messageID: item.messageID, version: item.version, action: 'hour' })
  f.advance(3601)
  f.router.runDue()
  assert.equal(f.bot().messages.at(-1).text, 'Reminder: call Pat')
  f.say('What is a good title?')
  await f.done()
  assert.equal(f.control('approveBrief'), undefined)
  f.say('What is the latest on AtlasX?')
  await f.done()
  assert.equal(f.control('approveBrief'), undefined)
  f.say('Do not prepare anything for Atlas.')
  await f.done()
  assert.equal(f.control('approveBrief'), undefined)
  f.say('Tell me how to watch a file.')
  await f.done()
  assert.equal(f.control('stop'), undefined)
  assert.equal(f.bot().messages.filter(m => m.receipt).length, 1)
})

test('budget is reserved across bots and crosses midnight without charging the new day', async t => {
  const delay = Promise.withResolvers()
  const f = setup(t, { initial: { ...config, dailyBudgetUSD: 0.00058 }, respond: () => delay.promise })
  const other = f.cmd({ type: 'create', name: 'Ops' }).selectedID
  f.say('One paid turn')
  f.say('Another paid turn', 'openai', other)
  await waitFor(() => f.control('retryReply') || f.control('retryReply', other))
  assert.equal(f.calls.length, 1)
  assert.ok(f.usage().reservedUSD > 0)
  f.advance(86400)
  assert.equal(f.usage().requests, 0)
  delay.resolve(result())
  await Promise.all([f.done(), f.done(other)])
  assert.equal(f.usage().reservedUSD, 0)
  assert.equal(f.usage().costUSD, 0)
  const stopped = f.control('retryReply') ? first : other
  f.act(f.control('retryReply', stopped), 'retryReply', stopped)
  await f.done(stopped)
  assert.equal(f.usage().requests, 1)
})

test('cancel and key revocation stop streams and ignore late completions', async t => {
  const pending = []
  const f = setup(t, { respond: opts => {
    const item = Promise.withResolvers()
    pending.push({ ...item, ...opts })
    return item.promise
  } })
  f.say('Write two paragraphs.')
  await waitFor(() => pending.length === 1)
  const stop = f.control('stopReply')
  f.act(stop, 'stopReply')
  assert.ok(pending[0].signal.aborted)
  assert.throws(() => f.act(stop, 'stopReply'), conflict)
  pending[0].resolve(result('Canceled answer'))
  f.say('Write something else.')
  await waitFor(() => pending.length === 2)
  f.configure({ ...config, providers: { openai: { key: 'rotated-private-key' } } })
  assert.equal(f.router.streams().replies.length, 0)
  assert.ok(pending[1].signal.aborted)
  pending[1].resolve(result('Revoked answer'))
  f.say('Use the new key.')
  await waitFor(() => pending.length === 3)
  assert.equal(pending[2].messages.length, 1)
  pending[2].resolve(result())
  await f.done()
  assert.doesNotMatch(JSON.stringify(f.snapshot()), /Revoked answer|Canceled answer|private-key/)
  assert.equal(f.usage().estimated, 2)
})

test('restart after uncertain acceptance never retries a paid request implicitly', async t => {
  const pending = Promise.withResolvers()
  const f = setup(t, { respond: () => pending.promise })
  const rid = randomUUID()
  f.say('Give me an outline.', 'openai', first, rid)
  await waitFor(() => f.calls.length)
  const held = f.usage().reservedUSD
  f.restart()
  pending.resolve(result('Too late'))
  f.say('Give me an outline.', 'openai', first, rid)
  assert.equal(f.usage().costUSD, held)
  assert.equal(f.usage().reservedUSD, 0)
  assert.equal(f.calls.length, 1)
  assert.doesNotMatch(JSON.stringify(f.snapshot()), /Too late/)
  f.act(f.control('retryReply'), 'retryReply')
  await f.done()
  assert.equal(f.calls.length, 2)
})

test('the live stream endpoint is authenticated and never exposes provider credentials or hidden decisions', async t => {
  const directory = mkdtempSync(join(tmpdir(), 'service-stream-'))
  publish(join(directory, 'models.json'), JSON.stringify(config))
  const delay = Promise.withResolvers()
  const service = await startService({ directory, port: 0, streamReply: async ({ onText }) => {
    onText('[[brief:Atlas]]')
    await delay.promise
    return result('[[brief:Atlas]]')
  } })
  t.after(async () => { delay.resolve(); await service.close(); rmSync(directory, { recursive: true }) })
  const url = service.url
  const { token, managedModels } = JSON.parse(readFileSync(join(directory, 'connection.json')))
  assert.equal(managedModels, true)
  const headers = { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' }
  const { workspaceID } = await (await fetch(url + '/v1/workspace', { headers })).json()
  assert.equal((await fetch(url + '/v1/streams')).status, 401)
  assert.equal((await fetch(url + '/v1/streams', { headers: { ...headers, Origin: 'https://elsewhere.invalid' } })).status, 403)
  assert.equal((await fetch(url + '/connected/models.json', { headers })).status, 404)
  const res = await fetch(url + '/v1/commands', { method: 'POST', headers,
    body: JSON.stringify({ workspaceID, botID: first, requestID: randomUUID(), type: 'send',
      expectedProvider: 'openai', text: 'I need details about Atlas.' }) })
  assert.equal(res.status, 200)
  assert.doesNotMatch(await res.text(), /fake-for-tests/)
  const stream = await (await fetch(url + '/v1/streams', { headers })).json()
  assert.equal(stream.replies[0].text, '')
  delay.resolve()
})

test('pinning the inherited provider leaves paid work and current context intact', async t => {
  const pending = Promise.withResolvers()
  const f = setup(t, { respond: () => pending.promise })
  f.say('Which city should host the offsite?')
  await waitFor(() => f.calls.length)
  f.model('openai')
  assert.equal(f.calls[0].signal.aborted, false)
  assert.ok(f.usage().reservedUSD)
  pending.resolve(result('Boston.'))
  await f.done()
  assert.equal(f.usage().estimated, 0)
  assert.equal(f.bot().messages.at(-1).inReplyToText, undefined)
  f.say('Give me three reasons.')
  await f.done()
  assert.equal(f.calls[1].messages[1].content, 'Boston.')
})

test('short prompts and one bounded context survive many turns, a truncated emoji and a missing usage frame', async t => {
  let count = 0
  const f = setup(t, { respond: () => ++count === 8
    ? { text: 'a'.repeat(15939) + '😀x', truncated: true }
    : result('Reply ' + count) })
  for (let i = 0; i < 8; i++) {
    f.say('Question ' + i)
    await f.done()
  }
  assert.equal(f.calls[7].messages.length, 9)
  assert.equal(f.calls[7].messages[0].content, 'Question 3')
  const reply = f.bot().messages.at(-1)
  assert.ok(reply.text.isWellFormed())
  assert.doesNotMatch(reply.text, /�/)
  assert.match(reply.text, /reached the reply limit/)
  assert.equal(reply.modelInfo.estimated, true)
  assert.ok(reply.modelInfo.costUSD > 0)
  assert.equal(f.usage().estimated, 1)
  f.say('What else?')
  await f.done()
  assert.equal(f.calls[8].messages.length, 1)
})

test('a later error identifies its original prompt, keeps provider diagnostics private and retries only on request', async t => {
  const gate = Promise.withResolvers()
  const f = setup(t, { respond: () => gate.promise })
  const question = 'Draft   an email with a headline\nfor ' + 'one launch '.repeat(12)
  f.say(question)
  await waitFor(() => f.calls.length)
  f.say('Remember that Maya owns Atlas.')
  gate.reject(Object.assign(new Error('diagnostic-should-be-hidden'), { code: 'auth' }))
  await f.done()
  assert.match(f.bot().messages.at(-1).inReplyToText, /^Draft an email with a headline for one launch.*…$/)
  assert.equal(Array.from(f.bot().messages.at(-1).inReplyToText).length, 96)
  assert.equal(f.usage().costUSD, 0)
  assert.doesNotMatch(JSON.stringify(f.snapshot()), /diagnostic-should-be-hidden/)
  const retry = f.control('retryReply')
  f.model('qwen')
  assert.throws(() => f.act(retry, 'retryReply'), conflict)
  assert.equal(f.calls.length, 1)
})

for (const failures of [1, 3]) test('local settlement fails ' + failures + ' time(s) without duplicate provider billing', async t => {
  const directory = mkdtempSync(join(tmpdir(), 'model-settlement-'))
  publish(join(directory, 'models.json'), JSON.stringify(config))
  const store = openStore(directory, initial)
  const commit = store.change
  let calls = 0, remaining = failures, interrupted = false
  const engine = modelRuntime({ directory, store, clock: () => 1800000000,
    onError: () => { interrupted = true },
    streamReply: async () => {
      calls++
      store.change = (...args) => {
        if (remaining-- > 0) throw new Error('Simulated local persistence failure')
        return commit(...args)
      }
      return result()
    }
  })
  t.after(async () => { await engine.close(); store.close(); rmSync(directory, { recursive: true }) })
  engine.start()
  store.change(state => applyCommand(state, {
    type: 'send', botID: first, workspaceID: state.workspaceID, requestID: randomUUID(),
    text: 'Write a welcome note.', expectedProvider: 'openai'
  }, 1800000000, engine))
  engine.wake()
  await waitFor(() => interrupted || store.state.bots[0].messages.at(-1).modelInfo)
  engine.sync()
  const view = engine.view()
  assert.equal(view.models.usage.reservedUSD, 0)
  assert.equal(calls, 1)
  if (failures === 1) assert.equal(view.bots[0].messages.at(-1).text, 'Cloud answer.')
  else assert.equal(view.bots[0].controls.at(-1).actions[0].key, 'retryReply')
})
