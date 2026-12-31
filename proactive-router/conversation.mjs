import { randomUUID } from 'node:crypto'
import { createRequire } from 'node:module'
import { digest } from './store.mjs'
import { routineTurn, routineControls, routineAction, routineDeadline, deliverRoutines } from './routines.mjs'
import { memoryTurn, memoryControls, memoryAction, memoryChanged, memoryDeadline } from './memory.mjs'
import { thresholdTurn, thresholdControls, thresholdAction, stopThresholds } from './threshold.mjs'
import { intent } from './intelligence.mjs'

// The offline client's pure turn and memory rules have no storage or timer
// side effects. Only this process executes them for a connected workspace.
const chat = createRequire(import.meta.url)('../docs/proactive/phone.js')
export const now = () => Date.now() / 1000
const timeZone = Intl.DateTimeFormat().resolvedOptions().timeZone
const format = new Intl.DateTimeFormat('en-US', { dateStyle: 'medium', timeStyle: 'medium' })
export const timeOf = at => format.format(at * 1000) + ' (' + timeZone + ')'
export const byID = (items, id) => items.find(item => item.id === id)
export const active = job => job.state === 'queued' || job.state === 'running'

export class Reject extends Error {
  constructor(status, message) {
    super(message)
    this.status = status
  }
}
const invalid = () => { throw new Reject(400, 'Check the command and try again.') }
const stale = () => { throw new Reject(409, 'This has changed. Review the latest message and try again.') }

function initialize(bot) {
  bot.followUps = []
  bot.watches = []
  bot.jobs = []
  bot.offers = []
}

export function initial() {
  const state = chat.load()
  const bot = state.bots[0]
  initialize(bot)
  bot.messages[0].text = 'Hi, I’m Proactive. What are we working on? Ask “What can you do?” to get started.'
  return { ...state, format: 1, workspaceID: randomUUID(), revision: 1, sources: [] }
}

export function bringForward(state, bot) {
  state.bots.splice(state.bots.indexOf(bot), 1)
  state.bots.unshift(bot)
}

export function post(state, bot, text, at, extra = {}) {
  bringForward(state, bot)
  return bot.messages.push({ role: 'bot', text, at, ...extra }) - 1
}

const buttons = {
  stop: 'Stop watching', retry: 'Try again', prepare: 'Prepare brief',
  dismiss: 'Dismiss', cancel: 'Cancel work', resume: 'Use latest notes'
}

function control(row, label, ...keys) {
  return { id: row.id, version: row.version, messageID: row.messageID, label,
    actions: keys.map(key => ({ key, label: buttons[key] })) }
}

function controls(bot) {
  const rows = [...routineControls(bot), ...memoryControls(bot), ...thresholdControls(bot)]
  for (const watch of bot.watches) {
    if (watch.state === 'watching') {
      rows.push(control(watch, 'Watching ' + watch.sourceID + ' · Read only', 'stop'))
    } else if (watch.state === 'connecting') rows.push(control(watch, 'Checking access…', 'stop'))
    else if (watch.state === 'failed') rows.push(control(watch, 'Can’t read ' + watch.sourceID, 'retry', 'stop'))
    else rows.push(control(watch, 'Stopped'))
  }
  for (const offer of bot.offers) {
    if (offer.state === 'open') rows.push(control(offer, 'Read-only brief', 'prepare', 'dismiss'))
    else rows.push(control(offer, offer.state === 'started' ? 'Brief requested' :
      offer.state === 'dismissed' ? 'Dismissed' : 'No longer current'))
  }
  for (const job of bot.jobs) {
    if (active(job)) rows.push(control(job, job.state === 'queued' ? 'Queued' : 'Preparing brief…', 'cancel'))
    else if (job.state === 'blocked') rows.push(control(job, 'Needs input', 'resume', 'cancel'))
    else if (job.state === 'failed') rows.push(control(job, 'Couldn’t finish', 'retry', 'cancel'))
    else rows.push(control(job, job.state === 'completed' ? 'Completed · ' + job.id.slice(0, 8) : 'Canceled'))
  }
  return rows
}

function messageView(message, index, messages) {
  // The transcript is append-only. Forgetting a fact changes the private
  // retrieval index, never the text or citations in earlier answers.
  if ('memoryForgotten' in message || 'memoryDetail' in message) {
    const { memoryForgotten, memoryDetail, ...visible } = message
    message = visible
  }
  const target = message.inReplyTo
  if (!Number.isInteger(target) || target < 0 || target >= index - 1 || messages[target]?.role !== 'user') return message
  const chars = Array.from(messages[target].text.trim().replace(/\s+/gu, ' '))
  const quote = chars.length > 96 ? chars.slice(0, 95).join('') + '…' : chars.join('')
  return { ...message, inReplyToText: quote }
}

function projection(messages, start = 0) {
  if (!start) return messages.map(messageView)
  return messages.slice(start).map((m, offset) => messageView(m, start + offset, messages))
}

export function snapshot(state, base) {
  return {
    workspaceID: state.workspaceID, revision: state.revision, timeZone,
    capabilities: ['routines', 'memory', 'delta', 'thresholds', 'projects'],
    ...(base && { baseRevision: base.revision }),
    sources: state.sources.map(source => source.id),
    bots: state.bots.map(bot => ({
      id: bot.id, name: bot.name, messages: projection(bot.messages, base?.counts.get(bot.id)),
      ...(base && { messageStart: base.counts.get(bot.id) ?? 0, messageCount: bot.messages.length }),
      followUps: bot.followUps.map(({ baseline, ...item }) => ({ ...item, onlyIfChanged: baseline != null })),
      projects: chat.projectsFor(bot), controls: controls(bot)
    }))
  }
}

export function nextDeadline(state) {
  let due = Math.min(memoryDeadline(state), routineDeadline(state))
  for (const bot of state.bots) for (const row of bot.followUps) {
    if (row.state === 'scheduled') due = Math.min(due, row.due)
  }
  return due
}

export function deliver(state, at, verified) {
  for (const bot of state.bots) memoryChanged(bot, at)
  deliverRoutines(state, at, verified)
  for (const bot of [...state.bots].reverse()) {
    const pending = chat.scheduledFollowUps(bot, at)
    if (!pending.length) continue
    if (chat.deliverFollowUps(bot, at)) bringForward(state, bot)
    const ids = new Set(pending.map(row => row.id))
    for (const row of bot.followUps) if (ids.has(row.id)) {
      row.version++
      row.checkedAt = at
      // The receipt belongs to one occurrence of one plan, never to a device.
      if (row.state === 'delivered') bot.messages[row.messageID].schedule = {
        botID: bot.id, originalMessageID: row.id - 1, id: row.id, version: row.version - 1, due: row.due
      }
    }
  }
}

function record(messageID) {
  return { id: randomUUID(), version: 1, messageID }
}

export function expireOffers(bot, watch) {
  for (const offer of bot.offers) if (offer.watchID === watch.id && offer.state === 'open') {
    offer.state = 'expired'
    offer.version++
  }
}

export function stopWatch(bot, watch) {
  watch.state = 'stopped'
  watch.version++
  delete watch.cursor
  delete watch.deferred
  stopThresholds(bot, watch)
  expireOffers(bot, watch)
  for (const job of bot.jobs) if (job.watchID === watch.id && !['completed', 'canceled'].includes(job.state)) {
    job.state = 'canceled'
    job.version++
  }
}

export function sourceFailure(state, bot, watch, at) {
  watch.state = 'failed'
  watch.version++
  expireOffers(bot, watch)
  watch.messageID = post(state, bot, 'I couldn’t read ' + watch.sourceID +
    '. I’ve paused checks. Restore access and try again, or stop watching.', at)
  for (const job of bot.jobs) if (job.watchID === watch.id && active(job)) {
    job.state = 'failed'
    job.version++
  }
}

export function jobInputs(bot, job) {
  const watch = job.watchID ? byID(bot.watches, job.watchID) : null
  const source = watch?.state === 'watching' ? { id: watch.sourceID, ...watch.cursor } : null
  const notes = chat.currentNotes(bot, job.topic).slice(0, 50)
  return { notes, source }
}

function enqueue(state, bot, job, at) {
  const { source, notes } = jobInputs(bot, job)
  job.version++
  if ((!source && job.watchID) || (!source?.text.trim() && !notes.length)) {
    job.state = 'blocked'
    job.messageID = post(state, bot, job.watchID && !source
      ? 'I need access to ' + job.topic + ' first. Check the watch in this chat, then try again.'
      : 'What should I include? Save a note like “Remember that ' + job.topic +
        ' is due Friday.” Then choose Use latest notes.', at)
    return
  }
  job.state = 'queued'
  job.messageID = post(state, bot, 'I’ll prepare a brief on ' + job.topic +
    ' and bring it back here. You can keep chatting.', at)
}

export function requestBrief(state, bot, topic, at, requestedWatch) {
  const existing = bot.jobs.find(job => job.topic.toLowerCase() === topic.toLowerCase() &&
    !['completed', 'canceled'].includes(job.state))
  if (existing && active(existing)) {
    post(state, bot, 'I’m already working on the ' + topic + ' brief.', at)
    return
  }
  const watch = requestedWatch ?? bot.watches.find(w => w.state !== 'stopped' &&
    w.sourceID.toLowerCase() === topic.toLowerCase())
  const job = existing ?? { ...record(0), topic, attempt: 0 }
  if (!existing) bot.jobs.push(job)
  job.watchID = watch?.id ?? null
  enqueue(state, bot, job, at)
}

function act(state, bot, cmd, at) {
  const row = byID(bot.followUps, cmd.id)
  if (!row || row.version !== cmd.version || row.messageID !== cmd.messageID ||
      !chat.changeFollowUp(bot, row, cmd.action, at)) stale()
  const updated = byID(bot.followUps, cmd.id)
  updated.version++
  if (cmd.action === 'snooze') updated.condition = 'due'
}

function controlAction(state, bot, cmd, at) {
  const item = byID(controls(bot), cmd.id)
  if (!item || item.version !== cmd.version || !item.actions.some(action => action.key === cmd.action)) stale()
  const watch = byID(bot.watches, cmd.id)
  if (watch) {
    if (cmd.action === 'stop') stopWatch(bot, watch)
    else { watch.state = 'connecting'; watch.version++ }
    return
  }
  const offer = byID(bot.offers, cmd.id)
  if (offer) {
    const granted = byID(bot.watches, offer.watchID)
    if (granted?.state !== 'watching' || offer.sourceVersion !== granted.cursor.version) stale()
    offer.version++
    offer.state = cmd.action === 'prepare' ? 'started' : 'dismissed'
    if (cmd.action === 'prepare') requestBrief(state, bot, granted.sourceID, at, granted)
    return
  }
  const job = byID(bot.jobs, cmd.id)
  if (cmd.action === 'cancel') {
    job.state = 'canceled'
    job.version++
  } else enqueue(state, bot, job, at)
}

function watchCommand(state, bot, sourceID, stop, at) {
  const source = state.sources.find(s => s.id.toLowerCase() === sourceID.toLowerCase())
  const watch = bot.watches.find(w => w.state !== 'stopped' && w.sourceID.toLowerCase() === sourceID.toLowerCase())
  if (stop) {
    if (watch) stopWatch(bot, watch)
    post(state, bot, watch ? 'I’ve stopped watching ' + watch.sourceID + ' and canceled its open work.'
      : 'I’m not watching that source in this chat.', at)
  } else if (!source) {
    post(state, bot, 'That source isn’t available. Ask “What are you watching?” for the configured sources.', at)
  } else if (watch) {
    post(state, bot, watch.state === 'failed' ? 'Access is paused. Choose Try again under the read error.'
      : 'That source is already connected to this chat.', at)
  } else {
    const index = post(state, bot, 'I’ll check ' + source.id +
      ' read-only and flag risks, deadlines and action items here. I won’t change the source.', at)
    bot.watches.push({ ...record(index), state: 'connecting', sourceID: source.id, binding: source.binding })
  }
}

function turn(state, bot, cmd, at, models) {
  if (typeof cmd.text !== 'string' || cmd.text.length > 4000 || !cmd.text.trim()) invalid()
  const text = cmd.text.trim()
  const route = intent(text)
  const watch = text.match(/^(watch|stop watching) ([a-z0-9][a-z0-9_-]{0,63})[.]?$/i)
  const brief = text.match(/^prepare (?:a )?brief on ([\p{L}\p{N}][\p{L}\p{N} &’'_-]{0,127})[.]?$/iu)
  const question = text.toLowerCase().replace(/[?.]$/, '')
  const user = { role: 'user', text, at, requestID: cmd.requestID }
  bot.messages.push(user)
  if (thresholdTurn(state, bot, text, at) || routineTurn(state, bot, text, at) ||
      memoryTurn(state, bot, text, at, models, cmd)) return
  if (watch || brief || route.brief || ['what are you watching', 'what are you working on', 'what can you do'].includes(question)) {
    if (watch) return watchCommand(state, bot, watch[2], watch[1].toLowerCase() !== 'watch', at)
    if (brief || route.brief) return requestBrief(state, bot, brief ? brief[1].trim() : route.brief, at)
    if (question === 'what are you watching') {
      const list = bot.watches.filter(w => w.state !== 'stopped').map(w =>
        '• ' + w.sourceID + ' · ' + w.state + (w.cursor ? ' · last read version from ' + timeOf(w.cursor.updatedAt) : ''))
      const config = state.sources.length ? 'Available read-only sources: ' + state.sources.map(s => s.id).join(', ') +
        '. Send “Watch ' + state.sources[0].id + '” to start.' : 'No sources configured on the Router.'
      post(state, bot, [...list, config].join('\n'), at)
    } else if (question === 'what are you working on') {
      const briefs = bot.jobs.slice(-10).reverse().map(j => '• ' + j.topic + ' · ' + j.state)
      const projects = chat.projectsFor(bot)
      if (projects.length || !briefs.length) briefs.unshift(chat.projectSummary(bot, projects, false))
      post(state, bot, briefs.join('\n'), at)
    } else {
      post(state, bot, 'I can follow a project, prepare a brief, watch a source or remind you later. ' +
        'Try “Check in with Maya about Atlas.” I’ll draft a message here. Open Projects to log a reply or finish. Nothing goes to Maya. ' +
        'Try “What do you remember?” or “Send me a morning brief every weekday at 8 AM.” ' +
        'Ask “What are you watching?” to see available sources. I use ' + timeZone + ' for reminders.', at)
    }
    return
  }
  bot.messages.pop() // The shared offline rules append their own user message.
  const previous = bot.followUps.length
  bot.draft = text
  let fallback = false
  if (!chat.send(state, at, { followUpText: route.followUpText, onFallback: () => { fallback = true } })) invalid()
  const messages = bot.messages
  messages.at(-2).requestID = cmd.requestID
  const response = messages.at(-1)
  if (fallback && models?.queue(state, bot, cmd, at)) return
  if (/^(?:who are you|what['’]s your name|what is your name)[?.!]?$/i.test(text)) {
    response.text = 'I’m ' + bot.name + '. I can help with notes, reminders, and project briefs in this chat.'
  }
  if (bot.followUps.length !== previous) {
    const item = bot.followUps.at(-1)
    item.version = 1
    item.originalMessageID = item.id - 1
    item.createdAt = at
    item.source = item.isBrief ? 'botNotes' : 'chat'
    item.condition = item.baseline == null ? 'due' : 'summaryChanged'
    if (item.due != null) {
      response.text = (item.isBrief ? item.title + ' brief' : 'Reminder') + ' set for ' + timeOf(item.due) +
        '. I’ll post in this chat' + (item.baseline ? ' only if the summary changes.' : '.') +
        ' If the Router is offline, I’ll check on restart.'
    }
  }
  if (!response.briefSources) {
    const sources = chat.memorySources(messages, messages.length - 1).get(messages.length - 1)
    if (sources) response.briefSources = sources.map(m => messages.indexOf(m))
  }
}

export function applyCommand(state, cmd, at, models) {
  if (cmd.workspaceID !== state.workspaceID) stale()
  if (cmd.type === 'create') {
    if (typeof cmd.name !== 'string' || !chat.createBot(state, cmd.name)) {
      throw new Reject(400, 'Choose a unique bot name up to 48 characters.')
    }
    initialize(state.bots[0])
    return state.selectedID
  }
  if (!chat.selectBot(state, cmd.botID)) throw new Reject(404, 'This bot is no longer available.')
  const bot = chat.selected(state)
  switch (cmd.type) {
    case 'rename':
      if (cmd.previousName !== bot.name) stale()
      if (typeof cmd.name !== 'string' || !chat.renameBot(state, bot.id, cmd.name)) {
        throw new Reject(400, 'Choose a new, unique bot name up to 48 characters.')
      }
      break
    case 'send': turn(state, bot, cmd, at, models); break
    case 'model': models.select(state, bot, cmd, at); break
    case 'act': act(state, bot, cmd, at); break
    case 'control':
      if (!thresholdAction(state, bot, cmd, at) && !routineAction(state, bot, cmd, at) &&
          !memoryAction(state, bot, cmd, at, models) &&
          !models?.act(state, bot, cmd, at)) controlAction(state, bot, cmd, at)
      break
    default: invalid()
  }
  memoryChanged(bot, at)
  models?.recheckShares?.(state, bot, at)
}

export function inputsKey({ notes, source }) {
  return digest(JSON.stringify([notes, source?.version]))
}
