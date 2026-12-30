import { test } from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { mkdtempSync, chmodSync, statSync, rmSync, readFileSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { startService } from './service.mjs'
import { openWorkspace } from './workspace.mjs'
import { publish } from './store.mjs'

function scratch(t) {
  const path = mkdtempSync(join(tmpdir(), 'connected-check-'))
  t.after(() => rmSync(path, { recursive: true }))
  return path
}

async function service(t, options = {}) {
  const directory = scratch(t)
  const settings = { directory, port: 0, ...options }
  let live = await startService(settings)
  const access = join(directory, 'connection.json')
  const { url, token, managedSources } = JSON.parse(readFileSync(access, 'utf8'))
  assert.equal(url, live.url)
  assert.equal(managedSources, true)
  assert.equal(statSync(access).mode & 0o777, 0o600)
  t.after(async () => { await live.close() })
  const headers = { Authorization: 'Bearer ' + token }
  const get = async (suffix = '') => fetch(live.url + '/v1/workspace' + suffix, { headers })
  const post = async body => fetch(live.url + '/v1/commands', {
    method: 'POST', body: JSON.stringify(body),
    headers: { ...headers, Origin: live.url, 'Content-Type': 'application/json' }
  })
  return { directory, url, get, post, headers,
    async restart() { await live.close(); live = await startService(settings) } }
}

test('connected web assets are separate from the offline cache and authentication is required for data', async t => {
  const { url, headers, get } = await service(t)
  const page = await fetch(url + '/connected/phone.html')
  const html = await page.text()
  assert.match(html, /name="proactive-router"/)
  assert.match(html, /phone-remote.js/)
  assert.doesNotMatch(html, /work-sample|phone.webmanifest/)
  assert.equal(html.includes(headers.Authorization.slice(7)), false)
  assert.equal(page.headers.get('cache-control'), 'no-store')
  for (const path of ['/v1/workspace', '/connected/connection.json', '/connected/phone-sw.js']) {
    assert.equal((await fetch(url + path)).status, 401)
  }
  for (const origin of ['null', 'https://example.com']) {
    assert.equal((await fetch(url + '/v1/workspace', { headers: { ...headers, Origin: origin } })).status, 403)
  }
  const revision = (await (await get()).json()).revision
  assert.equal((await get('?since=' + revision)).status, 204)
  assert.equal((await fetch(url + '/v1/inbox', { headers })).status, 404)
  for (const [body, type, status] of [['{}', 'text/plain', 415], ['x', 'application/json', 400],
    ['x'.repeat(32769), 'application/json', 413]]) {
    assert.equal((await fetch(url + '/v1/commands', { method: 'POST', headers: { ...headers, 'Content-Type': type }, body })).status, status)
  }
})

test('two clients share the same accepted turn and one delivery while both clients are away', async t => {
  const f = await service(t)
  const { workspaceID } = await (await f.get()).json()
  const request = { type: 'send', workspaceID, botID: 'proactive', requestID: randomUUID(),
    text: 'Remind me in 1 second to review Atlas.' }
  const [a, b] = await Promise.all([f.post(request), f.post(request)])
  assert.equal(a.status, 200)
  const saved = await a.json()
  assert.deepEqual(await b.json(), saved)
  await sleep(1200)
  const due = await (await f.get()).json()
  assert.equal(due.bots[0].messages.length, 4)
  assert.equal(due.bots[0].messages.at(-1).text, 'Reminder: review Atlas.')
  await f.restart()
  assert.deepEqual(await (await f.post(request)).json(), due)
  assert.equal((await f.post({ ...request, text: 'Another' })).status, 409)
  assert.equal((await f.post({ ...request, requestID: randomUUID(), type: 'complete', result: 'Fake' })).status, 400)
})

test('a real source event requires a Bot grant and an explicit click before specialist work starts', async t => {
  const file = join(scratch(t), 'Atlas.md')
  writeFileSync(file, 'Normal project discussion\n')
  const f = await service(t, { interval: 40 })
  const config = join(f.directory, 'sources.json')
  const original = await (await f.get()).json()
  publish(config, JSON.stringify({ Atlas: file }))
  const granted = await (await f.get('?since=' + original.revision)).json()
  assert.deepEqual(granted.sources, ['Atlas'])
  assert.equal(granted.bots[0].controls.length, 0)
  const send = data => f.post({ botID: 'proactive', requestID: randomUUID(), workspaceID: original.workspaceID, ...data })
  async function waitFor(condition) {
    for (let i = 0; i < 100; i++) {
      const bot = (await (await f.get()).json()).bots[0]
      if (condition(bot)) return bot
      await sleep(40)
    }
    assert.fail('Missing Router state. Controls ' + JSON.stringify((await (await f.get()).json()).bots[0].controls))
  }
  assert.equal((await send({ type: 'send', text: 'Watch Atlas' })).status, 200)
  await waitFor(bot => bot.controls[0]?.label.startsWith('Watching'))
  writeFileSync(file, 'Risk: Atlas handoff is blocked.\n- [ ] Confirm the owner.')
  const changed = await waitFor(bot => bot.messages.some(m => m.event))
  assert.equal(changed.messages.some(m => m.receipt), false)
  const { id, version } = changed.controls.find(c => c.actions.some(a => a.key === 'prepare'))
  const accepted = await (await send({ type: 'control', id, version, action: 'prepare' })).json()
  assert.equal(accepted.bots[0].controls.at(-1).label, 'Queued')
  const completed = await waitFor(bot => bot.messages.some(m => m.receipt))
  assert.match(completed.messages.at(-1).text, /handoff is blocked/)
  assert.equal(completed.messages.at(-1).receipt.source.id, 'Atlas')
  assert.equal(JSON.stringify(completed).includes(file), false)
  publish(config, '{}')
  const stopped = await waitFor(bot => bot.controls[0].label === 'Stopped')
  assert.match(stopped.messages.at(-1).text, /access was removed/)
})

test('local grants fail closed, cannot shadow an operator source, and cannot be set through chat', t => {
  const directory = scratch(t)
  const config = join(directory, 'sources.json')
  const r = openWorkspace({ directory, managedSources: true, manual: true, sources: { Atlas: '/tmp/Atlas.md' } })
  t.after(() => r.close())
  const workspaceID = r.snapshot().workspaceID
  publish(config, JSON.stringify({ atlas: '/tmp/Other.md', Engineering: '/tmp/launch.md' }))
  assert.deepEqual(r.snapshot().sources, ['Atlas', 'Engineering'])
  const cmd = { botID: 'proactive', type: 'send', requestID: randomUUID(), workspaceID }
  r.command({ ...cmd, text: 'Watch /tmp/Other.md' })
  assert.equal(r.snapshot().bots[0].controls.length, 0)
  chmodSync(config, 0o644)
  assert.deepEqual(r.snapshot().sources, ['Atlas'])
  publish(config, 'not valid')
  assert.deepEqual(r.snapshot().sources, ['Atlas'])
  publish(config, JSON.stringify({ Audit: 'relative.txt' }))
  assert.deepEqual(r.snapshot().sources, ['Atlas'])
})
