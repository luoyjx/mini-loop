import { createServer as httpServer } from 'node:http'
import { createServer as httpsServer } from 'node:https'
import { authorizer } from './devices.mjs'
import { once } from 'node:events'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { Reject } from './conversation.mjs'
import { openWorkspace } from './workspace.mjs'
import { privateDirectory, publish, tokenFor } from './store.mjs'

const local = '127.0.0.1'
export const defaultDirectory = join(homedir(), 'Library/Application Support/dev.miniloop.proactive/Router')
const shell = new Map([
  ['phone.html', 'text/html; charset=utf-8'], ['phone.css', 'text/css; charset=utf-8'],
  ['phone.js', 'text/javascript; charset=utf-8'], ['phone-remote.js', 'text/javascript; charset=utf-8'],
  ['phone-projects.js', 'text/javascript; charset=utf-8'],
  ['phone-computer.js', 'text/javascript; charset=utf-8'],
  ['apple-touch-icon.png', 'image/png']
])

function loadAssets() {
  const assets = new Map()
  for (const [name, type] of shell) {
    let body = readFileSync(new URL('../docs/proactive/' + name, import.meta.url))
    if (name === 'phone.html') {
      // Keep this web client outside the offline shell and its cache scope.
      body = body.toString('utf8').replace('<head>', '<head><meta name="proactive-router" content="v1">')
        .replace('  <link rel="manifest" href="phone.webmanifest">', '')
        .replace('src="work-sample.js"', 'src="phone-computer.js"></script>\n  <script defer src="phone-remote.js"')
    }
    assets.set('/connected/' + name, { type, body })
  }
  return assets
}

async function readCommand(request) {
  if (request.headers['content-type']?.split(';')[0].trim().toLowerCase() !== 'application/json') {
    throw new Reject(415, 'Expected application/json.')
  }
  const parts = []
  let length = 0
  for await (const chunk of request) {
    length += chunk.length
    if (length > 32768) throw new Reject(413, 'Command too large.')
    parts.push(chunk)
  }
  try { return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(Buffer.concat(parts))) }
  catch { throw new Reject(400, 'Invalid JSON.') }
}

function listener(workspace, authorize, assets, origin) {
  return async (request, response) => {
    const headers = {
      'Cache-Control': 'no-store', 'Referrer-Policy': 'same-origin',
      'X-Content-Type-Options': 'nosniff', 'Cross-Origin-Resource-Policy': 'same-origin',
      'Content-Security-Policy': "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'"
    }
    function send(status, value) {
      response.writeHead(status, { ...headers, 'Content-Type': 'application/json; charset=utf-8' })
      response.end(value === undefined ? undefined : JSON.stringify(value))
    }
    try {
      const authority = origin ?? ('http://' + local + ':' + request.socket.localPort)
      if (request.headers.host !== new URL(authority).host ||
          (request.headers.origin !== undefined && request.headers.origin !== authority)) {
        throw new Reject(403, 'Use the configured Router origin.')
      }
      const asset = assets.get(request.url)
      if (asset && request.method === 'GET') {
        response.writeHead(200, { ...headers, 'Content-Type': asset.type })
        response.end(asset.body)
        return
      }
      const actor = authorize(request.headers.authorization)
      if (!actor) {
        throw new Reject(401, 'Check your Router access token.')
      }
      async function authenticatedCommand() {
        const cmd = await readCommand(request)
        if (JSON.stringify(authorize(request.headers.authorization)) !== JSON.stringify(actor)) {
          throw new Reject(401, 'This device is disconnected.')
        }
        return cmd
      }
      if (actor.scope === 'worker') {
        if (request.method !== 'POST' || request.url !== '/v1/worker') throw new Reject(403, 'Worker access only.')
        return send(200, workspace.workerRequest(actor, await authenticatedCommand()))
      }
      workspace.assertAccess(actor)
      if (request.method === 'POST' && request.url === '/v1/computers') {
        const controller = new AbortController()
        response.once('close',() => { if (!response.writableFinished) controller.abort() })
        const cmd = await authenticatedCommand()
        const data = await workspace.computerRequest(actor,cmd,controller.signal)
        if (data === null) return send(204)
        if (Buffer.isBuffer(data)) {
          response.writeHead(200,{...headers,'Content-Type':'image/png','Content-Length':data.length})
          return response.end(data)
        }
        return send(200,data)
      }
      if (request.method === 'GET' && request.url === '/v1/streams') return send(200, workspace.streams(actor))
      const cursor = request.headers['x-proactive-base']
      const query = /^\/v1\/workspace(?:\?since=([0-9]+))?$/.exec(request.url)
      if (request.method === 'GET' && query) {
        if (query[1] === String(workspace.revision) &&
            (!cursor || cursor === workspace.workspaceID + ':' + query[1])) return send(204)
        return send(200, { ...workspace.snapshot(cursor, actor), access: actor.scope })
      }
      if (request.method === 'POST' && request.url === '/v1/commands') {
        if (actor.scope === 'read') throw new Reject(403, 'This device has read-only access.')
        const cmd = await authenticatedCommand()
        if (['openCopy','opened','openFailed'].includes(cmd?.action) &&
            (origin || request.headers.origin || actor.scope !== 'owner')) {
          throw new Reject(422, 'Complete this step on the host Mac.')
        }
        return send(200, { ...workspace.command(cmd, cursor, actor), access: actor.scope })
      }
      throw new Reject(404, 'Unknown route.')
    } catch (error) {
      if (error instanceof Reject) send(error.status, { error: error.message })
      else if (request.url === '/v1/computers') send(503,{error:'Remote connection interrupted. Check the computer before reconnecting.'})
      else send(503, { error: 'Couldn’t confirm this update. Retry the same command.' })
    }
  }
}

// A second, explicitly configured TLS listener shares this exact authority.
// The existing LAN static preview never serves tokens, chat or API responses.
export async function startService({ directory = defaultDirectory, port = 48762, tls, ...options } = {}) {
  const assets = loadAssets()
  const workspace = openWorkspace({ directory, ...options, managedSources: true })
  const servers = []
  const limits = { requestTimeout: 12000, headersTimeout: 10000, maxHeaderSize: 16384 }
  async function bind(server, port, host) {
    server.maxConnections = 32
    servers.push(server)
    server.listen(port, host)
    await once(server, 'listening')
    return server.address().port
  }
  let closed = false
  async function close() {
    if (closed) return
    closed = true
    await Promise.all(servers.filter(s => s.listening).map(s => {
      const stopped = once(s, 'close')
      s.close()
      s.closeAllConnections()
      return stopped
    }))
    workspace.close()
    await workspace.settled()
  }
  try {
    const token = tokenFor(directory)
    const authorize = authorizer(directory, token)
    const bound = await bind(httpServer(limits, listener(workspace, authorize, assets)), port, local)
    const url = 'http://' + local + ':' + bound
    if (tls) {
      const parsed = new URL(tls.origin)
      if (parsed.protocol !== 'https:' || parsed.origin !== tls.origin || !tls.bind || !tls.cert || !tls.key) {
        throw new Error('Specify a canonical HTTPS origin, bind address, certificate and key.')
      }
      const server = httpsServer({ ...limits, cert: readFileSync(tls.cert), key: readFileSync(tls.key) },
        listener(workspace, authorize, assets, parsed.origin))
      await bind(server, Number(parsed.port || 443), tls.bind)
    }
    publish(join(directory, 'connection.json'), JSON.stringify({ url, token, managedSources: true, managedModels: true }) + '\n')
    return { url, close }
  } catch (error) {
    await close()
    throw error
  }
}

async function main() {
  const { values } = parseArgs({ options: {
    data: { type: 'string' }, port: { type: 'string' }, source: { type: 'string', multiple: true },
    sample: { type: 'boolean' }, origin: { type: 'string' }, bind: { type: 'string' },
    'host-label': { type: 'string' },
    cert: { type: 'string' }, key: { type: 'string' }
  } })
  const directory = values.data ? resolve(values.data) : defaultDirectory
  const sources = Object.create(null)
  privateDirectory(directory)
  if (values.sample) {
    sources.Atlas = join(directory, 'Atlas.md')
    if (!existsSync(sources.Atlas)) {
      writeFileSync(sources.Atlas, '# Atlas · Sample launch notes\n\n- Decision: Use a staged rollout.\n- [ ] Maya to confirm the launch date.\n',
        { flag: 'wx', mode: 0o600 })
    }
  }
  for (const spec of values.source ?? []) {
    const split = spec.indexOf('=')
    const id = spec.slice(0, split)
    if (split < 1 || Object.hasOwn(sources, id)) throw new Error('Supply each --source as a unique Name=/absolute/file.md')
    sources[id] = spec.slice(split + 1)
  }
  const { origin, bind, cert, key } = values
  const tls = [origin, bind, cert, key].some(v => v !== undefined) ? { origin, bind, cert, key } : undefined
  const service = await startService({ directory, sources, tls, hostLabel:values['host-label'],
    port: Number(values.port ?? 48762), onError: message => console.error(message) })
  console.log('Proactive Router · ' + service.url + '/connected/phone.html')
  if (tls) console.log('HTTPS enabled · ' + origin + '/connected/phone.html')
  process.once('SIGINT', service.close)
  process.once('SIGTERM', service.close)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.umask(0o077)
  main().catch(error => {
    console.error('Router startup failed:', error.code ?? error.message)
    process.exitCode = 1
  })
}
