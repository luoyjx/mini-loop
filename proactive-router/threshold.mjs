import { randomUUID } from 'node:crypto'
import { post, Reject, timeOf } from './conversation.mjs'
import { quietUntil } from './routine-time.mjs'

const rows = bot => bot.priceAlerts ?? []
const open = row => row.state === 'active' || row.state === 'paused'
const button = (key, label) => ({ key, label })
const hint = 'Try “Alert me when Atlas is below $1,800.” Use a watched project with one USD price line.'
const usd = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' })
const display = cents => usd.format(cents / 100).replace(/\.00$/, '')

// Use integer cents. Treat missing currency, ranges, partial numbers, zero
// placeholders and non-US digit grouping as unknown rather than a low price.
function amount(value) {
  const match = value.trim().match(/^(?:\$|USD[ \t]+)([1-9]\d{0,8}|[1-9]\d{0,2}(?:,\d{3}){1,2}|0)(?:\.(\d\d))?$/i)
  return match && (Number(match[1].replaceAll(',', '')) * 100 + Number(match[2] ?? 0) || null)
}

// Only a standalone field is an observation. Ignore quoted examples, code
// fences and Markdown comments. Two fields make the whole quote ambiguous.
function quote(text) {
  let result, fence, comment = false, number = 0
  for (const line of text.split(/\r\n?|\n/)) {
    number++
    if (fence) {
      if (line.trim().startsWith(fence)) fence = undefined
      continue
    }
    if (comment || line.includes('<!--')) {
      if (line.includes('<!--')) comment = true
      if (line.includes('-->')) comment = false
      continue
    }
    fence = line.match(/^ {0,3}(`{3,}|~{3,})/)?.[1]
    if (fence) continue
    const field = line.match(/^ {0,3}price[ \t]*:(.*)$/i)
    if (!field) continue
    const cents = amount(field[1])
    if (!cents || result) return null
    result = { cents, number }
  }
  return result
}

function activeWatch(state, watch) {
  return watch && watch.state !== 'stopped' && state.sources.some(source =>
    source.id === watch.sourceID && source.binding === watch.binding && source.kind !== 'mcp')
}

function actions(row) {
  if (!open(row)) return []
  return [row.state === 'paused' ? button('priceResume', 'Resume') : button('pricePause', 'Pause'),
    button('priceCancel', 'Cancel alert')]
}

function status(bot, row) {
  if (row.state !== 'active') return row.state === 'paused' ? 'Paused' : 'Canceled'
  if (bot.watches.find(w => w.id === row.watchID)?.state === 'failed') return 'Source unavailable'
  if (row.check) return 'Checking price…'
  if (row.deferred) return 'Quiet hours · I’ll recheck before posting'
  if (!row.last) return 'No single USD price found'
  return 'Last price ' + display(row.last)
}

function label(bot, row) {
  return row.sourceID + ' below ' + display(row.limit) + ' · ' + status(bot, row)
}

export function thresholdControls(bot) {
  return rows(bot).map(row => ({
    id: row.id, messageID: row.messageID, version: row.version, label: label(bot, row), actions: actions(row)
  }))
}

function change(row, action, watch) {
  row.state = action === 'pricePause' ? 'paused' : action === 'priceResume' ? 'active' : 'canceled'
  row.version++
  row.check = row.state === 'active'
  row.deferred = false
  // The watch version is checked again after each asynchronous source read.
  // A read started before pause, resume or a limit edit cannot settle afterward.
  if (watch) watch.version++
}

export function stopThresholds(bot, watch) {
  for (const row of rows(bot)) if (open(row) && row.watchID === watch.id) {
    change(row, 'priceCancel')
    delete row.last
    delete row.best
  }
}

export function thresholdAction(state, bot, cmd, at) {
  const row = rows(bot).find(r => r.id === cmd.id)
  if (!row) return false
  const watch = bot.watches.find(w => w.id === row.watchID)
  if (!activeWatch(state, watch) || row.version !== cmd.version ||
      (cmd.messageID != null && row.messageID !== cmd.messageID) ||
      !actions(row).some(a => a.key === cmd.action)) {
    throw new Reject(409, 'This price alert changed. Ask “What are my price alerts?” to review it.')
  }
  change(row, cmd.action, watch)
  return true
}

export function thresholdTurn(state, bot, text, at) {
  const answer = message => { post(state, bot, message, at); return true }
  const phrase = text.replace(/^please /i, '').replace(/[.?!]$/, '')
  if (/^(?:what are my|list(?: my)?|show(?: my)?) price alerts$/i.test(phrase)) {
    const lines = rows(bot).filter(open).map(row => {
      const checked = row.checkedAt != null ? ' · checked ' + timeOf(row.checkedAt) : ''
      const low = row.best != null ? ' · best reported ' + display(row.best) : ''
      return '• ' + label(bot, row) + checked + low
    })
    return answer(lines.join('\n') || 'No open price alerts in this bot. ' + hint)
  }
  const create = phrase.match(/^(?:alert me|notify me|let me know) (?:when|if) ([a-z0-9_-]{1,64}) (?:is|drops|falls) (?:below|under) (.+)$/i)
  const edit = phrase.match(/^(?:change|update|set) (?:the )?([a-z0-9_-]{1,64}) price alert (?:from (\S+) )?to (.+)$/i)
  const manage = phrase.match(/^(pause|resume|cancel) (?:the )?([a-z0-9_-]{1,64}) price alert$/i)
  const id = create?.[1] ?? edit?.[1] ?? manage?.[2]
  if (!id) {
    if (/^(?:(?:alert me|notify me|let me know) (?:when|if) .*\b(?:below|under)\b|(?:change|update|set|pause|resume|cancel) .*price alert\b)/is.test(phrase)) {
      return answer('No change. ' + hint)
    }
    return false
  }
  const watch = bot.watches.find(w => w.state !== 'stopped' && w.sourceID.toLowerCase() === id.toLowerCase())
  if (!activeWatch(state, watch)) return answer('No change. Watch a local project file in this bot first. ' + hint)
  const current = rows(bot).find(r => r.watchID === watch.id && open(r))
  if (!current && !create) return answer('No open price alert for ' + watch.sourceID + '. ' + hint)
  if (manage) {
    const verb = manage[1].toLowerCase()
    const action = 'price' + verb[0].toUpperCase() + verb.slice(1)
    if (actions(current).some(a => a.key === action)) change(current, action, watch)
    return answer(label(bot, current))
  }
  const limit = amount(create?.[2] ?? edit[3])
  if (limit == null) return answer('No change. ' + hint)
  if (edit?.[2] && amount(edit[2]) !== current.limit) {
    return answer('That limit has changed. No edit made.\n' + label(bot, current))
  }
  if (current?.limit === limit) return answer('Already set. ' + label(bot, current))
  const row = current ?? { id: randomUUID(), watchID: watch.id, sourceID: watch.sourceID, state: 'active', version: 0 }
  if (!current) (bot.priceAlerts ??= []).push(row)
  row.version++
  watch.version++
  row.limit = limit
  row.check = row.state === 'active'
  row.deferred = false
  delete row.last
  delete row.best
  delete row.checkedAt
  row.messageID = post(state, bot, 'I’ll flag ' + watch.sourceID + ' prices strictly below ' + display(limit) +
    ' and only new lows after that. I’ll check one line like “Price: $1,750” in the watched file.' +
    (row.state === 'paused' ? ' This alert is still paused.' : ''), at)
  return true
}

export function needsThresholdCheck(bot, watch, at) {
  return rows(bot).some(row => row.watchID === watch.id && row.state === 'active' &&
    (row.check || (row.deferred && !quietUntil(bot, at))))
}

// Evaluate the current, verified observation inside the same transaction as
// the watch cursor. Silence never improves the best *reported* price. After
// quiet hours we read again, so a withdrawn quote cannot become an alert.
export function evaluateThresholds(state, bot, watch, source, at, muted) {
  if (!activeWatch(state, watch) || watch.state !== 'watching') return
  const row = rows(bot).find(item => item.watchID === watch.id && item.state === 'active')
  if (!row) return
  const price = quote(source.text)
  row.checkedAt = at
  row.check = false
  row.deferred = false
  row.last = price?.cents ?? null
  if (!price || price.cents >= row.limit || price.cents >= (row.best ?? Infinity)) return
  if (muted) {
    row.deferred = true
    return
  }
  row.best = price.cents
  row.version++
  row.messageID = post(state, bot, row.sourceID + ' is now ' + display(row.best) +
    ', below your ' + display(row.limit) + ' limit.\nLine ' + price.number + ' · ' +
    timeOf(source.updatedAt) + ' · ' + source.version.slice(0, 12), at, {
    priceAlert: { id: row.id, version: row.version, sourceID: row.sourceID, line: price.number,
      currency: 'USD', priceCents: price.cents, limitCents: row.limit,
      sourceVersion: source.version, updatedAt: source.updatedAt }
  })
}
