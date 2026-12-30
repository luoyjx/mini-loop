import { test } from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { mkdtempSync, readFileSync, statSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { createRequire } from 'node:module'
import { startService } from './service.mjs'
import { initial } from './conversation.mjs'
import { openStore, publish } from './store.mjs'
import { issue, revoke } from './devices.mjs'

const phone = createRequire(import.meta.url)('../docs/proactive/phone-remote.js')
const cursor = view => view.workspaceID + ':' + view.revision
async function host(t, seed) {
  const directory = mkdtempSync(join(tmpdir(), 'delivery-'))
  t.after(() => rmSync(directory, { recursive:true }))
  if (seed) {
    const store = openStore(directory, initial)
    store.change(seed)
    store.close()
  }
  let server = await startService({ directory, port:0, manual:true })
  t.after(() => server.close())
  const file = name => join(directory, name)
  const local = JSON.parse(readFileSync(file('connection.json'))).token
  async function call({ path = '/v1/workspace', body, base, token = local } = {}) {
    return fetch(server.url + (body ? '/v1/commands' : path), {
      headers:{ Authorization:'Bearer ' + token, 'Content-Type':'application/json', ...(base && {'X-Proactive-Base':cursor(base)}) },
      method:body ? 'POST' : 'GET', body:body && JSON.stringify(body)
    })
  }
  async function json(options) {
    const response = await call(options)
    assert.equal(response.status, 200)
    return response.json()
  }
  return { file, directory, call, json, async restart() {
    await server.close()
    server = await startService({ directory, port:0, manual:true })
  } }
}
const send = (view, text) => ({ type:'send', text, botID:view.bots[0].id, requestID:randomUUID(), workspaceID:view.workspaceID })

test('delta and replay keep absolute positions, all bot metadata, selection and no private retrieval flags', async t => {
  const hostAPI = await host(t)
  const { json, restart } = hostAPI
  const base = await json()
  const note = send(base, 'Remember that Maya owns Atlas.')
  await json({ body:note })
  const body = send(base, 'Who owns Atlas?')
  const delta = await json({ base, body })
  assert.equal(delta.baseRevision, base.revision)
  assert.deepEqual(delta.bots[0].messages.at(-1).briefSources, [1])
  const full = await json()
  assert.deepEqual(phone.expand(delta, phone.cursorFor(base)), full)
  const replay = await json({ base:full, body })
  assert.equal(replay.bots[0].messages.length, 0)
  assert.equal(replay.revision, full.revision)
  const next = await json({ base:full, body:{ type:'create', name:'New', workspaceID:full.workspaceID, requestID:randomUUID() } })
  assert.equal(next.bots[0].id, next.selectedID)
  assert.equal(next.bots[0].messageStart, 0)
  assert.equal(next.bots[1].messageStart, full.bots[0].messages.length)
  const web = phone.snapshot(phone.expand(next, phone.cursorFor(full)))
  assert.deepEqual(web.bots[1].messages, full.bots[0].messages)
  const replacement = await json({ base:{...full, workspaceID:'other'} })
  assert.equal(replacement.baseRevision, undefined)
  await restart()
  assert.equal((await json({base:full})).baseRevision, undefined)
  const after = await json({ body:send(base,'Remember my tone preference is concise.') })
  assert.doesNotMatch(JSON.stringify(after), /memoryDetail|memoryForgotten|cloudBinding/)
})

test('mobile client rejects malformed, out-of-order and cross-chat changes before applying them', async t => {
  const {json} = await host(t)
  const base = await json()
  const delta = await json({base, body:send(base,'Remember that Maya owns Atlas.')})
  for (const corrupt of [
    d => d.revision = base.revision,
    d => d.baseRevision--,
    d => d.workspaceID = 'other',
    d => d.bots[0].messageStart--,
    d => d.bots[0].messageCount++,
    d => d.bots[0].messages.at(-1).briefSources = [0],
    d => d.bots[0].messages.at(-1).briefSources = [1,1],
    d => d.bots.length = 0
  ]) {
    const altered = structuredClone(delta)
    corrupt(altered)
    assert.throws(() => phone.snapshot(phone.expand(altered, phone.cursorFor(base))))
    assert.equal(base.bots[0].messages.length, 1)
  }
  assert.throws(() => phone.snapshot(delta))
})

test('10k messages over loopback: only the new exchange crosses the wire on a warm revision', async t => {
  const {json} = await host(t, state => {
    state.bots[0].messages = Array.from({length:10000}, (_, i) => ({
      role:i % 2 ? 'bot' : 'user', text:'Atlas project discussion for team meeting ' + i, at:1770000000 + i
    }))
  })
  const base = await json()
  const changed = await json({ base, body:send(base, 'What are you watching?') })
  const full = await json()
  const size = object => Buffer.byteLength(JSON.stringify(object))
  t.diagnostic('10k full=' + size(full) + ' bytes, delta=' + size(changed) + ' bytes')
  assert.equal(changed.bots[0].messages.length, 2)
  assert.ok(size(changed) * 100 < size(full))
  assert.deepEqual(phone.expand(changed, phone.cursorFor(base)), full)
})

test('new device receives only its scope, independent revocation and expiry apply to all endpoints', async t => {
  const { file, directory, json, call, restart } = await host(t)
  const reader = issue(directory, 'iPhone', file('reader'))
  const writer = issue(directory, 'Laptop', file('writer'), 'chat')
  assert.throws(() => issue(directory, 'Other', file('reader')))
  assert.equal(statSync(file('reader')).mode & 0o777, 0o600)
  const read = readFileSync(file('reader'), 'utf8').trim()
  const token = readFileSync(file('writer'), 'utf8').trim()
  assert.equal(reader.scope, 'read')
  const base = await json({ token:read })
  assert.equal(base.access, 'read')
  assert.equal(JSON.stringify(base).includes(read), false)
  const body = send(base, 'Remember that Atlas launches on Friday.')
  assert.equal((await call({ token:read, body })).status, 403)
  assert.equal((await json({ token, body })).access, 'chat')
  await restart()
  assert.equal((await json({ token:read })).bots[0].messages.length, 3)
  revoke(directory, reader.id)
  for (const path of ['/v1/workspace','/v1/streams']) assert.equal((await call({token:read, path})).status,401)
  assert.equal((await call({token:read,body})).status,401)
  assert.equal((await call({token})).status,200)
  publish(file('device-' + writer.id + '.json'), JSON.stringify({...writer,expires:Date.now()-100}))
  assert.equal((await call({token})).status,401)
  assert.equal((await json()).access,'owner')
  assert.throws(() => revoke(directory, '../bad'))
  assert.throws(() => issue(directory, 'Expired', file('bad'), 'chat', 0))
  writeFileSync(file('device-' + writer.id + '.json'), 'invalid')
  assert.equal((await call({token})).status,401)
})
