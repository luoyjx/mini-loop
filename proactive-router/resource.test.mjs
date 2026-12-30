import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync, readFileSync, unlinkSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { once } from 'node:events'
import { createServer } from 'node:http'
import { randomUUID } from 'node:crypto'
import { readResource, resourceGrant } from './resource.mjs'
import { openWorkspace } from './workspace.mjs'
import { publish } from './store.mjs'

async function fixture(t) {
  const directory = mkdtempSync(join(tmpdir(), 'proactive-resource-'))
  const events = [], errors = []
  const config = join(directory, 'resources.json')
  const uri = 'office://projects/atlas'
  const mock = { text:'Baseline', uri, stream:false }
  const server = createServer(async (req, res) => {
    const body = []
    for await (const part of req) body.push(part)
    if (req.method === 'DELETE') {
      events.push(['release', req.headers])
      return res.writeHead(204).end()
    }
    const {id,method,params} = JSON.parse(Buffer.concat(body))
    events.push([method, req.headers, params])
    if (method === 'notifications/initialized') {
      if (mock.cut) unlinkSync(config)
      return res.writeHead(202).end()
    }
    if (mock.redirect) return res.writeHead(302,{Location:'/other'}).end()
    const result = method === 'initialize'
      ? { protocolVersion:'2025-11-25', capabilities:{resources:{}} }
      : { contents:[{uri:mock.uri,text:mock.text,mimeType:'text/markdown'}] }
    const frame = JSON.stringify({jsonrpc:'2.0', id, result})
    if (mock.stream && method === 'resources/read') {
      res.writeHead(200, {'Content-Type':'text/event-stream'})
      res.write(': ping\r\n\r\ndata: ' + frame.slice(0,14))
      return res.end(frame.slice(14) + '\r\n\r\n')
    }
    res.writeHead(200,{'Content-Type':'application/json', 'MCP-Session-Id':'test-local'})
    res.end(frame)
  })
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  const entry = {endpoint:'http://127.0.0.1:' + server.address().port + '/resource',uri}
  publish(config, JSON.stringify({Atlas:entry}))
  let at = Date.UTC(2026,11,31,18,1)/1000
  const router = openWorkspace({directory, managedSources:true, manual:true, clock:() => at,
    onError:error => errors.push(error)})
  t.after(async () => {
    router.close()
    server.closeAllConnections()
    await new Promise(resolve => server.close(resolve))
    rmSync(directory,{recursive:true})
  })
  const snapshot = () => router.snapshot()
  const cmd = fields => router.command({workspaceID:snapshot().workspaceID, type:'send', botID:'proactive', requestID:randomUUID(), ...fields})
  const say = text => cmd({text})
  const bot = () => snapshot().bots[0]
  return {entry, events, mock, router, config, snapshot, bot, say, cmd, errors, directory, advance:s => { at += s }}
}

test('real loopback MCP exchange reads only the pinned resource, delivers a cited change and runs a separate brief',async t => {
  const f = await fixture(t)
  await f.router.refreshSources()
  assert.deepEqual(f.events,[])
  f.say('Watch Atlas')
  await f.router.refreshSources()
  assert.deepEqual(f.events.map(e => e[0]), ['initialize','notifications/initialized','resources/read','release'])
  assert.equal(f.events[2][1]['mcp-session-id'], 'test-local')
  assert.equal(f.events[2][1]['mcp-protocol-version'],'2025-11-25')
  assert.deepEqual(f.events[2][2],{uri:f.entry.uri})
  f.mock.stream = true
  f.mock.text = 'Risk: Approval is blocked by a vendor.'
  f.advance(65)
  await f.router.refreshSources()
  await f.router.refreshSources()
  assert.equal(f.bot().messages.filter(m=>m.event).length,1)
  const offer = f.bot().controls.find(c=>c.actions.some(a=>a.key==='prepare'))
  f.cmd({type:'control',id:offer.id,version:offer.version,action:'prepare'})
  f.router.dispatch()
  await f.router.settled()
  assert.equal(f.bot().messages.at(-1).receipt.source.id,'Atlas')
  assert.match(f.bot().messages.at(-1).text,/vendor/)
  assert.ok(!JSON.stringify(f.snapshot()).includes('office://'))
  assert.ok(!readFileSync(join(f.directory,'workspace.sqlite')).includes('office://'))
  assert.deepEqual(f.errors,[])
  unlinkSync(f.config)
  assert.deepEqual(f.snapshot().sources,[])
  assert.equal(f.bot().controls[0].label,'Stopped')
})

test('revocation mid-handshake precludes even a single resource read',async t => {
  const f = await fixture(t)
  f.say('Watch Atlas')
  f.mock.cut = true
  await f.router.refreshSources()
  assert.deepEqual(f.events.map(x=>x[0]),['initialize','notifications/initialized'])
  assert.equal(f.bot().controls[0].label,'Stopped')
})

test('invalid endpoints, unapproved resources, malformed or oversized results and redirects fail closed',async t => {
  const f = await fixture(t)
  for (const override of [{endpoint:'http://example.org/x'}, {endpoint:'https://example.org/x?secret=key'},
    {token:'private'}, {command:'other'}, {uri:'broken'}]) {
    assert.throws(()=>resourceGrant({...f.entry,...override}))
  }
  f.mock.uri += '-other'
  await assert.rejects(readResource(f.entry))
  f.mock.uri = f.entry.uri
  f.mock.text = 'a'.repeat(262145)
  await assert.rejects(readResource(f.entry))
  f.mock.redirect = true
  const count = f.events.length
  await assert.rejects(readResource(f.entry))
  assert.equal(f.events.length,count+1)
  publish(f.config, 'invalid')
  assert.deepEqual(f.snapshot().sources,[])
  assert.equal(f.errors.length,1)
})

test('quiet hours combine edits, re-read before prompting and drop withdrawn signals',async t => {
  const f = await fixture(t)
  f.say('Quiet hours from 6 PM to 8 AM UTC.')
  f.say('Watch Atlas')
  await f.router.refreshSources()
  const events = () => f.bot().messages.filter(m=>m.event)
  for (const text of ['Risk: old', 'Risk: not current', 'Baseline']) {
    f.mock.text = text
    await f.router.refreshSources()
  }
  f.advance(14*3600)
  await f.router.refreshSources()
  assert.equal(events().length,0)
  f.advance(10*3600)
  for (const text of ['Risk: earlier', 'Risk: actual']) {
    f.mock.text = text
    await f.router.refreshSources()
    assert.equal(events().length,0)
  }
  f.advance(14*3600)
  await f.router.refreshSources()
  assert.equal(events().length,1)
  assert.match(events()[0].text,/actual/)
  for (const text of ['Risk: vendor','Risk: current']) {
    f.mock.text = text
    await f.router.refreshSources()
    assert.equal(events().length,1)
  }
  f.advance(300)
  await f.router.refreshSources()
  assert.equal(events().length,2)
  assert.match(events()[1].text,/current/)
})
