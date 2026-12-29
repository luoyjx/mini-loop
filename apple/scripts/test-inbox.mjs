// Run a throwaway Router and the native debug app in one test process tree.
import {spawn} from 'node:child_process'
import {once} from 'node:events'
import {resolve} from 'node:path'
import {startRouter} from '../../proactive-router/router.mjs'

if (!process.argv[2]) throw new Error('Pass the path to a Debug build of Proactive.app')
const router = await startRouter(0)
try {
  const app = spawn(resolve(process.argv[2], 'Contents/MacOS/Proactive'),
    ['--ui-check', '--router-check', '--phone-preview'], {
      env: {...process.env, PROACTIVE_TEST_PORT: new URL(router.url).port},
      stdio: 'inherit', timeout: 60000
    })
  const [code] = await once(app, 'exit')
  process.exitCode = code ?? 1
} finally {
  await router.close()
}
