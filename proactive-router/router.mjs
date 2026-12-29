import { createServer } from 'node:http'
import { once } from 'node:events'
import { pathToFileURL } from 'node:url'
import { createInbox, Rejection } from './inbox.mjs'
import { connectSandbox } from './mcp-client.mjs'

const host = '127.0.0.1'

async function readCommand(request) {
  if (request.headers['content-type']?.split(';')[0].trim().toLowerCase() !== 'application/json') {
    throw new Rejection(415, 'Expected application/json.')
  }
  const parts = []
  let size = 0
  for await (const part of request) {
    size += part.length
    if (size > 32_768) throw new Rejection(413, 'Command too large.')
    parts.push(part)
  }
  try {
    return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(parts)))
  } catch {
    throw new Rejection(400, 'Invalid JSON.')
  }
}

export async function startRouter(port = 48761) {
  const mcp = await connectSandbox()
  try {
    const inbox = await createInbox(mcp)
    const server = createServer({ requestTimeout: 10_000 }, async (request, response) => {
      const send = (status, value) => {
        response.writeHead(status, {
          'Content-Type': 'application/json',
          'Cache-Control': 'no-store',
          'X-Content-Type-Options': 'nosniff'
        })
        response.end(JSON.stringify(value))
      }
      const authority = host + ':' + request.socket.localPort
      const origin = request.headers.origin
      if (request.headers.host !== authority || (origin !== undefined && origin !== 'http://' + authority)) {
        return send(403, { error: 'Local clients only.' })
      }
      try {
        if (request.method === 'GET' && request.url === '/v1/inbox') {
          return send(200, inbox.snapshot())
        }
        if (request.method === 'POST' && request.url === '/v1/commands') {
          return send(200, await inbox.command(await readCommand(request)))
        }
        return send(404, { error: 'Unknown route.' })
      } catch (error) {
        if (error instanceof Rejection) return send(error.status, { error: error.message })
        send(503, { error: 'Sandbox connector unavailable. Restart the local Router.' })
      }
    })
    server.maxConnections = 32
    server.listen(port, host)
    await once(server, 'listening')
    let timer
    let closing = false
    async function poll() {
      try { await inbox.poll() }
      catch { console.error('Sandbox check failed. Restart the local Router.') }
      if (!closing) timer = setTimeout(poll, 15_000)
    }
    timer = setTimeout(poll, 15_000)
    return {
      url: 'http://' + host + ':' + server.address().port,
      async close() {
        closing = true
        clearTimeout(timer)
        const stopped = once(server, 'close')
        server.close()
        server.closeAllConnections()
        inbox.close()
        mcp.close()
        await stopped
      }
    }
  } catch (error) {
    mcp.close()
    throw error
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const router = await startRouter()
  console.log('Proactive Router Agent · Sandbox · ' + router.url)
  process.once('SIGINT', () => router.close())
  process.once('SIGTERM', () => router.close())
}
