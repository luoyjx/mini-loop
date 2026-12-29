import { randomUUID } from 'node:crypto'
import { active, item, Rejection } from './commands.mjs'
import { runSpecialist } from './specialist-harness.mjs'

const specialists = {
  release: { agent: 'Release analyst', title: 'Launch brief' },
  renewals: { agent: 'Account analyst', title: 'Renewal brief' },
  meetings: { agent: 'Meeting researcher', title: 'Board meeting brief' },
  reviews: { agent: 'Review analyst', title: 'Review brief' }
}

const topics = new Map([
  ['launch', /\b(launch|friday|release|checkout|eng-482|priya|alex|qa|284)\b/i],
  ['renewal', /\b(acme|renewals?|pricing|monthly|terms)\b/i],
  ['sync', /\b(board|meeting|deck|slides?)\b/i],
  ['auth', /\b(sso|eng-473|279|security)\b/i]
])

const now = () => Math.floor(Date.now() / 1000)
const maxDelay = 365 * 86400
const reminder = /^(?:please )?remind me in (\d+) (seconds?|minutes?|hours?|days?) to (.+)$/is
const brief = /^(?:(?:can|could|would) you )?(?:please )?(?:prepare|draft|make|create|put together|write)\b.*\b(?:brief|report|analysis)\b/i

function seconds(quantity, units) {
  return Number(quantity) * { s: 1, m: 60, h: 3600, d: 86400 }[units[0].toLowerCase()]
}

// Keep live work visible even if older, completed records are evicted.
function reserve(list, liveStatus) {
  if (list.length < 24) return
  const index = list.findIndex(entry => entry.status !== liveStatus)
  if (index < 0) throw new Rejection(409, 'Cancel a pending item before adding another.')
  list.splice(index, 1)
}

function answer(thread, question) {
  if (/\b(why|reason|trigger)\b/i.test(question)) return thread.reason
  if (thread.id === 'sync' && /\b(when|time|starts?)\b/i.test(question)) {
    return thread.sources.find(row => row.connectorID === 'calendar')?.excerpt ?? thread.summary
  }
  const source = thread.sources.findLast(row =>
    [row.connectorID, ...row.title.toLowerCase().split(/\s+/).filter(word => word.length > 3)]
      .some(word => question.toLowerCase().includes(word)))
  if (source) return source.excerpt
  if (/\b(latest|changed|update|new)\b/i.test(question)) return thread.sources.at(-1)?.excerpt ?? thread.summary
  return thread.summary
}

// In-memory agent. All changes, including timer and worker callbacks, commit
// through the inbox queue. Neither a timer nor a worker occupies that queue.
export function createAssistant(state, serialize, run = runSpecialist) {
  const { messages, jobs, reminders } = state.assistant
  const running = new Map()
  let timer
  let closed = false

  function post(role, text, links = {}) {
    messages.push({ id: randomUUID(), role, text, at: now(), ...links })
    if (messages.length > 80) messages.splice(0, messages.length - 80)
  }

  function resolveOffers(threadID, decision) {
    for (const message of messages) {
      if (message.threadID === threadID && message.offer === 'pending') message.offer = decision
    }
  }

  function offer(thread, source) {
    // Only the reviewed fixture's explicit high-priority event may interrupt.
    // A routine check or arbitrary source text never triggers an action.
    if (!active(state, thread)) return
    resolveOffers(thread.id, 'dismissed')
    post('alert', source.excerpt + ' Want me to prepare an updated brief?', {
      id: 'offer-' + source.id, threadID: thread.id, offer: 'pending'
    })
  }

  function armReminder() {
    clearTimeout(timer)
    const pending = reminders.filter(entry => entry.status === 'scheduled')
    if (!pending.length || closed) return
    const next = Math.min(...pending.map(entry => entry.dueAt))
    // Recheck long waits in case the wall clock moves or the machine sleeps.
    const delay = Math.min(60_000, Math.max(0, next * 1000 - Date.now()))
    timer = setTimeout(() => serialize(() => {
      if (closed) return
      for (const entry of [...reminders].sort((a, b) => a.dueAt - b.dueAt)) {
        if (entry.status !== 'scheduled' || entry.dueAt > now()) continue
        entry.status = 'delivered'
        post('reminder', entry.text, { reminderID: entry.id })
        state.revision++
      }
      armReminder()
    }), delay)
    timer.unref?.()
  }

  function schedule({ id, dueAt, text }, prompt) {
    if (dueAt <= now() || dueAt > now() + maxDelay) {
      throw new Rejection(422, 'Choose a time within the next 365 days.')
    }
    text = text.trim()
    reserve(reminders, 'scheduled')
    reminders.push({ id, text, dueAt, status: 'scheduled' })
    post('user', prompt ?? text, { reminderID: id })
    post('router', 'I’ll remind you here.', { reminderID: id })
    armReminder()
  }

  function finish(job, result) {
    return serialize(() => {
      if (closed || job.status !== 'running') return
      running.delete(job.id)
      const links = { threadID: job.threadID, jobID: job.id }
      if (result) {
        job.status = 'completed'
        job.result = result
        post('result', result, links)
      } else {
        job.status = 'failed'
        post('router', job.agent + ' couldn’t finish the brief. You can try again.', links)
      }
      state.revision++
    })
  }

  function cancel(job) {
    if (job.status !== 'running') throw new Rejection(409, 'This job has already ended.')
    job.status = 'cancelled'
    running.get(job.id)?.abort()
    running.delete(job.id)
    post('router', 'I stopped the ' + job.title.toLowerCase() + '.', { threadID: job.threadID, jobID: job.id })
  }

  function reconcile() {
    for (const job of jobs) {
      if (job.status === 'running' && !active(state, item(state.threads, job.threadID))) cancel(job)
    }
    for (const thread of state.threads) {
      if (thread.status === 'done') resolveOffers(thread.id, 'dismissed')
    }
  }

  function delegate(thread, id, prompt) {
    const specialist = specialists[thread.workflowID]
    if (!active(state, thread) || !specialist || !thread.sources.length) {
      throw new Rejection(409, 'Resume the thread, workflow and connectors before requesting a brief.')
    }
    if (jobs.some(job => job.threadID === thread.id && job.status === 'running')) {
      throw new Rejection(409, 'A specialist is already preparing this brief.')
    }
    reserve(jobs, 'running')
    const job = { id, ...specialist, threadID: thread.id, status: 'running', startedAt: now() }
    jobs.push(job)
    const links = { threadID: thread.id, jobID: id }
    resolveOffers(thread.id, 'accepted')
    post('user', prompt ?? 'Prepare the ' + job.title.toLowerCase() + '.', links)
    post('router', 'I asked the ' + job.agent.toLowerCase() + ' to prepare it. I’ll bring the brief back here.', links)

    // Copy only the selected thread's evidence. No chat history, proposal,
    // destination, MCP handle or user-provided instruction goes to the worker.
    const sources = thread.sources.map(({ title, stamp, excerpt }) => ({ title, stamp, excerpt }))
    const request = { id, task: thread.workflowID, sources }
    const controller = new AbortController()
    running.set(id, controller)
    Promise.resolve().then(() => run(request, controller.signal))
      .then(result => finish(job, result), () => finish(job))
  }

  function dismiss(message, prompt) {
    message.offer = 'dismissed'
    const links = { threadID: message.threadID }
    if (prompt) post('user', prompt, links)
    post('router', 'I’ll leave this one with you.', links)
  }

  function chat({ id, text }) {
    const prompt = text.trim()
    const match = prompt.match(reminder)
    if (match) {
      const delay = seconds(match[1], match[2])
      if (delay > 0 && delay <= maxDelay) return schedule({ id, dueAt: now() + delay, text: match[3] }, prompt)
    }
    const respond = (reply, links) => {
      post('user', prompt)
      post('router', reply, links)
    }
    if (/\b(approve|post|send|publish|dispatch)\b/i.test(prompt)) {
      return respond('Open the draft to review its destination and approve it separately. Nothing was sent.')
    }
    if (/\bremind me\b/i.test(prompt)) {
      return respond('Try “Remind me in 10 minutes to check the launch.” You can also pick a time.')
    }
    if (/^(hi|hello|hey|thanks|thank you)[!. ]*$/i.test(prompt)) {
      return respond(/^th/i.test(prompt) ? 'Anytime.' : 'Hi! I can check on the launch, Acme’s renewal or the board meeting.')
    }
    if (/\b(watching|monitoring)\b/i.test(prompt)) {
      const names = state.workflows.filter(flow =>
        state.threads.some(row => row.workflowID === flow.id && active(state, row))).map(flow => flow.name)
      return respond(names.length ? 'Active workflows include ' + names.join(', ') + '.' : 'No active workflows.')
    }
    if (/\b(jobs?|working on|running|in progress|brief status)\b/i.test(prompt)) {
      const pending = jobs.filter(job => job.status === 'running')
      return respond(pending.length ? pending.map(job => job.title + ' is in progress.').join(' ') : 'No briefs are in progress.')
    }
    // A bare yes/no applies only to an immediately preceding offer of a brief.
    // Never search earlier messages, drafts or other threads for a decision.
    const last = messages.at(-1)
    const pending = last?.role === 'alert' && last.offer === 'pending'
    const short = prompt.toLowerCase().replace(/[.,!?]+$/, '').trim().replace(/\s*,\s*/, ' ')
    if (pending && ['no', 'no thanks', 'not now'].includes(short)) return dismiss(last, prompt)
    const accept = pending && ['yes', 'yes please', 'sure', 'go ahead'].includes(short)
    const wantsBrief = accept || brief.test(prompt)
    const topic = [...topics].find(([, pattern]) => pattern.test(prompt))?.[0]
    const context = messages.findLast(message => message.threadID)?.threadID
    const thread = state.threads.find(row => row.id === (accept ? last.threadID : topic ?? context))
    if (/\b(attention|urgent|priorit(?:y|ies)|focus)\b/i.test(prompt)) {
      const first = state.threads.find(row => active(state, row) && row.status === 'review')
      return first ? respond(first.summary, { threadID: first.id }) : respond('No active drafts need your review.')
    }
    if (thread && (topic || wantsBrief || /\b(why|what changed|latest|update|that|it|this)\b/i.test(prompt))) {
      if (!active(state, thread)) return respond('That thread is closed or paused. Check its workflow and connectors.')
      if (wantsBrief) {
        if (jobs.some(job => job.threadID === thread.id && job.status === 'running')) {
          return respond('That brief is already in progress.', { threadID: thread.id })
        }
        return delegate(thread, id, prompt)
      }
      return respond(answer(thread, prompt), { threadID: thread.id })
    }
    respond('I can check the launch, Acme renewal, board meeting or SSO review. Ask for a brief or set a reminder anytime.')
  }

  function handle(command) {
    const { kind, targetID, id } = command
    switch (kind) {
      case 'chat': return chat(command)
      case 'schedule': return schedule(command)
      case 'delegate': return delegate(item(state.threads, targetID), id)
      case 'cancelJob': return cancel(item(jobs, targetID))
      case 'cancelReminder': {
        const entry = item(reminders, targetID)
        if (entry.status !== 'scheduled') throw new Rejection(409, 'This reminder has already ended.')
        entry.status = 'cancelled'
        post('router', 'I cancelled that reminder.', { reminderID: entry.id })
        return armReminder()
      }
      case 'acceptHelp':
      case 'dismissHelp': {
        const message = item(messages, targetID)
        if (message.offer !== 'pending') throw new Rejection(409, 'This offer is no longer open.')
        if (kind === 'acceptHelp') return delegate(item(state.threads, message.threadID), id)
        return dismiss(message)
      }
      default: return false
    }
  }

  function close() {
    closed = true
    clearTimeout(timer)
    for (const controller of running.values()) controller.abort()
    running.clear()
  }
  return { handle, offer, reconcile, close }
}
