// Both the Router and the optional outbound worker run this same closed set of
// operations. No file names, programs, network destinations or credentials are
// taken from task text. Only the explicitly selected text enters the child.
import { prepareBrief } from './brief-harness.mjs'

export const validText = (value, limit) => typeof value === 'string' && !!value.trim() &&
  value.isWellFormed() && value.length <= limit && !/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f\u202a-\u202e\u2066-\u2069]/u.test(value)

export async function runTask({ kind, instruction }, { signal } = {}) {
  if (!['brief', 'email'].includes(kind) || !validText(instruction, 2000)) throw new Error('Invalid task')
  const result = await prepareBrief({
    jobID: 'task', botID: 'private', topic: 'Handoff', notes: [instruction], kind
  }, { signal })
  return result.text
}
