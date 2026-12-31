// RFC 6143 §§7.1–7.7. Fixed-size, true-color Raw viewer inside a trusted
// transport. The Router owns destinations, device grants and session lifetime.
// No addresses, credentials, clipboard or other extensions enter this API.
import { Socket } from 'node:net'
import { TLSSocket } from 'node:tls'
import { promisify } from 'node:util'
import { crc32, deflate } from 'node:zlib'

const compress = promisify(deflate)
const version = Buffer.from('RFB 003.008\n')
const maxPixels = 8_388_608
const keys = new Map(Object.entries({
  Enter:0xff0d, Tab:0xff09, Escape:0xff1b, Backspace:0xff08, Delete:0xffff,
  ArrowLeft:0xff51, ArrowRight:0xff53, ArrowUp:0xff52, ArrowDown:0xff54,
  Home:0xff50, End:0xff57, PageUp:0xff55, PageDown:0xff56
}))
const buttons = new Map(Object.entries({click:1, rightClick:4, scrollUp:8, scrollDown:16}))
const invalid = () => { throw new Error('The remote display is unavailable or unsupported.') }

function pngChunk(name, data) {
  const start = Buffer.alloc(8), end = Buffer.alloc(4)
  start.writeUInt32BE(data.length)
  start.write(name, 4, 'ascii')
  end.writeUInt32BE(crc32(data, crc32(start.subarray(4))))
  return [start, data, end]
}

async function encode(width, height, rows) {
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width)
  header.writeUInt32BE(height, 4)
  header[8] = 8
  header[9] = 6 // RGBA8, filter byte zero on each row
  const data = await compress(rows, {level:1})
  return Buffer.concat([
    Buffer.from('89504e470d0a1a0a','hex'),
    ...pngChunk('IHDR', header), ...pngChunk('IDAT', data), ...pngChunk('IEND', Buffer.alloc(0))
  ])
}

// Pull only as many bytes as each validated field requires. A paused client
// applies socket backpressure instead of building a queue of screenshots.
function reader(socket) {
  const chunks = socket[Symbol.asyncIterator]()
  let chunk = Buffer.alloc(0)
  return async function read(count, into = Buffer.alloc(count)) {
    for (let offset = 0; offset < count;) {
      if (!chunk.length) {
        const next = await chunks.next()
        if (next.done || !Buffer.isBuffer(next.value)) invalid()
        chunk = next.value
      }
      const n = chunk.copy(into, offset, 0, Math.min(count - offset, chunk.length))
      chunk = chunk.subarray(n)
      offset += n
    }
    return into
  }
}

function keyPair(symbol) {
  const data = Buffer.alloc(16)
  data[0] = data[8] = 4
  data[1] = 1
  data.writeUInt32BE(symbol, 4)
  data.writeUInt32BE(symbol, 12)
  return data
}

function inputPacket(cmd, width, height) {
  const {action, text, key, x, y} = cmd
  if (action === 'key' && keys.has(key) && text === undefined &&
      x === undefined && y === undefined) return keyPair(keys.get(key))
  if (action === 'text' && typeof text === 'string' && /^[ -~]{1,120}$/.test(text) &&
      key === undefined && x === undefined && y === undefined) {
    return Buffer.concat([...text].map(char => keyPair(char.charCodeAt(0))))
  }
  if (buttons.has(action) && key === undefined && text === undefined && Number.isInteger(x) && Number.isInteger(y) &&
      x >= 0 && x < width && y >= 0 && y < height) {
    const event = Buffer.alloc(6)
    event[0] = 5
    event.writeUInt16BE(x, 2)
    event.writeUInt16BE(y, 4)
    const release = Buffer.from(event)
    event[1] = buttons.get(action)
    return Buffer.concat([event, release])
  }
  throw new Error('Check the display input.')
}

async function initialize(read, send) {
  if (!(await read(12)).equals(version)) invalid()
  send(version)
  // The sole security type on this private, already authenticated endpoint
  // must be None. Never negotiate down from any offered RFB authentication.
  if ((await read(1))[0] !== 1 || (await read(1))[0] !== 1) invalid()
  send(Buffer.from([1]))
  if ((await read(4)).readUInt32BE() !== 0) invalid()
  send(Buffer.from([1])) // Shared, never evict a connected user.
  const init = await read(24)
  const width = init.readUInt16BE(), height = init.readUInt16BE(2), nameLength = init.readUInt32BE(20)
  if (!width || !height || width > 4096 || height > 4096 || width * height > maxPixels ||
      nameLength > 4096) invalid()
  await read(nameLength)
  // Four bytes per pixel, little-endian RGBX. Request only encoding 0.
  send(Buffer.from([
    0,0,0,0, 32,24,0,1, 0,255,0,255,0,255, 0,8,16,0,0,0,
    2,0,0,1, 0,0,0,0
  ]))
  return {width,height}
}

async function rectangles(read, width, height, rows, incremental) {
  const count = (await read(3)).readUInt16BE(1)
  if (count > 4096) invalid()
  // Bound the number of small reads as well as total pixel bytes.
  let remaining = width * height * 2, lines = 262144
  const stride = width * 4 + 1
  for (let i = 0; i < count; i++) {
    const rect = await read(12)
    const x = rect.readUInt16BE(), y = rect.readUInt16BE(2)
    const w = rect.readUInt16BE(4), h = rect.readUInt16BE(6)
    remaining -= w*h
    lines -= h
    if (!w || !h || remaining < 0 || lines < 0 || rect.readInt32BE(8) !== 0 ||
        x+w > width || y+h > height) invalid()
    for (let offset = 1 + y * stride + x * 4, j = 0; j < h; j++, offset += stride) {
      const row = rows.subarray(offset, offset + w*4)
      await read(row.length, row)
      for (let k = 3; k < row.length; k += 4) row[k] = 255
    }
  }
  // Every received RGBX pixel has an explicit opaque alpha byte. A gap in
  // the first response indicates an incomplete non-incremental update.
  if (!incremental) {
    for (let y = 0; y < height; y++) {
      const end = (y+1) * stride
      for (let i = y * stride + 4; i < end; i += 4) if (rows[i] !== 255) invalid()
    }
  }
  return count > 0
}

export async function openViewer(socket, {control = false} = {}) {
  const read = reader(socket)
  let closed = false, deadline
  function close() {
    closed = true
    clearTimeout(deadline)
    socket.destroy()
  }
  const check = () => { if (closed || socket.destroyed || !socket.writable) invalid() }
  const send = bytes => {
    check()
    if (socket.writableLength > 65536) { close(); invalid() }
    socket.write(bytes)
  }
  function timeout() { deadline = setTimeout(close, 8000) }

  try {
    check()
    // The caller separately verifies ownership and permissions on the Unix
    // socket path, or authenticates the peer against its configured CA.
    if (!(socket instanceof Socket) || socket.connecting) invalid()
    if (socket instanceof TLSSocket) {
      if (!socket.authorized || !socket.getCertificate()?.raw || !socket.getPeerCertificate()?.raw) invalid()
    } else if (socket.remoteAddress || socket.remotePort || socket.localAddress) invalid()
    timeout()
    const {width,height} = await initialize(read,send)
    const rows = Buffer.alloc(height * (width * 4 + 1))

    async function update(incremental) {
      const request = Buffer.alloc(10)
      request[0] = 3
      request[1] = incremental ? 1 : 0
      request.writeUInt16BE(width, 6)
      request.writeUInt16BE(height, 8)
      send(request)
      for (let i = 0; i < 32; i++) {
        const type = (await read(1))[0]
        // An unchanged display may take arbitrarily long to reply. Once a
        // message starts, a stalled fragment must end the session.
        if (incremental) timeout()
        if (type === 0) {
          const changed = await rectangles(read,width,height,rows,incremental)
          clearTimeout(deadline)
          return changed
        }
        if (type === 3) {
          const bytes = (await read(7)).readUInt32BE(3)
          if (bytes > 65536) invalid()
          await read(bytes) // Discard bounded ServerCutText. Never reflect it.
        } else if (type !== 2) invalid() // Bell is ignored.
        if (incremental) clearTimeout(deadline)
      }
      invalid()
    }
    if (!await update(false)) invalid()
    check()

    // Hold a single update even across multiple HTTP 204 polls. Never issue
    // overlapping framebuffer requests, return a partial row or retry input.
    let first = true, busy = false, pending
    async function frame() {
      check()
      if (busy) throw new Error('A display update is already in progress.')
      busy = true
      let timer
      try {
        if (!first) {
          pending ??= update(true).catch(() => { close(); return false })
          const changed = await Promise.race([pending, new Promise(resolve => {
            timer = setTimeout(() => resolve(null),600)
          })])
          check()
          if (changed === null) return null
          pending = undefined
          if (!changed) return null
        }
        first = false
        const image = await encode(width,height,rows)
        check()
        return image
      } catch (error) {
        close()
        throw error
      } finally {
        clearTimeout(timer)
        busy = false
      }
    }
    return {width,height,frame,close,input(cmd) {
      if (control !== true) throw new Error('This connection is view only.')
      send(inputPacket(cmd,width,height))
    }}
  } catch (error) {
    close()
    throw error
  }
}
