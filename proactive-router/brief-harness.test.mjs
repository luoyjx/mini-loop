import test from 'node:test'
import assert from 'node:assert/strict'
import { prepareBrief } from './brief-harness.mjs'

const task = {
  jobID: 'job-1', botID: 'bot-2', topic: 'Atlas-launch',
  notes: ['Maya owns the Atlas-launch review.', 'Next step: Ask Legal to sign off.'],
  source: {
    id: 'release-notes', version: '123456abcdef7890', updatedAt: 1780401600,
    text: '# Atlas\n\nDesign is ready.\n- Deadline moved to June 12.\n- Billing is blocked by QA.'
  }
}

test('fixed child produces a brief from supplied evidence and returns both routing IDs', async () => {
  const result = await prepareBrief({ ...task, history: 'Other bot', draft: 'Private draft', path: '/unrelated' })
  assert.deepEqual(Object.keys(result).sort(), ['botID', 'jobID', 'text'])
  assert.equal(result.jobID, 'job-1')
  assert.equal(result.botID, 'bot-2')
  assert.match(result.text, /Atlas-launch · Project brief/)
  assert.match(result.text, /Risks and blockers\n• Billing is blocked by QA\. \[line 5\]/)
  assert.match(result.text, /Dates and decisions\n• Deadline moved to June 12\. \[line 4\]/)
  assert.match(result.text, /Maya owns the Atlas-launch review\. \[note 1\]/)
  assert.match(result.text, /Source · release-notes · 123456abcdef/)
  assert.doesNotMatch(result.text, /Other bot|Private draft|unrelated/)
})

test('notes and a selected document work independently, with duplicate evidence collapsed', async () => {
  const notes = ['Next step: Review the quote.', 'Next step: Review the quote.']
  const fromNotes = await prepareBrief({ ...task, notes, source: null })
  assert.match(fromNotes.text, /Next steps\n• Next step: Review the quote\./)
  assert.equal(fromNotes.text.match(/Review the quote/g).length, 1)
  assert.doesNotMatch(fromNotes.text, /release-notes|Billing/)
  const fromFile = await prepareBrief({ ...task, notes: [] })
  assert.match(fromFile.text, /Suggested follow-up/)
  assert.doesNotMatch(fromFile.text, /Maya/)
})

test('results stay bounded and retain a cited sample when evidence has many items', async () => {
  const notes = Array.from({ length: 50 }, (_, n) => 'Action item ' + n + ' ' + 'a'.repeat(3900))
  const { text } = await prepareBrief({ ...task, notes })
  assert.match(text, /showing 3 of 50/)
  assert.ok(text.length <= 4000)
})

test('invalid scope, empty inputs and canceled jobs do not return a completion receipt', async () => {
  for (const patch of [{ jobID: '' }, { topic: 'one\ntwo' }, { notes: [], source: null },
    { notes: ['a'.repeat(4001)] }, { source: { ...task.source, updatedAt: NaN } }]) {
    await assert.rejects(prepareBrief({ ...task, ...patch }))
  }
  const control = new AbortController()
  const running = prepareBrief(task, { signal: control.signal })
  control.abort()
  await assert.rejects(running, { name: 'AbortError' })
  await assert.rejects(prepareBrief(task, { signal: control.signal }), { name: 'AbortError' })
})
