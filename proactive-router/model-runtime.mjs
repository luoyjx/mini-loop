import { setTimeout as pause } from 'node:timers/promises'
import { randomUUID } from 'node:crypto'
import { streamReply as providerStream } from './providers/index.mjs'
import { byID, post, Reject, requestBrief, snapshot } from './conversation.mjs'
import { memoryPrompt, memoryChanged } from './memory.mjs'
import { context, suggestion, visibleText } from './intelligence.mjs'
import { effective, loadSettings, local, inherit, providerFor, dayOf, usage, reserve, settle } from './model-settings.mjs'

const active = item => item.state === 'running' || item.state === 'queued'
const changed = () => { throw new Reject(409, 'This reply or model changed. Check the current model and try again.') }
const binding = (bot, settings) => settings.bindings[effective(bot, settings)] ?? local
const action = (key, label) => ({ key, label })

function control(turn) {
  const { id, messageID, version } = turn
  const name = providerFor(turn.provider).name
  if (active(turn)) return { id, version, messageID: turn.promptID,
    label: turn.state === 'queued' ? 'Queued · ' + name : 'Replying · ' + name,
    actions: [action('stopReply', 'Stop')] }
  if (turn.state === 'failed') return { id, messageID, version,
    label: 'Retry with ' + name + ' · usage may apply', actions: [action('retryReply', 'Try again')] }
  if (turn.proposal === 'open') return { id, messageID, version, label: 'Read-only brief',
    actions: [action('approveBrief', 'Prepare brief'), action('dismissBrief', 'Dismiss')] }
}

function fail(state, bot, turn, reason, at, retry = true) {
  turn.version++
  turn.state = retry && !turn.shareID ? 'failed' : 'stopped'
  turn.messageID = post(state, bot, reason, at, { inReplyTo: turn.promptID })
}

function changeEpoch(state, bot, settings, at) {
  bot.cloudBinding = binding(bot, settings)
  bot.cloudEpoch = randomUUID()
  memoryChanged(bot, at)
  for (const turn of bot.modelTurns ?? []) {
    if (active(turn)) {
      if (turn.charge) settle(state, turn)
      fail(state, bot, turn, 'The model changed. I stopped this reply without resending it.', at, false)
    } else if (turn.state === 'failed') turn.state = 'stopped'
    if (turn.proposal === 'open') turn.proposal = 'expired'
  }
}

function acceptResult(state, bot, turn, result, elapsed, at) {
  const modelInfo = settle(state, turn, result, elapsed)
  const decision = !turn.shareID && !result.truncated && suggestion(result.text, bot.messages[turn.promptID].text)
  let text = result.text.trim()
  turn.version++
  turn.state = 'complete'
  if (decision) {
    if (decision.type === 'brief') {
      turn.proposal = 'open'
      turn.topic = decision.value
      text = 'Would you like me to prepare a brief on ' + decision.value + ' using your project notes?'
    } else {
      const id = bot.messages.length
      text = 'Would you like a reminder to ' + decision.value + '?'
      turn.proposal = 'reminder'
      bot.followUps.push({ id, messageID: id, originalMessageID: turn.promptID, botID: bot.id,
        title: decision.value, state: 'offered', isBrief: false, due: null, condition: 'due',
        createdAt: at, version: 1, source: 'chat' })
    }
  } else if (text.startsWith('[[')) {
    turn.proposal = 'invalid'
    text = 'I couldn’t verify that suggestion. Could you rephrase the request? No action was taken.'
  } else if (result.truncated) {
    text = text.slice(0, 15940).replace(/[\uD800-\uDBFF]$/, '') + '\n\nI reached the reply limit. Ask me to continue.'
  }
  turn.messageID = post(state, bot, text, at, { modelInfo, inReplyTo: turn.promptID })
}

const errors = new Map([
  ['auth', 'Check the API key on the Router.'],
  ['rate_limit', 'The provider is busy or over its limit. Try again later.'],
  ['rejected', 'The provider declined the request. Review the message or model settings.'],
  ['configuration', 'Check the provider settings on the Router.'],
  ['timeout', 'The reply timed out. It may count toward today’s usage.']
])

// One queue per bot, separate from the read-only specialist queue. The only
// non-durable data is the partial reply; it is never replayed as a completed turn.
export function modelRuntime({ store, directory, clock, onError, streamReply = providerStream }) {
  let settings, pump, timer, closed = false
  const running = new Map()
  const interrupted = new Set()

  function live(task) {
    if (closed) return false
    const bot = byID(store.state.bots, task.botID)
    const turn = bot?.modelTurns?.find(row => row.id === task.id)
    return turn?.state === 'running' && turn.epoch === bot.cloudEpoch &&
      turn.version === task.version && binding(bot, settings) === bot.cloudBinding
  }

  function sync(boot = false) {
    if (closed) return
    const candidate = loadSettings(directory)
    const at = clock()
    const date = dayOf(at)
    const previous = store.state
    const needsRecovery = interrupted.size > 0 || boot && previous.bots.some(b => b.modelTurns?.some(t => t.state === 'running'))
    if (candidate.version !== previous.modelVersion || date !== previous.usageDay || needsRecovery) {
      store.change(state => {
        state.modelVersion = candidate.version
        state.usageDay = date
        for (const bot of [...state.bots]) {
          if (bot.cloudBinding && bot.cloudBinding !== binding(bot, candidate)) changeEpoch(state, bot, candidate, at)
          if (needsRecovery) for (const turn of bot.modelTurns ?? []) {
            if (turn.state !== 'running' || (!boot && !interrupted.has(turn.id))) continue
            // A remote provider may already have accepted a paid request.
            // Keep the estimate and require a user decision to try again.
            settle(state, turn)
            fail(state, bot, turn, 'This reply was interrupted. The provider may have counted it. I didn’t send it again.', at)
          }
        }
      })
    }
    interrupted.clear()
    settings = candidate
    for (const job of running.values()) if (!live(job)) job.controller.abort()
  }

  function select(state, bot, cmd, at) {
    if ((bot.provider ?? inherit) !== cmd.previousProvider) changed()
    if (![local, inherit].includes(cmd.provider) && !settings.keys.has(cmd.provider)) {
      throw new Reject(400, 'Add a key for this provider on the Router first.')
    }
    if (cmd.provider === cmd.previousProvider) return
    const prior = binding(bot, settings)
    bot.provider = cmd.provider
    if (prior !== binding(bot, settings)) changeEpoch(state, bot, settings, at)
  }

  function queue(state, bot, cmd, at) {
    const provider = effective(bot, settings)
    if (provider === local) {
      if (cmd.expectedProvider && cmd.expectedProvider !== local) changed()
      if (settings.view.issue || ![inherit, local].includes(bot.provider ?? inherit)) {
        bot.messages.at(-1).text = 'This model isn’t available. Check the Router settings. Nothing was sent to a provider.'
      }
      return false
    }
    // Clients that predate provider selection have no cloud consent.
    if (cmd.expectedProvider !== provider) changed()
    const turns = bot.modelTurns ??= []
    if (turns.filter(active).length >= 5) throw new Reject(429, 'Wait for a reply or stop one before sending again.')
    if (!bot.cloudEpoch) changeEpoch(state, bot, settings, at)
    bot.messages.pop() // Replace the offline fallback; keep the original user message.
    turns.push({ id: randomUUID(), promptID: bot.messages.length - 1, version: 1, provider,
      epoch: bot.cloudEpoch, state: 'queued' })
    return true
  }

  function act(state, bot, cmd, at) {
    const turn = bot.modelTurns?.find(t => t.id === cmd.id)
    if (!turn) return false
    const item = control(turn)
    if (!item || turn.epoch !== bot.cloudEpoch || item.version !== cmd.version ||
        !item.actions.some(choice => choice.key === cmd.action)) changed()
    if (cmd.action === 'stopReply') {
      if (turn.charge) settle(state, turn)
      fail(state, bot, turn, 'Stopped the reply.', at, false)
    } else if (cmd.action === 'retryReply') {
      if (bot.modelTurns.filter(active).length >= 5) throw new Reject(429, 'Wait for a reply or stop one before trying again.')
      turn.version++
      turn.state = 'queued'
      delete turn.messageID
    } else {
      turn.version++
      turn.proposal = cmd.action === 'approveBrief' ? 'accepted' : 'dismissed'
      if (turn.proposal === 'accepted') requestBrief(state, bot, turn.topic, at)
    }
    return true
  }

  // A confirmed one-time share stays outside ordinary conversation context,
  // including retries. Re-check both the exact evidence and provider epoch.
  function memoryProvider(state, bot, at) {
    const id = effective(bot, settings)
    if (id === local) return null
    if (!bot.cloudEpoch) changeEpoch(state, bot, settings, at)
    return { id, name: providerFor(id).name, epoch: bot.cloudEpoch }
  }

  function queueMemory(state, bot, at, { provider, epoch, promptID, shareID }) {
    if (!shareID || !epoch || effective(bot, settings) !== provider || provider === local ||
        epoch !== bot.cloudEpoch || bot.messages[promptID]?.role !== 'user') changed()
    const turns = bot.modelTurns ??= []
    if (turns.some(t => t.shareID === shareID)) changed()
    if (turns.filter(active).length >= 5) throw new Reject(429, 'Wait for a reply or stop one before sending again.')
    turns.push({ id: randomUUID(), provider, epoch, promptID, shareID, version: 1, state: 'queued' })
  }

  function recheckShares(state, bot, at) {
    for (const turn of bot.modelTurns ?? []) {
      if (!turn.shareID || !active(turn) || memoryPrompt(bot, turn, at)) continue
      if (turn.charge) settle(state, turn)
      fail(state, bot, turn, 'The notes or permission changed. I stopped this one-time reply.', at, false)
    }
  }

  function view(base) {
    const state = store.state
    const result = snapshot(state, base)
    result.models = { ...settings.view, usage: usage(state, state.usageDay) }
    for (const [i, bot] of state.bots.entries()) {
      result.bots[i].provider = bot.provider ?? inherit
      for (const turn of bot.modelTurns ?? []) {
        const item = control(turn)
        if (item) result.bots[i].controls.push(item)
      }
    }
    return result
  }

  function streams() {
    sync()
    const replies = []
    for (const task of running.values()) if (live(task)) {
      replies.push({ id: task.id, botID: task.botID, messageID: task.promptID, text: visibleText(task.partial) })
    }
    return { workspaceID: store.state.workspaceID, revision: store.state.revision, replies }
  }

  async function execute(task, request) {
    const start = performance.now()
    const elapsed = () => Math.max(0, Math.round(performance.now() - start))
    let first, result, problem
    const deadline = setTimeout(() => task.controller.abort(), 60000)
    try {
      result = await streamReply({ ...request, signal: task.controller.signal, onText(delta) {
        if (task.controller.signal.aborted || !delta) return
        first ??= elapsed()
        if (typeof delta !== 'string' || delta.length + task.partial.length > 16000) throw new Error()
        task.partial += delta
      } })
      if (!result || typeof result.text !== 'string' || !result.text.trim() || result.text.length > 16000) throw new Error()
    } catch (error) {
      problem = errors.has(error?.code) ? error.code : 'unknown'
    } finally {
      clearTimeout(deadline)
    }
    if (task.controller.signal.aborted) problem = 'timeout'
    const at = clock()
    const duration = first ?? elapsed()
    const commit = state => {
      const bot = byID(state.bots, task.botID)
      const turn = byID(bot.modelTurns, task.id)
      if (problem) {
        settle(state, turn, undefined, first, ['auth', 'rate_limit', 'configuration', 'rejected'].includes(problem))
        fail(state, bot, turn, errors.get(problem) ?? 'The reply was interrupted. I didn’t send it again. Usage may apply.', at)
      } else acceptResult(state, bot, turn, result, duration, at)
    }
    // Retry only the SQLite write. Never submit a second paid request.
    for (const delay of [0, 60, 300]) {
      if (delay) await pause(delay)
      if (closed) return
      try {
        sync()
        if (!live(task)) return
        store.change(commit)
        return
      } catch { /* A temporary write failure may clear before the next attempt. */ }
    }
    throw new Error('Settlement unavailable')
  }

  function dispatch() {
    sync()
    for (const bot of store.state.bots) {
      if (closed || running.size >= 3) break
      const next = bot.modelTurns?.find(row => row.state === 'queued')
      if (!next || running.has(bot.id)) continue
      const at = clock()
      const prompt = next.shareID ? memoryPrompt(bot, next, at) : context(bot, next)
      if (!prompt) {
        store.change(state => recheckShares(state, byID(state.bots, bot.id), at))
        continue
      }
      const limits = settings.view
      let accepted = false
      store.change(state => {
        const owner = byID(state.bots, bot.id)
        const turn = byID(owner.modelTurns, next.id)
        accepted = reserve(state, turn, prompt, limits, at)
        if (accepted) turn.state = 'running'
        else fail(state, owner, turn, 'This reply would exceed today’s model budget. No request was sent. Try again after midnight UTC or change the limit.', at)
      })
      if (!accepted) continue
      const task = { id: next.id, version: next.version, botID: bot.id, promptID: next.promptID,
        controller: new AbortController(), partial: '' }
      running.set(bot.id, task)
      task.promise = execute(task, { ...prompt, provider: next.provider,
        key: settings.keys.get(next.provider), maxTokens: limits.maxOutputTokens })
        .catch(() => {
          interrupted.add(task.id)
          onError('Could not save a model reply. The next refresh will reconcile the interrupted request.')
        })
        .finally(() => { running.delete(bot.id); wake() })
    }
    wake()
  }

  function wake() {
    if (closed) return
    for (const task of running.values()) if (!live(task)) task.controller.abort()
    if (running.size && !timer) timer = setInterval(() => {
      try { sync() } catch { onError('Could not check model settings.') }
    }, 1000)
    if (!running.size && timer) { clearInterval(timer); timer = undefined }
    if (!pump && running.size < 3 && store.state.bots.some(bot =>
      !running.has(bot.id) && bot.modelTurns?.some(t => t.state === 'queued'))) {
      pump = setImmediate(() => {
        pump = undefined
        try { dispatch() } catch { onError('Could not schedule a model reply. Restart the Router to recover.') }
      })
    }
  }

  return {
    start() { sync(true); wake() },
    sync, select, act, queue, wake, view, streams, memoryProvider, queueMemory, recheckShares,
    close() {
      closed = true
      clearImmediate(pump)
      clearInterval(timer)
      for (const job of running.values()) job.controller.abort()
      return Promise.allSettled([...running.values()].map(job => job.promise))
    }
  }
}
