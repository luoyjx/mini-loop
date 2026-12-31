// Offline interaction study only. No Router, permission service, or mail client.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import study from './dispatch-model.js'

const { sample, start, transition } = study
const act = (state, type, now = 0, fields = {}) =>
  transition(state, { version: state.version, type, ...fields }, now)
const draft = scenario => act(act(act(start(scenario), 'draft'), 'accepted'), 'ready')
const review = scenario => act(draft(scenario), 'review')

test('Drafting and sending are separate decisions, each accepted only once', () => {
  const queued = act(start(), 'draft')
  assert.equal(queued.stage, 'queued')
  assert.equal(act(queued, 'draft'), queued)
  const ready = draft('standard')
  assert.equal(act(ready, 'send'), ready)
  assert.equal(act(ready, 'keep').stage, 'kept')
  const pending = act(ready, 'review')
  assert.deepEqual(pending.review, { ...sample, revision: 1, until: 60_000 })
  const sending = act(pending, 'send', 59_999)
  assert.equal(sending.stage, 'sending')
  assert.deepEqual(sending.submitted, pending.review)
  assert.equal(sending.review, null)
  assert.equal(act(sending, 'send'), sending)
  const sent = act(sending, 'ack')
  assert.equal(sent.stage, 'sent')
  assert.ok(sent.receipt)
  assert.equal(act(sent, 'ack'), sent)
})

test('Offline prevents dispatch and a reader cannot even dismiss the proposal', () => {
  const offline = start('offline')
  assert.equal(act(offline, 'draft'), offline)
  assert.equal(act(offline, 'dismiss').stage, 'dismissed')
  const reader = start('reader')
  for (const type of ['draft', 'dismiss']) assert.equal(act(reader, type), reader)
})

test('Stopping queued or running work requires acknowledgment and ignores late events', () => {
  const queued = act(start(), 'draft')
  for (const work of [queued, act(queued, 'accepted')]) {
    const stopping = act(work, 'stop')
    assert.equal(stopping.stage, 'stopping')
    assert.equal(act(stopping, 'ack', 0, { version: work.version }), stopping)
    const stopped = act(stopping, 'ack')
    assert.equal(stopped.stage, 'stopped')
    for (const state of [stopping, stopped]) {
      for (const event of ['accepted', 'ready']) assert.equal(act(state, event), state)
    }
  }
})

test('Editing drops the review and an old confirmation cannot submit the new draft', () => {
  const old = review('standard')
  const edit = act(old, 'edit')
  assert.equal(edit.review, null)
  for (const body of ['  ', 'x'.repeat(1001)]) assert.equal(act(edit, 'save', 0, { body }), edit)
  const saved = act(edit, 'save', 0, { body: ' Friday at noon. ' })
  assert.equal(act(saved, 'send'), saved)
  const next = act(saved, 'review')
  assert.equal(next.review.revision, old.review.revision + 1)
  assert.equal(next.review.body, 'Friday at noon.')
  assert.equal(act(next, 'send', 0, { version: old.version }), next)
  assert.deepEqual(act(next, 'send').submitted, next.review)
})

test('A change on the Mac requires a fresh preview before sending', () => {
  const old = review('changed')
  const changed = act(old, 'send')
  assert.equal(changed.stage, 'changed')
  assert.equal(changed.review, null)
  assert.equal(changed.previous, old.review.body)
  assert.equal(act(changed, 'send'), changed)
  const next = act(changed, 'review')
  assert.notEqual(next.review.body, old.review.body)
  assert.deepEqual(act(next, 'send').submitted, next.review)
})

test('Simulated sign-in returns to review and revoked access blocks submission', () => {
  const handoff = review('handoff')
  assert.equal(handoff.stage, 'handoff')
  assert.equal(act(handoff, 'send'), handoff)
  const verified = act(handoff, 'verified')
  assert.equal(verified.stage, 'review')
  assert.equal(verified.submitted, undefined)
  assert.equal(act(act(act(verified, 'edit'), 'back'), 'review').stage, 'review')
  const denied = act(review('revoked'), 'send')
  assert.equal(denied.stage, 'revoked')
  assert.equal(denied.review, null)
  assert.equal(denied.submitted, undefined)
  assert.equal(act(denied, 'send'), denied)
})

test('Expiration is enforced at the deadline even before the timer fires', () => {
  const pending = review('expired')
  assert.equal(act(pending, 'expire', 4999), pending)
  for (const event of ['send', 'expire']) {
    const expired = act(pending, event, 5000)
    assert.equal(expired.stage, 'expired')
    assert.equal(expired.review, null)
    const next = act(expired, 'review', 5100)
    assert.equal(next.review.until, 65_100)
    assert.equal(act(next, 'send', 5100, { version: pending.version }), next)
  }
})

test('A missing receipt allows reconciliation without resubmitting', () => {
  const sending = act(review('lost'), 'send')
  const unknown = act(sending, 'ack')
  assert.equal(unknown.stage, 'unknown')
  assert.equal(unknown.receipt, null)
  assert.equal(act(unknown, 'found'), unknown)
  const checking = act(unknown, 'check')
  assert.equal(checking.stage, 'checking')
  assert.equal(act(checking, 'check'), checking)
  const sent = act(checking, 'found')
  assert.equal(sent.stage, 'sent')
  assert.ok(sent.receipt)
  for (const state of [unknown, checking, sent]) {
    assert.equal(act(state, 'send'), state)
    assert.deepEqual(state.submitted, sending.submitted)
  }
})
