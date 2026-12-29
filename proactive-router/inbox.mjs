import { randomUUID } from 'node:crypto'

export class Rejection extends Error {
  constructor(status, message) {
    super(message)
    this.status = status
  }
}

const fields = new Map([
  ['approve', 'text'], ['reply', 'text'], ['workflow', 'enabled'], ['connector', 'enabled'],
  ['decline', null], ['snooze', null], ['resume', null], ['refresh', null]
])

function validate(command) {
  const { kind, id, revision, targetID, text, enabled } = command ?? {}
  const extra = fields.get(kind)
  if (!fields.has(kind) || typeof id !== 'string' ||
      !/^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(id) ||
      !Number.isSafeInteger(revision) || typeof targetID !== 'string' ||
      Object.keys(command).some(key => !['kind', 'id', 'revision', 'targetID', extra].includes(key)) ||
      (extra === 'text' && (typeof text !== 'string' || !text.trim() || text.length > 4000)) ||
      (extra === 'enabled' && typeof enabled !== 'boolean')) {
    throw new Rejection(422, 'Invalid command or fields.')
  }
}

function item(list, id) {
  const found = list.find(entry => entry.id === id)
  if (!found) throw new Rejection(404, 'Unknown item.')
  return found
}

function available(state, flow) {
  return flow.enabled && flow.connectorIDs.every(id => item(state.connectors, id).enabled)
}

function append(thread, role, text) {
  thread.messages.push({ id: randomUUID(), role, text })
  if (thread.messages.length > 40) thread.messages.splice(0, thread.messages.length - 40)
}

function answer(thread, question) {
  // Deliberately limited to evidence already present in the thread. Free
  // text can never select a tool, approve an action, or change permissions.
  if (/\b(why|reason|trigger)\b/i.test(question)) return thread.reason
  const source = thread.sources.find(row => {
    const words = row.title.toLowerCase().split(/\s+/).filter(word => word.length > 3)
    return [row.connectorID, ...words].some(word => question.toLowerCase().includes(word))
  }) ?? thread.sources.at(-1)
  if (!source) return thread.summary
  return source.title + ' · ' + source.stamp + '\n' + source.excerpt
}

export async function createInbox(mcp) {
  const state = await mcp.bootstrap()
  if (!state.sandbox || state.version !== 1) throw new Error('Expected a sandbox workspace')
  // A restart must invalidate any approval dialog from the previous process.
  state.revision = Date.now()
  const accepted = new Map()

  async function check(flow, manual) {
    const open = state.threads.filter(thread => thread.workflowID === flow.id &&
      ['active', 'review'].includes(thread.status))
    if (!available(state, flow)) {
      if (manual) throw new Rejection(409, 'Resume the workflow and its connectors before checking.')
      return
    }
    if (!open.length) return
    const { signals } = await mcp.check(flow.id, manual)
    let changed = false
    for (const { threadID, source } of signals) {
      const thread = open.find(row => row.id === threadID)
      if (!thread || !flow.connectorIDs.includes(source.connectorID) ||
          thread.sources.some(row => row.id === source.id)) continue
      thread.sources.push(source)
      thread.stamp = source.stamp
      append(thread, 'router', source.title + '\n' + source.excerpt)
      changed = true
    }
    if (manual) {
      const result = changed ? 'New evidence added.' : 'No new evidence.'
      append(open[0], 'receipt', 'Sandbox · ' + flow.name + ' checked via MCP. ' + result)
    } else if (changed) {
      state.revision++
    }
  }

  async function apply({ kind, targetID, text, id, enabled }) {
    if (kind === 'connector' || kind === 'workflow') {
      item(kind === 'connector' ? state.connectors : state.workflows, targetID).enabled = enabled
      return
    }
    if (kind === 'refresh') return check(item(state.workflows, targetID), true)

    const thread = item(state.threads, targetID)
    const flow = item(state.workflows, thread.workflowID)
    const action = thread.action
    if (thread.status === 'done') throw new Rejection(409, 'Thread already completed.')
    if (kind === 'reply') {
      if (thread.status === 'snoozed' || !available(state, flow)) {
        throw new Rejection(409, 'Resume the thread, workflow and connectors before replying.')
      }
      append(thread, 'user', text)
      append(thread, 'router', answer(thread, text))
      return
    }
    if (kind === 'resume' && thread.status === 'snoozed') {
      thread.status = action ? 'review' : 'active'
      return
    }
    if (kind === 'snooze' && thread.status !== 'snoozed') {
      thread.status = 'snoozed'
      return
    }
    if (!action || thread.status !== 'review' || !['approve', 'decline'].includes(kind)) {
      throw new Rejection(409, 'Action unavailable in this state.')
    }
    if (kind === 'decline') {
      append(thread, 'receipt', 'Declined. Nothing was sent.')
    } else {
      if (!available(state, flow) || !flow.connectorIDs.includes(action.connectorID)) {
        throw new Rejection(409, 'Enable the workflow and its required connectors before approving.')
      }
      const receipt = await mcp.dispatch(thread.id, id, text)
      if (receipt.sandbox !== true || receipt.requestID !== id || receipt.text !== text ||
          receipt.threadID !== thread.id || receipt.connectorID !== action.connectorID ||
          receipt.destination !== action.destination) throw new Error('Unexpected delivery receipt')
      action.body = text
      append(thread, 'receipt', 'Sandbox · Saved for ' + action.destination + ' in the MCP outbox. Nothing was sent.')
    }
    thread.status = 'done'
  }

  // Keep revision checks, MCP calls and commits in the same serial queue.
  // A simultaneous check or double click cannot invoke two dispatches.
  let tail = Promise.resolve()
  function serialize(job) {
    const next = tail.then(job)
    tail = next.catch(() => {})
    return next
  }

  return {
    snapshot: () => structuredClone(state),
    poll: () => serialize(async () => {
      for (const flow of state.workflows) await check(flow, false)
    }),
    command: command => serialize(async () => {
      validate(command)
      const { id, revision, targetID, kind, text, enabled } = command
      const key = id.toLowerCase()
      const signature = JSON.stringify([revision, targetID, kind, text, enabled])
      if (accepted.get(key) === signature) return structuredClone(state)
      if (accepted.has(key) || revision !== state.revision) {
        throw new Rejection(409, 'Inbox changed. Refresh and review again.')
      }
      await apply(command)
      accepted.set(key, signature)
      if (accepted.size > 1024) accepted.delete(accepted.keys().next().value)
      state.revision++
      return structuredClone(state)
    })
  }
}
