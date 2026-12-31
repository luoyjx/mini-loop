'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const remote = require('./phone-computer.js');

const desktop = {id:'studio', label:'Studio', kind:'desktop', transport:'vnc', access:'control',
  destination:'Studio', version:'v1', botIDs:['atlas']};
const web = {id:'browser', label:'QA browser', kind:'browser', transport:'web', access:'open',
  destination:'https://console.example.org/browser', version:'v2', botIDs:['atlas']};
const workspace = () => ({access:'chat',selectedID:'atlas', execution:{computers:[desktop,web]}});
const lease = mode => ({sessionID:'demo',mode,width:800,height:450,expiresAt:Date.now()/1000 + 60});

test('a device sees only computers assigned to this bot and cannot upgrade view access', () => {
  const state = workspace();
  assert.deepEqual(remote.targets(state),[desktop,web]);
  for (const access of ['read','worker',null]) assert.deepEqual(remote.targets({...state,access}),[]);
  assert.deepEqual(remote.targets({...state,selectedID:'other'}),[]);
  assert.deepEqual(remote.targets({access:'owner'}),[]);
  assert.equal(remote.approved(state,'atlas',desktop,'view'),true);
  assert.equal(remote.approved(state,'atlas',desktop,'control'),true);
  assert.equal(remote.approved(state,'atlas',web,'view'),false);
  assert.equal(remote.approved(state,'atlas',{...web,version:'v3'},'open'),false);
  assert.equal(remote.approved(state,'atlas',{...web,destination:'https://other.example.org/'},'open'),false);
  const read = {...desktop,access:'view'};
  state.execution.computers = [read];
  assert.equal(remote.approved(state,'atlas',read,'control'),false);
  state.execution.computers = [web,web];
  assert.deepEqual(remote.targets(state),[]);
});

test('external destinations must match the reviewed HTTPS login without forwarded credentials', async () => {
  const state = workspace();
  for (const destination of ['http://example.org/', 'https://name@example.org/', 'https://localhost/',
      'https://127.0.0.1/', 'ftp://example.org/', 'https://example.org/?code=demo', 'https://example.org/#demo',
      'https://example.org/path/../other', 'javascript:void(0)', 'https://example.org/%23']) {
    state.execution.computers = [{...web,destination}];
    assert.deepEqual(remote.targets(state),[],destination);
  }
  const attempt = url => remote.session(async () => ({url}), 'atlas', web, 'open', workspace, () => {});
  await assert.rejects(attempt('https://other.example.org/').connect(), /Access changed/);
  assert.deepEqual(await attempt(web.destination).connect(),{url:web.destination});
  const html = fs.readFileSync(__dirname + '/phone.html','utf8');
  assert.match(html,/id="computer-link"[^>]*target="_blank" rel="noopener noreferrer" referrerpolicy="no-referrer"/);
  assert.doesNotMatch(html,/src="phone-computer/);
  assert.doesNotMatch(fs.readFileSync(__dirname + '/phone-sw.js','utf8'),/phone-computer/);
});

test('pointer positions exclude letterboxing, scale after rotation and clamp the far edges', () => {
  const rect = {left:5,top:12,width:400,height:400};
  const tap = (x,y) => remote.point(rect,800,400,x,y);
  assert.deepEqual(tap(5,112),{x:0,y:0});
  assert.deepEqual(tap(205,212),{x:400,y:200});
  assert.deepEqual(tap(405,312),{x:799,y:399});
  assert.equal(tap(210,20),null);
  assert.equal(tap(210,315),null);
  assert.equal(tap(NaN,200),null);
  assert.equal(remote.point(rect,400,800,100,200),null);
  assert.deepEqual(remote.point(rect,400,800,105,12),{x:0,y:0});
  assert.deepEqual(remote.point({...rect,left:-100,top:-120},400,400,5,8),{x:105,y:128});
  assert.equal(remote.point({...rect,width:0},400,400,5,8),null);
});

test('computer requests are scoped, non-cacheable, reject redirects and never retry an input', async () => {
  const sent = [];
  const request = remote.transport('test-only','workspace',async (path,init) => {
    sent.push({path,init});
    switch (sent.length) {
      case 1: return Response.json(lease('view'));
      case 2: return new Response(null,{status:204});
      case 3: return new Response('binary',{headers:{'Content-Type':'image/png'}});
      case 4: return new Response('unexpected',{headers:{'Content-Type':'text/html'}});
      case 5: return Response.json({error:'private failure'},{status:422});
      default: throw Error('interrupted');
    }
  });
  assert.equal((await request('atlas',{type:'connect',mode:'view'})).sessionID,'demo');
  const frame = {type:'frame',sessionID:'demo'};
  assert.equal(await request('atlas',frame),null);
  assert.equal((await request('atlas',frame)).size,6);
  await assert.rejects(request('atlas',frame),/interrupted/);
  await assert.rejects(request('atlas',frame),/Access changed/);
  await assert.rejects(request('atlas',{type:'input',action:'key',key:'Enter'}),/interrupted/);
  assert.equal(sent.length,6);
  for (const {path,init} of sent) {
    assert.equal(path,'/v1/computers');
    assert.equal(init.method,'POST');
    assert.equal(init.mode,'same-origin');
    assert.equal(init.credentials,'omit');
    assert.equal(init.redirect,'error');
    assert.equal(init.cache,'no-store');
    assert.equal(init.headers.Authorization,'Bearer test-only');
    assert.equal(init.referrerPolicy,'same-origin');
    assert.equal(JSON.parse(init.body).workspaceID,'workspace');
    assert.equal(JSON.parse(init.body).botID,'atlas');
    assert.doesNotMatch(init.body,/test-only/);
  }
});

test('view only never transmits input and closes once when the bot changes', async () => {
  const state = workspace();
  const packets = [];
  const client = remote.session(async (bot,packet) => {
    packets.push([bot,packet]);
    if (packet.type === 'connect') return lease('view');
  },'atlas',desktop,'view',()=>state,()=>{});
  await client.connect();
  assert.equal(await client.input({action:'key',key:'Enter'}),false);
  assert.equal(packets.length,1);
  assert.deepEqual(packets[0][1],{type:'connect',id:'studio',version:'v1',mode:'view'});
  state.selectedID = 'other';
  assert.equal(await client.frame(),undefined);
  client.stop();
  assert.deepEqual(packets.slice(1),[['atlas',{type:'close',sessionID:'demo'}]]);
});

test('a late, invalid, expired or upgraded VNC connection is discarded and released', async () => {
  for (const outcome of ['dismiss','expire','mode','size']) {
    const packets = [];
    const gate = Promise.withResolvers();
    const client = remote.session(async (_,packet) => {
      packets.push(packet);
      if (packet.type === 'connect') return gate.promise;
    },'atlas',desktop,'view',workspace,()=>{});
    const started = client.connect();
    const reply = lease('view');
    if (outcome === 'dismiss') client.stop();
    if (outcome === 'mode') reply.mode = 'control';
    if (outcome === 'size') reply.width = 10000;
    if (outcome === 'expire') reply.expiresAt = 0;
    gate.resolve(reply);
    await assert.rejects(started);
    assert.deepEqual(packets[1],{type:'close',sessionID:'demo'});
  }
});

test('an in-flight gesture blocks concurrent input and revoked access discards the pending frame', async () => {
  const state = workspace(), packets = [];
  const gesture = Promise.withResolvers(), image = Promise.withResolvers();
  const client = remote.session(async (_,packet) => {
    packets.push(packet);
    if (packet.type === 'connect') return lease('control');
    if (packet.type === 'input') return gesture.promise;
    if (packet.type === 'frame') return image.promise;
  },'atlas',desktop,'control',()=>state,()=>{});
  await client.connect();
  const click = client.input({action:'click',x:4,y:6});
  assert.equal(await client.input({action:'text',text:'second'}),false);
  gesture.resolve({ok:true});
  assert.equal(await click,true);
  const frame = client.frame();
  state.execution.computers = [web];
  image.resolve(new Blob(['stale']));
  assert.equal(await frame,undefined);
  assert.equal(await client.input({action:'key',key:'Enter'}),false);
  assert.deepEqual(packets.map(p=>p.type),['connect','input','frame','close']);
});

test('only bounded gestures become computer input and unrelated data stays out', async () => {
  const packets = [];
  const client = remote.session(async (_,packet) => {
    if (packet.type === 'connect') return lease('control');
    if (packet.type === 'input') packets.push(packet);
    return {ok:true};
  },'atlas',desktop,'control',workspace,()=>{});
  try {
    await client.connect();
    for (const packet of [
      {action:'click',x:800,y:448}, {action:'click',x:20,y:-1}, {action:'rightClick',x:12.5,y:34},
      {action:'text',text:'ab\nc'}, {action:'text',text:'x'.repeat(121)},
      {action:'key',key:'Unknown'}, {action:'unsupported'}
    ]) assert.equal(await client.input(packet),false);
    assert.equal(packets.length,0);
    const valid = [{action:'click',x:799,y:449}, {action:'scrollUp',x:2,y:0},
      {action:'key',key:'Enter'}, {action:'text',text:'x'.repeat(120)}];
    for (const packet of valid) assert.ok(await client.input({...packet,draft:'unrelated'}));
    assert.deepEqual(packets,valid.map(packet => ({...packet,type:'input',sessionID:'demo'})));
  } finally { client.stop(); }
});
