// Test-only RFB server. Synthetic pixels and input events, no host screen,
// browser, input device, external service, or access to the real workspace.
import { once } from 'node:events'
import { chmodSync, lstatSync } from 'node:fs'
import { createServer } from 'node:net'
import { join } from 'node:path'

const width = 800, height = 480
const hello = Buffer.from('RFB 003.008\n')
const size = new Map([[0,20], [2,8], [3,10], [4,8], [5,6]])
const font = {
  A:'699F999',B:'E99E99E',C:'7888887',D:'E99999E',E:'F88E88F',F:'F88E888',
  G:'788B997',H:'999F999',I:'7222227',J:'1111196',K:'99ACA99',L:'888888F',
  M:'9FF9999',N:'9DDDBB9',O:'6999996',P:'E99E888',Q:'69999A5',R:'E99EA99',
  S:'788611E',T:'F444444',U:'9999996',V:'9999966',W:'9999FF9',X:'9966699',
  Y:'9996222',Z:'F11248F'
}

function display(changed) {
  const pixels = Buffer.alloc(width * height * 4)
  function box(x, y, w, h, color) {
    const rgb = Buffer.from(color+'00','hex')
    for (let i = y; i < y+h; i++) {
      const offset = (i * width + x) * 4
      pixels.fill(rgb,offset,offset + w * 4)
    }
  }
  function text(label, x, y, color, scale = 2) {
    for (const ch of label) {
      const glyph = font[ch] ?? ''
      for (let i = 0; i < glyph.length; i++) {
        const bits = parseInt(glyph[i],16)
        for (let j = 0; j < 4; j++) if (bits & (8 >> j)) box(x+j*scale,y+i*scale,scale,scale,color)
      }
      x += 6*scale
    }
  }

  const ink = '202447', light = 'DDE2F1', accent = changed ? '108471' : '6551DD'
  box(0,0,width,height,'F2F4FA')
  box(0,0,164,height,ink)
  box(22,26,10,18,'A49BFF')
  box(35,19,10,25,'77DCD2')
  text('ATLAS',60,23,'FFFFFF',3)
  box(16,90,132,44,'3A4067')
  text('REPORTS',34,105,'FFFFFF')
  text('NOTES',34,164,light)
  text('FILES',34,223,light)
  text('DEMO',34,431,'A49BFF')
  box(164,0,636,64,'FFFFFF')
  text('WEEKLY REPORT',196,21,ink,3)
  box(640,12,132,40,accent)
  text(changed ? 'SAVED' : 'SAVE',680,25,'FFFFFF')
  box(192,90,580,235,'FFFFFF')
  text('VISITS',214,114,ink)
  for (const y of [171,209,247,285]) box(216,y,527,1,light)
  const bars = [50,64,42,73,59,89,73,93,104,87,111,133]
  bars.forEach((h,i) => box(224+i*43,285-h,27,h,i === bars.length-1 ? accent : 'A49BFF'))
  box(192,349,580,104,'FFFFFF')
  text('SPRINT',214,368,ink)
  box(214,401,529,14,light)
  box(214,401,changed ? 529 : 354,14,accent)
  return pixels
}

function packet(pixels, partial) {
  // The unchanged sidebar is excluded from incremental updates.
  const x = partial ? 164 : 0
  const bytes = (width - x)*4
  const data = Buffer.alloc(16 + bytes*height)
  data.writeUInt16BE(1,2)
  data.writeUInt16BE(x,4)
  data.writeUInt16BE(width-x,8)
  data.writeUInt16BE(height,10)
  for (let row = 0; row < height; row++) {
    const start = (row*width+x)*4
    pixels.copy(data,16+row*bytes,start,start+bytes)
  }
  return data
}

export function serveDisplay(socket, events) {
  let bytes = Buffer.alloc(0), phase = 0, changed = false, dirty = false, waiting = false
  function refresh() {
    if (waiting && dirty) {
      socket.write(packet(display(changed),true))
      waiting = dirty = false
    }
  }
  socket.on('error', () => socket.destroy())
  socket.on('data', chunk => {
    bytes = Buffer.concat([bytes,chunk])
    while (bytes.length) {
      const n = [12,1,1][phase] ?? size.get(bytes[0])
      if (!n) return socket.destroy()
      if (bytes.length < n) return
      const command = bytes.subarray(0,n)
      bytes = bytes.subarray(n)
      if (phase === 0) {
        if (!command.equals(hello)) return socket.destroy()
        socket.write(Buffer.from([1,1]))
        phase++
      } else if (phase === 1) {
        if (command[0] !== 1) return socket.destroy()
        socket.write(Buffer.alloc(4))
        phase++
      } else if (phase === 2) {
        if (command[0] !== 1) return socket.destroy()
        const init = Buffer.alloc(24)
        init.writeUInt16BE(width)
        init.writeUInt16BE(height,2)
        init.set([32,24,0,1,0,255,0,255,0,255,0,8,16],4)
        socket.write(init)
        phase++
      } else if (command[0] === 0) {
        if (command.subarray(4,17).toString('hex') !== '2018000100ff00ff00ff000810') return socket.destroy()
      } else if (command[0] === 2) {
        if (command.readUInt16BE(2) !== 1 || command.readInt32BE(4) !== 0) return socket.destroy()
      } else if (command[0] === 3) {
        if (waiting || command.readUInt16BE(6) !== width || command.readUInt16BE(8) !== height) return socket.destroy()
        if (command[1]) { waiting = true; refresh() }
        else socket.write(packet(display(changed),false))
      } else if (command[0] === 4) {
        events.push({type:'key',down:!!command[1],key:command.readUInt32BE(4)})
      } else if (command[0] === 5) {
        const mask = command[1]
        events.push({type:'pointer',mask,x:command.readUInt16BE(2),y:command.readUInt16BE(4)})
        if (mask === 1) { changed = !changed; dirty = true; refresh() }
      }
    }
  })
  socket.write(hello)
}

export async function startDisplay(directory) {
  const stat = lstatSync(directory)
  if (!stat.isDirectory() || stat.uid !== process.getuid() || stat.mode & 0o077) {
    throw new Error('Use a private fixture directory.')
  }
  const path = join(directory,'studio.sock')
  if (Buffer.byteLength(path) >= 104) throw new Error('Use a shorter fixture directory.')
  const events = [], clients = new Set()
  const server = createServer(socket => {
    clients.add(socket)
    socket.once('close',()=>clients.delete(socket))
    serveDisplay(socket,events)
  })
  server.listen(path)
  await once(server,'listening')
  chmodSync(path,0o600)
  return {events,width,height,async close() {
    for (const client of clients) client.destroy()
    if (server.listening) await new Promise(resolve=>server.close(resolve))
  }}
}
