import { test } from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { mkdtempSync, rmSync, writeFileSync, unlinkSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { openWorkspace } from './workspace.mjs'
import { digest, openStore } from './store.mjs'
import { initial } from './conversation.mjs'

function fixture(t, options = {}) {
  const directory = mkdtempSync(join(tmpdir(), 'proactive-test-'))
  const file = join(directory, 'Atlas.md')
  let at = 1850000000
  writeFileSync(file, '# Atlas\n\nNormal project update.')
  const defaults = { directory, manual: true, sources: { Atlas: file }, clock: () => at, ...options }
  let router = openWorkspace(defaults)
  t.after(() => {
    router.close()
    rmSync(directory, { recursive: true })
  })
  const workspaceID = router.snapshot().workspaceID
  const bot = (id = 'proactive') => router.snapshot().bots.find(b => b.id === id)
  const command = (fields, requestID = randomUUID()) =>
    router.command({ workspaceID, requestID, botID: 'proactive', ...fields })
  const say = (text, botID = 'proactive', requestID) => command({ type: 'send', botID, text }, requestID)
  const act = (item, action, botID = 'proactive') => command({
    type: typeof item.id === 'string' ? 'control' : 'act', id: item.id,
    version: item.version, messageID: item.messageID, action, botID
  })
  return {
    directory, file, bot, command, say, act, workspaceID, get router() { return router },
    advance(seconds) { at += seconds },
    restart(config = {}) { router.close(); router = openWorkspace({ ...defaults, ...config }) },
    control(key) { return bot().controls.find(c => c.actions.some(a => a.key === key)) }
  }
}

const conflict = error => error.status === 409
const results = bot => bot.messages.filter(m => m.receipt)
const events = bot => bot.messages.filter(m => m.event)

test('exclusive writer, rollback, workspace identity and durable request receipts', t => {
  const f = fixture(t)
  assert.throws(() => openWorkspace({ directory: f.directory, manual: true }), /locked/)
  const rid = randomUUID()
  const created = f.command({ type: 'create', name: 'Finance' }, rid)
  assert.throws(() => f.command({ type: 'create', name: 'Other' }, rid), conflict)
  const id = randomUUID()
  f.say('Remember that Maya owns Atlas.', created.selectedID, id)
  f.restart()
  assert.equal(f.command({ type: 'create', name: 'Finance' }, rid).selectedID, created.selectedID)
  const retry = f.say('Remember that Maya owns Atlas.', created.selectedID, id)
  assert.equal(retry.workspaceID, f.workspaceID)
  assert.equal(retry.bots.length, 2)
  assert.equal(f.bot(created.selectedID).messages.length, 2)
  assert.equal(f.bot(created.selectedID).messages[0].requestID, id)
  assert.throws(() => f.command({ type: 'send', text: 'wrong', workspaceID: randomUUID() }), conflict)
  assert.throws(() => f.command({ type: 'rename', previousName: 'wrong', name: 'New' }), conflict)
  f.router.close()
  const db = openStore(f.directory, initial)
  try {
    const before = db.state.revision
    assert.throws(() => db.change(next => { next.bots = [] }, { id, fingerprint: 'duplicate' }), /UNIQUE/)
    assert.equal(db.state.revision, before)
    assert.equal(db.state.bots.length, 2)
    // A failed receipt must leave the same connection ready for another command.
    db.change(() => {})
    assert.equal(db.state.revision, before + 1)
  } finally { db.close() }
  f.restart()
  assert.equal(f.router.snapshot().bots.length, 2)
})

test('only the latest reminder version publishes, even with two clients, several wakes and a restart', t => {
  const f = fixture(t)
  f.say('Remind me in 2 seconds to review the notes.')
  const [first] = f.bot().followUps
  assert.equal(first.originalMessageID, 1)
  assert.equal(first.source, 'chat')
  const other = f.command({ type: 'create', name: 'Personal' }).selectedID
  assert.throws(() => f.act(first, 'cancel', other), conflict)
  f.act(first, 'hour')
  assert.throws(() => f.act(first, 'cancel'), conflict)
  f.advance(5)
  f.restart()
  assert.equal(f.bot().messages.length, 3)
  f.advance(3600)
  f.restart()
  for (let i = 0; i < 7; i++) f.router.runDue()
  const [delivered] = f.bot().followUps
  assert.equal(delivered.state, 'delivered')
  assert.equal(f.bot().messages.at(-1).schedule.version, 2)
  assert.equal(f.bot().messages.length, 4)
  assert.equal(f.bot(other).messages.length, 0)
  f.act(delivered, 'snooze')
  assert.throws(() => f.act(delivered, 'done'), conflict)
  f.act(f.bot().followUps[0], 'cancel')
  f.advance(1000)
  f.restart()
  assert.equal(f.bot().messages.length, 4)
})

test('the Router only posts changed summaries, cites the latest note and omits private baselines', t => {
  const f = fixture(t)
  f.say('Remember that Maya owns Atlas.')
  f.say('Brief me on Atlas in 2 seconds if anything changes')
  f.say('Brief me on Phoenix in 2 seconds if anything changes')
  assert.equal(f.bot().followUps[0].condition, 'summaryChanged')
  assert.equal('baseline' in f.bot().followUps[0], false)
  f.say('Actually, Jordan owns Atlas.')
  f.advance(5)
  f.restart()
  assert.deepEqual(f.bot().followUps.map(r => r.state), ['delivered', 'unchanged'])
  const delivered = f.bot().messages.at(-1)
  assert.match(delivered.text, /Jordan owns Atlas/)
  assert.deepEqual(delivered.briefSources, [7])
  f.say('Actually, Casey owns Atlas.')
  f.say('Who owns Atlas?')
  assert.deepEqual(f.bot().messages.at(-1).briefSources, [10])
  assert.deepEqual(f.bot().messages[9], delivered)
})

test('explicit grants, persisted cursor, quiet edits, actual read-only job receipt, no cross-bot authority', async t => {
  const f = fixture(t)
  const other = f.command({ type: 'create', name: 'Legal' }).selectedID
  f.say('Watch Other')
  assert.equal(f.bot().controls.length, 0)
  f.say('Watch Atlas')
  await f.router.refreshSources()
  const count = f.bot().messages.length
  writeFileSync(f.file, 'Routine project update.')
  await f.router.refreshSources()
  assert.equal(f.bot().messages.length, count)
  const content = 'Routine project update.\nRisk: Payment approval is blocked.\n- [ ] Maya to follow up.'
  writeFileSync(f.file, content)
  await f.router.refreshSources()
  f.restart()
  for (let i = 0; i < 7; i++) await f.router.refreshSources()
  assert.equal(events(f.bot()).length, 1)
  assert.equal(events(f.bot())[0].event.version, digest(content))
  assert.equal(f.bot(other).messages.length, 0)
  assert.equal(JSON.stringify(f.router.snapshot()).includes(f.file), false)
  assert.equal(JSON.stringify(f.router.snapshot()).includes('Routine project update.'), false)
  const offer = f.control('prepare')
  assert.throws(() => f.act(offer, 'prepare', other), conflict)
  f.act(offer, 'prepare')
  assert.throws(() => f.act(offer, 'prepare'), conflict)
  f.router.dispatch()
  await f.router.settled()
  const [reply] = results(f.bot())
  assert.match(reply.text, /Payment approval/)
  assert.equal(reply.receipt.source.version, digest(content))
  assert.equal(reply.receipt.botID, 'proactive')
  assert.equal(reply.receipt.result, digest(reply.text))
  f.act(f.control('stop'), 'stop')
  writeFileSync(f.file, 'Risk: new event after stop.')
  f.restart()
  await f.router.refreshSources()
  assert.equal(events(f.bot()).length, 1)
})

test('broken, revoked and rebound sources are visible, never silently treated as no change', async t => {
  const f = fixture(t)
  f.say('Watch Atlas')
  await f.router.refreshSources()
  unlinkSync(f.file)
  await f.router.refreshSources()
  assert.match(f.bot().messages.at(-1).text, /couldn’t read/)
  const length = f.bot().messages.length
  await f.router.refreshSources()
  assert.equal(f.bot().messages.length, length)
  writeFileSync(f.file, 'Deadline: Friday')
  f.act(f.control('retry'), 'retry')
  await f.router.refreshSources()
  const offer = f.control('prepare')
  const second = join(f.directory, 'Private.md')
  writeFileSync(second, 'Risk: must never enter the first chat')
  f.restart({ sources: { Atlas: second } })
  await f.router.refreshSources()
  assert.match(f.bot().messages.at(-1).text, /access was removed/)
  assert.throws(() => f.act(offer, 'prepare'), conflict)
  assert.equal(JSON.stringify(f.router.snapshot()).includes('must never enter'), false)
  assert.equal(f.control('stop'), undefined)
})

test('a transient file replacement retries once, but never reads after a stop', async t => {
  let reads = 0
  const interrupted = Promise.withResolvers()
  const f = fixture(t, { read: async () => {
    reads++
    if (reads === 2) return { text: 'Atlas', version: 'a', updatedAt: 100 }
    if (reads === 3) interrupted.resolve()
    throw new Error('Editor replaced the file')
  } })
  f.say('Watch Atlas')
  const count = f.bot().messages.length
  await f.router.refreshSources()
  assert.equal(reads, 2)
  assert.equal(f.bot().messages.length, count)
  assert.match(f.control('stop').label, /Watching Atlas/)
  const scan = f.router.refreshSources()
  await interrupted.promise
  f.say('Stop watching Atlas')
  await scan
  assert.equal(reads, 3)
  assert.equal(f.control('stop'), undefined)
  assert.equal(events(f.bot()).length, 0)
})

test('a scan awaiting another resource never starts a revoked read', async t => {
  const paused = Promise.withResolvers()
  const reads = []
  const f = fixture(t, {
    sources: { Atlas: '/tmp/a.md', More: '/tmp/b.md' },
    read: async path => { reads.push(path); return paused.promise }
  })
  f.say('Watch Atlas')
  f.say('Watch More')
  const scan = f.router.refreshSources()
  f.say('Stop watching More')
  f.say('Stop watching Atlas')
  paused.resolve({ text: 'Risk: old', version: 'a', updatedAt: 100 })
  await scan
  assert.deepEqual(reads, ['/tmp/a.md'])
  assert.equal(f.control('stop'), undefined)
  assert.equal(events(f.bot()).length, 0)
})

test('missing evidence asks once, a stalled worker cannot block chat, canceled results cannot reappear', async t => {
  const paused = Promise.withResolvers()
  let attempt
  const f = fixture(t, { worker: async (input, { signal }) => {
    attempt = { input, signal }
    return paused.promise
  } })
  f.say('Prepare a brief on Atlas')
  assert.equal(f.control('resume').label, 'Needs input')
  f.say('Remember that Maya owns Atlas.')
  f.act(f.control('resume'), 'resume')
  assert.equal(results(f.bot()).length, 0)
  f.router.dispatch()
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(f.control('cancel').label, 'Preparing brief…')
  f.say('Who owns Atlas?')
  assert.match(f.bot().messages.at(-1).text, /Maya/)
  f.act(f.control('cancel'), 'cancel')
  assert.equal(attempt.signal.aborted, true)
  paused.resolve({ ...attempt.input, text: 'Late result' })
  await f.router.settled()
  assert.equal(results(f.bot()).length, 0)
  assert.equal(f.bot().controls.at(-1).label, 'Canceled')
})

test('interruption reclaims read-only work once and rejects late returns and wrong-owner receipts', async t => {
  const paused = Promise.withResolvers()
  const f = fixture(t, { worker: async input => { await paused.promise; return { ...input, text: 'Discard me' } } })
  f.say('Remember that Maya owns Atlas.')
  f.say('Prepare a brief on Atlas')
  f.router.dispatch()
  await new Promise(resolve => setImmediate(resolve))
  const old = f.router
  f.restart({ worker: async input => ({ ...input, botID: 'other', text: 'Wrong owner' }) })
  f.router.dispatch()
  await f.router.settled()
  assert.equal(results(f.bot()).length, 0)
  f.act(f.control('retry'), 'retry')
  f.restart({ worker: async input => ({ ...input, text: 'Current result' }) })
  f.router.dispatch()
  await f.router.settled()
  paused.resolve()
  await old.settled()
  f.restart()
  const replies = results(f.bot())
  assert.equal(replies.length, 1)
  assert.equal(replies[0].text, 'Current result')
  assert.equal(replies[0].receipt.attempt, 3)
  assert.deepEqual(replies[0].briefSources, [1])
})

test('changed evidence, source revocation and stale stop callbacks cannot publish old worker output', async t => {
  const started = Promise.withResolvers(), paused = Promise.withResolvers()
  const f = fixture(t, { worker: async input => { started.resolve(); await paused.promise; return { ...input, text: 'Old' } } })
  f.say('Watch Atlas')
  await f.router.refreshSources()
  f.say('Prepare a brief on Atlas')
  f.router.dispatch()
  await started.promise
  writeFileSync(f.file, 'Risk: the schedule changed.')
  paused.resolve()
  await f.router.settled()
  assert.equal(results(f.bot()).length, 0)
  assert.ok(f.control('retry'))
  await f.router.refreshSources()
  f.act(f.control('retry'), 'retry')
  f.router.dispatch()
  f.act(f.control('stop'), 'stop')
  await f.router.settled()
  assert.equal(results(f.bot()).length, 0)
})
