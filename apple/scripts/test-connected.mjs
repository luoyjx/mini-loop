import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { setTimeout as sleep } from 'node:timers/promises'
import assert from 'node:assert/strict'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { createServer } from 'node:http'
import { issue, revoke } from '../../proactive-router/devices.mjs'
import { startDisplay } from '../../proactive-router/rfb-fixture.mjs'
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
let creations = 0, lostReceipts = 0, denials = 0, revoked = false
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
      if (body && JSON.parse(body).text === 'Test a denied operation.') {
        denials++
        return res.writeHead(422, {'content-type':'application/json'})
          .end(JSON.stringify({error:'This operation is unavailable.'}))
      }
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

// No network transport for mail. Install test-only credentials only after
// the native app has confirmed that an unconfigured Router can keep a draft.
const mailFrom = 'alex@example.com'
let draft, submissions = 0, lookups = 0
async function localGraph(url, options) {
  const root = 'https://graph.microsoft.com/v1.0/me'
  assert.equal(options.headers.Authorization, 'Bearer fake-test-native-mail')
  if (url === root + '?$select=mail') return Response.json({ mail: mailFrom })
  if (url === root + '/messages') {
    assert.equal(draft, undefined)
    const fields = JSON.parse(options.body)
    assert.equal(fields.subject, 'Atlas confirmation')
    assert.equal(fields.body.content, 'Please confirm Friday.')
    assert.deepEqual(fields.toRecipients, [{ emailAddress: { address: 'maya@example.org' } }])
    draft = { ...fields, id: 'example123', changeKey: 'A', isDraft: true, hasAttachments: false,
      ccRecipients: [], bccRecipients: [], replyTo: [], attachments: [] }
    return Response.json(draft, {status:201})
  }
  if (url === root + '/messages/example123/send') {
    submissions++
    assert.equal(submissions, 1)
    const from = {emailAddress:{address:mailFrom}}
    draft = {...draft, changeKey:'B', isDraft:false, from, sender:from,
      parentFolderId:'sentFolder', sentDateTime:'2026-12-31T13:00:00Z'}
    return new Response(null, {status:202})
  }
  if (url === root + '/mailFolders/sentitems?$select=id') {
    lookups++
    return Response.json({id:'sentFolder'})
  }
  if (url.startsWith(root + '/messages/example123?$select=')) return Response.json(draft)
  throw new Error('Unexpected mail fixture request')
}

let service, relay, mailboxTimer, display
try {
  display = await startDisplay(directory)
  writeFileSync(join(directory, 'computers.json'), JSON.stringify([
    {id:'browser', label:'Research', kind:'browser', url:'https://example.org/browser'},
    {id:'cloud', label:'Office PC', kind:'desktop', url:'https://example.org/desktop'},
    {id:'studio', label:'Studio', kind:'vnc', socket:'studio.sock', control:true}
  ]), {mode:0o600, flag:'wx'})
  service = await startService({ directory, port: 0, sources: { Atlas: file }, interval: 300, streamReply, mailOptions: { fetchImpl: localGraph } })
  mailboxTimer = setInterval(() => {
    if (!existsSync(join(directory, 'load-test-mailbox'))) return
    clearInterval(mailboxTimer)
    writeFileSync(join(directory, 'graph-mail.json'),
      JSON.stringify({from:mailFrom, token:'fake-test-native-mail'}), {mode:0o600, flag:'wx'})
  }, 100)
  relay = await recoveryConnection(service.url)
  const check = spawn(resolve(process.argv[2], 'Contents/MacOS/Proactive'), ['--router-check'], {
    stdio: 'inherit', timeout: 105_000,
    env: { ...process.env, PROACTIVE_ROUTER_TEST_FILE: join(directory, 'connection.json') }
  })
  const [status] = await once(check, 'exit')
  process.exitCode = status ?? 1
  if (status === 0) {
    assert.equal(calls, 2)
    assert.equal(submissions, 1)
    assert.equal(lookups, 1)
    assert.equal(creations, 1)
    assert.equal(denials, 1)
    assert.equal(lostReceipts, 1)
    assert.equal(revoked, true)
    assert.deepEqual(display.events, [
      {type:'pointer', mask:1, x:706, y:32}, {type:'pointer', mask:0, x:706, y:32},
      {type:'key', down:true, key:65}, {type:'key', down:false, key:65},
      {type:'key', down:true, key:0xff0d}, {type:'key', down:false, key:0xff0d}
    ])
  }
} finally {
  clearInterval(mailboxTimer)
  if (relay) {
    relay.close()
    relay.closeAllConnections()
  }
  await service?.close()
  await display?.close()
  rmSync(directory, { recursive: true, force: true })
}
