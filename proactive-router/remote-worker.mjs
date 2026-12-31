// Outbound-only specialist. It has no workspace token, mailbox access,
// shell, desktop automation or arbitrary tool selection.
import { parseArgs } from 'node:util'
import { pathToFileURL } from 'node:url'
import { setTimeout as delay } from 'node:timers/promises'
import { readPrivate } from './store.mjs'
import { runTask } from './task-harness.mjs'

export function workerClient({ origin, keyFile, signal, execute = runTask }) {
  const host = new URL(origin)
  if (host.origin !== origin || !(host.protocol === 'https:' || host.protocol === 'http:' &&
    host.hostname === '127.0.0.1')) throw new Error('A trusted HTTPS origin is required.')
  const key = readPrivate(keyFile).trim()
  if (!/^[A-Za-z0-9_-]{43}$/.test(key)) throw new Error('Invalid worker credential.')
  async function request(body) {
    const response = await fetch(origin + '/v1/worker', {
      method:'POST', redirect:'error', headers:{Authorization:'Bearer ' + key, 'Content-Type':'application/json'},
      body:JSON.stringify(body), signal:AbortSignal.any([signal,AbortSignal.timeout(7000)])
    })
    if (!response.ok) {
      await response.body?.cancel()
      if (response.status === 401 || response.status === 403) throw new Error('Access ended.',{cause:'revoked'})
      throw new Error('Cannot reach the Router.')
    }
    const chunks = []
    let size = 0
    for await (const bytes of response.body) {
      if ((size += bytes.length) > 16384) throw new Error('Invalid work packet.')
      chunks.push(bytes)
    }
    return JSON.parse(Buffer.concat(chunks).toString('utf8'))
  }
  return async function poll() {
    const {work} = await request({type:'poll'})
    if (!work) return false
    if (typeof work.leaseID !== 'string' || work.leaseID.length !== 36) throw new Error('Invalid lease.')
    const leaseID = work.leaseID
    const cancel = new AbortController()
    const limit = AbortSignal.any([signal,cancel.signal,AbortSignal.timeout(30000)])
    let busy = false
    const heartbeat = setInterval(async () => {
      if (busy) return
      busy = true
      try {
        if ((await request({type:'beat',leaseID})).stop) cancel.abort()
      } catch { cancel.abort() }
      finally { busy = false }
    }, 750)
    let body
    try {
      const text = await execute({kind:work.kind,instruction:work.instruction}, {signal:limit})
      if (!limit.aborted) body = text
    } catch { /* Report the end of the lease without returning local errors. */ }
    finally { clearInterval(heartbeat) }
    await request({type:'finish',leaseID,body})
    return true
  }
}

async function main() {
  const {values} = parseArgs({options:{origin:{type:'string'},key:{type:'string'}}})
  const controller = new AbortController()
  const signal = controller.signal
  const poll = workerClient({ origin:values.origin, keyFile:values.key, signal })
  process.once('SIGINT',() => controller.abort())
  process.once('SIGTERM',() => controller.abort())
  let waiting = false
  while (!signal.aborted) {
    try {
      await poll()
      waiting = false
    } catch (error) {
      if (signal.aborted) return
      if (error.cause === 'revoked') throw error
      if (!waiting) console.error('Waiting for the Router to reconnect.')
      waiting = true
    }
    await delay(waiting ? 5000 : 1500,null,{signal}).catch(() => {})
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(() => {
    console.error('Worker stopped. Check --origin, --key and device access.')
    process.exitCode = 1
  })
}
