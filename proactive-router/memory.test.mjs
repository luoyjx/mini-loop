import { test } from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { setTimeout as pause } from 'node:timers/promises'
import { openWorkspace } from './workspace.mjs'
import { publish } from './store.mjs'

const first = 'proactive'
const share = 'Use Atlas notes once: Draft a short update for Maya.'
const conflict = error => error.status === 409
const answer = (text = 'The one-time answer.') =>
  ({ text, inputTokens: 100, cachedTokens: 0, outputTokens: 20, model: 'gpt-6-luna' })

async function waitFor(done) {
  for (let i = 0; i < 200; i++) {
    if (done()) return
    await pause(10)
  }
  assert.fail('Timed out waiting for a reply')
}

function fixture(t, respond = () => answer(), worker) {
  const directory = mkdtempSync(join(tmpdir(), 'proactive-notes-'))
  const configure = (key = 'mock-key-1') => publish(join(directory, 'models.json'), JSON.stringify({
    defaultProvider: 'openai', maxOutputTokens: 512, dailyBudgetUSD: 1,
    providers: { openai: { key }, gemini: { key: 'mock-key-2' } }
  }))
  configure()
  const calls = [], errors = []
  let at = Date.UTC(2026, 11, 31, 12) / 1000
  const open = () => openWorkspace({
    directory, clock: () => at, manual: true, worker,
    streamReply: async request => { calls.push(request); return respond(request) },
    onError: err => errors.push(err)
  })
  let router = open()
  t.after(async () => {
    router.close()
    await router.settled()
    rmSync(directory, { recursive: true })
    assert.deepEqual(errors, [])
  })
  const snapshot = () => router.snapshot()
  const bot = (id = first) => snapshot().bots.find(b => b.id === id)
  const cmd = (body, requestID = randomUUID()) =>
    router.command({ requestID, workspaceID: snapshot().workspaceID, botID: first, ...body })
  const say = (text, botID = first, expectedProvider = 'openai') =>
    cmd({ type: 'send', text, botID, expectedProvider })
  const model = provider => cmd({ type: 'model', provider, previousProvider: bot().provider })
  const control = key => bot().controls.find(c => c.actions.some(a => a.key === key))
  const act = (row, action, botID = first, id) =>
    cmd({ type: 'control', id: row.id, version: row.version, action, botID }, id)
  return { get router() { return router }, bot, say, cmd, control, act, configure, calls, model, last: () => bot().messages.at(-1),
    done: () => waitFor(() => !control('stopReply')),
    advance(seconds) { at += seconds; router.runDue() },
    restart() { router.close(); router = open() } }
}

test('review, edit and forget saved notes without replaying earlier versions or changing cited history', async t => {
  const f = fixture(t)
  f.say('Remember that Maya owns Atlas.')
  f.say('Who owns Atlas?')
  const oldAnswer = f.last()
  assert.deepEqual(oldAnswer.briefSources, [1])
  f.say('Forget note #1.')
  const old = f.control('confirmForget')
  f.say('Actually, Jordan owns Atlas.')
  assert.equal(f.control('confirmForget'), undefined)
  assert.throws(() => f.act(old, 'confirmForget'), conflict)
  f.say('Remember that Atlas date is May 4.')
  f.say('What do you remember?')
  assert.match(f.last().text, /#7 · Jordan owns Atlas/)
  assert.doesNotMatch(f.last().text, /Maya/)
  assert.deepEqual(f.last().briefSources, [9, 7])
  const row = f.control('forget7')
  assert.throws(() => f.act(row, 'forget1'), conflict)
  f.act(row, 'forget7')
  const confirm = f.control('confirmForget')
  const second = f.cmd({ type: 'create', name: 'Separate' }).selectedID
  f.say('Remember that Lee owns Atlas.', second)
  assert.throws(() => f.act(confirm, 'confirmForget', second), conflict)
  f.restart()
  f.act(confirm, 'confirmForget')
  assert.throws(() => f.act(confirm, 'confirmForget'), conflict)
  assert.deepEqual(f.bot().messages[4], oldAnswer)
  assert.equal(f.bot().messages[1].text, 'Remember that Maya owns Atlas.')
  f.restart()
  f.say('Who owns Atlas?')
  assert.match(f.last().text, /don’t have an owner/)
  f.say('Brief me on Atlas.')
  assert.deepEqual(f.last().briefSources, [9])
  assert.doesNotMatch(f.last().text, /Jordan|Maya/)
  f.say('Update note #9: Atlas date is June 10.')
  f.say('When is Atlas date?')
  assert.match(f.last().text, /June 10/)
  f.say('What do you remember?', second)
  assert.match(f.bot(second).messages.at(-1).text, /Lee/)
  assert.equal(f.calls.length, 0)
})

test('preference corrections are explicit, cited, scoped, and cannot revive after deletion', async t => {
  const f = fixture(t)
  f.say('Remember my tone preference is concise.')
  f.say('Remember that my writing style is direct.')
  f.say('Actually, my tone preference is warm.')
  f.say('What is my tone preference?')
  assert.match(f.last().text, /warm/)
  assert.deepEqual(f.last().briefSources, [5])
  f.say('What are my preferences?')
  assert.match(f.last().text, /direct/)
  assert.doesNotMatch(f.last().text, /concise/)
  f.say('Forget note #5.')
  f.act(f.control('cancelMemory'), 'cancelMemory')
  f.say('Update note #3: my tone preference is terse.')
  assert.match(f.last().text, /different note/)
  f.say('Forget my tone preference is warm.')
  f.act(f.control('confirmForget'), 'confirmForget')
  f.say('Correction: my tone preference is formal.')
  assert.match(f.last().text, /No matching/)
  f.restart()
  f.say('What do you remember?')
  assert.doesNotMatch(f.last().text, /warm|concise|formal|terse/)
  assert.deepEqual(f.last().briefSources, [3])
  assert.ok(!JSON.stringify(f.bot()).includes('memoryDetail'))
  assert.ok(!JSON.stringify(f.bot()).includes('memoryForgotten'))
  assert.equal(f.calls.length, 0)
})

test('pages remain bound to their own sources, time out silently and invalidate on edits', t => {
  const f = fixture(t)
  for (let i = 0; i < 5; i++) f.say('Remember that Item ' + i + ' needs review.')
  f.say('What do you remember?')
  assert.deepEqual(f.last().briefSources, [9, 7, 5])
  const row = f.control('moreNotes')
  f.act(row, 'moreNotes')
  assert.deepEqual(f.last().briefSources, [3, 1])
  const next = f.control('forget1')
  f.say('Update note #1: We sent the draft.')
  assert.throws(() => f.act(next, 'forget1'), conflict)
  f.say('What do you remember?')
  const latest = f.control('moreNotes')
  const size = f.bot().messages.length
  f.advance(600)
  assert.equal(f.bot().messages.length, size)
  assert.equal(f.control('moreNotes'), undefined)
  assert.throws(() => f.act(latest, 'moreNotes'), conflict)
  assert.equal(f.calls.length, 0)
})

test('one-time context sends just the exact preview once and never reuses the question or reply', async t => {
  const f = fixture(t, req => answer(req.messages[0].content.includes('notes') ? 'Private answer' : 'Ordinary answer'))
  const other = f.cmd({ type: 'create', name: 'Second' }).selectedID
  f.say('Remember that Hidden owns Atlas.', other)
  f.say('Remember that Mia owns AtlasX.')
  f.say('Remember that Daniel owns Atlas.')
  f.say('Actually, Pat owns Atlas.')
  f.say('Remember that Atlas needs legal review.')
  f.say('Ordinary question.')
  await f.done()
  f.say(share)
  assert.deepEqual(f.last().briefSources, [7, 5])
  assert.match(f.last().text, /OpenAI once/)
  assert.match(f.last().text, /Atlas needs legal review/)
  assert.doesNotMatch(f.last().text, /Hidden|Mia|Daniel|Ordinary/)
  const offer = f.control('shareOnce')
  assert.equal(f.calls.length, 1)
  assert.throws(() => f.act(offer, 'shareOnce', other), conflict)
  assert.throws(() => f.act({ ...offer, version: 0 }, 'shareOnce'), conflict)
  f.restart()
  const requestID = randomUUID()
  f.act(offer, 'shareOnce', first, requestID)
  f.act(offer, 'shareOnce', first, requestID)
  assert.throws(() => f.act(offer, 'shareOnce'), conflict)
  await f.done()
  assert.equal(f.calls.length, 2)
  const prompt = f.calls[1]
  assert.equal(prompt.provider, 'openai')
  assert.equal(prompt.messages.length, 1)
  assert.deepEqual(JSON.parse(prompt.messages[0].content), {
    question: 'Draft a short update for Maya.', notes: ['Atlas needs legal review.', 'Pat owns Atlas.']
  })
  f.say('Another ordinary request.')
  await f.done()
  assert.deepEqual(f.calls[2].messages.map(m => m.content), ['Ordinary question.', 'Ordinary answer', 'Another ordinary request.'])
  assert.equal(f.bot().messages.filter(m => m.modelInfo).length, 3)
})
test('local replies, missing matching notes, invalid intent and cancellation never release data', t => {
  const f = fixture(t)
  f.say('Remember that Maya owns AtlasX.')
  f.say(share)
  assert.match(f.last().text, /Nothing shared/)
  f.say('Remember that Maya owns Atlas.')
  f.model('local')
  f.say(share, first, 'local')
  assert.match(f.last().text, /local replies/)
  f.model('openai')
  assert.throws(() => f.say(share, first, 'gemini'), conflict)
  f.say('Use Atlas notes once:')
  assert.match(f.last().text, /Nothing shared/)
  f.say(share)
  const offer = f.control('shareOnce')
  f.act(offer, 'cancelMemory')
  assert.throws(() => f.act(offer, 'shareOnce'), conflict)
  f.say('Remember that Atlas ' + '重'.repeat(3000))
  f.say(share)
  assert.match(f.last().text, /too long/)
  assert.equal(f.control('shareOnce'), undefined)
  assert.equal(f.calls.length, 0)
})

test('correction, expiry, provider change, key rotation and forgetting revoke prior consent requests', t => {
  const f = fixture(t)
  f.say('Remember that Maya owns Atlas.')
  for (const invalidate of [
    () => f.say('Actually, Olivia owns Atlas.'),
    () => f.advance(600),
    () => { f.model('gemini'); f.model('openai') },
    () => f.configure('rotated-test-key'),
    () => { f.say('Forget Olivia owns Atlas.'); f.act(f.control('confirmForget'), 'confirmForget') }
  ]) {
    f.say(share)
    const proposal = f.control('shareOnce')
    assert.ok(proposal)
    invalidate()
    assert.equal(f.control('shareOnce'), undefined)
    assert.throws(() => f.act(proposal, 'shareOnce'), conflict)
  }
  f.say(share)
  assert.equal(f.control('shareOnce'), undefined)
  assert.equal(f.calls.length, 0)
})

test('queued one-time requests expire without dispatch even if another reply is occupying this bot', async t => {
  const gate = Promise.withResolvers()
  const f = fixture(t, () => gate.promise)
  f.say('Remember that Maya owns Atlas.')
  f.say('Please propose a title.')
  await waitFor(() => f.calls.length === 1)
  f.say(share)
  f.act(f.control('shareOnce'), 'shareOnce')
  f.advance(601)
  gate.resolve(answer())
  await f.done()
  assert.equal(f.calls.length, 1)
  assert.match(f.last().text, /one-time reply/)
  assert.equal(f.control('retryReply'), undefined)
})

test('forgetting mid-stream aborts a one-time request and discards the provider’s late result', async t => {
  const gate = Promise.withResolvers()
  const f = fixture(t, req => req.messages[0].content.includes('notes') ? gate.promise : answer('A generic intro.'))
  f.say('Remember that Maya owns Atlas.')
  f.say(share)
  f.act(f.control('shareOnce'), 'shareOnce')
  await waitFor(() => f.calls.length === 1)
  f.say('Forget note #1.')
  f.act(f.control('confirmForget'), 'confirmForget')
  assert.equal(f.calls[0].signal.aborted, true)
  gate.resolve(answer('Maya is in charge.'))
  f.say('Write a generic intro.')
  await f.done()
  assert.equal(f.calls.length, 2)
  assert.deepEqual(f.calls[1].messages, [{ role: 'user', content: 'Write a generic intro.' }])
  assert.deepEqual(f.bot().messages.filter(m => m.modelInfo).map(m => m.text), ['A generic intro.'])
  assert.equal(f.control('retryReply'), undefined)
})

test('one-time model output cannot request actions, persist a note, or be retried without renewed consent', async t => {
  let attempt = 0
  const f = fixture(t, () => {
    attempt++
    if (attempt === 1) return answer('[[brief:Atlas]]')
    if (attempt === 2) return answer('Remember that Jones owns Atlas.')
    throw new Error('upstream interrupted')
  })
  f.say('Remember that Maya owns Atlas.')
  for (let i = 0; i < 3; i++) {
    f.say(share)
    f.act(f.control('shareOnce'), 'shareOnce')
    await f.done()
  }
  assert.equal(f.control('approveBrief'), undefined)
  assert.equal(f.control('retryReply'), undefined)
  f.say('Who owns Atlas?')
  assert.equal(f.last().text, 'Maya owns Atlas.')
  assert.equal(f.calls.length, 3)
})
test('forgetting while a specialist is running invalidates that result and the next scheduled summary', async t => {
  const started = Promise.withResolvers(), gate = Promise.withResolvers()
  const f = fixture(t, undefined, async input => {
    started.resolve(input.notes)
    await gate.promise
    return { ...input, text: 'Stale specialist output' }
  })
  f.say('Remember that Maya owns Atlas.')
  f.say('Remember that Atlas needs QA.')
  f.say('Brief me on Atlas in 10 seconds.')
  f.say('Brief me on Atlas every day at 12:01 PM UTC.')
  f.say('Prepare a brief on Atlas.')
  f.router.dispatch()
  const notes = await started.promise
  try {
    assert.deepEqual(notes, ['Atlas needs QA.', 'Maya owns Atlas.'])
    f.say('Forget note #1.')
    f.act(f.control('confirmForget'), 'confirmForget')
  } finally { gate.resolve() }
  await f.router.settled()
  assert.equal(f.bot().messages.some(m => m.receipt || m.text === 'Stale specialist output'), false)
  assert.ok(f.control('retry'))
  f.restart()
  f.advance(10)
  assert.deepEqual(f.last().briefSources, [3])
  assert.doesNotMatch(f.last().text, /Maya/)
  f.advance(50)
  assert.match(f.last().text, /Atlas brief\n/)
  assert.deepEqual(f.last().briefSources, [3])
  assert.doesNotMatch(f.last().text, /Maya/)
  assert.equal(f.calls.length, 0)
})

test('forgetting updates controls and future retrieval without rewriting any delivered message in a delta', t => {
  const f = fixture(t)
  f.say('Remember my Atlas preference is weekly reports.')
  f.say('What do you remember?')
  f.act(f.control('forget1'), 'forget1')
  const before = f.router.snapshot()
  const cursor = before.workspaceID + ':' + before.revision
  f.act(f.control('confirmForget'), 'confirmForget')
  f.say('What do you remember?')
  const delta = f.router.snapshot(cursor)
  assert.equal(delta.baseRevision, before.revision)
  const patch = delta.bots[0]
  assert.equal(patch.messageStart, before.bots[0].messages.length)
  assert.deepEqual([...before.bots[0].messages, ...patch.messages], f.bot().messages)
  assert.deepEqual(patch.controls, [])
  assert.doesNotMatch(JSON.stringify(delta), /weekly reports|memoryForgotten|memoryDetail/)
  assert.doesNotMatch(f.last().text, /weekly reports/)
})

test('a pending offer protects the exact three newest matching notes, even when edited back to the same wording', async t => {
  const f = fixture(t)
  for (const text of ['Atlas old detail.', 'Atlas status.', 'Atlas needs QA.', 'Atlas feedback.']) {
    f.say('Remember that ' + text)
  }
  f.say(share)
  const firstOffer = f.control('shareOnce')
  assert.deepEqual(f.last().briefSources, [7, 5, 3])
  f.say('Update note #3: Atlas status.')
  assert.throws(() => f.act(firstOffer, 'shareOnce'), conflict)
  f.say(share)
  const next = f.control('shareOnce')
  f.say('Remember that Beacon is private.')
  f.act(next, 'shareOnce')
  await f.done()
  assert.equal(f.calls.length, 1)
  const payload = JSON.parse(f.calls[0].messages[0].content)
  assert.deepEqual(payload.notes, ['Atlas status.', 'Atlas feedback.', 'Atlas needs QA.'])
})

test('check-in stays local even with a selected provider, uses current notes and asks separately for refinement', async t => {
  const f = fixture(t)
  f.say('Remember that Atlas is blocked by Legal.')
  f.say('Update note #1: Atlas deadline is Friday.')
  f.say('Check in with Maya about Atlas')
  assert.match(f.last().text, /timeline/)
  assert.deepEqual(f.last().briefSources, [3])
  assert.doesNotMatch(f.last().text, /Friday|Legal|blocked/)
  const original = f.last()
  const offered = f.bot().followUps.at(-1)
  assert.equal(offered.state, 'offered')
  assert.equal(offered.due, null)
  assert.equal(f.calls.length, 0)
  f.restart()
  f.advance(3601)
  assert.deepEqual(f.last(), original)
  f.cmd({ type: 'act', id: offered.id, messageID: offered.messageID, version: offered.version, action: 'hour' })
  f.advance(3600)
  assert.equal(f.last().text, 'Reminder: Check in with Maya about Atlas')
  assert.equal(f.last().schedule.originalMessageID, offered.id - 1)
  f.say('Use Atlas notes once: Draft a short check-in for Maya asking about the next step. Omit private details.')
  assert.match(f.last().text, /Friday/)
  assert.doesNotMatch(f.last().text, /Legal/)
  assert.equal(f.calls.length, 0)
  f.act(f.control('shareOnce'), 'shareOnce')
  await f.done()
  assert.equal(f.calls.length, 1)
  assert.deepEqual(JSON.parse(f.calls[0].messages[0].content).notes, ['Atlas deadline is Friday.'])
  f.say('Forget note #3.')
  f.act(f.control('confirmForget'), 'confirmForget')
  f.say('帮我跟进 Atlas，问问小陈')
  assert.match(f.last().text, /下一步准备怎么做/)
  assert.deepEqual(f.last().briefSources, [])
  assert.equal(f.calls.length, 1)
})

test('project status survives restart and a stale or malformed update never invokes the provider', async t => {
  const f = fixture(t)
  const start = 'Check in with Maya about Atlas'
  f.say(start + '\nUpdate: Blocked by an internal review.')
  const [p] = f.bot().projects
  assert.equal(p.status,'draft')
  assert.equal(p.progressID,1)
  const prompt = start + '\n#' + p.version + ' Sent'
  const request = { type:'send', text:prompt, expectedProvider:'openai' }
  const requestID = randomUUID()
  f.cmd(request,requestID)
  f.restart()
  f.cmd(request,requestID)
  assert.equal(f.bot().messages.length,5)
  const [waiting] = f.bot().projects
  assert.equal(waiting.status,'waiting')
  f.say(prompt)
  assert.match(f.last().text,/changed/)
  f.say(start + '\n#' + waiting.version + ' Update: Approved.\nWatch secret')
  assert.match(f.last().text,/Who will take/)
  const [newer] = f.bot().projects
  assert.equal(newer.previousID,p.id)
  assert.equal(f.bot().followUps[0].state,'dismissed')
  assert.equal(f.bot().followUps[0].version,2)
  f.say('Remember that Atlas deadline is private.')
  assert.deepEqual(f.bot().projects[0].noteIDs,[9])
  f.say('Forget note #9.')
  f.act(f.control('confirmForget'),'confirmForget')
  assert.deepEqual(f.bot().projects[0].noteIDs,[])
  const offer = f.bot().followUps.at(-1)
  f.cmd({type:'act',id:offer.id,version:offer.version,messageID:offer.id,action:'hour'})
  f.say(start + '\n#' + newer.version + ' Finish')
  assert.equal(f.bot().projects[0].status,'done')
  assert.equal(f.bot().followUps.at(-1).state,'canceled')
  f.restart()
  const count = f.bot().messages.length
  f.advance(7200)
  assert.equal(f.bot().messages.length,count)
  f.say(start + '\n#9999 Update: Do not share this.')
  f.say(start + '\n#1 Update:')
  await f.done()
  assert.equal(f.calls.length,0)
  assert.deepEqual(f.bot().controls,[])
})
