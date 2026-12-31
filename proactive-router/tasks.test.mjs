import { test } from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { spawn, execFileSync } from 'node:child_process'
import { createServer } from 'node:net'
import { once } from 'node:events'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import { startService } from './service.mjs'
import { issue, revoke } from './devices.mjs'
import { publish } from './store.mjs'
import { workerClient } from './remote-worker.mjs'
import phone from '../docs/proactive/phone-remote.js'

const main = 'proactive'
const card = data => data.bots.find(b => b.id === main).controls.filter(c => c.card).at(-1)
const example = { type:'dispatch', hostID:'local', kind:'email', subject:'Atlas', to:'maya@example.org', instruction:'Launch on Friday.' }
const act = (item,action,extra) => ({ type:'control', id:item.id, version:item.version, action,
  ...(action === 'start' && {hostID:item.card.hostID}), ...extra })

async function fixture(t, options = {}) {
  const directory = mkdtempSync(join(tmpdir(),'proactive-tasks-'))
  const file = name => join(directory,name)
  const read = name => readFileSync(file(name),'utf8').trim()
  const settings = {directory,port:0,...options}
  let service = await startService(settings)
  const {token:owner} = JSON.parse(read('connection.json'))
  t.after(async () => { await service.close(); rmSync(directory,{recursive:true,force:true}) })
  async function call({token=owner,path,body,headers={}} = {}) {
    return fetch(service.url + (path ?? (body ? '/v1/commands' : '/v1/workspace')), {
      method:body ? 'POST' : 'GET', headers:{Authorization:'Bearer ' + token, 'Content-Type':'application/json', ...headers},
      body:body ? JSON.stringify(body) : undefined
    })
  }
  const get = async token => (await call({token})).json()
  const {workspaceID} = await get()
  const command = (data,requestID=randomUUID()) => ({workspaceID,requestID,botID:main,...data})
  async function send(data, token, status=200) {
    const resp = await call({body:command(data),token})
    const view = await resp.json()
    assert.equal(resp.status,status, view.error)
    return view
  }
  async function wait(predicate, token, n=180) {
    for (let i=0;i<n;i++) {
      const view = await get(token)
      if (predicate(view)) return view
      await sleep(30)
    }
    assert.fail('Missing expected state, got ' + card(await get(token))?.card.phase)
  }
  const phase = async (name,token) => card(await wait(data => card(data)?.card.phase === name,token))
  const grant = (label,scope,rights) => {
    const record = issue(directory,label,file(label),scope,1,rights)
    return {id:record.id,token:read(label),keyFile:file(label)}
  }
  const account = (token = 'test-mail-credential') => publish(file('graph-mail.json'),JSON.stringify({from:'alex@example.com',token}))
  return {directory,file,send,call,get,wait,phase,command,grant,account,owner,
    async restart(overrides) { await service.close(); service = await startService({...settings,...overrides}) },
    get origin() { return service.url }}
}

test('per-device scope covers reads, deltas, streams, actions, request receipts and old chat grants', async t => {
  const f = await fixture(t)
  const other = await f.send({type:'create',name:'Private project'})
  const otherID = other.selectedID
  await f.send({type:'send',botID:otherID,text:'Private detail'})
  const phone = f.grant('phone','chat',{bots:[main],permissions:['dispatch','stop']})
  const legacy = f.grant('old','chat')
  const reader = f.grant('reader','read',{bots:[main]})
  assert.throws(() => f.grant('bad','read',{permissions:['send']}))
  assert.throws(() => f.grant('bad','chat',{permissions:['arbitrary']}))
  assert.deepEqual((await f.get(legacy.token)).execution.permissions,[])
  await f.send(example,legacy.token,422)
  await f.send(example,reader.token,403)
  await f.send({...example,botID:otherID},phone.token,422)
  await f.send({type:'create',name:'Nope'},phone.token,422)
  const before = await f.get(phone.token)
  assert.deepEqual(before.bots.map(b => b.id),[main])
  const body = {...example,requestID:randomUUID()}
  const proposal = await f.send(body,phone.token)
  assert.deepEqual(await f.send(body,phone.token),proposal)
  await f.send({...body,instruction:'Different'},phone.token,409)
  assert.equal(card(proposal).card.requestID,body.requestID)
  const second = await f.send(body,f.owner)
  assert.equal(second.bots.find(b => b.id===main).controls.filter(c=>c.card).length,2)
  const delta = await (await f.call({token:phone.token,headers:{'X-Proactive-Base':before.workspaceID+':'+before.revision}})).json()
  assert.equal(delta.baseRevision,before.revision)
  assert.equal(JSON.stringify(delta).includes('Private detail'),false)
  assert.equal(JSON.stringify(delta).includes(otherID),false)
  assert.deepEqual(card(await f.get(reader.token)).actions,[])
  await f.send(act(card(proposal),'start'),legacy.token,422)
  revoke(f.directory,phone.id)
  for (const path of ['/v1/streams','/v1/workspace']) assert.equal((await f.call({token:phone.token,path})).status,401)
})

test('a restricted reader cannot see another bot’s live model text or its completed reply', async t => {
  const gate = Promise.withResolvers()
  let streaming = false
  const f = await fixture(t,{streamReply:async ({onText,signal}) => {
    onText('Private project amount')
    streaming = true
    signal.addEventListener('abort',gate.resolve,{once:true})
    await gate.promise
    return {text:'Private project amount confirmed.',model:'fixture',inputTokens:10,outputTokens:5}
  }})
  const first = f.grant('Reader','read',{bots:[main]})
  const other = (await f.send({type:'create',name:'Separate project'})).selectedID
  const second = f.grant('Assigned','read',{bots:[other]})
  publish(f.file('models.json'),JSON.stringify({defaultProvider:'openai',dailyBudgetUSD:1,
    maxOutputTokens:512,providers:{openai:{key:'fake-for-tests-openai'}}}))
  const streams = async token => (await (await f.call({token,path:'/v1/streams'})).json()).replies
  try {
    await f.send({type:'send',text:'Write a project update.',botID:other,expectedProvider:'openai'})
    await f.wait(()=>streaming)
    assert.deepEqual(await streams(first.token),[])
    assert.equal((await streams(second.token))[0].text,'Private project amount')
    revoke(f.directory,second.id)
    assert.equal((await f.call({token:second.token,path:'/v1/streams'})).status,401)
  } finally { gate.resolve() }
  await f.wait(v => v.bots.find(b=>b.id===other).messages.at(-1)?.text === 'Private project amount confirmed.')
  assert.ok(!JSON.stringify(await f.get(first.token)).includes('Private project amount'))
})

test('legacy controls and a changed host cannot start a proposal without confirming its target', async t => {
  const f = await fixture(t)
  const item = card(await f.send(example))
  await f.send(act(item,'start',{hostID:undefined}),f.owner,409)
  await f.send(act(item,'start',{hostID:'cloud-0123456789abcdef'}),f.owner,409)
  assert.deepEqual(await f.phase('proposed'),item)
  await f.send(act(item,'start'))
  assert.equal((await f.phase('draft')).card.hostID,'local')
})

test('an explicitly named Mac cannot inherit another host’s unapproved work', async t => {
  const f = await fixture(t,{hostLabel:'Studio Mac'})
  const proposal = card(await f.send(example))
  assert.equal(proposal.card.host,'Studio Mac')
  await f.restart({hostLabel:'Laptop'})
  assert.deepEqual(card(await f.get()).actions.map(a => a.key),['dismiss'])
  await f.send(act(proposal,'start'),f.owner,422)
  const fresh = card(await f.send({...example,instruction:'- We have approval.\n- Friday is still tentative.'}))
  assert.equal(fresh.card.host,'Laptop')
  await f.send(act(fresh,'start'))
  assert.equal((await f.phase('draft')).card.body,
    'Hi,\n\nA quick update for you.\n\n• We have approval.\n• Friday is still tentative.\n\nThanks!')
})

test('explicit local brief runs a child, returns a stable anchor and a result in the original bot', async t => {
  const f = await fixture(t)
  const input = {type:'dispatch',hostID:'local',kind:'brief',instruction:'Risk: Late quote.\nNext steps: review the vendor proposal.'}
  const proposed = card(await f.send(input))
  await f.send(act(proposed,'edit',{body:'blocked'}),undefined,422)
  await f.send(act(proposed,'start'))
  await f.send(act(proposed,'start'),undefined,409)
  await f.send({type:'create',name:'Elsewhere'})
  const ready = await f.phase('draft')
  assert.match(ready.card.body,/Risks and blockers/)
  assert.equal(ready.messageID,proposed.messageID)
  assert.ok(ready.card.resultMessageID > ready.messageID)
  const changed = card(await f.send(act(ready,'edit',{body:'Final version'})))
  await f.send(act(ready,'keep'),undefined,409)
  await f.send(act(changed,'keep'))
  await f.restart()
  assert.equal((await f.phase('kept')).card.body,'Final version')
  assert.equal((await f.get()).bots.find(b => b.name==='Elsewhere').controls.length,0)
})

test('running stop waits for acknowledgement, ignores late results and survives disconnect', async t => {
  let resolve
  const worker = (input,{signal}) => new Promise(ok => {
    assert.deepEqual(input,{kind:'email',instruction:example.instruction})
    resolve = () => { assert.ok(signal.aborted); ok('late') }
  })
  const f = await fixture(t,{taskWorker:worker})
  const phone = f.grant('phone','chat',{permissions:['dispatch','stop']})
  const propose = async () => f.send(act(card(await f.send(example,phone.token)),'start'),phone.token)
  await propose()
  const running = await f.phase('running')
  assert.equal(card(await f.send(act(running,'stop'))).card.phase,'stopping')
  resolve()
  assert.equal((await f.phase('stopped')).card.body,'')
  await propose()
  await f.phase('running')
  revoke(f.directory,phone.id)
  await f.phase('stopping')
  resolve()
  assert.equal((await f.phase('stopped')).card.body,'')
})

test('worker credential sees only assigned text; cloud permission, lease, stop and timeout are independent', async t => {
  let at = Date.now()/1000
  const f = await fixture(t,{clock:()=>at})
  const worker = f.grant('Studio','worker',{bots:[main]})
  const other = f.grant('Extra','worker')
  const client = f.grant('mobile','chat',{permissions:['dispatch']})
  const post = (body,token=worker.token) => f.call({token,body,path:'/v1/worker'})
  assert.equal((await f.call({token:worker.token})).status,403)
  assert.equal((await f.call({token:worker.token,path:'/v1/streams'})).status,403)
  assert.equal((await post({type:'poll'},f.owner)).status,404)
  const {hostID} = await (await post({type:'poll'})).json()
  assert.equal(hostID,'cloud-'+worker.id.slice(0,16))
  await f.send({...example,hostID},client.token,422)
  const remote = async () => f.send(act(card(await f.send({...example,hostID})),'start'))
  await remote()
  const packet = await (await post({type:'poll'})).json()
  assert.deepEqual(Object.keys(packet.work).sort(),['instruction','kind','leaseID'])
  const leaseID = packet.work.leaseID
  assert.equal((await post({type:'finish',leaseID,body:'unrelated'},other.token)).status,409)
  const running = await f.phase('running')
  await f.send(act(running,'stop'))
  assert.deepEqual(await (await post({type:'beat',leaseID})).json(),{stop:true})
  await post({type:'finish',leaseID,body:'late'})
  assert.equal((await f.phase('stopped')).card.body,'')
  assert.equal((await post({type:'finish',leaseID,body:'duplicate'})).status,409)
  await remote()
  const work = (await (await post({type:'poll'})).json()).work
  at += 46
  assert.equal((await post({type:'finish',leaseID:work.leaseID,body:'expired'})).status,409)
  await f.phase('failed')
  at += 16
  await f.send({...example,hostID},undefined,409)
  revoke(f.directory,worker.id)
  assert.equal((await post({type:'poll'})).status,401)
  assert.throws(() => workerClient({origin:'http://remote.example.org',keyFile:worker.keyFile}))
})

test('outbound worker in another process picks up a real job over verified HTTPS', async t => {
  const dir = mkdtempSync(join(tmpdir(),'worker-tls-'))
  t.after(() => rmSync(dir,{recursive:true,force:true}))
  const cert = join(dir,'test.crt'), key = join(dir,'test.key'), conf = join(dir,'req.cnf')
  writeFileSync(conf,'[req]\nprompt=no\ndistinguished_name=dn\nx509_extensions=ext\n' +
    '[dn]\nCN=127.0.0.1\n[ext]\nsubjectAltName=IP:127.0.0.1\n')
  execFileSync('openssl',['req','-newkey','rsa:2048','-nodes','-x509','-days','1','-config',conf,
    '-keyout',key,'-out',cert],{stdio:'pipe',timeout:10000})
  const server = createServer().listen(0,'127.0.0.1')
  await once(server,'listening')
  const origin = 'https://127.0.0.1:' + server.address().port
  await new Promise(resolve => server.close(resolve))
  const f = await fixture(t,{tls:{origin,bind:'127.0.0.1',key,cert}})
  const worker = f.grant('Remote specialist','worker',{bots:[main]})
  const child = spawn(process.execPath,[...process.execArgv.filter(arg=>arg==='--experimental-sqlite'),
    fileURLToPath(new URL('./remote-worker.mjs',import.meta.url)),
    '--origin',origin,'--key',worker.keyFile],{env:{NODE_EXTRA_CA_CERTS:cert},stdio:'pipe',timeout:20000})
  const done = once(child,'exit')
  try {
    const view = await f.wait(v=>v.execution.hosts.length === 2)
    const host = view.execution.hosts.find(h=>h.remote)
    const device = f.grant('Travel phone','chat',{bots:[main],hosts:[host.id],permissions:['dispatch','cloud']})
    const onPhone = frame => ({...phone.snapshot(frame),selectedID:main})
    const state = onPhone(await f.get(device.token))
    assert.equal(phone.taskHostSelection(state),'')
    const input = phone.taskCommand(state,state.bots[0],{kind:'brief',instruction:'Risk: date slipped.',hostID:host.id})
    const preview = onPhone(await f.send(input,device.token))
    const start = phone.taskControl(preview,main,card(preview),'start')
    assert.equal(start.hostID,host.id)
    await f.send(start,device.token)
    // The phone makes no requests during execution. Observe from the Mac.
    const ready = await f.phase('draft')
    assert.equal(ready.card.remote,true)
    assert.match(ready.card.body,/Risk: date slipped/)
    const rejoined = onPhone(await f.get(device.token))
    assert.equal(card(rejoined).card.resultMessageID,ready.card.resultMessageID)
    assert.equal(rejoined.bots[0].messages.filter(m=>m.text.includes('brief is ready')).length,1)
  } finally {
    child.kill('SIGTERM')
    await done
  }
})

function graph() {
  const state = { sends:0, creates:0, drop:false, acknowledged:false }
  const recipient = address => ({emailAddress:{address}})
  const sent = recipient('alex@example.com')
  const receipt = 'MailOne_12xx'
  const base = 'https://graph.microsoft.com/v1.0/me'
  state.fetchImpl = async (url, init) => {
    if (url === base+'?$select=mail') return Response.json({mail:'alex@example.com'})
    if (url === base+'/messages') {
      state.creates++
      state.draft = {...JSON.parse(init.body),id:receipt,isDraft:true,changeKey:'A',ccRecipients:[],bccRecipients:[],
        replyTo:[],hasAttachments:false,attachments:[]}
      return Response.json(state.draft,{status:201})
    }
    if (url.startsWith(base+'/messages/'+receipt+'?')) return Response.json(state.acknowledged ?
      {...state.draft,isDraft:false,from:sent,sender:sent,sentDateTime:'2026-12-31T14:00:00Z',parentFolderId:'sent'} : state.draft)
    if (url === base+'/messages/'+receipt+'/send') {
      state.sends++
      state.acknowledged = true
      if (state.drop) throw new Error('Connection lost')
      return new Response(null,{status:202})
    }
    if (url.startsWith(base+'/mailFolders/sentitems?')) return Response.json({id:'sent'})
    throw new Error('Unexpected endpoint')
  }
  return state
}

async function proposal(f) {
  const p = card(await f.send(example))
  await f.send(act(p,'start'))
  return f.phase('draft')
}
const approve = item => act(item,'send',{decisionID:item.card.decisionID})

test('review is bound to author, envelope, expiry and credential. Old clients cannot send', async t => {
  let at = Date.now()/1000
  const mail = graph()
  const f = await fixture(t,{mailOptions:mail,clock:()=>at})
  const phone = f.grant('mobile','chat',{permissions:['send']})
  f.account()
  const draft = await proposal(f)
  const preview = card(await f.send(act(draft,'review'),phone.token))
  assert.ok(preview.card.decisionID)
  assert.equal(card(await f.get()).card.decisionID,undefined)
  await f.send(approve(preview),f.owner,422)
  await f.send(act(preview,'send'),phone.token,409)
  const edited = card(await f.send(act(preview,'edit',{body:'New details.'})))
  await f.send(approve(preview),phone.token,409)
  const next = card(await f.send(act(edited,'review')))
  at += 301
  await f.send(approve(next),undefined,409)
  const another = card(await f.send(act(await f.phase('draft'),'review')))
  f.account('replacement-auth-fixture')
  await f.send(approve(another),undefined,409)
  const revoked = card(await f.send(act(await f.phase('draft'),'review'),phone.token))
  revoke(f.directory,phone.id)
  await f.send(approve(revoked),phone.token,401)
  assert.equal((await f.phase('draft')).card.body,'New details.')
  assert.equal(mail.creates,0)
})

for (const drop of [false,true]) test('one Outlook submission across racing clients and restart; dropped response = '+drop, async t => {
  const mail = graph()
  mail.drop = drop
  const f = await fixture(t,{mailOptions:mail})
  f.account()
  const draft = await proposal(f)
  const preview = card(await f.send(act(draft,'review')))
  const first = f.command(approve(preview))
  const results = await Promise.all([first,first,f.command(approve(preview))].map(body=>f.call({body})))
  assert.deepEqual(results.map(r=>r.status).sort(),[200,200,409])
  const current = await f.phase(drop?'unknown':'accepted')
  assert.deepEqual(current.actions.map(a=>a.key),['check'])
  assert.ok(current.card.receipt)
  assert.equal(JSON.stringify(current).includes('MailOne_12xx'),false)
  await f.restart()
  await f.send(approve(preview),undefined,409)
  f.account('renewed-test-credential')
  await f.send(act(current,'check'))
  assert.equal((await f.phase('sent')).card.receipt,current.card.receipt)
  assert.equal(mail.sends,1)
  assert.equal(mail.creates,1)
})

test('checking a delayed sent copy never sends again or repeats uncertain posts',async t=>{
  const mail = graph()
  const f = await fixture(t,{mailOptions:mail})
  f.account()
  const preview = card(await f.send(act(await proposal(f),'review')))
  await f.send(approve(preview))
  let item = await f.phase('accepted')
  const count = async () => (await f.get()).bots[0].messages.length
  const before = await count()
  mail.acknowledged = false
  for (let i=0;i<2;i++) {
    await f.send(act(item,'check'))
    item = await f.phase('unknown')
    assert.equal(await count(),before)
  }
  mail.acknowledged = true
  await f.send(act(item,'check'))
  await f.phase('sent')
  assert.equal(await count(),before + 1)
  assert.equal(mail.sends,1)
})

test('interrupted write is never replayed even when the Router closes before the first Graph reply',async t=>{
  let calls = 0
  const f = await fixture(t,{mailOptions:{fetchImpl:(_url,{signal}) => new Promise((_,reject)=>{
    calls++
    signal.addEventListener('abort',()=>reject(new Error('stop')),{once:true})
  })}})
  f.account()
  const preview = card(await f.send(act(await proposal(f),'review')))
  await f.send(approve(preview))
  await f.wait(()=>calls===1)
  await f.restart()
  const uncertain = await f.phase('unknown')
  assert.equal(uncertain.actions.length,0)
  assert.equal(calls,1)
})

test('removing a worker ends queued and unconfirmed running work immediately', async t => {
  const f = await fixture(t)
  const worker = f.grant('Host','worker')
  const poll = async () => f.call({path:'/v1/worker',token:worker.token,body:{type:'poll'}})
  const {hostID} = await (await poll()).json()
  for (let i=0;i<2;i++) {
    const item = card(await f.send({...example,hostID}))
    await f.send(act(item,'start'))
    if (!i) assert.ok((await (await poll()).json()).work)
  }
  revoke(f.directory,worker.id)
  const view = await f.get()
  assert.deepEqual(view.bots[0].controls.map(c=>c.card.phase),['failed','stopped'])
  assert.deepEqual(view.execution.hosts.map(h=>h.id),['local'])
  assert.equal((await poll()).status,401)
})

test('local Mac handoff requires a fresh local owner choice and one ticket; no remote launch',
  {skip:process.platform !== 'darwin'},async t=>{
    let at = Date.now()/1000
    const f = await fixture(t,{clock:()=>at})
    const phone = f.grant('Phone','chat',{permissions:['dispatch']})
    const remoteOnly = f.grant('Remote','chat',{permissions:['dispatch','cloud'],hosts:['cloud-1234567890abcdef']})
    const draft = await proposal(f)
    await f.send(act(draft,'handoff'),remoteOnly.token,422)
    const waiting = card(await f.send(act(draft,'handoff'),phone.token))
    await f.send(act(waiting,'openCopy'),phone.token,422)
    assert.equal((await f.call({body:f.command(act(waiting,'openCopy')),headers:{Origin:f.origin}})).status,422)
    const claim = card(await f.send(act(waiting,'openCopy')))
    assert.ok(claim.card.copyID)
    assert.equal(card(await f.get(phone.token)).card.copyID,undefined)
    await f.send(act(waiting,'openCopy'),f.owner,409)
    await f.send(act(claim,'opened',{copyID:'wrong'}),f.owner,409)
    const ack = act(claim,'opened',{copyID:claim.card.copyID})
    await f.send(ack)
    await f.send(ack,f.owner,409)
    const request = card(await f.send(act(await f.phase('draft'),'handoff'),phone.token))
    at += 301
    await f.send(act(request,'openCopy'),f.owner,409)
    await f.send(act(await f.phase('draft'),'handoff'),phone.token)
    revoke(f.directory,phone.id)
    assert.equal((await f.phase('draft')).card.body,example.instruction)
  })

test('revoking the reviewing device while Outlook creates its draft prevents the actual send', async t=>{
  const mail = graph()
  const original = mail.fetchImpl
  let revokeNow
  mail.fetchImpl = async (url,init) => {
    const result = await original(url,init)
    if (url.endsWith('/messages')) revokeNow()
    return result
  }
  const f = await fixture(t,{mailOptions:mail})
  f.account()
  const phone = f.grant('Approval','chat',{permissions:['send']})
  revokeNow = () => revoke(f.directory,phone.id)
  const preview = card(await f.send(act(await proposal(f),'review'),phone.token))
  await f.send(approve(preview),phone.token)
  const denied = await f.phase('blocked')
  assert.equal(denied.actions.length,0)
  assert.equal(mail.creates,1)
  assert.equal(mail.sends,0)
})

test('invalid or oversized commands never cause dispatch or change the approved payload',async t=>{
  const f = await fixture(t)
  for (const extra of [{to:'maya@example.org,other@example.org'}, {instruction:' '}, {subject:'cc:\r\n'},
    {instruction:'𝄞'.repeat(1001)},{kind:'shell'},{kind:'brief',to:'extra'}]) {
    await f.send({...example,...extra},f.owner,422)
  }
  const draft = await proposal(f)
  for (const body of ['\u0000','a'.repeat(4001),'  ']) await f.send(act(draft,'edit',{body}),f.owner,422)
  assert.deepEqual(await f.phase('draft'),draft)
})
