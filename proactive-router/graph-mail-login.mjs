// Owner-only setup. No HTTP login route, browser callback server or refresh token.
import { homedir } from 'node:os'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { setTimeout as delay } from 'node:timers/promises'
import { parseArgs } from 'node:util'
import { digest, privateDirectory, publish, readPrivate } from './store.mjs'
import { readGraphJSON, validMailbox, validToken } from './graph-mail.mjs'

const guid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i
const scopes = ['User.Read', 'Mail.ReadWrite', 'Mail.Send']
const signIn = 'https://microsoft.com/devicelogin'
const failed = () => { throw new Error('Outlook sign-in did not complete. Check the app, consent and mailbox, then try again.') }

function version(file) {
  try { return digest(readPrivate(file)) }
  catch (error) { if (error.code === 'ENOENT') return null; failed() }
}

async function challengeResponse(response) {
  if (response.redirected || ![200,400].includes(response.status)) {
    await response.body?.cancel()
    failed()
  }
  const result = await readGraphJSON(response)
  if (!result || response.status !== (result.error ? 400 : 200)) failed()
  return result
}

// The sign-in screen only gets the short, interactive user code. Neither the
// polling credential nor provider messages or suggested URLs are rendered.
export async function login(directory, {clientID, tenant, from}, {
  present, signal, fetchImpl = fetch, now = Date.now, wait = delay
}) {
  try {
    if (typeof clientID !== 'string' || !guid.test(clientID) || typeof tenant !== 'string' ||
        (!guid.test(tenant) && !['organizations','consumers','common'].includes(tenant)) ||
        !validMailbox(from) || typeof present !== 'function') failed()
    privateDirectory(directory)
    const file = join(directory, 'graph-mail.json')
    const original = version(file)
    const endpoint = 'https://login.microsoftonline.com/' + tenant + '/oauth2/v2.0/'
    const current = () => {
      if (signal?.aborted || version(file) !== original) failed()
    }
    const request = (url, init) => {
      current()
      const timeout = AbortSignal.timeout(12000)
      return fetchImpl(url, { ...init, redirect:'error', credentials:'omit',
        signal:signal ? AbortSignal.any([signal, timeout]) : timeout })
    }
    const post = async (path, form) => challengeResponse(await request(endpoint + path, {
      method:'POST', body:new URLSearchParams({client_id:clientID, ...form})
    }))

    const start = now()
    const challenge = await post('devicecode', {
      scope:scopes.map(name => 'https://graph.microsoft.com/' + name).join(' ')
    })
    if (challenge.error || typeof challenge.user_code !== 'string' ||
        !/^[A-Za-z0-9-]{4,32}$/.test(challenge.user_code) ||
        typeof challenge.device_code !== 'string' || !/^[\x21-\x7e]{1,16384}$/.test(challenge.device_code) ||
        ![signIn,'https://www.microsoft.com/devicelogin'].includes(challenge.verification_uri) ||
        !Number.isSafeInteger(challenge.expires_in) || challenge.expires_in < 1) failed()
    const deadline = start + 1000 * Math.min(challenge.expires_in, 900)
    let interval = challenge.interval ?? 5
    if (!Number.isSafeInteger(interval) || interval < 1 || interval > 900) failed()
    current()
    present(challenge.user_code)
    while (now() + interval * 1000 < deadline) {
      await wait(interval * 1000, undefined, {signal})
      const issued = now()
      if (issued >= deadline) failed()
      const grant = await post('token', {
        grant_type:'urn:ietf:params:oauth:grant-type:device_code', device_code:challenge.device_code
      })
      if (grant.error === 'authorization_pending') continue
      if (grant.error === 'slow_down') { interval += 5; continue }
      if (grant.error || now() >= deadline || grant.token_type?.toLowerCase() !== 'bearer' ||
          !validToken(grant.access_token) || !Number.isSafeInteger(grant.expires_in) || grant.expires_in <= 30 ||
          typeof grant.scope !== 'string') failed()
      const granted = new Set(grant.scope.split(/\s+/).map(s => s.replace(/^https:\/\/graph\.microsoft\.com\//i, '').toLowerCase()))
      if (scopes.some(s => !granted.has(s.toLowerCase()))) failed()
      const expiresAt = Math.floor(issued / 1000) + grant.expires_in
      const profile = await request('https://graph.microsoft.com/v1.0/me?$select=mail', {
        method:'GET', headers:{Authorization:'Bearer ' + grant.access_token}
      })
      if (profile.status !== 200 || profile.redirected) {
        await profile.body?.cancel()
        failed()
      }
      const {mail} = await readGraphJSON(profile)
      if (!validMailbox(mail) || mail.toLowerCase() !== from.toLowerCase() ||
          !Number.isSafeInteger(expiresAt) || now() / 1000 + 30 >= expiresAt) failed()
      current()
      publish(file, JSON.stringify({from, token:grant.access_token, expiresAt}))
      return {from, expiresAt}
    }
    failed()
  } catch { failed() }
}

async function main() {
  const {values} = parseArgs({options:{
    'client-id':{type:'string'}, tenant:{type:'string'}, from:{type:'string'}, data:{type:'string'}
  }})
  if (!process.stdin.isTTY || !process.stderr.isTTY) failed()
  const folder = values.data ? resolve(values.data) : join(homedir(), 'Library/Application Support/dev.miniloop.proactive/Router')
  const controller = new AbortController()
  process.once('SIGINT', () => controller.abort())
  let displayed = false
  try {
    const result = await login(folder, {
      clientID:values['client-id'], tenant:values.tenant, from:values.from
    }, {
      signal:controller.signal,
      present(code) {
        process.stderr.write('Open ' + signIn + ' and confirm your app and account. Never share this code.\n')
        process.stderr.write('Microsoft sign-in code  ' + code)
        displayed = true
      }
    })
    process.stderr.write('\r\x1b[2KOutlook connected until ' + new Date(result.expiresAt * 1000).toISOString() + '.\n')
    displayed = false
  } finally {
    if (displayed) process.stderr.write('\r\x1b[2K')
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(() => {
    process.stderr.write('Sign-in stopped. Use an interactive terminal and check the settings in GRAPH.md.\n')
    process.exitCode = 1
  })
}
