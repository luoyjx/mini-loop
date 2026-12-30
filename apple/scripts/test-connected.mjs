import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { setTimeout as sleep } from 'node:timers/promises'
import assert from 'node:assert/strict'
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
// Exercise the real workspace transport without making any provider calls.
let calls = 0
async function streamReply({ provider, maxTokens, signal, onText }) {
  assert.equal(provider, 'openai')
  assert.equal(maxTokens, 320)
  calls++
  const first = 'Hi Maya, can you confirm the launch date'
  onText(first)
  await sleep(2300, undefined, { signal })
  const second = ' before Friday’s review?'
  onText(second)
  return { model: 'gpt-6-luna', text: first + second, inputTokens: 48, outputTokens: 18, cachedTokens: 0 }
}
let service
try {
  service = await startService({ directory, port: 0, sources: { Atlas: file }, interval: 300, streamReply })
  const check = spawn(resolve(process.argv[2], 'Contents/MacOS/Proactive'), ['--router-check'], {
    stdio: 'inherit', timeout: 60_000,
    env: { ...process.env, PROACTIVE_ROUTER_TEST_FILE: join(directory, 'connection.json') }
  })
  const [status] = await once(check, 'exit')
  process.exitCode = status ?? 1
  if (status === 0) assert.equal(calls, 2)
} finally {
  await service?.close()
  rmSync(directory, { recursive: true, force: true })
}
