import { execFile } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const worker = fileURLToPath(new URL('./specialist-worker.mjs', import.meta.url))

// Only the launcher owns the executable, task catalog and time budget.
// The sandbox simulates specialist latency. Tests can shorten the delay.
export function runSpecialist(request, signal, delayMs = 7000) {
  return new Promise((resolve, reject) => {
    const child = execFile(process.execPath, [worker, String(delayMs)], {
      env: {}, signal, timeout: 20_000, maxBuffer: 32_768, encoding: 'utf8'
    }, (error, output) => {
      if (error) return reject(error)
      try {
        const { id, report } = JSON.parse(output)
        if (id !== request.id || typeof report !== 'string' || !report.trim() || report.length > 4000) {
          throw new Error('Invalid specialist result')
        }
        resolve(report)
      } catch (error) {
        reject(error)
      }
    })
    child.stdin?.on('error', reject)
    child.stdin?.end(JSON.stringify(request))
  })
}
