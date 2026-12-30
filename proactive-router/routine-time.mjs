// Keep the accepted time zone with the plan. A Mac that changes time zone
// while asleep must not move an existing 9 AM New York commitment.
const aliases = new Map([
  ['ET', 'America/New_York'], ['CT', 'America/Chicago'],
  ['MT', 'America/Denver'], ['PT', 'America/Los_Angeles'], ['UTC', 'UTC']
])
const formats = new Map()
const daySeconds = 86400

function format(zone) {
  if (!formats.has(zone)) {
    const formatter = new Intl.DateTimeFormat('en-US', {
      timeZone: zone, year: 'numeric', month: 'short', day: 'numeric',
      hour: 'numeric', minute: '2-digit'
    })
    const parts = new Intl.DateTimeFormat('en-US', {
      timeZone: zone, hourCycle: 'h23', year: 'numeric', month: 'numeric', day: 'numeric',
      hour: 'numeric', minute: 'numeric'
    })
    formats.set(zone, { formatter, parts })
  }
  return formats.get(zone)
}

export function zoneID(name) {
  if (!name) return Intl.DateTimeFormat().resolvedOptions().timeZone
  const alias = aliases.get(name.toUpperCase())
  if (alias) return alias
  if (name.length > 64 || !/^[A-Za-z_]+(?:\/[A-Za-z0-9_+-]+){1,2}$/.test(name)) return null
  try { return new Intl.DateTimeFormat('en-US', { timeZone: name }).resolvedOptions().timeZone }
  catch { return null }
}

// The wall minute is a civil date and time on an offset-free calendar.
// Only epoch seconds go into the Router's deadline queue.
function wallMinute(at, zone) {
  const parts = {}
  for (const { type, value } of format(zone).parts.formatToParts(at * 1000)) {
    if (type !== 'literal') parts[type] = Number(value)
  }
  return Date.UTC(parts.year, parts.month - 1, parts.day, parts.hour, parts.minute) / 60000
}

export function calendarDay(at, zone) {
  return Math.floor(wallMinute(at, zone) / 1440)
}

export function displayTime(at, zone) {
  return format(zone).formatter.format(at * 1000) + ' (' + zone + ')'
}

export function displayMinute(minute) {
  const hour = Math.floor(minute / 60)
  return (hour % 12 || 12) + ':' + String(minute % 60).padStart(2, '0') + (hour < 12 ? ' AM' : ' PM')
}

// Check the candidate offsets on both sides of a clock change. Recurrences
// choose the first occurrence of a repeated time and advance by the gap
// at a skipped time. Meetings require an unambiguous local time.
function instant(day, minute, zone, mode = 'first') {
  const wall = day * 1440 + minute
  const offsets = new Set()
  for (const dayOffset of [-1, 0, 1]) {
    const at = wall * 60 + dayOffset * daySeconds
    offsets.add(wallMinute(at, zone) - at / 60)
  }
  const candidates = [...offsets].map(offset => (wall - offset) * 60).sort((a, b) => a - b)
  const exact = candidates.filter(at => wallMinute(at, zone) === wall)
  if (mode === 'meeting') return exact.length === 1 ? exact[0] : null
  if (exact.length) return mode === 'last' ? exact.at(-1) : exact[0]
  return candidates.find(at => wallMinute(at, zone) > wall)
}

export const weekdays = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday']

export function nextOccurrence(row, after) {
  const today = calendarDay(after, row.zone)
  for (let day = today; day <= today + 7; day++) {
    const weekday = new Date(day * daySeconds * 1000).getUTCDay()
    if (row.repeat === 'weekday' && (weekday === 0 || weekday === 6)) continue
    if (!['weekday', 'day', weekdays[weekday]].includes(row.repeat)) continue
    const due = instant(day, row.minute, row.zone)
    if (due > after) return due
  }
  throw new Error('Cannot determine the next routine time.')
}

export function meetingStart(date, minute, zone, at, previous) {
  const today = calendarDay(at, zone)
  let day
  if (!date && previous != null) day = calendarDay(previous, zone)
  else if (date === 'today' || date === 'tomorrow') day = today + Number(date === 'tomorrow')
  else {
    const value = Date.parse(date + 'T00:00:00Z')
    if (!Number.isFinite(value) || new Date(value).toISOString().slice(0, 10) !== date) return null
    day = value / 1000 / daySeconds
  }
  if (day < today || day > today + 365) return null
  const start = instant(day, minute, zone, 'meeting')
  return start > at ? start : null
}

export function quietUntil(bot, at) {
  const quiet = bot.quietHours
  if (!quiet) return 0
  const { start, end, zone } = quiet
  const today = calendarDay(at, zone)
  // Windows can straddle midnight. If the end time repeats, stay quiet
  // until the second occurrence, even between the two copies of that hour.
  for (const day of start > end ? [today - 1, today] : [today]) {
    if (at < instant(day, start, zone)) continue
    const until = instant(day + Number(start > end), end, zone, 'last')
    if (at < until) return until
  }
  return 0
}
