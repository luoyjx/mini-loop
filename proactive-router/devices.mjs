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
const rights = ['dispatch', 'stop', 'send', 'cloud']
export const owner = Object.freeze({ id: 'owner', scope: 'owner', label: 'Workspace owner', permissions: Object.freeze(rights) })
export const permitsBot = (actor, botID) => !actor.bots || actor.bots.includes(botID)
const list = (values, allow) => values == null || (Array.isArray(values) && values.length > 0 &&
  values.length <= 64 && new Set(values).size === values.length && values.every(v => typeof v === 'string' && allow(v)))
function validGrant(data) {
  return ['read','chat','worker'].includes(data.scope) &&
    list(data.bots, v => /^[a-zA-Z0-9_-]{1,128}$/.test(v)) &&
    list(data.permissions, v => data.scope === 'chat' && rights.includes(v)) &&
    list(data.hosts, v => data.scope === 'chat' && /^(local|cloud-[a-f0-9]{16})$/.test(v)) &&
    list(data.computers, v => data.scope === 'chat' && /^[a-z][a-z0-9_-]{0,47}:(open|view|control)$/.test(v)) &&
    (!data.computers || new Set(data.computers.map(v => v.split(':')[0])).size === data.computers.length)
}
function grant(directory, id) {
  if (!allowedID.test(id)) return
  const data = JSON.parse(readPrivate(join(directory, fileName(id))))
  if (data?.id === id && typeof data.label === 'string' &&
      validGrant(data) && Number.isSafeInteger(data.expires)) return data
}

export function issue(directory, label, destination, scope = 'read', days = 30, {bots, permissions, hosts, computers} = {}) {
  if (!isAbsolute(destination) || !/^[\p{L}\p{N} ._()-]{1,64}$/u.test(label) || !label.trim() ||
      !validGrant({ scope, bots, permissions, hosts, computers }) || !Number.isInteger(days) || days < 1 || days > 365) throw new Error('Invalid settings')
  privateDirectory(directory)
  const token = randomBytes(32).toString('base64url')
  const data = { id: digest(token), label: label.trim(), scope, expires: Date.now() + days * 86400000,
    ...(bots && { bots }), ...(permissions && { permissions }), ...(hosts && { hosts }),
    ...(computers && { computers }) }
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
export function principal(directory, id) {
  if (id === 'owner') return owner
  try {
    const data = grant(directory, id)
    if (data && Date.now() < data.expires) return { ...data, permissions: data.permissions ?? [] }
  } catch { /* A missing or invalid grant has no authority. */ }
}

export function authorizer(directory, token) {
  const expected = Buffer.from('Bearer ' + token)
  return header => {
    if (typeof header !== 'string') return
    const supplied = Buffer.from(header)
    if (supplied.length === expected.length && timingSafeEqual(supplied, expected)) return owner
    if (!/^Bearer [a-zA-Z0-9_-]{43}$/.test(header)) return
    return principal(directory, digest(header.slice(7)))
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const {values, positionals:args} = parseArgs({allowPositionals:true, options:{
      data:{type:'string'}, days:{type:'string'}, scope:{type:'string'},
      bots:{type:'string'}, permissions:{type:'string'}, hosts:{type:'string'}, computers:{type:'string'}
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
      console.log(JSON.stringify(issue(root, args[1], args[2], values.scope, Number(values.days ?? 30), {
        bots: values.bots?.split(','), permissions: values.permissions?.split(','), hosts: values.hosts?.split(','),
        computers: values.computers?.split(',')
      })))
    } else throw new Error()
  } catch {
    console.error('Use list, revoke ID or issue LABEL /new/private/file [--scope read|chat|worker] [--days 1..365] [--bots ID,ID] [--permissions dispatch,stop,send,cloud] [--hosts local,cloud-ID] [--computers ID:view,ID:control,ID:open].')
    process.exitCode = 1
  }
}
