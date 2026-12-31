// Only operator-provisioned consoles and protected displays. Sessions, images,
// input and endpoint details stay outside the workspace and command receipts.
import { randomUUID } from 'node:crypto'
import { lstatSync } from 'node:fs'
import { connect as localConnect, isIP } from 'node:net'
import { connect as tlsConnect } from 'node:tls'
import { join } from 'node:path'
import { once } from 'node:events'
import { readPrivate, digest } from './store.mjs'
import { permitsBot, principal } from './devices.mjs'
import { byID, Reject } from './conversation.mjs'
import { openViewer } from './rfb.mjs'

const invalid = () => { throw new Reject(400, 'Check the remote computer request.') }
const denied = () => { throw new Reject(422, 'This device cannot use that computer or mode.') }
const ended = () => { throw new Reject(409, 'The connection changed. Review this computer and reconnect.') }
const offline = () => { throw new Reject(503, 'The display is unavailable. Check the connection before trying again.') }
const object = value => value && typeof value === 'object' && !Array.isArray(value)
const only = (value, names) => Object.keys(value).every(key => names.includes(key))
const name = id => typeof id === 'string' && /^[a-z][a-z0-9_-]{0,47}$/.test(id)
const fingerprint = value => digest(JSON.stringify(value))
const modes = ['view','control']

// A web launch is a fixed provider login page. No deep links carrying tokens,
// embedded credentials, query strings or fragments.
function consoleURL(raw) {
  if (typeof raw !== 'string' || raw.length > 256 ||
      !/^https:\/\/[a-z0-9.-]+(?::[0-9]+)?(?:\/[a-zA-Z0-9._~\/-]*)?$/.test(raw)) invalid()
  const url = new URL(raw)
  if (url.href !== raw && url.href !== raw + '/' || !url.hostname.includes('.') ||
      isIP(url.hostname) || url.hostname.endsWith('.localhost') ||
      url.pathname.includes('//') || url.hostname.split('.').some(x => !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(x))) invalid()
  return url.href
}

export function readComputers(directory) {
  const rows = JSON.parse(readPrivate(join(directory,'computers.json')))
  if (!Array.isArray(rows) || rows.length > 32) invalid()
  const ids = new Set(), labels = new Set(), displays = new Set()
  return rows.map(row => {
    if (!object(row) || !name(row.id) || ids.has(row.id) ||
        !['desktop','browser','vnc'].includes(row.kind) ||
        typeof row.label !== 'string' || !/^[\p{L}\p{N} ._()-]{1,64}$/u.test(row.label) ||
        row.label.trim() !== row.label || !row.label || labels.has(row.label.toLowerCase()) ||
        (Object.hasOwn(row,'bots') && (!Array.isArray(row.bots) || !row.bots.length || row.bots.length > 64 ||
          !row.bots.every(id => typeof id === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(id))))) invalid()
    ids.add(row.id)
    labels.add(row.label.toLowerCase())
    const base = ['id','label','kind','bots']
    const version = fingerprint(row)
    if ('url' in row) {
      if (!only(row,[...base,'url'])) invalid()
      return {...row,version,transport:'web',destination:consoleURL(row.url)}
    }
    if ('control' in row && typeof row.control !== 'boolean') invalid()
    if ('socket' in row) {
      if (!only(row,[...base,'control','socket']) || typeof row.socket !== 'string' ||
          !/^[a-z][a-z0-9_-]{0,47}\.sock$/.test(row.socket)) invalid()
    } else {
      if (!only(row,[...base,'control','tls']) || !object(row.tls) || !only(row.tls,['host','port']) ||
          typeof row.tls.host !== 'string' || row.tls.host.length > 253 || !Number.isInteger(row.tls.port) ||
          row.tls.port < 1 || row.tls.port > 65535 ||
          !row.tls.host.split('.').every(x => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(x))) invalid()
    }
    // An endpoint cannot appear twice under aliases with independent controller locks.
    const endpoint = row.socket ?? row.tls.host + ':' + row.tls.port
    if (displays.has(endpoint)) invalid()
    displays.add(endpoint)
    return {...row,version,transport:'vnc',destination:row.label}
  })
}

function access(actor, target) {
  if (!target || !actor || !['owner','chat'].includes(actor.scope)) return
  const limit = target.transport === 'web' ? 'open' : target.control ? 'control' : 'view'
  if (actor.scope === 'owner') return limit
  const right = actor.computers?.find(rule => rule.startsWith(target.id + ':'))?.split(':')[1]
  if (limit === 'open') return right === 'open' ? right : undefined
  if (modes.includes(right)) return limit === 'control' ? right : 'view'
}

function tlsIdentity(directory, target) {
  const pem = part => readPrivate(join(directory, target.id + '.' + part + '.pem'))
  return {ca:pem('ca'),cert:pem('client'),key:pem('key')}
}

function connectDisplay(directory, target, session) {
  if (target.socket) {
    const path = join(directory,target.socket)
    const info = lstatSync(path)
    // Some platforms truncate overlong Unix-domain paths. Never connect to a prefix.
    if (!info.isSocket() || info.uid !== process.getuid() || Buffer.byteLength(path) > 103) offline()
    return localConnect({path})
  }
  const {host,port} = target.tls
  const identity = tlsIdentity(directory,target)
  // Keep the fingerprint private. Retire active sessions when their trust
  // material is removed or replaced, even with an unchanged host and port.
  session.identity = fingerprint(identity)
  return tlsConnect({host,port,servername:isIP(host) ? undefined : host,
    minVersion:'TLSv1.2',rejectUnauthorized:true,...identity})
}

export function computerRuntime({directory,store,clock,onError}) {
  let rows = [], config = '', closed = false
  const sessions = new Map()
  function sync(initial = false) {
    if (closed) return
    let next = [], bad = false
    try { next = readComputers(directory) }
    catch (error) { bad = error.code !== 'ENOENT' }
    const version = bad ? 'invalid' : fingerprint(next)
    if (version === config) return
    if (bad) onError('Remote computers disabled. Check the private computers.json file.')
    // Only configuration changes advance the revision. Pixels and input never do.
    if (!initial) store.change(() => {})
    config = version
    rows = next
    for (const s of sessions.values()) if (!valid(s)) dispose(s)
  }

  function project(result, actor) {
    const computers = []
    for (const row of rows) {
      const right = access(actor,row)
      const botIDs = result.bots.filter(b => permitsBot(row,b.id)).map(b => b.id)
      if (!right || !botIDs.length) continue
      const {id,label,kind,version,transport,destination} = row
      computers.push({id,label,kind,version,transport,destination,access:right,botIDs})
    }
    if (computers.length) result.execution.computers = computers
  }

  function dispose(s) {
    if (sessions.get(s.actorID) !== s) return
    sessions.delete(s.actorID)
    s.socket?.destroy()
    s.viewer?.close()
  }
  function valid(s) {
    if (closed || sessions.get(s.actorID) !== s || clock() >= s.expiresAt ||
        clock() - s.seen >= 45 || s.socket?.destroyed) return false
    const actor = principal(directory,s.actorID)
    const target = byID(rows,s.targetID)
    if (!actor || fingerprint(actor) !== s.grant || !permitsBot(actor,s.botID) ||
        target?.version !== s.version || !permitsBot(target,s.botID)) return false
    const right = access(actor,target)
    if (right !== 'control' && right !== s.mode) return false
    if (!target.tls) return true
    try { return s.identity === fingerprint(tlsIdentity(directory,target)) }
    catch { return false }
  }
  function check(s) {
    if (!valid(s)) { dispose(s); ended() }
  }

  async function start(actor, cmd, signal) {
    const target = byID(rows,cmd.id)
    const right = access(actor,target)
    if (!right || !permitsBot(target,cmd.botID) ||
        !(right === cmd.mode || right === 'control' && cmd.mode === 'view')) denied()
    if (cmd.version !== target.version) ended()
    if (cmd.mode === 'open') return {url:target.destination}
    for (const session of sessions.values()) if (!valid(session)) dispose(session)
    if (sessions.has(actor.id)) throw new Reject(409,'Disconnect your current display first.')
    if (sessions.size >= 4 || cmd.mode === 'control' &&
        [...sessions.values()].some(s=>s.mode === 'control' && s.targetID === target.id)) {
      throw new Reject(409,'This display is busy. Try view only or reconnect later.')
    }
    const now = clock()
    const s = {actorID:actor.id,grant:fingerprint(actor),botID:cmd.botID,targetID:target.id,
      version:target.version,sessionID:randomUUID(),mode:cmd.mode,seen:now,expiresAt:now + 900,
      windowStart:now,inputs:0}
    sessions.set(actor.id,s)
    const stop = () => dispose(s)
    const timer = setTimeout(stop,12000)
    signal?.addEventListener('abort',stop,{once:true})
    try {
      if (signal?.aborted) ended()
      const socket = s.socket = connectDisplay(directory,target,s)
      socket.once('close',stop)
      socket.on('error',stop)
      await once(socket, target.tls ? 'secureConnect' : 'connect', {signal:AbortSignal.timeout(9000)})
      if (target.tls && !socket.authorized) offline()
      sync()
      check(s)
      s.viewer = await openViewer(socket,{control:s.mode === 'control'})
      sync()
      check(s)
      return {sessionID:s.sessionID,mode:s.mode,expiresAt:s.expiresAt,
        width:s.viewer.width,height:s.viewer.height}
    } catch (error) {
      dispose(s)
      if (error instanceof Reject) throw error
      offline()
    } finally {
      clearTimeout(timer)
      signal?.removeEventListener('abort',stop)
    }
  }

  async function request(actor,cmd,signal) {
    if (closed || !object(cmd) || !['owner','chat'].includes(actor.scope)) denied()
    if (cmd.workspaceID !== store.state.workspaceID) ended()
    if (!permitsBot(actor,cmd.botID) || !byID(store.state.bots,cmd.botID)) denied()
    const fields = ['workspaceID','botID','type']
    sync()
    if (cmd.type === 'connect') {
      if (!only(cmd,[...fields,'mode','version','id'])) invalid()
      return start(actor,cmd,signal)
    }
    const s = sessions.get(actor.id)
    if (!s?.viewer || s.botID !== cmd.botID || s.sessionID !== cmd.sessionID) ended()
    check(s)
    fields.push('sessionID')
    if (cmd.type === 'input') {
      if (s.mode !== 'control') denied()
      if (!only(cmd,[...fields,'action','text','key','x','y'])) invalid()
      // No queue and no replay. Only one bounded user gesture per request.
      const now = clock()
      if (now - s.windowStart >= 1) { s.windowStart = now; s.inputs = 0 }
      if (s.inputs >= 30) throw new Reject(429,'Wait a moment before sending more input.')
      try { s.viewer.input(cmd) } catch { invalid() }
      s.inputs++
      s.seen = now
      return {ok:true}
    }
    if (!only(cmd,fields)) invalid()
    if (cmd.type === 'close') { dispose(s); return {ok:true} }
    if (cmd.type !== 'frame') invalid()
    if (s.reading) throw new Reject(409,'A frame is already pending.')
    s.reading = true
    try {
      const frame = await s.viewer.frame()
      sync()
      check(s)
      s.seen = clock()
      return frame
    } catch {
      dispose(s)
      ended()
    } finally { s.reading = false }
  }

  sync(true)
  const sweep = setInterval(() => {
    if (!sessions.size) return
    try {
      sync()
      for (const s of sessions.values()) if (!valid(s)) dispose(s)
    } catch { for (const s of sessions.values()) dispose(s) }
  },1000)
  sweep.unref()
  return {sync,project,request,close(){
    closed = true
    clearInterval(sweep)
    for (const s of sessions.values()) dispose(s)
  }}
}
