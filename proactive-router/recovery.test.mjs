import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import http from 'node:http'
import https from 'node:https'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'

function fixture(t) {
  const directory = mkdtempSync(join(tmpdir(), 'router-recovery-'))
  let child
  async function stop(signal = 'SIGTERM') {
    if (!child || child.exitCode !== null || child.signalCode !== null) return
    const exit = once(child, 'exit')
    child.kill(signal)
    return (await exit)[1]
  }
  t.after(async () => {
    await stop()
    rmSync(directory, { recursive: true, force: true })
  })
  async function start(...args) {
    const flags = process.execArgv.filter(arg => arg === '--experimental-sqlite')
    child = spawn(process.execPath, [...flags, fileURLToPath(new URL('./service.mjs', import.meta.url)),
      '--data', directory, '--port', '0', ...args], { cwd: directory, env: {}, stdio: ['ignore', 'pipe', 'inherit'] })
    // Wait for this process to publish its endpoint, even on the second boot.
    await once(child.stdout, 'data', { signal: AbortSignal.timeout(8000) })
    const connection = JSON.parse(readFileSync(join(directory, 'connection.json'), 'utf8'))
    assert.match(connection.url, /^http:\/\/127\.0\.0\.1:\d+$/)
    return connection
  }
  return { directory, start, stop }
}

async function request({ url, token, ca }, command) {
  const client = ca ? https : http
  const req = client.request(url + (command ? '/v1/commands' : '/v1/workspace'), {
    agent: false, ca, rejectUnauthorized: true, signal: AbortSignal.timeout(5000),
    method: command ? 'POST' : 'GET',
    headers: { Authorization: 'Bearer ' + token, Origin: url, 'Content-Type': 'application/json' }
  })
  req.end(JSON.stringify(command))
  const [response] = await once(req, 'response')
  if (ca) assert.equal(response.socket.authorized, true)
  assert.equal(response.statusCode, 200)
  let data = ''
  for await (const chunk of response.setEncoding('utf8')) data += chunk
  return JSON.parse(data)
}

test('CLI recovers a committed reminder after SIGKILL and replays neither request nor delivery', async t => {
  const f = fixture(t)
  const first = await f.start()
  const { workspaceID } = await request(first)
  const command = { workspaceID, requestID: randomUUID(), type: 'send', botID: 'proactive',
    text: 'Remind me in 1 second to check the launch.' }
  const plan = (await request(first, command)).bots[0].followUps[0]
  assert.equal(plan.state, 'scheduled')
  assert.equal(await f.stop('SIGKILL'), 'SIGKILL')
  await sleep(Math.max(0, plan.due * 1000 + 30 - Date.now()))
  for (let i = 0; i < 2; i++) {
    const connection = await f.start()
    const state = await request(connection)
    assert.equal(state.workspaceID, workspaceID)
    assert.equal(state.bots[0].messages.length, 4)
    const deliveries = state.bots[0].messages.filter(m => m.schedule)
    assert.equal(deliveries.length, 1)
    const [delivery] = deliveries
    assert.equal(delivery.schedule.id, plan.id)
    assert.equal(delivery.schedule.version, plan.version)
    assert.equal(delivery.schedule.botID, command.botID)
    assert.equal(delivery.text, 'Reminder: check the launch.')
    assert.deepEqual(await request(connection, command), state)
    await f.stop()
  }
})

test('HTTP and verified loopback HTTPS share one workspace and one command receipt', async t => {
  const f = fixture(t)
  const cert = join(f.directory, 'test.crt'), key = join(f.directory, 'test.key')
  const config = join(f.directory, 'test.cnf')
  writeFileSync(config, '[req]\nprompt=no\ndistinguished_name=dn\nx509_extensions=ext\n' +
    '[dn]\nCN=127.0.0.1\n[ext]\nsubjectAltName=IP:127.0.0.1\n')
  try {
    execFileSync('openssl', ['req', '-newkey', 'rsa:2048', '-nodes', '-x509', '-days', '1',
      '-config', config, '-keyout', key, '-out', cert], { stdio: 'pipe', timeout: 10000 })
  } catch (error) {
    if (error.code === 'ENOENT') return t.skip('OpenSSL is unavailable for the temporary certificate.')
    throw error
  }
  const socket = createServer().listen(0, '127.0.0.1')
  await once(socket, 'listening')
  const url = 'https://127.0.0.1:' + socket.address().port
  await new Promise(resolve => socket.close(resolve))
  const local = await f.start('--origin', url, '--bind', '127.0.0.1', '--cert', cert, '--key', key)
  const secure = { url, token: local.token, ca: readFileSync(cert) }
  const { workspaceID } = await request(local)
  const command = { workspaceID, requestID: randomUUID(), type: 'send', botID: 'proactive',
    text: 'Remember that Maya owns Atlas.' }
  const accepted = await request(secure, command)
  assert.equal(accepted.bots[0].messages.length, 3)
  assert.deepEqual(await request(local, command), accepted)
  assert.deepEqual(await request(secure), accepted)
})
