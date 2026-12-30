import { digest } from './store.mjs'
import { sourceByteLimit } from './source.mjs'

const protocol = '2025-11-25'
const maximum = 1024 * 1024
const printable = /^[\x21-\x7e]{1,2048}$/
const unavailable = () => { throw new Error('The selected MCP resource could not be read.') }

// The local operator pins both the MCP origin and one resource identifier.
// Never discover destinations or invoke server-provided tools.
export function resourceGrant(input) {
  if (!input || Object.keys(input).some(k => !['endpoint','uri','token'].includes(k)) ||
      typeof input.endpoint !== 'string' || !printable.test(input.endpoint) ||
      typeof input.uri !== 'string' || !printable.test(input.uri) ||
      (input.token != null && (typeof input.token !== 'string' || !printable.test(input.token)))) unavailable()
  const target = new URL(input.endpoint)
  const resource = new URL(input.uri)
  if (target.username || target.password || target.hash || target.search ||
      resource.username || resource.password ||
      (target.protocol !== 'https:' &&
        !(target.protocol === 'http:' && target.hostname === '127.0.0.1' && !input.token))) unavailable()
  return { endpoint: target.href, uri: input.uri, token: input.token ?? null }
}

async function reply(response, id) {
  const type = response.headers.get('content-type')?.split(';')[0].trim().toLowerCase()
  if (!['application/json', 'text/event-stream'].includes(type) || !response.body) unavailable()
  const decoder = new TextDecoder('utf-8', { fatal: true })
  const reader = response.body.getReader()
  let text = '', bytes = 0
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      bytes += value.byteLength
      if (bytes > maximum) unavailable()
      text += decoder.decode(value, { stream: true })
      if (type === 'application/json') continue
      let end
      while ((end = /\r?\n\r?\n/.exec(text))) {
        const lines = text.slice(0, end.index).split(/\r?\n/)
        text = text.slice(end.index + end[0].length)
        const data = lines.filter(l => l.startsWith('data:')).map(l => l.slice(5).trimStart()).join('\n')
        if (!data) continue
        const frame = JSON.parse(data)
        if (frame.jsonrpc !== '2.0' || (frame.method && frame.id != null)) unavailable()
        if (frame.id === id) return frame
      }
    }
    if (type !== 'application/json') unavailable()
    return JSON.parse(text + decoder.decode())
  } finally { await reader.cancel().catch(() => {}) }
}

export async function readResource(config, { signal, valid = () => true, clock = () => Date.now() / 1000 } = {}) {
  const { endpoint, uri, token } = resourceGrant(config)
  const timer = AbortSignal.timeout(9000)
  const deadline = signal ? AbortSignal.any([timer, signal]) : timer
  const headers = { 'Content-Type':'application/json', Accept:'application/json, text/event-stream' }
  if (token) headers.Authorization = 'Bearer ' + token
  async function rpc(method, params, id) {
    if (!valid()) unavailable()
    const response = await fetch(endpoint, {
      method:'POST', headers, signal:deadline, redirect:'error',
      body: JSON.stringify({ jsonrpc:'2.0', id, method, params })
    })
    if (!response.ok || (id == null && response.status !== 202)) {
      await response.body?.cancel()
      unavailable()
    }
    if (id == null) { await response.body?.cancel(); return }
    const result = await reply(response, id)
    if (result?.jsonrpc !== '2.0' || result.id !== id || result.error || !result.result) unavailable()
    if (method === 'initialize') {
      const session = response.headers.get('MCP-Session-Id')
      if (session !== null) {
        if (!printable.test(session)) unavailable()
        headers['MCP-Session-Id'] = session
      }
    }
    return result.result
  }
  try {
    const hello = await rpc('initialize', {
      protocolVersion:protocol, capabilities:{}, clientInfo:{name:'proactive-router', version:'0.9.0'}
    }, 1)
    if (hello.protocolVersion !== protocol || !hello.capabilities?.resources) unavailable()
    headers['MCP-Protocol-Version'] = protocol
    await rpc('notifications/initialized', {})
    const { contents } = await rpc('resources/read', {uri}, 2)
    if (!valid() || !Array.isArray(contents) || contents.length !== 1) unavailable()
    const [item] = contents
    if (item?.uri !== uri || typeof item.text !== 'string' || item.blob != null ||
        item.text.includes('\0') || Buffer.byteLength(item.text) > sourceByteLimit ||
        (item.mimeType && !/^text\/(plain|markdown)(;|$)/i.test(item.mimeType))) unavailable()
    // The clock records observation time. Never trust a server-supplied time
    // to change the client's delivery schedule.
    return { version:digest(item.text), text:item.text, updatedAt:clock() }
  } catch { unavailable() }
  finally {
    if (headers['MCP-Session-Id'] && valid() && !deadline.aborted) {
      // Release only this transport session. No write to the resource.
      await fetch(endpoint, { method:'DELETE', headers, redirect:'error',
        signal:AbortSignal.any([deadline, AbortSignal.timeout(1200)]) })
        .then(r => r.body?.cancel()).catch(() => {})
    }
  }
}
