import test from 'node:test'
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { link, mkdir, mkdtemp, readFile, rename, rm, symlink, utimes, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { readSource, sourceByteLimit, summarizeChange } from './source.mjs'

async function folder(t) {
  const dir = await mkdtemp(join(tmpdir(), 'proactive-source-'))
  t.after(() => rm(dir, { recursive: true, force: true }))
  return dir
}

test('a read-only note snapshot has stable content identity and the file update time', async t => {
  const dir = await folder(t)
  const path = join(dir, 'launch.md')
  const text = '# Launch\r\n- QA approved. 📅\r\n'
  await writeFile(path, text)
  const time = 1780401600
  await utimes(path, time, time)
  const snapshot = await readSource(path)
  assert.deepEqual(snapshot, {
    version: createHash('sha256').update(text).digest('hex'), updatedAt: time, text
  })
  assert.equal(await readFile(path, 'utf8'), text)
  await utimes(path, time + 300, time + 300)
  assert.equal((await readSource(path)).version, snapshot.version)
  const replacement = join(dir, 'new.txt')
  await writeFile(replacement, 'Launch blocked by billing.')
  await rename(replacement, path)
  assert.notEqual((await readSource(path)).version, snapshot.version)
})

test('invalid or unavailable evidence fails explicitly without disclosing local paths', async t => {
  const dir = await folder(t)
  async function denied(path) {
    await assert.rejects(readSource(path), { message: 'The selected project notes could not be read.' })
  }
  const path = join(dir, 'private.txt')
  await denied(path)
  await denied('private.txt')
  for (const input of [Buffer.from([0xc0, 0xff]), 'hidden\0suffix', 'a'.repeat(sourceByteLimit + 1)]) {
    await writeFile(path, input)
    await denied(path)
  }
  await writeFile(path, 'a'.repeat(sourceByteLimit))
  assert.equal((await readSource(path)).text.length, sourceByteLimit)
  const dirAsFile = join(dir, 'folder.md')
  await mkdir(dirAsFile)
  await denied(dirAsFile)
  const wrongType = join(dir, 'launch.js')
  await writeFile(wrongType, 'unrelated')
  await denied(wrongType)
  const indirect = join(dir, 'linked.md')
  await symlink(path, indirect)
  await denied(indirect)
  const alias = join(dir, 'alias')
  await symlink(dir, alias)
  await denied(join(alias, 'private.txt'))
  await link(path, join(dir, 'second.md'))
  await denied(path)
})

test('whitespace, reordering, replay and an old risk do not create fresh alerts', () => {
  const initial = 'Risk: Checkout failed.\nDesign is reviewing the copy.'
  assert.equal(summarizeChange(initial, '  Design is reviewing the copy.\r\n- Risk: Checkout failed.'), null)
  assert.equal(summarizeChange(initial, initial + '\n\nRisk: Checkout failed.'), null)
  for (const addition of ['Edited copy', 'No blockers.', '[x] Confirm deadline', 'Resolved: QA was blocked']) {
    assert.equal(summarizeChange(initial, initial + '\n' + addition).important, false)
  }
  assert.equal(summarizeChange(initial, 'Design is reviewing the copy.').important, false)
  assert.equal(summarizeChange(initial, initial + '\n~~~\nCritical incident\n~~~'), null)
})

test('new material facts carry a bounded plain quote and original line number', () => {
  for (const line of ['Risk: QA failed', 'New deadline March 14', 'Decision: postpone', '- [ ] Ask Legal',
    'Action item: Review the draft', '## Blockers\nPayment service']) {
    assert.equal(summarizeChange('', line).important, true, line)
  }
  const update = 'Routine edit\nApproved\n\n- QA blocked by Acme.\u202e'
  assert.deepEqual(summarizeChange('QA blocked by Legal.', update),
    { important: true, summary: 'Line 4 · “QA blocked by Acme.”' })
  const { summary } = summarizeChange('', 'Action: ' + '📅'.repeat(4000))
  assert.ok(summary.length < 260 && !summary.includes('\ufffd'))
})
