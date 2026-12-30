import { randomUUID } from 'node:crypto'
import { createRequire } from 'node:module'
import { post, Reject } from './conversation.mjs'
import { digest } from './store.mjs'
import { evidenceLines, excerpt } from './brief-worker.mjs'
import {
  calendarDay, displayMinute, displayTime, meetingStart, nextOccurrence, quietUntil, weekdays, zoneID
} from './routine-time.mjs'

export { quietUntil }
const { currentNotes } = createRequire(import.meta.url)('../docs/proactive/phone.js')
const open = row => row.state === 'active' || row.state === 'paused'
const rows = bot => bot.routines ?? []
const dateHint = 'Choose one future meeting time within a year. Use a time that occurs exactly once on that date.'
const scheduleHint = 'Try “Remind me every weekday at 9 AM ET to review the pipeline” or ' +
  '“Brief me on Atlas every Monday at 8 AM.” You can also use 24-hour time or a zone like America/Chicago.'

function clock(value, fallback) {
  const match = value.match(/^(?:(0?[1-9]|1[012])(?::([0-5]\d))? ?(am|pm)|([01]?\d|2[0-3]):([0-5]\d))(?: ([A-Za-z][A-Za-z0-9_+/-]*))?$/i)
  if (!match) return null
  const zone = match[6] ? zoneID(match[6]) : fallback ?? zoneID()
  const hour = match[3] ? Number(match[1]) % 12 + (/pm/i.test(match[3]) ? 12 : 0) : Number(match[4])
  return zone && { minute: hour * 60 + Number(match[2] ?? match[5] ?? 0), zone }
}

function repeatDay(value) {
  return ['day', 'weekday', ...weekdays].find(day => day.toLowerCase() === value.toLowerCase())
}

function describe(row) {
  if (row.kind === 'meeting') return row.title + ' meeting · ' + displayTime(row.meeting, row.zone)
  const name = row.kind === 'reminder' ? row.title : row.title ? row.title + ' brief' : 'Morning brief'
  return name + ' · every ' + row.repeat + ' at ' + displayMinute(row.minute) + ' (' + row.zone + ')' +
    (row.changedOnly ? ' · only if the summary changes' : '')
}

function status(row) {
  if (row.state !== 'active') return row.state[0].toUpperCase() + row.state.slice(1)
  const next = displayTime(row.deferred ?? row.due, row.zone)
  if (row.deferred) return row.reason + ' until ' + next
  return (row.reason ? row.reason + ' · ' : '') + (row.kind === 'meeting' ? 'Prep ' : 'Next ') + next
}

function actions(row) {
  if (!open(row)) return []
  return [row.state === 'paused'
    ? { key: 'routineResume', label: 'Resume' }
    : { key: 'routinePause', label: 'Pause' },
  { key: 'routineCancel', label: 'Cancel' }]
}

export function routineControls(bot) {
  return rows(bot).map(row => ({
    id: row.id, version: row.version, messageID: row.messageID,
    label: 'Routine ' + row.number + ' · ' + status(row), actions: actions(row)
  }))
}

function resetDelay(row) {
  delete row.deferred
  delete row.reason
}

function change(row, action, at) {
  if (action === 'routineCancel') row.state = 'canceled'
  else if (row.meeting && row.meeting <= at) row.state = 'expired'
  else if (action === 'routinePause') row.state = 'paused'
  else {
    row.state = 'active'
    row.due = row.meeting ? Math.max(at, row.meeting - 3600) : nextOccurrence(row, at)
  }
  resetDelay(row)
  row.version++
}

export function routineAction(state, bot, cmd, at) {
  const row = rows(bot).find(r => r.id === cmd.id)
  if (!row) return false
  if (row.version !== cmd.version || (cmd.messageID != null && row.messageID !== cmd.messageID) ||
      !actions(row).some(a => a.key === cmd.action)) {
    throw new Reject(409, 'This routine has changed. Ask “What are my routines?” to review it.')
  }
  change(row, cmd.action, at)
  return true
}

function quietSummary(bot) {
  const quiet = bot.quietHours
  return quiet
    ? 'Quiet hours for routines and project updates run from ' + displayMinute(quiet.start) +
      ' to ' + displayMinute(quiet.end) + ' (' + quiet.zone + '). One-time reminders keep their scheduled times.'
    : 'Quiet hours are off in this chat.'
}

function setQuiet(bot, setting) {
  if (setting) bot.quietHours = setting
  else delete bot.quietHours
  for (const row of rows(bot)) {
    if (row.deferred) {
      resetDelay(row)
      row.version++
    }
  }
  return quietSummary(bot)
}

function duplicate(bot, plan, skip) {
  return rows(bot).find(row => row !== skip && open(row) && row.kind === plan.kind &&
    row.title.toLowerCase() === plan.title.toLowerCase() && row.repeat === plan.repeat &&
    row.minute === plan.minute && row.zone === plan.zone && row.meeting === plan.meeting)
}

function manage(bot, number, verb, target, at) {
  const row = rows(bot).find(r => r.number === Number(number))
  if (!row || !open(row)) return 'No open routine with that number. Ask “What are my routines?”'
  if (target) {
    const [, date, time] = target.match(/^(?:(today|tomorrow|\d{4}-\d\d-\d\d) at )?(.+)$/i)
    const slot = clock(time, row.zone)
    if (!slot || (date && !row.meeting)) return 'Time unchanged. Try “Move routine ' + row.number + ' to 10 AM.”'
    if (row.meeting) {
      slot.meeting = meetingStart(date?.toLowerCase(), slot.minute, slot.zone, at, row.meeting)
      if (!slot.meeting) return 'Time unchanged. ' + dateHint
    }
    if (duplicate(bot, { ...row, ...slot }, row)) return 'Time unchanged. Another routine already covers that slot.'
    Object.assign(row, slot)
    row.due = row.meeting ? Math.max(at, row.meeting - 3600) : nextOccurrence(row, at)
    resetDelay(row)
    row.version++
  } else {
    const key = 'routine' + verb[0].toUpperCase() + verb.slice(1).toLowerCase()
    if (actions(row).some(a => a.key === key)) change(row, key, at)
  }
  return 'Routine ' + row.number + ' · ' + describe(row) + '\n' + status(row)
}

// Parse one explicit instruction. Do not accept forwarded notes, a quotation
// or a conditional start as authority to create recurring work.
function parsePlan(text, at) {
  const meeting = text.match(/^(?:prepare|prep)(?: me)? for (?:the |my )?(.+?) meeting (today|tomorrow|\d{4}-\d\d-\d\d) at (.+)$/i)
  if (meeting) {
    const slot = clock(meeting[3])
    if (slot) slot.meeting = meetingStart(meeting[2].toLowerCase(), slot.minute, slot.zone, at)
    return slot?.meeting
      ? { kind: 'meeting', title: meeting[1].trim(), ...slot, due: Math.max(at, slot.meeting - 3600) }
      : { error: dateHint }
  }
  let kind, title, repeat, time
  const changedOnly = / (?:only )?if (?:anything changes|changed)$/i.test(text)
  const body = text.replace(/ (?:only )?if (?:anything changes|changed)$/i, '')
  const reminder = body.match(/^remind me every (\w+) at (.+?) to (.+)$/i) ??
    body.match(/^every (\w+) at (.+?),? remind me to (.+)$/i)
  const after = body.match(/^remind me to (.+) every (\w+) at (.+)$/i)
  const project = body.match(/^(?:brief me on|send me a brief on) (.+?) every (\w+) at (.+)$/i)
  const morning = body.match(/^(?:send me (?:a |my )?)?morning brief(?:ing)?(?: every (\w+))? at (.+)$/i)
  const daily = body.match(/^(?:send me (?:a |my )?)?daily brief(?:ing)?(?: on (.+?))? at (.+)$/i)
  if (reminder || after) {
    if (changedOnly) return { error: scheduleHint }
    kind = 'reminder'
    if (reminder) [, repeat, time, title] = reminder
    else [, title, repeat, time] = after
  } else if (project || morning || daily) {
    kind = 'brief'
    title = project?.[1] ?? daily?.[1] ?? ''
    repeat = project?.[2] ?? morning?.[1] ?? 'day'
    time = project?.[3] ?? morning?.[2] ?? daily[2]
  } else return null
  const slot = clock(time)
  repeat = repeatDay(repeat)
  if (!slot || !repeat || ((project || daily?.[1] != null) && !title.trim())) return { error: scheduleHint }
  const plan = { kind, title: title.trim(), repeat, ...slot, changedOnly }
  return { ...plan, due: nextOccurrence(plan, at) }
}

export function routineTurn(state, bot, text, at) {
  const answer = message => { post(state, bot, message, at); return true }
  const phrase = text.replace(/^(?:(?:can|could|would) you (?:please )?|please )/i, '').replace(/[?!.]$/, '')
  if (/^(?:what are my routines|list (?:my )?routines|show (?:my )?routines)$/i.test(phrase)) {
    const lines = rows(bot).filter(open).map(row => '• ' + row.number + ' · ' + describe(row) + '\n' + status(row))
    return answer((lines.length ? lines.join('\n\n') + '\n\nUse a number to pause, resume, cancel or move a routine.'
      : 'No routines in this chat. ' + scheduleHint) + '\n' + quietSummary(bot))
  }
  if (/^what are my quiet hours$/i.test(phrase)) return answer(quietSummary(bot))
  if (/^(?:turn off|disable|clear) quiet hours$/i.test(phrase)) return answer(setQuiet(bot))
  const quiet = phrase.match(/^(?:set )?quiet hours (?:from )?(.+?) to (.+)$/i)
  if (quiet) {
    const end = clock(quiet[2])
    const start = clock(quiet[1], end?.zone)
    if (!start || !end || start.zone !== end.zone || start.minute === end.minute) {
      return answer('Quiet hours unchanged. Try “Quiet hours from 6 PM to 8 AM ET.”')
    }
    return answer(setQuiet(bot, { start: start.minute, end: end.minute, zone: start.zone }))
  }
  const edit = phrase.match(/^(pause|resume|cancel) routine #?(\d+)$/i) ??
    phrase.match(/^(move|reschedule) routine #?(\d+) to (.+)$/i)
  if (edit) return answer(manage(bot, edit[2], edit[1], edit[3], at))
  const plan = parsePlan(phrase, at)
  if (!plan) {
    if (/^(?:remind me every\b|(?:remind me to|brief me on|send me a brief on) .+? every \w+ at\b|(?:prep|prepare)(?: me)? for .+ meeting\b|(?:set )?quiet hours\b|(?:send me (?:a |my )?)?(?:daily|morning) brief(?:ing)?\b)/i.test(phrase)) {
      return answer('No routine set. ' + scheduleHint)
    }
    return false
  }
  if (plan.error || (!plan.title && plan.kind !== 'brief') || plan.title.length > 128 ||
      /[\p{Cc}\p{Cf}"“”]|\b(?:if|unless|except|instead|when|or|until)\b/iu.test(plan.title) ||
      (plan.title && !/[\p{L}\p{N}]/u.test(plan.title))) {
    return answer('No routine set. ' + (plan.error ?? scheduleHint))
  }
  const prior = duplicate(bot, plan)
  if (prior) return answer('You already have routine ' + prior.number + ' · ' + describe(prior) + '\n' + status(prior))
  const list = bot.routines ??= []
  const row = { ...plan, id: randomUUID(), number: list.length + 1, version: 1, state: 'active' }
  if (row.changedOnly) row.baseline = summary(state, bot, row).key
  const detail = row.meeting ? 'I’ll prepare notes an hour before the meeting or right away if it’s sooner.'
    : row.kind === 'brief' ? 'I’ll use saved notes and the latest snapshots of sources you watch here.'
    : 'I’ll remind you here.'
  row.messageID = post(state, bot, 'Routine ' + row.number + ' · ' + describe(row) + '\n' + detail +
    ' To reschedule, say “Move routine ' + row.number + ' to 10 AM.”', at)
  list.push(row)
  return true
}

// A private change baseline is a digest only. Delivery additionally requires
// this process to have observed the same grant and version recently. A failed
// read, Router restart or a long sleep invalidates an old database snapshot.
function summary(state, bot, row, verified, at) {
  const notes = currentNotes(bot, row.title).slice(0, 4)
  const items = notes.map(n => '• ' + excerpt(n.text.replace(/\s+/gu, ' '), 240))
  const sources = []
  let missing = false
  for (const watch of bot.watches) {
    if (watch.state === 'stopped' || (row.title && row.title.toLowerCase() !== watch.sourceID.toLowerCase())) continue
    const grant = state.sources.find(s => s.id === watch.sourceID && s.binding === watch.binding)
    const seen = verified?.get(watch.id)
    const source = watch.cursor
    if (!grant || watch.state !== 'watching' || !source || (verified &&
        (seen?.version !== source.version || !(at >= seen.at && at - seen.at <= (grant.kind === 'mcp' ? 90 : 60))))) {
      missing = true
      continue
    }
    let top
    for (const line of evidenceLines(source.text)) {
      if (line.line.toLowerCase() === watch.sourceID.toLowerCase()) continue
      if (!top || line.group < top.group) top = line
      if (top.group === 0) break
    }
    if (!top) continue
    items.push('• ' + watch.sourceID + ' · “' + excerpt(top.line, 240) + '”')
    sources.push(watch.sourceID + ' · line ' + top.number + ' · ' + source.version.slice(0, 12) +
      ' · ' + displayTime(source.updatedAt, row.zone))
    if (sources.length === 3) break
  }
  const key = digest(JSON.stringify(items))
  if (!items.length) items.push('No matching notes or watched sources are available in this chat.')
  if (sources.length) items.push('\nWatched snapshots\n' + sources.join('\n'))
  if (missing) items.push('I couldn’t verify every watched source. I left out unverified snapshots.')
  return { body: items.join('\n'), key, missing, briefSources: notes.map(note => note.index) }
}

function deadline(row) {
  const due = row.state === 'active' ? row.deferred ?? row.due : Infinity
  return row.meeting && open(row) ? Math.min(due, row.meeting) : due
}

export function routineDeadline(state) {
  let due = Infinity
  for (const bot of state.bots) for (const row of rows(bot)) due = Math.min(due, deadline(row))
  return due
}

// Catch up once, using current inputs. Rebuild the next wall time from now
// rather than posting a series of stale briefs after a long absence.
export function deliverRoutines(state, at, verified = new Map()) {
  for (const bot of [...state.bots].reverse()) {
    const ready = rows(bot).filter(r => deadline(r) <= at).sort((a, b) => a.due - b.due)
    if (!ready.length) continue
    const quiet = quietUntil(bot, at)
    const recent = (bot.recentBriefs ?? []).filter(time => time > at - 900)
    const sent = new Set()
    for (const row of ready) {
      const waited = row.reason === 'Checking sources'
      row.version++
      resetDelay(row)
      if (row.meeting && row.meeting <= at) {
        row.state = 'expired'
        continue
      }
      // Different calendars may overlap (daily plus Monday). One bot should
      // post just one copy of the same commitment for that occurrence.
      const key = JSON.stringify([row.kind, row.title.toLowerCase(), row.meeting ?? row.due])
      // A 9 PM delivery delayed overnight belongs to yesterday's slot.
      // It must not consume today's 9 PM slot when quiet hours end.
      const slotDay = row.kind === 'brief' && calendarDay(row.due, row.zone)
      if (sent.has(key) || (row.kind === 'brief' && row.lastDay === slotDay)) {
        row.reason = 'Already sent'
        if (row.meeting) row.state = 'completed'
        else row.due = nextOccurrence(row, at)
        continue
      }
      const limited = row.kind === 'brief' && recent.length >= 3
      if (quiet || limited) {
        row.deferred = quiet || recent[0] + 900
        row.reason = quiet ? 'Quiet hours' : 'Spaced out'
        continue
      }
      const result = row.kind !== 'reminder' && summary(state, bot, row, verified, at)
      if (result.missing && !waited && (!row.meeting || at + 15 < row.meeting)) {
        // Let the existing source scan run once on wake. Never issue an
        // additional connector request from inside a SQLite transaction.
        row.deferred = at + 15
        row.reason = 'Checking sources'
        continue
      }
      row.checkedAt = at
      if (row.meeting) row.state = 'completed'
      else row.due = nextOccurrence(row, at)
      if (row.kind === 'reminder') {
        sent.add(key)
        row.messageID = post(state, bot, 'Reminder: ' + row.title, at)
        continue
      }
      if (row.changedOnly && (result.missing || row.baseline === result.key)) {
        row.reason = result.missing ? 'Source unavailable' : 'No change'
        continue
      }
      sent.add(key)
      row.baseline = result.key
      const heading = row.meeting ? row.title + ' meeting prep · ' + displayTime(row.meeting, row.zone)
        : row.title ? row.title + ' brief' : 'Morning brief'
      row.messageID = post(state, bot, heading + '\n' + result.body, at, { briefSources: result.briefSources })
      if (row.kind === 'brief') {
        row.lastDay = slotDay
        recent.push(at)
      }
    }
    bot.recentBriefs = recent
  }
}
