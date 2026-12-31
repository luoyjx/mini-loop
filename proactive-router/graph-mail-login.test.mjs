import assert from 'node:assert/strict'
import { test } from 'node:test'
import { mkdtempSync, rmSync, statSync, unlinkSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { login } from './graph-mail-login.mjs'
import { graphAccount } from './graph-mail.mjs'
import { publish, readPrivate } from './store.mjs'

const from = 'alex@example.com'
const clientID = '43200000-1111-2222-3333-444444444444'
const tenant = 'organizations'
const base = 'https://login.microsoftonline.com/organizations/oauth2/v2.0/'
const genericError = /^Error: Outlook sign-in did not complete\. Check the app, consent and mailbox, then try again\.$/

function fixture(t) {
  const directory = mkdtempSync(join(tmpdir(), 'proactive-mail-login-'))
  t.after(() => rmSync(directory,{recursive:true}))
  const file = join(directory, 'graph-mail.json')
  const requests = [], shown = [], waits = [], errors = []
  const challenge = {device_code:'poll-secret', user_code:'CODE12345', message:'untrusted provider text',
    verification_uri:'https://microsoft.com/devicelogin', expires_in:900, interval:5}
  const token = {scope:'User.Read Mail.ReadWrite Mail.Send', access_token:'test.access.token',
    refresh_token:'never-saved', token_type:'Bearer', expires_in:3600}
  const profile = {mail:from}
  const controller = new AbortController()
  const config = {clientID,tenant,from}
  const start = Date.now()
  let now = start
  const transport = {
    now:() => now, present:code => shown.push(code), signal:controller.signal,
    wait: async ms => { waits.push(ms); now += ms },
    async fetchImpl(url, options) {
      requests.push({url, ...options})
      if (url === base + 'devicecode') return Response.json(challenge)
      if (url === base + 'token') {
        if (errors.length) return Response.json({error:errors.shift(),error_description:'private'}, {status:400})
        return Response.json(token)
      }
      if (url === 'https://graph.microsoft.com/v1.0/me?$select=mail') return Response.json(profile)
      throw new Error('unexpected request')
    }
  }
  const begin = () => login(directory, config, transport)
  return {directory,file,requests,shown,waits,errors,challenge,token,profile,controller,config,start,transport,begin}
}

test('Device login waits for consent, verifies the primary mailbox and persists only a short-lived access token', async t => {
  const f = fixture(t)
  f.errors.push('authorization_pending','slow_down')
  f.profile.mail = from.toUpperCase()
  f.token.scope = 'https://graph.microsoft.com/User.Read Mail.ReadWrite Mail.Send'
  const result = await f.begin()
  const expiresAt = Math.floor(f.start / 1000) + 20 + 3600
  assert.deepEqual(result,{from,expiresAt})
  assert.deepEqual(f.shown,[f.challenge.user_code])
  assert.deepEqual(f.waits,[5000,5000,10000])
  assert.equal(f.requests.length,5)
  assert.equal(f.requests[0].url,base + 'devicecode')
  assert.deepEqual(Object.fromEntries(f.requests[0].body), {
    client_id:clientID,
    scope:'https://graph.microsoft.com/User.Read https://graph.microsoft.com/Mail.ReadWrite https://graph.microsoft.com/Mail.Send'
  })
  for (const req of f.requests) {
    assert.equal(req.redirect,'error')
    assert.equal(req.credentials,'omit')
    assert.ok(!req.url.includes('secret'))
  }
  for (const req of f.requests.slice(1,4)) {
    assert.equal(req.url,base + 'token')
    assert.equal(req.method,'POST')
    assert.deepEqual(Object.fromEntries(req.body), {
      client_id:clientID, device_code:f.challenge.device_code, grant_type:'urn:ietf:params:oauth:grant-type:device_code'
    })
  }
  assert.equal(f.requests.at(-1).method,'GET')
  assert.equal(f.requests.at(-1).headers.Authorization,'Bearer ' + f.token.access_token)
  assert.equal(statSync(f.file).mode & 0o777,0o600)
  assert.deepEqual(JSON.parse(readPrivate(f.file)), {from,token:f.token.access_token,expiresAt})
  assert.equal(graphAccount(f.directory).from,from)
  publish(f.file, JSON.stringify({from, token:f.token.access_token,expiresAt:Math.floor(Date.now()/1000) + 15}))
  assert.equal(graphAccount(f.directory),null)
})

test('Login rejects untrusted targets and malformed terminal challenges before showing anything', async t => {
  for (const patch of [{tenant:'other.com/login'}, {clientID:'invalid'}, {from:'bad address'}]) {
    const f = fixture(t)
    Object.assign(f.config,patch)
    await assert.rejects(f.begin(),genericError)
    assert.deepEqual(f.requests,[])
  }
  for (const patch of [{verification_uri:'https://example.org'}, {user_code:'code\nmessage'},
    {user_code:'abc\u001b[2K'}, {device_code:null}, {interval:0}, {expires_in:-1}]) {
    const f = fixture(t)
    Object.assign(f.challenge,patch)
    await assert.rejects(f.begin(),genericError)
    assert.deepEqual(f.shown,[])
    assert.equal(f.requests.length,1)
    assert.equal(graphAccount(f.directory),null)
  }
})

test('Denial, timeout, redirects, incomplete consent or wrong account keep the old credential unchanged', async t => {
  for (const change of [
    f => f.errors.push('authorization_declined'),
    f => f.errors.push('expired_token'),
    f => { f.challenge.expires_in = 4 },
    f => { f.token.scope = 'Mail.Send' },
    f => { f.token.expires_in = 0 },
    f => { f.profile.mail = 'other@example.org' },
    f => { f.transport.fetchImpl = async () => Response.redirect('https://example.com') },
    f => { f.transport.fetchImpl = async () => { throw new Error('poll-secret') } },
    f => { f.transport.wait = async () => { f.controller.abort() } }
  ]) {
    const f = fixture(t)
    publish(f.file,JSON.stringify({from,token:'previous'}))
    const old = graphAccount(f.directory)
    change(f)
    await assert.rejects(f.begin(),genericError)
    assert.deepEqual(graphAccount(f.directory),old)
  }
})

test('A competing sign-in or a revoked connection wins over a pending login', async t => {
  for (const remove of [true,false]) {
    const f = fixture(t)
    publish(f.file,JSON.stringify({from,token:'previous'}))
    f.transport.wait = async () => {
      if (remove) unlinkSync(f.file)
      else publish(f.file,JSON.stringify({from,token:'newer'}))
    }
    await assert.rejects(f.begin(),genericError)
    assert.equal(f.requests.length,1)
    if (remove) assert.equal(graphAccount(f.directory),null)
    else assert.equal(JSON.parse(readPrivate(f.file)).token,'newer')
  }
})
