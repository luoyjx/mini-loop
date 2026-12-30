import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { setTimeout as sleep } from 'node:timers/promises'
import assert from 'node:assert/strict'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createServer } from 'node:http'
import { issue, revoke } from '../../proactive-router/devices.mjs'
import { startService } from '../../proactive-router/service.mjs'

// The Debug application creates a temporary native archive. Both it and
// the real Router use this run's private connection file, never a user's.
if (!process.argv[2]) throw new Error('Pass the path to a Debug build of Proactive.app')
const directory = mkdtempSync(join(tmpdir(), 'router-check-'))
const file = join(directory, 'Atlas.md')
writeFileSync(file, '# Atlas project\n\n- [ ] Maya to confirm rollout timing.\nPrice: $1,750\n')
// Exercise the real workspace transport without making any provider calls.
let calls = 0
async function streamReply({ provider, maxTokens, signal, onText }) {
  assert.equal(provider, 'openai')
  assert.equal(maxTokens, 320)
  calls++
  const first = 'Hi Maya, can you confirm the launch date'
  onText(first)
  // Screen capture time varies with host load. Complete reply one only
  // once the interleaved local answer is visible. Reply two must be stopped.
  const permit = join(directory, 'finish-reply')
  const deadline = Date.now() + 18000
  while (calls !== 1 || !existsSync(permit)) {
    assert.ok(Date.now() < deadline, 'Expected the native client to finish or stop this reply')
    await sleep(60, undefined, { signal })
  }
  const second = ' before Friday’s review?'
  onText(second)
  return { model: 'gpt-6-luna', text: first + second, inputTokens: 48, outputTokens: 18, cachedTokens: 0 }
}
// A separate test-only connection lets the client encounter a damaged
// delta, an accepted command with a missing receipt and a revoked device.
// Only temporary test credentials are used. All forwarding stays on loopback.
let creations = 0, lostReceipts = 0, revoked = false
async function recoveryConnection(url) {
  const receiver = issue(directory, 'Reader', join(directory, 'reader.key'))
  issue(directory, 'Writer', join(directory, 'writer.key'), 'chat')
  const relay = createServer(async (req, res) => {
    try {
      const { method, headers } = req
      assert.match(req.url, /^\/v1\/(workspace(\?since=\d+)?|commands|streams)$/)
      if (!revoked && existsSync(join(directory, 'revoke-reader'))) {
        revoke(directory, receiver.id)
        revoked = true
      }
      if (lostReceipts && !existsSync(join(directory, 'restore'))) return res.writeHead(503).end()
      const outgoing = { Authorization: headers.authorization, 'Content-Type': 'application/json' }
      if (headers['x-proactive-base']) outgoing['X-Proactive-Base'] = headers['x-proactive-base']
      const chunks = []
      for await (const chunk of req) chunks.push(chunk)
      const body = method === 'POST' ? Buffer.concat(chunks) : undefined
      const result = await fetch(url + req.url, { method, body, headers: outgoing, redirect: 'error' })
      if (result.status === 204) return res.writeHead(204).end()
      const payload = await result.json()
      if (body && result.status === 200) {
        const command = JSON.parse(body)
        if (command.type === 'create') {
          creations++
          assert.ok(payload.selectedID && Number.isInteger(payload.baseRevision))
          payload.bots[0].messageCount++
        } else if (command.type === 'send') {
          lostReceipts++
          return res.writeHead(503).end()
        }
      }
      res.writeHead(result.status, { 'content-type': 'application/json' }).end(JSON.stringify(payload))
    } catch (error) {
      console.error('Recovery fixture failed', error.message)
      res.writeHead(500).end()
    }
  })
  relay.listen(0, '127.0.0.1')
  await once(relay, 'listening')
  for (const device of ['writer', 'reader']) {
    const token = readFileSync(join(directory, device + '.key'), 'utf8').trim()
    const setup = { url: 'http://127.0.0.1:' + relay.address().port, token }
    writeFileSync(join(directory, device + '.json'), JSON.stringify(setup), { mode: 0o600, flag: 'wx' })
  }
  return relay
}

let service, relay
try {
  service = await startService({ directory, port: 0, sources: { Atlas: file }, interval: 300, streamReply })
  relay = await recoveryConnection(service.url)
  const check = spawn(resolve(process.argv[2], 'Contents/MacOS/Proactive'), ['--router-check'], {
    stdio: 'inherit', timeout: 90_000,
    env: { ...process.env, PROACTIVE_ROUTER_TEST_FILE: join(directory, 'connection.json') }
  })
  const [status] = await once(check, 'exit')
  process.exitCode = status ?? 1
  if (status === 0) {
    assert.equal(calls, 2)
    assert.equal(creations, 1)
    assert.equal(lostReceipts, 1)
    assert.equal(revoked, true)
  }
} finally {
  if (relay) {
    relay.close()
    relay.closeAllConnections()
  }
  await service?.close()
  rmSync(directory, { recursive: true, force: true })
}
