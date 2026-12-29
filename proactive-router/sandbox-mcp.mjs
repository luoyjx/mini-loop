import { readFileSync } from 'node:fs'
import { createInterface } from 'node:readline'

const sample = readFileSync(new URL('../docs/proactive/work-sample.js', import.meta.url), 'utf8')
const prefix = 'globalThis.proactiveSample = '
if (!sample.startsWith(prefix)) throw new Error('Missing sample data')
const seed = JSON.parse(sample.slice(prefix.length))
if (seed.version !== 1 || seed.sandbox !== true) throw new Error('Expected a v1 sandbox')

const string = { type: 'string', minLength: 1 }
function tool(name, description, properties) {
  return {
    name, description,
    inputSchema: { type: 'object', properties, required: Object.keys(properties), additionalProperties: false }
  }
}
const tools = [
  tool('work.bootstrap', 'Load the sample inbox and workflow catalog.', {}),
  tool('work.check', 'Read sample evidence for one workflow.', {
    workflowID: string, manual: { type: 'boolean' }
  }),
  tool('work.dispatch', 'Store approved text in a private, in-memory sandbox outbox.', {
    threadID: string, requestID: string, text: { ...string, maxLength: 4000 }
  })
]

const outbox = new Map()
const nextSignal = Date.now() + 90_000
let released = false

function check({ workflowID, manual }) {
  if (!seed.workflows.some(item => item.id === workflowID)) return null
  const launch = seed.threads.find(item => item.id === 'launch')
  if (workflowID !== launch?.workflowID) return { signals: [] }
  // The first manual check advances the fixture. Automatic checks can also
  // discover this event with the messaging client closed.
  released ||= manual || Date.now() >= nextSignal
  if (!released) return { signals: [] }
  return { signals: [{
    threadID: launch.id, priority: 'high',
    source: {
      id: 'launch-qa-followup', connectorID: 'linear',
      title: 'ENG-482 · QA update', stamp: '10:12 AM',
      excerpt: 'QA reproduced the checkout failure on the release build. Friday’s launch is still blocked.'
    }
  }] }
}

function dispatch({ requestID, threadID, text }) {
  const thread = seed.threads.find(item => item.id === threadID)
  const action = thread?.action
  if (thread?.status !== 'review' || !action || text.length > 4000 || !text.trim()) return null
  const previous = outbox.get(requestID)
  if (previous && (previous.threadID !== threadID || previous.text !== text)) return null
  const record = { threadID, text, connectorID: action.connectorID, destination: action.destination }
  outbox.set(requestID, record)
  return { sandbox: true, requestID, ...record }
}

function invoke({ name, arguments: args } = {}) {
  const schema = tools.find(item => item.name === name)?.inputSchema
  if (!schema || !args || Array.isArray(args) || typeof args !== 'object' ||
      Object.keys(args).length !== schema.required.length ||
      schema.required.some(key => typeof args[key] !== schema.properties[key].type || args[key] === '')) {
    return null
  }
  switch (name) {
    case 'work.bootstrap': return seed
    case 'work.check': return check(args)
    case 'work.dispatch': return dispatch(args)
  }
}

let state = 'starting'
function handle({ id, method, params }) {
  const result = value => ({ id, result: value })
  const error = (code, message) => ({ id, error: { code, message } })
  if (method === 'notifications/initialized' && state === 'negotiating') {
    state = 'ready'
    return
  }
  if (id == null) return
  if (method === 'ping') return result({})
  if (method === 'initialize' && state === 'starting') {
    state = 'negotiating'
    return result({
      protocolVersion: '2025-11-25', capabilities: { tools: {} },
      serverInfo: { name: 'proactive-sandbox', version: '1.0.0' }
    })
  }
  if (state !== 'ready') return error(-32002, 'Initialization required')
  if (method === 'tools/list') return result({ tools })
  if (method === 'tools/call') {
    const payload = invoke(params)
    if (!payload) return error(-32602, 'Invalid tool or arguments')
    return result({
      content: [{ type: 'text', text: JSON.stringify(payload) }],
      structuredContent: payload
    })
  }
  return error(-32601, 'Method not found')
}

for await (const line of createInterface({ input: process.stdin })) {
  let response
  try {
    const message = JSON.parse(line)
    response = message?.jsonrpc === '2.0' && typeof message.method === 'string'
      ? handle(message)
      : { id: null, error: { code: -32600, message: 'Invalid request' } }
  } catch {
    response = { id: null, error: { code: -32700, message: 'Parse error' } }
  }
  if (response) process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...response }) + '\n')
}
