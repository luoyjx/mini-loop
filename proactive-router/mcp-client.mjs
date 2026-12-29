import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'

// The client only has a transport to this reviewed local fixture. Inbox data
// and HTTP commands cannot specify a binary, environment, URL, or tool name.
const fixture = fileURLToPath(new URL('./sandbox-mcp.mjs', import.meta.url))
const version = '2025-11-25'

export async function connectSandbox() {
  const child = spawn(process.execPath, [fixture], { env: {}, stdio: ['pipe', 'pipe', 'inherit'] })
  const lines = createInterface({ input: child.stdout })
  const pending = new Map()
  let nextID = 1
  let closed = false

  function close() {
    if (closed) return
    closed = true
    for (const request of pending.values()) request.reject(new Error('Connector stopped'))
    pending.clear()
    child.stdin.end()
    if (child.exitCode === null) {
      const timer = setTimeout(() => child.kill(), 1000)
      timer.unref()
      child.once('exit', () => clearTimeout(timer))
    }
  }
  child.on('error', close)
  child.stdin.on('error', close)
  lines.on('close', close)
  lines.on('line', line => {
    let response
    try { response = JSON.parse(line) } catch { close(); return }
    if (response?.jsonrpc !== '2.0') return close()
    const slot = pending.get(response.id)
    if (!slot) return
    if (response.error) slot.reject(new Error('MCP request failed'))
    else slot.resolve(response.result)
  })

  function write(message) {
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n')
  }

  async function request(method, params) {
    if (closed) throw new Error('Connector unavailable')
    const id = nextID++
    const timer = setTimeout(close, 4000)
    try {
      return await new Promise((resolve, reject) => {
        pending.set(id, { resolve, reject })
        write({ id, method, params })
      })
    } finally {
      clearTimeout(timer)
      pending.delete(id)
    }
  }

  try {
    const hello = await request('initialize', {
      protocolVersion: version,
      capabilities: {},
      clientInfo: { name: 'proactive-router', version: '1.0.0' }
    })
    if (hello?.protocolVersion !== version || !hello?.capabilities?.tools) {
      throw new Error('Incompatible connector')
    }
    write({ method: 'notifications/initialized' })
    const { tools } = await request('tools/list', {})
    for (const name of ['work.bootstrap', 'work.check', 'work.dispatch']) {
      if (!tools.some(tool => tool.name === name)) throw new Error('Missing connector tool')
    }
  } catch (error) {
    close()
    throw error
  }

  async function call(name, args) {
    const result = await request('tools/call', { name, arguments: args })
    if (result?.isError || !result?.structuredContent) throw new Error('Connector declined the request')
    return result.structuredContent
  }

  return {
    bootstrap: () => call('work.bootstrap', {}),
    check: (workflowID, manual) => call('work.check', { workflowID, manual }),
    dispatch: (threadID, requestID, text) => call('work.dispatch', { threadID, requestID, text }),
    close
  }
}
