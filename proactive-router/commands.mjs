// Both the conversation and thread controls use the same revisioned command
// envelope. No request can select a tool, program, agent or destination.
export class Rejection extends Error {
  constructor(status, message) {
    super(message)
    this.status = status
  }
}

const fields = new Map([
  ['chat', ['text']], ['schedule', ['text', 'dueAt']], ['cancelReminder', []],
  ['delegate', []], ['acceptHelp', []], ['dismissHelp', []], ['cancelJob', []],
  ['approve', ['text']], ['reply', ['text']], ['workflow', ['enabled']], ['connector', ['enabled']],
  ['decline', []], ['snooze', []], ['resume', []], ['refresh', []]
])

export function validate(command) {
  const { kind, id, revision, targetID, text, enabled, dueAt } = command ?? {}
  const extra = fields.get(kind)
  if (!extra || typeof id !== 'string' ||
      !/^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(id) ||
      !Number.isSafeInteger(revision) || typeof targetID !== 'string' ||
      Object.keys(command).some(key => !['kind', 'id', 'revision', 'targetID', ...extra].includes(key)) ||
      (extra.includes('text') && (typeof text !== 'string' || !text.trim() || text.length > 4000)) ||
      (extra.includes('enabled') && typeof enabled !== 'boolean') ||
      (extra.includes('dueAt') && !Number.isSafeInteger(dueAt)) ||
      (['chat', 'schedule'].includes(kind) && targetID !== 'main')) {
    throw new Rejection(422, 'Invalid command or fields.')
  }
}

export function item(list, id) {
  const found = list.find(entry => entry.id === id)
  if (!found) throw new Rejection(404, 'Unknown item.')
  return found
}

export function available(state, flow) {
  return flow.enabled && flow.connectorIDs.every(id => item(state.connectors, id).enabled)
}

export function active(state, thread) {
  return ['active', 'review'].includes(thread.status) && available(state, item(state.workflows, thread.workflowID))
}
