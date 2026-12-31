import assert from 'node:assert/strict'
import { test } from 'node:test'
import { chmodSync, mkdtempSync, rmSync, symlinkSync, unlinkSync } from 'node:fs'
import { once } from 'node:events'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { publish } from './store.mjs'
import { checkMail, graphAccount, sendMail, validMailbox, validMailText } from './graph-mail.mjs'

const from = 'alex@example.com', to = 'maya@example.org'
const token = 'fake-graph-fixture.token', receipt = 'AA+ABY/fow=='
const recipient = address => ({ emailAddress:{address} })
const me = 'https://graph.microsoft.com/v1.0/me'
const itemURL = me + '/messages/AA%2BABY%2Ffow%3D%3D'

function fixture(t) {
  const directory = mkdtempSync(join(tmpdir(), 'graph-mail-'))
  t.after(() => rmSync(directory,{ recursive:true }))
  const config = join(directory, 'graph-mail.json')
  const install = data => publish(config, JSON.stringify(data))
  install({from,token})
  const action = { ...graphAccount(directory), to, subject:'Launch', body:'Friday at 10.\nAlex', actionID:'mail_1' }
  const draft = { id:receipt, isDraft:true, changeKey:'A', subject:action.subject, toRecipients:[recipient(to)],
    ccRecipients:[], bccRecipients:[], replyTo:[], hasAttachments:false, attachments:[],
    body:{contentType:'text', content:'Friday at 10.\r\nAlex\r\n'} }
  const sent = { ...draft, isDraft:false, changeKey:'B', from:recipient(from), sender:recipient(from),
    sentDateTime:'2026-12-31T13:00:00Z', parentFolderId:'sentFolder' }
  const calls = []
  const events = []
  const simulated = {
    address:from, authorized:true, copy:draft, status:202,
    created:{id:receipt, isDraft:true, changeKey:'A'}
  }
  async function fetchImpl(url, options) {
    calls.push({url, ...options})
    events.push(options.method + ' ' + new URL(url).pathname)
    if (simulated.intercept) {
      const response = simulated.intercept(calls.length)
      if (response) return response
    }
    if (url === me + '?$select=mail') return Response.json({mail:simulated.address})
    if (url === me + '/messages') return Response.json(simulated.created, {status:201})
    if (url.startsWith(itemURL + '?$select=')) return Response.json(simulated.copy)
    if (url === itemURL + '/send') return new Response(null, {status:simulated.status})
    if (url === me + '/mailFolders/sentitems?$select=id') return Response.json({id:'sentFolder'})
    return new Response(null, {status:404})
  }
  const options = {fetchImpl, valid:() => simulated.authorized}
  const commit = id => {
    events.push('commit ' + id)
    return true
  }
  const send = (record = commit) => sendMail(directory, action, options, record)
  const check = (id = receipt) => checkMail(directory, {...action, receipt:id}, options)
  const writes = () => calls.filter(c => c.method === 'POST').map(c => c.url)
  return {directory, config, install, action, draft, sent, simulated, calls, events, options, send, check, writes}
}

test('Graph is opt-in and only reads a private, owner-controlled credential file', t => {
  const f = fixture(t)
  const read = () => graphAccount(f.directory)
  assert.deepEqual(Object.keys(read()).sort(), ['epoch','from'])
  assert.equal(read().from, from)
  chmodSync(f.config, 0o644)
  assert.equal(read(), null)
  for (const data of [{token}, {from}, {from, token:'bad\nheader'}, {from, token, endpoint:me}]) {
    f.install(data)
    assert.equal(read(), null)
  }
  f.install({from,token:'replacement'})
  assert.notEqual(read().epoch, f.action.epoch)
  unlinkSync(f.config)
  assert.equal(read(), null)
  const other = join(f.directory,'link')
  publish(other, JSON.stringify({from,token}))
  symlinkSync(other, f.config)
  assert.equal(read(), null)
})

test('Only a single unambiguous mailbox and visible subject and body are accepted', async t => {
  const f = fixture(t)
  assert.ok(validMailbox('some.name+tag@team.example.org'))
  for (const value of [null, 'a@', 'name <' + to + '>', to + ',' + from, to + '\nBcc:' + from,
    'a..b@example.com', 'a@-bad.example', 'a@bad..example', 'a@example.com@bad']) {
    assert.equal(validMailbox(value),false)
    f.action.to = value
    assert.deepEqual(await f.send(), {status:'blocked'})
  }
  for (const subject of [' ', 'x\r\nBcc: b', 'x\u202ey', 'x'.repeat(256), '\ud800']) {
    assert.equal(validMailText(subject,'ok'),false)
  }
  assert.equal(validMailText('Subject', 'line 1\r\nline 2'),true)
  assert.equal(validMailText('Subject', 'a\0b'),false)
  assert.equal(validMailText('Subject', 'x'.repeat(12001)),false)
  assert.deepEqual(f.calls, [])
})

test('Draft is created once, read back and committed before send. A 202 is accepted only', async t => {
  const f = fixture(t)
  assert.deepEqual(await f.send(), {status:'accepted', receipt})
  assert.deepEqual(f.events, [
    'GET /v1.0/me','POST /v1.0/me/messages','GET /v1.0/me/messages/AA%2BABY%2Ffow%3D%3D',
    'commit ' + receipt, 'POST /v1.0/me/messages/AA%2BABY%2Ffow%3D%3D/send'
  ])
  for (const call of f.calls) {
    assert.equal(new URL(call.url).origin,'https://graph.microsoft.com')
    assert.equal(call.headers.Authorization,'Bearer ' + token)
    assert.match(call.headers.Prefer,/IdType="ImmutableId"/)
    assert.equal(call.redirect,'error')
    assert.equal(call.credentials,'omit')
    assert.equal(call.signal.aborted,false)
    assert.ok(!call.url.includes(token))
  }
  assert.deepEqual(JSON.parse(f.calls[1].body), {
    subject:f.action.subject, body:{contentType:'Text', content:f.action.body}, toRecipients:[recipient(to)]
  })
  assert.equal(f.calls[3].headers['Content-Length'],'0')
  assert.equal(f.calls[3].body,undefined)
})

test('Account identity, grant revocation and action expiry are checked before the draft and send', async t => {
  const wrong = fixture(t)
  wrong.simulated.address = 'different@example.com'
  assert.deepEqual(await wrong.send(), {status:'blocked'})
  assert.deepEqual(wrong.writes(), [])
  for (const cutoff of [0,1,2,3]) {
    for (const revoke of [f => f.install({from,token:'replacement'}), f => { f.simulated.authorized = false },
      f => { f.options.signal = AbortSignal.abort() }]) {
      const f = fixture(t)
      const controller = new AbortController()
      f.options.signal = controller.signal
      const change = () => {
        revoke(f)
        if (f.options.signal.aborted) controller.abort()
      }
      if (!cutoff) change()
      else f.simulated.intercept = i => { if (i === cutoff) change() }
      assert.deepEqual(await f.send(), {status:'blocked'})
      assert.equal(f.calls.length,cutoff)
      assert.ok(f.events.every(event => !event.startsWith('commit')))
    }
  }
})

test('Draft identity, version, sender, recipients, text and attachments are revalidated', async t => {
  for (const patch of [
    {id:'other'}, {changeKey:'B'}, {isDraft:false}, {subject:'changed'},
    {from:recipient(to)}, {sender:recipient(to)}, {body:{contentType:'html',content:'x'}},
    {body:{contentType:'text',content:'changed'}}, {toRecipients:[recipient(from)]},
    {toRecipients:[recipient(to),recipient(from)]}, {ccRecipients:[recipient(from)]},
    {bccRecipients:[recipient(from)]}, {replyTo:[recipient(from)]},
    {attachments:[{id:'inline'}]}, {hasAttachments:true}, {'attachments@odata.nextLink':'another page'}
  ]) {
    const f = fixture(t)
    Object.assign(f.draft,patch)
    assert.deepEqual(await f.send(), {status:'blocked'})
    assert.deepEqual(f.writes(),[me + '/messages'])
    assert.ok(!f.events.some(event => event.startsWith('commit')))
  }
})

test('Refusal or failure to persist the single-use decision prevents any send', async t => {
  for (const commit of [() => false, () => { throw new Error('transaction failed') }, async () => true]) {
    const f = fixture(t)
    assert.deepEqual(await f.send(commit), {status:'blocked'})
    assert.deepEqual(f.writes(),[me + '/messages'])
  }
})

test('Malformed responses and opaque IDs fail closed without following links or reflecting error data', async t => {
  for (const invalid of ['../move', '?$select=*', '', 'abc#def', 'https://graph.microsoft.com', null]) {
    const f = fixture(t)
    f.simulated.created.id = invalid
    assert.deepEqual(await f.send(), {status:'blocked'})
    assert.deepEqual(await f.check(invalid), {status:'unknown'})
    assert.equal(f.calls.length, 2)
  }
  for (const reply of [Response.redirect('https://example.org'), new Response(token, {status:401}),
    Response.json({mail:from,other:'X'.repeat(262144)}), new Response('invalid',{headers:{'content-type':'application/json'}})]) {
    const f = fixture(t)
    f.simulated.intercept = () => reply
    assert.deepEqual(await f.send(), {status:'blocked'})
    assert.deepEqual(f.writes(), [])
  }
})

test('Lost or unexpected response after submission allows read-only reconciliation without retry', async t => {
  for (const status of [null, 200, 429, 500]) {
    const f = fixture(t)
    f.simulated.intercept = i => {
      if (i === 4 && !status) throw new Error('lost ' + token)
    }
    f.simulated.status = status
    assert.deepEqual(await f.send(), {status:'unknown', receipt})
    f.simulated.copy = f.sent
    assert.deepEqual(await f.check(), {status:'sent', receipt})
    assert.deepEqual(f.writes(),[me + '/messages', itemURL + '/send'])
  }
})

test('Checking requires a matching immutable ID, sender, complete content and a Sent Items copy', async t => {
  const f = fixture(t)
  for (const patch of [{isDraft:true}, {parentFolderId:'trash'}, {sender:null}, {sentDateTime:null},
    {id:'different'}, {from:recipient(to)}, {subject:'changed'}, {body:null}]) {
    f.simulated.copy = {...f.sent, ...patch}
    assert.deepEqual(await f.check(), {status:'unknown'})
  }
  f.simulated.copy = f.sent
  f.simulated.intercept = i => i % 3 === 0 ? new Response(null, {status:404}) : null
  assert.deepEqual(await f.check(), {status:'unknown'})
  f.simulated.intercept = undefined
  assert.deepEqual(await f.check(), {status:'sent', receipt})
  f.install({from,token:'replacement'})
  assert.deepEqual(await f.check(), {status:'unknown'})
  f.action.epoch = graphAccount(f.directory).epoch
  assert.deepEqual(await f.check(), {status:'sent', receipt})
  assert.deepEqual(f.writes(),[])
})

test('Node fetch writes an empty send request, then checks the sent item over a local HTTP fixture', async t => {
  const f = fixture(t)
  const mockGraph = f.options.fetchImpl
  const requests = []
  const server = createServer(async (request, response) => {
    const chunks = []
    for await (const chunk of request) chunks.push(chunk)
    requests.push({ headers:request.headers, body:Buffer.concat(chunks).toString('utf8') })
    const reply = await mockGraph('https://graph.microsoft.com' + request.url, {method:request.method})
    response.writeHead(reply.status, Object.fromEntries(reply.headers))
    response.end(Buffer.from(await reply.arrayBuffer()))
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => {
    server.closeAllConnections()
    server.close()
  })
  f.options.fetchImpl = (url, init) => {
    const {pathname,search} = new URL(url)
    return fetch('http://127.0.0.1:' + server.address().port + pathname + search, init)
  }
  assert.deepEqual(await f.send(), {status:'accepted',receipt})
  assert.equal(requests[3].body,'')
  assert.equal(requests[3].headers['content-length'],'0')
  assert.equal(requests[3].headers.authorization,'Bearer ' + token)
  assert.equal(JSON.parse(requests[1].body).body.content, f.action.body)
  f.simulated.copy = f.sent
  assert.deepEqual(await f.check(), {status:'sent',receipt})
  assert.equal(requests.length,7)
})
