import { randomUUID } from 'node:crypto'
import { createAssistant } from './assistant-agent.mjs'
import { available, item, validate, Rejection } from './commands.mjs'

export { Rejection }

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

export async function createInbox(mcp, { runSpecialist } = {}) {
  const state = await mcp.bootstrap()
  if (!state.sandbox || state.version !== 1) throw new Error('Expected a sandbox workspace')
  // A restart must invalidate any approval dialog from the previous process.
  state.revision = Date.now()
  const accepted = new Map()

  const assistant = createAssistant(state, serialize, runSpecialist)
  const openThreads = flow => state.threads.filter(thread => thread.workflowID === flow.id &&
    ['active', 'review'].includes(thread.status))

  async function check(flow, manual) {
    if (!available(state, flow)) {
      if (manual) throw new Rejection(409, 'Resume the workflow and its connectors before checking.')
      return
    }
    if (!openThreads(flow).length) return
    const { signals } = await mcp.check(flow.id, manual)
    // A background connector read does not occupy the conversation queue.
    // Re-check scope at commit in case the user paused during the read.
    if (manual) merge(flow, signals, true)
    else await serialize(() => merge(flow, signals, false))
  }

  function merge(flow, signals, manual) {
    if (!available(state, flow)) return
    const open = openThreads(flow)
    let changed = false
    for (const { threadID, source, priority } of signals) {
      const thread = open.find(row => row.id === threadID)
      if (!thread || !flow.connectorIDs.includes(source.connectorID) ||
          thread.sources.some(row => row.id === source.id)) continue
      thread.sources.push(source)
      thread.stamp = source.stamp
      append(thread, 'router', source.title + '\n' + source.excerpt)
      if (priority === 'high') assistant.offer(thread, source)
      changed = true
    }
    if (manual) {
      const result = changed ? 'New evidence added.' : 'No new evidence.'
      append(open[0], 'receipt', 'Sandbox · ' + flow.name + ' checked via MCP. ' + result)
    } else if (changed) {
      state.revision++
    }
  }

  async function apply(command) {
    if (assistant.handle(command) !== false) return
    const { kind, targetID, text, id, enabled } = command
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

  // Keep revision checks, explicit MCP actions and commits in one serial queue.
  // A simultaneous check or double click cannot invoke two dispatches.
  let tail = Promise.resolve()
  function serialize(job) {
    const next = tail.then(job)
    tail = next.catch(() => {})
    return next
  }

  return {
    snapshot: () => structuredClone(state),
    close: assistant.close,
    async poll() {
      for (const flow of state.workflows) await check(flow, false)
    },
    command: command => serialize(async () => {
      validate(command)
      const { id, revision, targetID, kind, text, enabled, dueAt } = command
      const key = id.toLowerCase()
      const signature = JSON.stringify([revision, targetID, kind, text, enabled, dueAt])
      if (accepted.get(key) === signature) return structuredClone(state)
      if (accepted.has(key) || revision !== state.revision) {
        throw new Rejection(409, 'Inbox changed. Refresh and review again.')
      }
      await apply(command)
      assistant.reconcile()
      accepted.set(key, signature)
      if (accepted.size > 1024) accepted.delete(accepted.keys().next().value)
      state.revision++
      return structuredClone(state)
    })
  }
}
