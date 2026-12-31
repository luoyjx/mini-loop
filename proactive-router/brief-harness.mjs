import { execFile } from 'node:child_process'
import { dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import { sourceByteLimit } from './source.mjs'

const worker = fileURLToPath(new URL('./brief-worker.mjs', import.meta.url))

function label(value) {
  if (typeof value !== 'string' || !value.trim() || value.length > 256 || /[\p{C}\p{Zl}\p{Zp}]/u.test(value)) {
    throw new Error('Invalid brief identifier or topic.')
  }
  return value
}

// Construct a new object, rather than forwarding a whole bot, job, or grant.
function snapshot({ jobID, botID, topic, notes, source, kind }) {
  if (!Array.isArray(notes) || notes.length > 50 ||
      notes.some(note => typeof note !== 'string' || note.length > 4000)) {
    throw new Error('Invalid project notes.')
  }
  const input = { jobID: label(jobID), botID: label(botID), topic: label(topic), notes: [...notes], source: null }
  if (kind === 'email' && !source && notes.length === 1) input.kind = 'email'
  if (source != null) {
    const { id, text, version, updatedAt } = source
    if (typeof text !== 'string' || Buffer.byteLength(text) > sourceByteLimit ||
        !Number.isFinite(updatedAt) || !Number.isFinite(new Date(updatedAt * 1000).getTime())) {
      throw new Error('Invalid project source.')
    }
    input.source = { id: label(id), version: label(version), updatedAt, text }
  }
  if (!input.source?.text.trim() && !input.notes.some(note => note.trim())) throw new Error('Missing evidence.')
  return input
}

// One process, one trusted script, one immutable request over stdin. Node
// permissions restrict filesystem/child access. Network isolation does not
// rely on that flag: this fixed worker only reads stdin and writes stdout.
export async function prepareBrief(request, { signal } = {}) {
  signal?.throwIfAborted()
  const input = snapshot(request)
  return new Promise((resolve, reject) => {
    const child = execFile(process.execPath, [
      '--experimental-permission', '--allow-fs-read=' + worker, '--no-addons',
      '--disallow-code-generation-from-strings', '--max-old-space-size=64', worker
    ], {
      env: {}, cwd: dirname(worker), timeout: 20_000, killSignal: 'SIGKILL',
      maxBuffer: 32_768, encoding: 'utf8', signal
    }, (error, output) => {
      if (signal?.aborted) return reject(signal.reason)
      if (error) return reject(new Error('The brief worker did not finish.'))
      try {
        const { jobID, botID, text } = JSON.parse(output)
        if (jobID === input.jobID && botID === input.botID &&
            typeof text === 'string' && text.trim() && text.length <= 4000) {
          return resolve({ jobID, botID, text })
        }
      } catch { /* Do not include worker output or local paths in an error. */ }
      reject(new Error('Invalid brief receipt.'))
    })
    child.stdin?.on('error', () => child.kill('SIGKILL'))
    child.stdin?.end(JSON.stringify(input))
  })
}
