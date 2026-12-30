import { join } from 'node:path'
import { providers, rates } from './providers/index.mjs'
import { digest, readPrivate } from './store.mjs'

export const local = 'local'
export const inherit = 'inherit'
export const providerFor = id => providers.find(p => p.id === id)
const plain = object => object && typeof object === 'object' && !Array.isArray(object)
const defaults = () => ({ providers: {}, defaultProvider: local, dailyBudgetUSD: 1, maxOutputTokens: 512 })

// No environment discovery or user-supplied endpoints. A key must be
// provisioned for this Router, in its own private workspace directory.
export function loadSettings(directory) {
  let data = defaults(), issue
  try {
    const raw = JSON.parse(readPrivate(join(directory, 'models.json')))
    if (!plain(raw) || Object.keys(raw).length !== 4 || !plain(raw.providers) ||
        !Number.isFinite(raw.dailyBudgetUSD) || raw.dailyBudgetUSD < 0 || raw.dailyBudgetUSD > 1000 ||
        !Number.isInteger(raw.maxOutputTokens) || raw.maxOutputTokens < 64 || raw.maxOutputTokens > 2048 ||
        typeof raw.defaultProvider !== 'string' ||
        (raw.defaultProvider !== local && !Object.hasOwn(raw.providers, raw.defaultProvider))) throw new Error()
    for (const [id, item] of Object.entries(raw.providers)) {
      if (!providerFor(id) || !plain(item) || Object.keys(item).length !== 1 ||
          typeof item.key !== 'string' || !/^[!-~]{8,512}$/.test(item.key)) throw new Error()
    }
    data = raw
  } catch (error) {
    if (error.code !== 'ENOENT') issue = 'Check the private model settings on the Router. Cloud replies are off.'
  }
  const catalog = providers.map(({ id, name, model, region }) =>
    ({ id, name, model, region, configured: Object.hasOwn(data.providers, id) }))
  const { defaultProvider, dailyBudgetUSD, maxOutputTokens } = data
  const view = { providers: catalog, defaultProvider, dailyBudgetUSD, maxOutputTokens, ...(issue ? { issue } : {}) }
  const keys = new Map(Object.entries(data.providers).map(([id, value]) => [id, value.key]))
  const bindings = Object.fromEntries(catalog.filter(p => p.configured)
    .map(p => [p.id, digest(JSON.stringify([p.id, p.model, p.region, keys.get(p.id)]))]))
  return { view, keys, bindings, version: digest(JSON.stringify([bindings, view])) }
}

export function effective(bot, settings) {
  const selected = bot.provider ?? inherit
  const id = selected === inherit ? settings.view.defaultProvider : selected
  return settings.keys.has(id) ? id : local
}

// Integer nano-dollars keep sub-cent replies additive. A UTC day owns the
// entire attempt, including results received after midnight.
export const dayOf = at => new Date(at * 1000).toISOString().slice(0, 10)
export const usd = amount => amount / 1e9

export function ledger(state, date) {
  state.usage ??= {}
  return state.usage[date] ??= {
    date, requests: 0, inputTokens: 0, outputTokens: 0, spent: 0, reserved: 0, estimated: 0
  }
}

export function usage(state, date) {
  const row = state.usage?.[date] ?? ledger({}, date)
  const { spent, reserved, ...counters } = row
  return { ...counters, costUSD: usd(spent), reservedUSD: usd(reserved) }
}

function price(id, input, output, cached = 0) {
  const rate = rates(id)
  return Math.ceil(1000 * (rate.input * (input - cached) + (rate.cachedInput ?? rate.input) * cached + rate.output * output))
}

export function reserve(state, turn, prompt, limits, at) {
  // Conservatively allow a token per UTF-8 byte plus framing. Check the
  // shared limit atomically with marking this attempt in flight.
  const bytes = Buffer.byteLength(JSON.stringify(prompt))
  const amount = price(turn.provider, bytes + 512, limits.maxOutputTokens)
  const row = ledger(state, dayOf(at))
  if (row.spent + row.reserved + amount > Math.floor(limits.dailyBudgetUSD * 1e9)) return false
  turn.charge = { date: row.date, amount }
  row.reserved += amount
  row.requests++
  return true
}

export function settle(state, turn, result, firstTokenMs, rejected = false) {
  const { amount, date } = turn.charge
  const row = ledger(state, date)
  row.reserved -= amount
  delete turn.charge
  const valid = count => Number.isSafeInteger(count) && count >= 0 && count <= 1e7
  const measured = valid(result?.inputTokens) && valid(result?.outputTokens)
  const inputTokens = measured ? result.inputTokens : 0
  const outputTokens = measured ? result.outputTokens : 0
  const cached = valid(result?.cachedTokens) ? Math.min(inputTokens, result.cachedTokens) : 0
  const cost = measured ? price(turn.provider, inputTokens, outputTokens, cached) : rejected ? 0 : amount
  row.spent += cost
  if (!measured && !rejected) row.estimated++
  row.inputTokens += inputTokens
  row.outputTokens += outputTokens
  if (Number.isInteger(firstTokenMs)) row.lastFirstTokenMs = firstTokenMs
  return { provider: turn.provider, model: result?.model || providerFor(turn.provider).model,
    inputTokens, outputTokens, costUSD: usd(cost), firstTokenMs, estimated: !measured }
}
