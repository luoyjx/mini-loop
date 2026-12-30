import { randomBytes, timingSafeEqual } from 'node:crypto'
import { openSync, closeSync, readdirSync, unlinkSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { isAbsolute, join, resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { pathToFileURL } from 'node:url'
import { digest, privateDirectory, readPrivate } from './store.mjs'

// This CLI shares no secret with chat. The private output file is the only
// copy of the new token. The owner can remove each grant independently.
const fileName = id => 'device-' + id + '.json'
const allowedID = /^[a-f0-9]{64}$/
function grant(directory, id) {
  if (!allowedID.test(id)) return
  const data = JSON.parse(readPrivate(join(directory, fileName(id))))
  if (data?.id === id && typeof data.label === 'string' &&
      ['read', 'chat'].includes(data.scope) && Number.isSafeInteger(data.expires)) return data
}

export function issue(directory, label, destination, scope = 'read', days = 30) {
  if (!isAbsolute(destination) || !/^[\p{L}\p{N} ._()-]{1,64}$/u.test(label) || !label.trim() ||
      !['read', 'chat'].includes(scope) || !Number.isInteger(days) || days < 1 || days > 365) throw new Error('Invalid settings')
  privateDirectory(directory)
  const token = randomBytes(32).toString('base64url')
  const data = { id: digest(token), label: label.trim(), scope, expires: Date.now() + days * 86400000 }
  const fd = openSync(destination, 'wx', 0o600)
  try {
    writeFileSync(fd, token + '\n')
    writeFileSync(join(directory, fileName(data.id)), JSON.stringify(data), { flag: 'wx', mode: 0o600 })
  } catch (error) {
    unlinkSync(destination)
    throw error
  } finally { closeSync(fd) }
  return data
}

export function revoke(directory, id) {
  if (!allowedID.test(id)) throw new Error('Invalid device ID')
  unlinkSync(join(directory, fileName(id)))
}

// Re-check on every HTTP request, also after awaiting a command body.
// No client-supplied value is used as a file name.
export function authorizer(directory, token) {
  const expected = Buffer.from('Bearer ' + token)
  return header => {
    if (typeof header !== 'string') return
    const supplied = Buffer.from(header)
    if (supplied.length === expected.length && timingSafeEqual(supplied, expected)) return 'owner'
    if (!/^Bearer [a-zA-Z0-9_-]{43}$/.test(header)) return
    try {
      const data = grant(directory, digest(header.slice(7)))
      if (data && Date.now() < data.expires) return data.scope
    } catch { /* Unissued, inaccessible or revoked. */ }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const {values, positionals:args} = parseArgs({allowPositionals:true, options:{
      data:{type:'string'}, days:{type:'string'}, scope:{type:'string'}
    }})
    const root = resolve(values.data ?? join(homedir(), 'Library/Application Support/dev.miniloop.proactive/Router'))
    privateDirectory(root)
    if (args[0] === 'list' && args.length === 1) {
      for (const name of readdirSync(root)) {
        const id = /^device-([a-f0-9]{64})\.json$/.exec(name)?.[1]
        if (id) console.log(JSON.stringify(grant(root, id)))
      }
    } else if (args[0] === 'revoke' && args.length === 2) revoke(root, args[1])
    else if (args[0] === 'issue' && args.length === 3) {
      console.log(JSON.stringify(issue(root, args[1], args[2], values.scope, Number(values.days ?? 30))))
    } else throw new Error()
  } catch {
    console.error('Check the private Router directory, device ID and new file path. Use list, revoke ID or issue LABEL /new/private/file [--scope read|chat] [--days 1..365].')
    process.exitCode = 1
  }
}
