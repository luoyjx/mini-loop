import { randomUUID } from 'node:crypto'
import { byID, post, Reject } from './conversation.mjs'
import { permitsBot, principal } from './devices.mjs'
import { runTask, validText } from './task-harness.mjs'
import { graphAccount, sendMail, checkMail, validMailText } from './graph-mail.mjs'
import { allowed, allowedHost, currentDecision, fingerprint, forbidden, jobIn, mailAction,
  move, taskCommand, taskControl } from './tasks.mjs'

function* jobs(state) {
  for (const bot of state.bots) yield* bot.tasks ?? []
}
const interrupted = 'The host did not confirm completion. No email was requested.'
const uncertain = 'Check the original message in Sent Items. This request will not be sent again.'
const stopped = 'The host confirmed the stop. No email was requested.'
const invalidLease = () => { throw new Reject(409, 'This work lease has ended.') }

export function taskRuntime({ directory, store, clock, manual, onError, hostLabel,
  taskWorker = runTask, mailOptions = {} }) {
  const local = {id:'local', label:hostLabel, remote:false, online:true}
  const readActor = id => principal(directory, id)
  const peers = new Map()
  const live = new Map()
  const submitted = new Set()
  const hosts = () => [local, ...peers.values()]
  const account = () => graphAccount(directory)
  let lastEpoch = account()?.epoch
  let closed = false, interval, pump
  const get = j => closed ? null : jobIn(store.state, j.botID, j.id)
  const validDispatch = j => {
    const actor = readActor(j.dispatchedBy)
    return allowed(actor, j.botID, 'dispatch') && fingerprint(actor) === j.grant
  }
  const validWorker = j => {
    if (!j.remote) return true
    const worker = readActor(j.workerID)
    return worker?.scope === 'worker' && permitsBot(worker,j.botID) && fingerprint(worker) === j.workerGrant
  }

  function project(result, actor) {
    const mail = account()
    const available = hosts().filter(h => allowedHost(actor,h) && (!h.remote ||
      result.bots.some(b => permitsBot(h, b.id))))
    result.execution = {
      device: actor.label, scoped: !!actor.bots, permissions: actor.permissions,
      hosts: available.map(({id,label,online,remote,bots}) => ({id,label,online,remote,
        ...(bots && {botIDs:result.bots.map(b => b.id).filter(id => bots.includes(id))})})),
      ...(actor.permissions.includes('send') && mail && {mailFrom:mail.from})
    }
    for (const dest of result.bots) {
      const bot = byID(store.state.bots, dest.id)
      for (const j of bot.tasks ?? []) {
        const host = available.find(h => j.hostID === h.id && permitsBot(h, bot.id))
        dest.controls.push(taskControl(j, actor, host, mail, clock()))
      }
    }
  }

  function apply(state, cmd, actor, at) {
    const available = hosts().filter(h => permitsBot(h, cmd.botID))
    return taskCommand(state, cmd, actor, available, account(), at)
  }

  function finish(state, job, text, at) {
    if (job.phase === 'stopping') return move(job, 'stopped', stopped, at)
    if (!validDispatch(job) || !validText(text, 4000) ||
        (job.kind === 'email' && !validMailText(job.subject,text))) {
      move(job, 'failed', 'Unable to verify this result or its permission. Nothing was sent.', at)
      return
    }
    job.body = text
    job.revision = 1
    move(job, 'draft', 'Prepared on ' + job.host + '. Nothing was sent.', at)
    job.resultMessageID = post(state, byID(state.bots, job.botID),
      job.kind === 'email' ? 'Your email draft is ready for review.' : 'Your project brief is ready for review.', at)
  }

  // The Router commits the immutable Graph ID before the irreversible request.
  // A restart in any ambiguous state permits a read only; it never resubmits.
  async function mailEffect(j, signal) {
    const checking = j.phase === 'checking'
    if (!checking) {
      if (submitted.has(j.id) || j.mailID) throw new Error('A send may already have been submitted.')
      submitted.add(j.id)
    }
    const action = mailAction(j)
    if (checking) action.epoch = account()?.epoch
    function valid() {
      const job = get(j)
      if (signal.aborted || !job || job.version !== j.version || job.phase !== j.phase) return false
      if (!checking) return currentDecision(job, readActor(job.decision.actor), account(), clock())
      const actor = readActor(job.checkedBy)
      return allowed(actor,job.botID,'send') && fingerprint(actor) === job.checkGrant &&
        account()?.from === action.from && account()?.epoch === action.epoch
    }
    const options = { ...mailOptions, signal, valid }
    const result = checking ? await checkMail(directory,action,options) :
      await sendMail(directory,action,options, id => {
        if (!valid() || get(j).mailID) return false
        store.change(state => { jobIn(state,j.botID,j.id).mailID = id })
        return true
      })
    if (get(j)?.version !== j.version) return
    store.change(state => {
      const job = jobIn(state,j.botID,j.id)
      const at = clock()
      switch (result.status) {
        case 'sent': move(job,'sent','A matching copy is in Sent Items. Recipient delivery is not verified.',at); break
        case 'accepted': move(job,'accepted','Outlook accepted the request. Check Sent Items to confirm.',at); break
        case 'blocked': move(job,'blocked','No send was attempted. A draft may remain in Outlook. Check account access on the Router host.',at); break
        default: move(job,'unknown',uncertain,at)
      }
      // A receipt check can be repeated while Outlook publishes its copy.
      // Keep inconclusive checks on the card without flooding the chat.
      if (!checking || result.status === 'sent') post(state, byID(state.bots,j.botID), job.detail, at)
    })
  }

  async function execute(task, controller) {
    const {signal} = controller
    try {
      if (task.phase !== 'running') {
        await mailEffect(task, signal)
        return
      }
      const text = await taskWorker({kind:task.kind, instruction:task.instruction}, {signal})
      if (get(task)?.phase !== 'running' || get(task)?.version !== task.version || signal.aborted) return
      store.change(state => finish(state, jobIn(state,task.botID,task.id), text, clock()))
    } finally {
      const current = get(task)
      if (current?.phase === 'stopping' || current?.version === task.version) {
        store.change(state => {
          const j = jobIn(state,task.botID,task.id)
          if (j.phase === 'stopping') move(j,'stopped',stopped,clock())
          else if (j.phase === 'running') move(j,'failed',interrupted,clock())
          else move(j,'unknown',uncertain,clock())
        })
      }
    }
  }

  function dispatch() {
    if (closed) return
    sync()
    for (const j of jobs(store.state)) {
      if (live.size >= 2) break
      if (live.has(j.id) || !((j.phase === 'queued' && !j.remote) || ['sending','checking'].includes(j.phase))) continue
      if (j.phase === 'queued') store.change(state => {
        const job = jobIn(state,j.botID,j.id)
        move(job,'running','The local specialist accepted your task.',clock())
        job.deadline = clock() + 30
      })
      const controller = new AbortController()
      const handle = {controller}
      live.set(j.id,handle)
      handle.promise = execute(get(j),controller).catch(() => onError('Task execution interrupted. Check the latest card.'))
        .finally(() => { live.delete(j.id); wake() })
    }
  }
  function wake() {
    if (manual || closed || pump || live.size >= 2) return
    if (!Array.from(jobs(store.state)).some(j => !live.has(j.id) &&
        (j.phase === 'queued' && !j.remote || ['sending','checking'].includes(j.phase)))) return
    pump = setImmediate(() => {
      pump = undefined
      try { dispatch() } catch { onError('Task pickup failed.') }
    })
  }

  function sync(boot = false) {
    if (closed) return
    const at = clock()
    const mail = account()
    let dirty = lastEpoch !== mail?.epoch
    for (const peer of peers.values()) {
      const grant = readActor(peer.actorID)
      if (!grant || grant.scope !== 'worker' || fingerprint(grant) !== peer.grant) {
        peers.delete(peer.id)
        dirty = true
      } else if (peer.online && peer.last + 15 <= at) {
        peer.online = false
        dirty = true
      }
    }
    const updates = []
    for (const j of jobs(store.state)) {
      const mark = (phase,detail) => updates.push({ j,phase,detail })
      if (j.phase === 'handoff') {
        const actor = readActor(j.handoffBy)
        if (at >= j.updatedAt + 300 || (boot && j.copyID) || j.host !== local.label ||
            !j.copyID && (!allowed(actor,j.botID,'dispatch') || fingerprint(actor) !== j.handoffGrant)) {
          mark('draft',j.copyID ? 'No confirmation from TextEdit. Check your Mac before requesting another copy.' :
            'The handoff expired or access ended. No copy was requested.')
        }
      } else if (j.phase === 'review' && !currentDecision(j, readActor(j.decision.actor), mail, at)) {
        mark('draft','Review expired or permissions changed. Review again before sending.')
      } else if (['sending','checking'].includes(j.phase)) {
        if (boot || (!live.has(j.id) && (j.phase === 'sending' && (j.mailID || submitted.has(j.id))))) {
          mark('unknown',j.mailID ? uncertain : 'Submission was interrupted. Check Outlook manually. No retry was made.')
        }
      } else if (['queued','running','stopping'].includes(j.phase)) {
        const revoked = !validDispatch(j) || (!j.remote && j.host !== local.label)
        if (!validWorker(j)) {
          if (j.phase === 'queued') mark('stopped','Worker access ended before pickup.')
          else mark('failed','Worker access ended. Completion could not be confirmed.')
        } else if (boot && j.phase !== 'queued' || j.deadline <= at) {
          mark('failed',interrupted)
        } else if (revoked && j.phase === 'queued') mark('stopped','Access ended before pickup.')
        else if (revoked && j.phase === 'running') mark('stopping','Permission ended. Waiting for the host to stop.')
        if (j.phase === 'stopping' || revoked || j.deadline <= at) live.get(j.id)?.controller.abort()
      }
    }
    if (dirty || updates.length) {
      store.change(state => {
        for (const {j,phase,detail} of updates) {
          const job = jobIn(state,j.botID,j.id)
          if (j.phase === 'review') delete job.decision
          if (j.phase === 'handoff') delete job.copyID
          move(job,phase,detail,at)
        }
      })
      lastEpoch = mail?.epoch
    }
  }

  // Workers can only poll for a task explicitly assigned to their own grant.
  // They cannot read the workspace, choose the bot or submit control actions.
  function workerRequest(actor, cmd) {
    if (actor.scope !== 'worker') forbidden()
    if (!cmd || !['poll','beat','finish'].includes(cmd.type)) throw new Reject(400,'Unknown worker operation.')
    sync()
    const at = clock()
    const id = 'cloud-' + actor.id.slice(0,16)
    const peer = peers.get(id)
    if (peer && peer.actorID !== actor.id || !peer && peers.size >= 32) forbidden()
    peers.set(id, { id, actorID:actor.id, grant:fingerprint(actor), label:actor.label, bots:actor.bots,
      online:true, remote:true, last:at })
    if (!peer?.online) store.change(() => {})
    const owned = Array.from(jobs(store.state)).filter(j => j.hostID === id && j.workerID === actor.id &&
      permitsBot(actor,j.botID) && j.workerGrant === fingerprint(actor))
    const task = owned.find(j => j.phase === 'running' || j.phase === 'stopping')
    if (cmd.type === 'poll') {
      const next = owned.find(j => j.phase === 'queued' && validDispatch(j))
      if (task || !next) return {hostID:id}
      const leaseID = randomUUID()
      store.change(state => {
        const j = jobIn(state,next.botID,next.id)
        move(j,'running',j.host + ' accepted this task.',at)
        Object.assign(j, {leaseID,deadline:at + 45})
      })
      return {hostID:id, work:{leaseID,kind:next.kind,instruction:next.instruction}}
    }
    if (!task || !task.leaseID || cmd.leaseID !== task.leaseID || task.deadline <= at) invalidLease()
    const stop = task.phase === 'stopping' || !validDispatch(task)
    if (cmd.type === 'beat') return {stop}
    store.change(state => finish(state,jobIn(state,task.botID,task.id),stop ? null : cmd.body,at))
    return {done:true}
  }

  return {
    apply, project, sync, wake, workerRequest, dispatch,
    start() {
      sync(true)
      if (!manual) interval = setInterval(() => {
        try { sync(); wake() } catch { onError('Could not refresh task permissions.') }
      }, 1000)
      wake()
    },
    close() {
      closed = true
      clearInterval(interval)
      clearImmediate(pump)
      for (const item of live.values()) item.controller.abort()
      return Promise.all([...live.values()].map(item => item.promise))
    }
  }
}
