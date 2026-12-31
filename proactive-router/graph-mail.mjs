// One delegated Outlook mailbox, one recipient, plain text only. The Router owns
// the decision and the durable attempt. This adapter never retries a write.
import { lstatSync } from 'node:fs'
import { join } from 'node:path'
import { digest, readPrivate } from './store.mjs'

const base = 'https://graph.microsoft.com/v1.0/me'
const fields = '?$select=id,changeKey,isDraft,from,sender,toRecipients,ccRecipients,bccRecipients,replyTo,subject,body,' +
  'hasAttachments,parentFolderId,sentDateTime&$expand=attachments($select=id)'
const safeID = value => typeof value === 'string' && /^[A-Za-z0-9+/_-]{1,1024}={0,2}$/.test(value)
const blocked = () => { throw new Error('Mail operation unavailable.') }

export function validMailbox(value) {
  if (typeof value !== 'string' || value.length > 254) return false
  const [local, domain, extra] = value.split('@')
  return !!domain && extra === undefined && domain.includes('.') &&
    local.length <= 64 && /^[A-Za-z0-9_%+-]+(?:\.[A-Za-z0-9_%+-]+)*$/.test(local) &&
    domain.split('.').every(part => /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?$/.test(part))
}

export function validMailText(subject, body) {
  const plain = (v, n) => typeof v === 'string' && v.length <= n && !!v.trim() && v.isWellFormed() &&
    !/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/.test(v)
  return plain(subject, 255) && !/[\r\n\t\u2028\u2029]/.test(subject) &&
    plain(body, 12000) && !/\r(?!\n)/.test(body)
}

export function validToken(token) {
  return typeof token === 'string' && /^[A-Za-z0-9._~+/-]{1,32768}={0,8}$/.test(token)
}

function credential(directory) {
  const file = join(directory, 'graph-mail.json')
  if ((lstatSync(file).mode & 0o777) !== 0o600) blocked()
  const data = JSON.parse(readPrivate(file))
  if (!validMailbox(data?.from) || !validToken(data.token) ||
      Object.keys(data).some(k => !['from','token','expiresAt'].includes(k)) ||
      (Object.hasOwn(data,'expiresAt') && (!Number.isSafeInteger(data.expiresAt) ||
        data.expiresAt <= Date.now() / 1000 + 30))) blocked()
  return { ...data, epoch: digest(JSON.stringify([data.from, data.token, data.expiresAt])) }
}

// Epoch is internal. Never render it in a preview or expose it to a worker.
export function graphAccount(directory) {
  try {
    const { from, epoch } = credential(directory)
    return { from, epoch }
  } catch { return null }
}

export async function readGraphJSON(response) {
  const reader = response.body?.getReader()
  if (!reader) blocked()
  const decoder = new TextDecoder('utf8', { fatal:true })
  let length = 0, text = ''
  try {
    if (response.headers.get('content-type')?.split(';')[0].trim().toLowerCase() !== 'application/json') blocked()
    for (;;) {
      const {done, value} = await reader.read()
      if (done) return JSON.parse(text + decoder.decode())
      length += value.byteLength
      if (length > 256 * 1024) blocked()
      text += decoder.decode(value, { stream:true })
    }
  } finally { await reader.cancel().catch(() => {}) }
}

function sameAddress(actual, expected) {
  return validMailbox(actual) && actual.toLowerCase() === expected.toLowerCase()
}

// Outlook can canonicalize line endings or append a final newline.
function matches(message, id, action, draft) {
  const text = message?.body?.content
  const approved = action.body.replaceAll('\r\n', '\n')
  const actual = typeof text === 'string' && text.replaceAll('\r\n', '\n')
  return message?.id === id && message.isDraft === draft &&
    message.subject === action.subject && message.body?.contentType?.toLowerCase() === 'text' &&
    (actual === approved || actual === approved + '\n') &&
    Array.isArray(message.toRecipients) && message.toRecipients.length === 1 &&
    sameAddress(message.toRecipients[0]?.emailAddress?.address, action.to) &&
    ['from','sender'].every(key => (draft && message[key] == null) ||
      sameAddress(message[key]?.emailAddress?.address, action.from)) &&
    ['ccRecipients','bccRecipients','replyTo','attachments'].every(key =>
      Array.isArray(message[key]) && message[key].length === 0) &&
    message.hasAttachments === false && !message['attachments@odata.nextLink']
}

function connection(directory, action, {signal, valid, fetchImpl = fetch}) {
  if (!validMailbox(action.from) || !validMailbox(action.to) || !validMailText(action.subject, action.body) ||
      typeof action.actionID !== 'string' || !/^[a-zA-Z0-9_-]{1,128}$/.test(action.actionID)) blocked()
  const timer = AbortSignal.timeout(20000)
  const deadline = signal ? AbortSignal.any([timer, signal]) : timer

  function authorize() {
    if (deadline.aborted || valid() !== true) blocked()
    const { from, token, epoch } = credential(directory)
    if (action.from !== from || action.epoch !== epoch) blocked()
    return token
  }

  async function request(path, expected = 200, payload) {
    const headers = {
      Authorization: 'Bearer ' + authorize(),
      Prefer: 'IdType="ImmutableId", outlook.body-content-type="text"',
      Accept: 'application/json'
    }
    if (payload) headers['Content-Type'] = 'application/json'
    if (expected === 202) headers['Content-Length'] = '0'
    const response = await fetchImpl(base + path, {
      method: expected === 200 ? 'GET' : 'POST', headers,
      signal: deadline, redirect: 'error', credentials: 'omit',
      ...(payload && {body: JSON.stringify(payload)})
    })
    if (response.redirected || response.status !== expected) {
      await response.body?.cancel()
      blocked()
    }
    if (expected === 202) {
      await response.body?.cancel()
      return
    }
    return readGraphJSON(response)
  }

  async function verifyAccount() {
    const profile = await request('?$select=mail')
    if (!sameAddress(profile.mail, action.from)) blocked()
  }
  return { request, authorize, verifyAccount }
}

export async function sendMail(directory, input, options, beforeSend) {
  let receipt
  try {
    if (typeof beforeSend !== 'function') blocked()
    const action = { ...input }
    const graph = connection(directory, action, options)
    await graph.verifyAccount()
    const draft = await graph.request('/messages', 201, {
      subject: action.subject, body: { contentType:'Text', content:action.body },
      toRecipients: [{ emailAddress: { address:action.to } }]
    })
    if (!safeID(draft.id) || draft.isDraft !== true || !draft.changeKey || typeof draft.changeKey !== 'string') blocked()
    const path = '/messages/' + encodeURIComponent(draft.id)
    const copy = await graph.request(path + fields)
    if (!matches(copy, draft.id, action, true) || copy.changeKey !== draft.changeKey) blocked()
    graph.authorize()
    // Persist the immutable ID and recheck the single-use decision synchronously.
    // If the Router crashes from here on, only a read-only check is safe.
    if (beforeSend(draft.id) !== true) blocked()
    receipt = draft.id
    await graph.request(path + '/send', 202)
    return { status:'accepted', receipt }
  } catch {
    return receipt ? { status:'unknown', receipt } : { status:'blocked' }
  }
}

export async function checkMail(directory, input, options) {
  try {
    const action = { ...input }
    if (!safeID(action.receipt)) blocked()
    const graph = connection(directory, action, options)
    await graph.verifyAccount()
    const folder = await graph.request('/mailFolders/sentitems?$select=id')
    if (!safeID(folder.id)) blocked()
    const copy = await graph.request('/messages/' + encodeURIComponent(action.receipt) + fields)
    graph.authorize()
    if (matches(copy, action.receipt, action, false) && copy.parentFolderId === folder.id &&
        typeof copy.sentDateTime === 'string' && Number.isFinite(Date.parse(copy.sentDateTime))) {
      return { status:'sent', receipt:action.receipt }
    }
  } catch { /* No credential, cancellation, unreadable message or lost connection. */ }
  return { status:'unknown' }
}
