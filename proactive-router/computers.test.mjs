import { test } from 'node:test'
import assert from 'node:assert/strict'
import { chmodSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { createServer } from 'node:tls'
import { execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { setTimeout as delay } from 'node:timers/promises'
import { issue, revoke } from './devices.mjs'
import { publish } from './store.mjs'
import { startService } from './service.mjs'
import { serveDisplay, startDisplay } from './rfb-fixture.mjs'
import { readComputers } from './computers.mjs'
import computer from '../docs/proactive/phone-computer.js'

const botID = 'proactive'
const settings = [
  {id:'reports', label:'Reports', kind:'browser', url:'https://office.example.org/browser', bots:[botID]},
  {id:'office', label:'Windows 365', kind:'desktop', url:'https://windows.cloud.microsoft/'},
  {id:'studio', label:'Design Mac', kind:'vnc', socket:'studio.sock', control:true, bots:[botID]}
]
const click = {type:'input',action:'click',x:706,y:32}
async function setup(t) {
  const directory = mkdtempSync('/tmp/remote-test-')
  let now = Math.floor(Date.now()/1000)
  const file = name => join(directory,name)
  const read = name => readFileSync(file(name),'utf8').trim()
  const configure = rows => publish(file('computers.json'),JSON.stringify(rows))
  configure(settings)
  const display = await startDisplay(directory)
  const launch = () => startService({directory,port:0,clock:()=>now})
  let server = await launch()
  t.after(async()=>{
    await server.close()
    await display.close()
    rmSync(directory,{recursive:true,force:true})
  })
  const owner = read('access-token')
  const grant = (label,computers,scope='chat',bots=[botID]) => {
    const {id} = issue(directory,label,file(label),scope,1,{computers,bots})
    return {token:read(label),id}
  }
  const get = async (token=owner,path='/v1/workspace') => (await fetch(server.url + path,
    {headers:{Authorization:'Bearer ' + token}}))
  const view = async token => (await get(token)).json()
  const {workspaceID} = await view()
  const send = async (cmd, token=owner, path='/v1/computers') => fetch(server.url + path,{
    method:'POST',headers:{Authorization:'Bearer ' + token, 'Content-Type':'application/json'},
    body:JSON.stringify({workspaceID,botID,...cmd})
  })
  const propose = async (id,mode,token) => {
    const row = (await view(token)).execution.computers.find(c=>c.id===id)
    return {type:'connect',id,mode,version:row.version}
  }
  const connect = async (mode,token) => {
    const res = await send(await propose('studio',mode,token),token)
    assert.equal(res.status,200)
    const value = await res.json()
    assert.equal(value.mode,mode)
    assert.equal(value.width,800)
    assert.equal(value.height,480)
    assert.equal(value.expiresAt,now+900)
    return {sessionID:value.sessionID}
  }
  return {send,get,view,owner,grant,file,read,display,configure,connect,propose,workspaceID,directory,
    advance:n=>{now+=n},restart:async()=>{await server.close(); server=await launch()}}
}

test('remote browsers and cloud PCs require separate scoped grants and an exact current destination',async t=>{
  const f = await setup(t)
  const phone = f.grant('mobile',['reports:open'])
  const gallery = (await f.view(phone.token)).execution.computers
  assert.deepEqual(gallery.map(c=>c.id),['reports'])
  const proposal = await f.propose('reports','open',phone.token)
  const url = settings[0].url
  assert.deepEqual(await (await f.send(proposal,phone.token)).json(),{url})
  assert.equal((await f.send({...proposal,url:'https://elsewhere.example'},phone.token)).status,400)
  assert.equal((await f.send({...proposal,mode:'control'},phone.token)).status,422)
  const cloud = await f.propose('office','open')
  assert.equal((await f.send(cloud,phone.token)).status,422)
  assert.equal((await (await f.send(cloud)).json()).url,settings[1].url)
  const legacy = f.grant('legacy')
  const read = f.grant('read',undefined,'read')
  const worker = f.grant('worker',undefined,'worker')
  for (const device of [read,legacy]) {
    assert.equal((await f.view(device.token)).execution.computers,undefined)
    assert.equal((await f.send(proposal,device.token)).status,422)
  }
  assert.equal((await f.send(proposal,worker.token)).status,403)
  for (const scope of ['read','worker']) assert.throws(()=>f.grant('invalid',['studio:view'],scope))
  for (const rights of [['studio:full'],['studio:control','studio:view'],['*']]) {
    assert.throws(()=>f.grant('invalid',rights))
  }
  const old = await f.view(phone.token)
  f.configure([{...settings[0],url:'https://elsewhere.example/desktop'}])
  assert.equal((await f.get(phone.token,'/v1/workspace?since='+old.revision)).status,200)
  assert.equal((await f.send(proposal,phone.token)).status,409)
  assert.equal((await f.send({...proposal,workspaceID:'wrong'},phone.token)).status,409)
})

test('invalid catalog data cannot add a destination, disclose a socket path or leave stale access',async t=>{
  const f = await setup(t)
  const [browser,,local] = settings
  assert.ok(!JSON.stringify(await f.view()).includes('studio.sock'))
  for (const url of ['http://wrong.example','https://token@portal.example/','https://portal.example/?token=value',
    'https://portal.example/#id','file:///home','https://127.0.0.1','https://portal.example/../other']) {
    f.configure([{...browser,url}])
    assert.throws(()=>readComputers(f.directory))
  }
  for (const rows of [[local,local],[local,{...local,id:'copy',label:'Duplicate'}],
    [browser,{...local,label:browser.label}],[{...local,socket:'../escape.sock'}],[{...local,control:'true'}],
    [{...local,url:browser.url}],[{...browser,bots:null}],[{...browser,command:'whoami'}]]) {
    f.configure(rows)
    assert.throws(()=>readComputers(f.directory))
  }
  f.configure(settings)
  chmodSync(f.file('computers.json'),0o644)
  assert.equal((await f.view()).execution.computers,undefined)
  symlinkSync('studio.sock',f.file('other.sock'))
  f.configure([{...local,socket:'other.sock'}])
  assert.equal((await f.send(await f.propose('studio','view'))).status,503)
})

test('the connected phone adapter reads PNGs, sends one deliberate click, and releases the VNC session',async t=>{
  const f = await setup(t)
  const phone = f.grant('Tablet',['studio:control'])
  const state = {...await f.view(phone.token),selectedID:botID}
  const row = state.execution.computers[0]
  assert.equal(row.access,'control')
  const request = computer.transport(phone.token,f.workspaceID,(path,init) => {
    assert.equal(path,'/v1/computers')
    assert.equal(init.redirect,'error')
    return f.send(JSON.parse(init.body),phone.token)
  })
  const lease = await request(botID,{type:'connect',id:row.id,version:row.version,mode:'control'})
  const call = (command) => request(botID,{sessionID:lease.sessionID,...command})
  const initial = await call({type:'frame'})
  assert.equal(initial.type,'image/png')
  const pending = call({type:'frame'})
  await call(click)
  const updated = await pending
  assert.notDeepEqual(await initial.arrayBuffer(),await updated.arrayBuffer())
  assert.deepEqual(f.display.events.map(e=>e.mask),[1,0])
  await call({type:'input',action:'text',text:'Test'})
  await call({type:'input',action:'key',key:'Tab'})
  assert.deepEqual(await call({type:'close'}),{ok:true})
  await assert.rejects(call(click))
  const after = await f.view(phone.token)
  assert.equal(after.revision,state.revision)
  assert.ok(!JSON.stringify(after).includes(lease.sessionID))
  assert.ok(!f.read('workspace.sqlite').includes(lease.sessionID))
})

test('view and control are separate, with exclusive control and per-bot and per-device isolation',async t=>{
  const f = await setup(t)
  const view = f.grant('View',['studio:view'])
  const edit = f.grant('Edit',['studio:control'])
  const another = await (await f.send({type:'create',requestID:'new-bot-999',name:'Other'},f.owner,'/v1/commands')).json()
  const second = another.selectedID
  assert.ok(second)
  const request = await f.propose('studio','control')
  assert.equal((await f.send(request,view.token)).status,422)
  assert.equal((await f.send({...request,botID:second})).status,422)
  const read = await f.connect('view',view.token)
  assert.equal((await f.send({...read,...click},view.token)).status,422)
  assert.equal((await f.send({...read,type:'frame'},edit.token)).status,409)
  const s = await f.connect('control')
  assert.equal((await f.send({...s,botID:second,...click})).status,409)
  assert.equal((await f.send(request,edit.token)).status,409)
  assert.equal((await f.send({...s,...click,x:800})).status,400)
  assert.equal(f.display.events.length,0)
  const r = await f.send({...read,type:'frame'},view.token)
  assert.equal(r.headers.get('cache-control'),'no-store')
  assert.equal(r.headers.get('content-type'),'image/png')
  await r.arrayBuffer()
  assert.equal((await f.send({...s,type:'close'})).status,200)
  const control = await f.connect('control',edit.token)
  f.configure([{...settings[2],control:false}])
  assert.equal((await f.send({...control,...click},edit.token)).status,409)
  assert.equal((await f.view(edit.token)).execution.computers[0].access,'view')
  assert.equal(f.display.events.length,0)
})

test('revoke while awaiting a frame, expire on idle and absolute deadline, and discard sessions on restart',async t=>{
  const f = await setup(t)
  const phone = f.grant('mobile',['studio:control'])
  const s = await f.connect('control',phone.token)
  const next = () => f.send({...s,type:'frame'},phone.token)
  await (await next()).arrayBuffer()
  const pending = next()
  await delay(50)
  assert.equal((await next()).status,409)
  revoke(f.directory,phone.id)
  assert.equal((await pending).status,409)
  assert.equal((await next()).status,401)
  const idle = await f.connect('view')
  f.advance(45)
  assert.equal((await f.send({...idle,type:'frame'})).status,409)
  const active = await f.connect('control')
  for (let i=0;i<22;i++) {
    f.advance(40)
    assert.equal((await f.send({...active,...click})).status,200)
  }
  f.advance(20)
  assert.equal((await f.send({...active,...click})).status,409)
  const last = await f.connect('control')
  await f.restart()
  assert.equal((await f.send({...last,...click})).status,409)
})

test('mutually authenticated TLS carries real RFB frames and rejects another trust root',async t=>{
  const f = await setup(t)
  const make = label => {
    writeFileSync(f.file('req.cnf'),'[req]\nprompt=no\ndistinguished_name=dn\nx509_extensions=ext\n' +
      '[dn]\nCN=127.0.0.1\n[ext]\nsubjectAltName=IP:127.0.0.1\n')
    execFileSync('openssl',['req','-newkey','rsa:2048','-nodes','-x509','-days','1','-config',f.file('req.cnf'),
      '-keyout',f.file(label+'.key.pem'),'-out',f.file(label+'.client.pem')],{stdio:'pipe',timeout:10000})
    for (const part of ['key','client']) chmodSync(f.file(label+'.'+part+'.pem'),0o600)
    return {cert:f.read(label+'.client.pem'),key:f.read(label+'.key.pem')}
  }
  const client = make('studio'), gateway = make('remote')
  publish(f.file('studio.ca.pem'),gateway.cert)
  const events = []
  const server = createServer({...gateway,ca:client.cert,requestCert:true,rejectUnauthorized:true},
    socket => { assert.ok(socket.authorized); serveDisplay(socket,events) })
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  t.after(()=>server.close())
  f.configure([{id:'studio',label:'Studio',kind:'desktop',control:true,
    tls:{host:'127.0.0.1',port:server.address().port}}])
  const lease = await f.connect('control')
  const r = await f.send({...lease,type:'frame'})
  assert.equal(r.status,200)
  assert.equal(Buffer.from(await r.arrayBuffer()).subarray(1,4).toString(),'PNG')
  assert.equal((await f.send({...lease,...click})).status,200)
  await f.send({...lease,type:'close'})
  assert.deepEqual(events.map(v=>v.mask),[1,0])
  const live = await f.connect('control')
  publish(f.file('studio.ca.pem'),client.cert)
  assert.equal((await f.send({...live,...click})).status,409)
  assert.equal(events.length,2)
  assert.equal((await f.send(await f.propose('studio','view'))).status,503)
})
