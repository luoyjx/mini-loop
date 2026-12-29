// Exercise an isolated bot archive, never the user's real conversations.
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { resolve } from 'node:path'

if (!process.argv[2]) throw new Error('Pass the path to a Debug build of Proactive.app')
const app = spawn(resolve(process.argv[2], 'Contents/MacOS/Proactive'), ['--ui-check', '--phone-preview'], {
  stdio: 'inherit', timeout: 60_000
})
const [code] = await once(app, 'exit')
process.exitCode = code ?? 1
