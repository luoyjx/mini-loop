// Wire projection and policy for typed controls. No task can be constructed
// from model output or ordinary chat. Authority always comes from the caller.
import { randomUUID } from 'node:crypto'
import { digest } from './store.mjs'
import { byID, post, Reject } from './conversation.mjs'
import { permitsBot } from './devices.mjs'
import { validMailbox, validMailText } from './graph-mail.mjs'
import { validText } from './task-harness.mjs'

const headings = {
  proposed: 'Review task', queued: 'Waiting for pickup', running: 'In progress',
  stopping: 'Stop requested', stopped: 'Stopped', failed: 'Couldn’t finish',
  draft: 'Ready for review', review: 'Confirm one email', kept: 'Saved in this chat',
  sending: 'Submitting to Outlook', accepted: 'Accepted by Outlook', unknown: 'Send status unknown',
  checking: 'Checking Sent Items', sent: 'Found in Sent Items', blocked: 'Send blocked',
  handoff: 'Continue on the host Mac'
}
const labels = { start:'Start task', dismiss:'Not now', stop:'Stop task', edit:'Edit', keep:'Keep in chat',
  review:'Review email', send:'Send once', check:'Check receipt',
  handoff:'Ask to open on Mac', resume:'Cancel handoff' }

export function move(job, phase, detail, at) {
  Object.assign(job, { phase, detail, updatedAt: at, version: job.version + 1 })
}
export const forbidden = () => { throw new Reject(422, 'This device cannot perform this action. Check its task permissions.') }
const invalid = () => { throw new Reject(422, 'Check the task, email address and text length.') }
const stale = () => { throw new Reject(409, 'The task changed. Review its latest state before continuing.') }
export const allowed = (actor, botID, right) => !!actor && ['chat','owner'].includes(actor.scope) &&
  permitsBot(actor, botID) && actor.permissions.includes(right)
export const allowedHost = (actor, host) => (!host.remote || actor.permissions.includes('cloud')) &&
  (!actor.hosts || actor.hosts.includes(host.id))
export const fingerprint = actor => digest(JSON.stringify(actor))
export const jobIn = (state, botID, id) => byID(byID(state.bots, botID)?.tasks ?? [], id)
export const mailAction = job => ({
  from: job.from, to: job.to, subject: job.subject, body: job.body, actionID: job.decision.id,
  epoch: job.decision.epoch, receipt: job.mailID
})
export function currentDecision(job, actor, account, at) {
  const d = job.decision
  if (!d || !allowed(actor, job.botID, 'send') || d.actor !== actor.id || d.grant !== fingerprint(actor) ||
      d.until <= at || !account || d.epoch !== account.epoch || account.from !== job.from) return false
  return d.payload === payload(job)
}
const payload = job => digest(JSON.stringify([job.botID,job.id,job.hostID,job.revision,job.from,job.to,job.subject,job.body]))

function actions(job, actor, target, account, at) {
  const out = []
  const can = right => allowed(actor, job.botID, right)
  const change = can('dispatch')
  const mail = job.kind === 'email' && can('send') && account
  switch (job.phase) {
    case 'proposed':
      if (change && target?.online && target.label === job.host && allowedHost(actor, target)) out.push('start')
      if (change) out.push('dismiss')
      break
    case 'queued': case 'running':
      if (can('stop')) out.push('stop')
      break
    case 'draft': case 'review':
      if (job.phase === 'review') {
        if (currentDecision(job, actor, account, at)) out.push('send')
      } else if (mail) out.push('review')
      if (change) out.push('edit')
      if (change || mail) out.push('keep')
      if (change && job.phase === 'draft' && job.kind === 'email' && !job.remote &&
          target?.label === job.host && allowedHost(actor,target) && process.platform === 'darwin') {
        out.push('handoff')
      }
      break
    case 'handoff': if (change && !job.copyID) out.push('resume'); break
    case 'unknown': case 'accepted':
      if (mail && job.mailID && job.from === account.from) out.push('check')
      break
  }
  return out
}

export function taskControl(job, actor, target, account, at) {
  const { id, version, messageID, kind, phase, hostID, host, remote, instruction, body, revision,
    to, subject, from, detail, resultMessageID, updatedAt } = job
  const keys = actions(job, actor, target, account, at)
  const note = phase === 'review' && !keys.includes('send') ? 'Waiting for the reviewing device.' :
    phase === 'draft' && kind === 'email' && !keys.includes('review') ?
      'Draft only. Outlook or send access is unavailable on this device.' :
    phase === 'proposed' && (!target?.online || target.label !== job.host) ? 'This host is unavailable. No work has started.' : detail
  return {id, version, messageID, label:headings[phase],
    actions:keys.map(key => ({key, label:labels[key]})),
    card: { kind, phase, hostID, host, remote, instruction, body, revision, to, subject, from,
      requestID:job.proposedBy === actor.id ? job.requestID : undefined,
      decisionID:keys.includes('send') ? job.decision.id : undefined,
      copyID:actor.scope === 'owner' ? job.copyID : undefined,
      detail:note, resultMessageID, updatedAt, expiresAt:phase === 'review' ? job.decision.until : undefined,
      receipt:job.mailID ? digest(job.mailID).slice(0, 16) : undefined }
  }
}

function propose(state, bot, cmd, actor, host, at) {
  if (!allowed(actor, bot.id, 'dispatch') || !host || !allowedHost(actor, host)) forbidden()
  if (!host.online) stale()
  const { kind, instruction, to, subject } = cmd
  if (!['brief','email'].includes(kind) || !validText(instruction, 2000)) invalid()
  if (kind === 'email' && (!validMailbox(to) || !validMailText(subject, instruction) || subject.length > 160)) invalid()
  if (kind === 'brief' && (to || subject)) invalid()
  const tasks = bot.tasks ??= []
  if (tasks.filter(j => ['proposed','queued','running','stopping'].includes(j.phase)).length >= 8) {
    throw new Reject(422, 'Finish or dismiss an open task in this bot first.')
  }
  const messageID = post(state, bot, kind === 'email' ? 'Prepare an email draft?' : 'Prepare a project brief?', at)
  tasks.push({
    id:randomUUID(), botID:bot.id, messageID, kind, instruction,
    ...(kind === 'email' && { to, subject }), body:'', revision:0,
    phase:'proposed', version:1, updatedAt:at, proposedBy:actor.id, requestID:cmd.requestID,
    hostID:host.id, host:host.label, remote:host.remote,
    detail:'Only the text below goes to ' + host.label + '. No mailbox access, model charges or external send.'
  })
}

// Called inside the same transaction as the command receipt.
export function taskCommand(state, cmd, actor, hosts, account, at) {
  const bot = byID(state.bots, cmd.botID)
  if (!bot || !permitsBot(actor, bot.id)) forbidden()
  if (cmd.type === 'dispatch') return propose(state, bot, cmd, actor, byID(hosts, cmd.hostID), at)
  const job = byID(bot.tasks ?? [], cmd.id)
  if (!job || job.version !== cmd.version) stale()
  // Native-only acknowledgements are also restricted at the listener. These
  // operations are never advertised as generic buttons to other clients.
  if (['openCopy','opened','openFailed'].includes(cmd.action)) {
    if (actor.scope !== 'owner' || job.phase !== 'handoff' || job.remote || job.kind !== 'email') forbidden()
    if (cmd.action === 'openCopy') {
      if (job.copyID) stale()
      job.copyID = randomUUID()
      move(job,'handoff','The Mac owner approved opening a private copy in TextEdit.',at)
    } else {
      if (!job.copyID || cmd.copyID !== job.copyID) stale()
      const detail = cmd.action === 'opened' ? 'Opened a private TextEdit copy on the Mac. Changes stay on that Mac.' :
        'TextEdit could not open the copy. Your draft is still here.'
      delete job.copyID
      move(job,'draft',detail,at)
      post(state,bot,detail,at)
    }
    return
  }
  const host = byID(hosts, job.hostID)
  if (!actions(job, actor, host, account, at).includes(cmd.action)) forbidden()
  switch (cmd.action) {
    case 'start':
      // An older client can display a generic button without showing the
      // destination. Only accept a start tied to the host on the typed card.
      if (cmd.hostID !== job.hostID) stale()
      job.dispatchedBy = actor.id
      job.grant = fingerprint(actor)
      if (host.remote) {
        job.workerID = host.actorID
        job.workerGrant = host.grant
      }
      job.deadline = at + 60
      move(job, 'queued', 'Waiting for ' + job.host + ' to accept this task.', at)
      break
    case 'stop':
      if (job.phase === 'queued') move(job, 'stopped', 'Canceled before pickup.', at)
      else move(job, 'stopping', 'Waiting for the host to acknowledge. No email was requested.', at)
      break
    case 'dismiss': move(job, 'stopped', 'Dismissed before dispatch.', at); break
    case 'handoff':
      job.handoffBy = actor.id
      job.handoffGrant = fingerprint(actor)
      move(job,'handoff','Open this task on the host Mac within five minutes. The owner must approve opening a TextEdit copy.',at)
      break
    case 'resume':
      move(job,'draft','Handoff canceled. No copy was requested from TextEdit.',at)
      break
    case 'edit':
      if (!validText(cmd.body, 4000) || (job.kind === 'email' && !validMailText(job.subject, cmd.body))) invalid()
      job.body = cmd.body
      job.revision++
      delete job.decision
      move(job, 'draft', 'Changes saved. Any earlier approval expired.', at)
      break
    case 'keep':
      delete job.decision
      move(job, 'kept', 'Saved here. Nothing was sent.', at)
      break
    case 'review':
      job.from = account.from
      job.decision = { id:randomUUID(), actor:actor.id, grant:fingerprint(actor), epoch:account.epoch,
        until:at + 300, payload:payload(job) }
      move(job, 'review', 'Create one Outlook draft and send it to this recipient. No attachments or other recipients.', at)
      break
    case 'send':
      // Generic controls on old clients cannot attest to rendering this review.
      if (cmd.decisionID !== job.decision.id || job.decision.consumedAt != null) stale()
      job.decision.consumedAt = at
      move(job, 'sending', 'Checking the approved email and Outlook account. Do not resubmit.', at)
      break
    case 'check':
      job.checkedBy = actor.id
      job.checkGrant = fingerprint(actor)
      move(job, 'checking', 'Checking only the original message in Sent Items.', at)
      break
    default: forbidden()
  }
}
