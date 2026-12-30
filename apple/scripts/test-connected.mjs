import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { startService } from '../../proactive-router/service.mjs'

// The Debug application creates a temporary native archive. Both it and
// the real Router use this run's private connection file, never a user's.
if (!process.argv[2]) throw new Error('Pass the path to a Debug build of Proactive.app')
const directory = mkdtempSync(join(tmpdir(), 'router-check-'))
const file = join(directory, 'Atlas.md')
writeFileSync(file, '# Atlas project\n\n- [ ] Maya to confirm rollout timing.\n')
let service
try {
  service = await startService({ directory, port: 0, sources: { Atlas: file }, interval: 300 })
  const check = spawn(resolve(process.argv[2], 'Contents/MacOS/Proactive'), ['--router-check'], {
    stdio: 'inherit', timeout: 60_000,
    env: { ...process.env, PROACTIVE_ROUTER_TEST_FILE: join(directory, 'connection.json') }
  })
  const [status] = await once(check, 'exit')
  process.exitCode = status ?? 1
} finally {
  await service?.close()
  rmSync(directory, { recursive: true, force: true })
}
