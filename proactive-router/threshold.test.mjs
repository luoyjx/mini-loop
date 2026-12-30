import { test } from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { mkdtempSync, rmSync, writeFileSync, readFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { digest, publish } from './store.mjs'
import { readSource } from './source.mjs'
import { openWorkspace } from './workspace.mjs'

const first = 'proactive'
const alert = 'Alert me when Atlas is below $1,800.'
const conflict = error => error.status === 409
function fixture(t, read) {
  const directory = mkdtempSync(join(tmpdir(), 'proactive-threshold-'))
  const file = join(directory, 'atlas.md')
  writeFileSync(file, 'Price: $2,100')
  publish(join(directory, 'models.json'), JSON.stringify({
    providers: { openai: { key: 'mock-openai' } }, defaultProvider: 'openai', dailyBudgetUSD: 1, maxOutputTokens: 512
  }))
  let at = Date.UTC(2026, 11, 31, 12) / 1000
  const options = { directory, sources: { Atlas: file }, clock: () => at, manual: true, read,
    streamReply: () => { throw new Error('Unexpected model dispatch') } }
  let owner = openWorkspace(options)
  t.after(() => { owner.close(); rmSync(directory, { recursive: true }) })
  const workspaceID = owner.snapshot().workspaceID
  const bot = (id = first) => owner.snapshot().bots.find(b => b.id === id)
  const cmd = (fields, requestID = randomUUID()) =>
    owner.command({ workspaceID, botID: first, requestID, ...fields })
  const say = (text, botID = first) => cmd({ type: 'send', text, botID, expectedProvider: 'openai' })
  const act = (row, action, botID = first) =>
    cmd({ type: 'control', id: row.id, version: row.version, action, botID })
  return {
    bot, cmd, say, act, file, get owner() { return owner },
    control: key => bot().controls.find(c => c.actions.some(a => a.key === key)),
    alerts: id => bot(id).messages.filter(m => m.priceAlert),
    async watch() { say('Watch Atlas.'); await owner.refreshSources() },
    async update(text) { writeFileSync(file, text); await owner.refreshSources() },
    advance(seconds) { at += seconds; owner.runDue() },
    restart(changes) { owner.close(); owner = openWorkspace({ ...options, ...changes }) }
  }
}

test('12 silent price observations, one low and a durable new-low baseline, with a real file and no model calls', async t => {
  const f = fixture(t)
  await f.watch()
  f.say('Alert me when Atlas is below $2,000.')
  const size = f.bot().messages.length
  for (let i = 11; i >= 0; i--) await f.update('Price: $' + (2000 + i))
  assert.equal(f.bot().messages.length, size)
  const content = '# Vendor quote\nPrice: $1,860.00'
  await f.update(content)
  assert.equal(f.alerts().length, 1)
  const [firstLow] = f.alerts()
  assert.equal(firstLow.priceAlert.currency, 'USD')
  assert.equal(firstLow.priceAlert.priceCents, 186000)
  assert.equal(firstLow.priceAlert.limitCents, 200000)
  assert.equal(firstLow.priceAlert.line, 2)
  assert.equal(firstLow.priceAlert.sourceVersion, digest(content))
  assert.match(firstLow.text, /\$1,860/)
  f.restart()
  const revision = f.owner.revision
  await f.owner.refreshSources()
  assert.equal(f.owner.revision, revision)
  await f.update('Price: USD 1860')
  await f.update('Price: $1,930')
  await f.update('Price: $2,100')
  await f.update('Price: $1,900')
  assert.equal(f.alerts().length, 1)
  await f.update('Price: $1,859.99')
  assert.equal(f.alerts()[1].priceAlert.priceCents, 185999)
  assert.deepEqual(f.alerts()[0], firstLow)
  f.say('What are my price alerts?')
  assert.match(f.bot().messages.at(-1).text, /best reported \$1,859.99/)
  assert.equal(f.owner.snapshot().models.usage.requests, 0)
  assert.equal(f.control('stopReply'), undefined)
})

test('a limit edit rejects in-flight reads, stale edits and buttons, then posts only the new qualifying price', async t => {
  // Reuse the scenario's numerical thresholds, with USD-denominated test
  // quotes. Currency conversion and fare purchasing are outside this connector.
  const scenario = JSON.parse(readFileSync(new URL('../docs/proactive/examples/fare-v1.json', import.meta.url)))
  const started = Promise.withResolvers(), release = Promise.withResolvers()
  let block = false
  const f = fixture(t, async path => {
    const source = await readSource(path)
    if (block) { started.resolve(); await release.promise }
    return source
  })
  await f.watch()
  f.say('Alert me when Atlas is below $2,000.')
  await f.update('Price: $1860')
  const old = f.control('pricePause')
  block = true
  const pending = f.update('Price: $' + scenario.checks[0].amount_minor / 100)
  await started.promise
  try {
    f.say('Change the Atlas price alert from $2,000 to $1,700.')
    assert.throws(() => f.act(old, 'pricePause'), conflict)
    f.say('Change the Atlas price alert from $2,000 to $1,750.')
    assert.match(f.bot().messages.at(-1).text, /No edit made/)
  } finally { release.resolve() }
  await pending
  assert.equal(f.alerts().length, 1)
  await f.update('Price: $' + scenario.checks[1].amount_minor / 100)
  assert.equal(f.alerts().length, 1)
  await f.update('Price: $' + scenario.checks[2].amount_minor / 100)
  assert.deepEqual(f.alerts().map(m => m.priceAlert.priceCents), [186000, 166000])
  assert.equal(f.alerts()[1].priceAlert.limitCents, scenario.change.request.limit.minor)
  await f.update('Price: $1,680')
  assert.equal(f.alerts().length, 2)
  f.say('Change the Atlas price alert to $1,900.')
  await f.owner.refreshSources()
  assert.equal(f.alerts().length, 3)
  assert.equal(f.alerts()[2].priceAlert.priceCents, 168000)
})

test('quiet hours recheck once, suppress withdrawn prices and retain only a still-current low', async t => {
  const f = fixture(t)
  await f.watch()
  f.say('Quiet hours from 11 AM to 1 PM UTC.')
  f.say(alert)
  await f.update('Price: $1,700')
  await f.update('Price: $1,620')
  const rev = f.owner.revision
  await f.owner.refreshSources()
  assert.equal(f.owner.revision, rev)
  assert.equal(f.alerts().length, 0)
  f.restart()
  f.advance(3600)
  await f.owner.refreshSources()
  assert.deepEqual(f.alerts().map(m => m.priceAlert.priceCents), [162000])
  await f.owner.refreshSources()
  assert.equal(f.alerts().length, 1)
  f.advance(23 * 3600)
  await f.update('Price: $1,610')
  await f.update('Price: $1,800')
  f.advance(3600)
  await f.owner.refreshSources()
  assert.equal(f.alerts().length, 1)
  await f.update('Price: $1,615')
  assert.equal(f.alerts().length, 2)
})

test('one explicit USD field only, no code examples, ambiguous lines, other currencies or partial prices', async t => {
  const f = fixture(t)
  await f.watch()
  f.say(alert)
  for (const text of [
    'A quote at $1,600', '> Price: $500', 'Price: 1600', 'Price: CAD $1,600', 'Price: $1,600 EUR',
    'Price: -$200', 'Price: $0', 'Price: $1,60.00', 'Price: $1,600.000', 'Price: $100 to $120',
    'Price: $1500\nPrice: $1600', 'Price: $1,540\nPrice: TBD', '~~~\nPrice: $90\n~~~',
    '<!--\nPrice: $200\n-->', '    Price: $1,600', 'Price: $1,800'
  ]) await f.update(text)
  assert.equal(f.alerts().length, 0)
  await f.update('Price: $1,799.99')
  assert.equal(f.alerts().length, 1)
})

test('watch authority, bot isolation, pause, resume, stop and grant replacement survive restart', async t => {
  const f = fixture(t)
  f.say(alert)
  assert.equal(f.control('pricePause'), undefined)
  await f.watch()
  await f.update('Price: $1,500')
  f.say(alert)
  f.say(alert)
  await f.owner.refreshSources()
  assert.equal(f.alerts().length, 1)
  const other = f.cmd({ type: 'create', name: 'Other' }).selectedID
  f.say(alert, other)
  const row = f.control('pricePause')
  assert.throws(() => f.act(row, 'pricePause', other), conflict)
  f.act(row, 'pricePause')
  assert.throws(() => f.act(row, 'pricePause'), conflict)
  await f.update('Price: $1,490')
  assert.equal(f.alerts().length, 1)
  f.restart()
  f.say('Resume Atlas price alert.')
  await f.owner.refreshSources()
  assert.equal(f.alerts().length, 2)
  assert.equal(f.alerts(other).length, 0)
  f.say('Cancel Atlas price alert.')
  await f.update('Price: $1,480')
  assert.equal(f.alerts().length, 2)
  f.say(alert)
  const beforeStop = f.control('priceCancel')
  f.say('Stop watching Atlas.')
  assert.throws(() => f.act(beforeStop, 'priceCancel'), conflict)
  await f.watch()
  await f.update('Price: $1,450')
  assert.equal(f.alerts().length, 2)
  f.say(alert)
  const beforeRevoke = f.control('priceCancel')
  f.restart({ sources: {} })
  assert.equal(f.control('pricePause'), undefined)
  assert.throws(() => f.act(beforeRevoke, 'priceCancel'), conflict)
  assert.equal(f.control('stopReply'), undefined)
})
