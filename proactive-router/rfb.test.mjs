import { test } from 'node:test'
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { mkdtempSync, rmSync } from 'node:fs'
import { createConnection, createServer } from 'node:net'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { crc32, inflateSync } from 'node:zlib'
import { openViewer } from './rfb.mjs'
import { startDisplay } from './rfb-fixture.mjs'

function folder(t) {
  const dir = mkdtempSync('/tmp/proactive-rfb-')
  t.after(() => rmSync(dir,{recursive:true,force:true}))
  return dir
}

async function connect(path) {
  const socket = createConnection({path})
  await once(socket,'connect')
  return socket
}

async function fixture(t, control) {
  const dir = folder(t)
  const display = await startDisplay(dir)
  t.after(()=>display.close())
  const socket = await connect(join(dir,'studio.sock'))
  const viewer = await openViewer(socket,{control})
  t.after(()=>viewer.close())
  return {...display,viewer,socket}
}

function decode(image, width, height) {
  assert.equal(image.subarray(0,8).toString('hex'),'89504e470d0a1a0a')
  const parts = {}
  for (let i=8; i<image.length;) {
    const end = i+8+image.readUInt32BE(i)
    assert.equal(crc32(image.subarray(i+4,end)),image.readUInt32BE(end))
    parts[image.toString('ascii',i+4,i+8)] = image.subarray(i+8,end)
    i = end + 4
  }
  assert.deepEqual(Object.keys(parts),['IHDR','IDAT','IEND'])
  assert.equal(parts.IHDR.readUInt32BE(),width)
  assert.equal(parts.IHDR.readUInt32BE(4),height)
  assert.equal(parts.IHDR.readUInt16BE(8),0x0806)
  const raw = inflateSync(parts.IDAT)
  assert.equal(raw.length,(width*4+1)*height)
  return (x,y) => raw.readUInt32BE(1 + y*(width*4+1)+4*x)
}

test('VNC opens shared, shows the first actual frame and defaults to view only', async t => {
  const {viewer,events} = await fixture(t)
  assert.equal(viewer.width,800)
  assert.equal(viewer.height,480)
  const pixel = decode(await viewer.frame(),800,480)
  assert.equal(pixel(0,0),0x202447ff)
  assert.equal(pixel(799,479),0xf2f4faff)
  assert.throws(()=>viewer.input({action:'click',x:3,y:4}),/view only/)
  assert.deepEqual(events,[])
  viewer.close()
  await assert.rejects(viewer.frame())
})

test('an idle poll returns no PNG, reuses one request and preserves pixels outside the incremental update',async t=>{
  const {viewer,events} = await fixture(t,true)
  const before = decode(await viewer.frame(),800,480)
  const active = viewer.frame()
  await assert.rejects(viewer.frame(),/already/)
  assert.equal(await active,null)
  viewer.input({action:'click',x:703,y:31})
  let frame
  for (let i=0;i<4 && !frame;i++) frame = await viewer.frame()
  const after = decode(frame,800,480)
  assert.deepEqual(events,[{type:'pointer',mask:1,x:703,y:31},{type:'pointer',mask:0,x:703,y:31}])
  assert.equal(before(0,100),after(0,100))
  assert.equal(before(642,15),0x6551ddff)
  assert.equal(after(642,15),0x108471ff)
  const pending = viewer.frame()
  viewer.close()
  await assert.rejects(pending)
  assert.throws(()=>viewer.input({action:'text',text:'stale'}))
})

test('input accepts only bounded pointer positions, named keys and printable ASCII, with a matching release', async t => {
  const {viewer,events} = await fixture(t,true)
  for (const cmd of [
    {action:'key',key:'Control'}, {action:'text',text:'\t'}, {action:'text',text:'x'.repeat(121)},
    {action:'text',text:'A\nB'}, {action:'clipboard'}, {action:'click',x:800,y:0},
    {action:'key',key:'Enter',text:'mixed'}, {action:'click',x:3,y:4,key:'Delete'},
    {action:'rightClick',x:0,y:480}, {action:'click',x:-1,y:1}, {action:'scrollUp',x:1.5,y:2}
  ]) assert.throws(()=>viewer.input(cmd))
  for (const action of ['rightClick','scrollUp','scrollDown']) viewer.input({action,x:799,y:479})
  viewer.input({action:'key',key:'Enter'})
  viewer.input({action:'text',text:'A '})
  const expected = [
    ...[4,0,8,0,16,0].map(mask=>({type:'pointer',mask,x:799,y:479})),
    ...[0xff0d,65,32].flatMap(key=>[true,false].map(down=>({type:'key',key,down})))
  ]
  for (let i=0;i<100 && events.length < expected.length;i++) await sleep(10)
  assert.deepEqual(events,expected)
})

test('a plain TCP connection cannot be used for a private viewer',async t=>{
  const server = createServer(socket=>socket.resume())
  server.listen(0,'127.0.0.1')
  await once(server,'listening')
  t.after(()=>server.close())
  const socket = createConnection({host:'127.0.0.1',port:server.address().port})
  await once(socket,'connect')
  await assert.rejects(openViewer(socket),/unsupported/)
  assert.equal(socket.destroyed,true)
})

// A one-pixel synthetic display, emitted in fragments. A valid frame carries
// RGBX 12 34 56 00. Neither the server's desktop name nor its clipboard is used.
const banner = Buffer.from('RFB 003.008\n')
const agreement = Buffer.from([1,1,0,0,0,0])
const init = Buffer.from('000100012018000100ff00ff00ff00081000000000000000','hex')
const one = Buffer.from('0000000100000000000100010000000012345600','hex')

async function transcript(t, parts) {
  const path = join(folder(t),'display.sock')
  const server = createServer(socket=>{
    socket.on('error',()=>socket.destroy())
    socket.resume()
    for (const part of parts) socket.write(part)
  })
  server.listen(path)
  await once(server,'listening')
  t.after(()=>server.close())
  const socket = await connect(path)
  t.after(()=>socket.destroy())
  return socket
}

test('discard bounded bell and clipboard messages, then render only the pixel data',async t=>{
  const socket = await transcript(t,[banner,agreement,init,Buffer.from([2,3,0,0,0,0,0,0,4]),
    Buffer.from('test'),one.subarray(0,3),one.subarray(3)])
  const viewer = await openViewer(socket)
  const frame = await viewer.frame()
  assert.equal(decode(frame,1,1)(0,0),0x123456ff)
  viewer.close()
})

test('unexpected handshake, size, pixel encoding, rectangle or side channel ends the display', async t=>{
  const data = (value,offset,n) => {const copy = Buffer.from(value); copy[offset] = n; return copy}
  const parts = [banner,agreement,init]
  for (const fields of [
    [Buffer.from('RFB 003.003\n')],
    [banner,Buffer.from([1,2])],
    [banner,Buffer.from([2,2,1])],
    [banner,data(agreement,5,1)],
    [banner,agreement,data(init,0,17)],
    [banner,agreement,data(init,1,0)],
    [banner,agreement,data(init,1,2),one],
    [banner,agreement,data(init,20,1)],
    [...parts,data(one,3,0)],
    [...parts,data(one,7,1)],
    [...parts,data(one,9,2)],
    [...parts,data(one,15,1)],
    [...parts,Buffer.from([3,0,0,0,0,1,0,1])],
    [...parts,Buffer.from([99])]
  ]) {
    const socket = await transcript(t,fields)
    await assert.rejects(openViewer(socket),/unsupported/)
    assert.equal(socket.destroyed,true)
  }
})
