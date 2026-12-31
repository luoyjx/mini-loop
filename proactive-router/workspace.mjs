import { setTimeout as sleep } from 'node:timers/promises'
import { randomUUID } from 'node:crypto'
import { extname, isAbsolute, join, normalize } from 'node:path'
import { digest, openStore, readPrivate } from './store.mjs'
import { readSource, summarizeChange } from './source.mjs'
import { resourceGrant, readResource } from './resource.mjs'
import { modelRuntime } from './model-runtime.mjs'
import { evaluateThresholds, needsThresholdCheck } from './threshold.mjs'
import { quietUntil } from './routines.mjs'
import { prepareBrief } from './brief-harness.mjs'
import { taskRuntime } from './task-runtime.mjs'
import { computerRuntime } from './computers.mjs'
import { owner, permitsBot } from './devices.mjs'
import { forbidden, jobIn } from './tasks.mjs'
import {
  Reject, active, applyCommand, byID, deliver, expireOffers, initial, inputsKey,
  jobInputs, nextDeadline, now, post, sourceFailure, stopWatch, timeOf
} from './conversation.mjs'

function configuredSources(sources) {
  const seen = new Set()
  return Object.entries(sources).map(([id, path]) => {
    if (!/^[a-z0-9][a-z0-9_-]{0,63}$/i.test(id) || seen.has(id.toLowerCase()) ||
        !isAbsolute(path) || normalize(path) !== path || !/^\.(md|txt)$/i.test(extname(path))) {
      throw new Error('Each source needs a unique short name and one absolute Markdown or text file path.')
    }
    seen.add(id.toLowerCase())
    return { id, binding: digest(path) }
  })
}

// One bounded, read-only worker per accepted job. The revision of its inputs,
// the user's grant and the attempt all have to survive until publication.
export function openWorkspace({ directory, sources = {}, clock = now, manual = false, taskWorker, mailOptions, hostLabel = 'Router host',
  managedSources = false, streamReply, read = readSource, worker = prepareBrief, interval = 3000, onError = () => {} }) {
  if (typeof hostLabel !== 'string' || !/^[\p{L}\p{N} ._()-]{1,64}$/u.test(hostLabel) || !hostLabel.trim()) {
    throw new Error('Give this host a short, recognizable label.')
  }
  const fixed = configuredSources(sources)
  const reserved = new Set(fixed.map(r => r.id.toLowerCase()))
  let grants = fixed, paths = new Map(Object.entries(sources))
  const fetching = new AbortController()
  const nextRead = new Map()
  const verified = new Map()
  let lastFile, lastResources, invalidFile = false, invalidResources = false
  const store = openStore(directory, initial)
  let closed = false, alarm, sweep, pump, refresh
  const running = new Map()
  const models = modelRuntime({ store, directory, clock, streamReply, onError })
  const tasks = taskRuntime({ directory, store, clock, manual, onError, taskWorker, mailOptions, hostLabel:hostLabel.trim() })
  const computers = computerRuntime({directory,store,clock,onError})
  let closingModels, closingTasks

  // Only the local file picker can amend this private allow-list. The network
  // protocol accepts aliases, never paths. Unreadable grants fail closed.
  function syncSources(boot = false) {
    if (closed || (!boot && !managedSources)) return
    let file = '', resources = ''
    if (managedSources) {
      try { file = readPrivate(join(directory, 'sources.json')) }
      catch (error) { if (error.code !== 'ENOENT') file = 'invalid' }
      try { resources = readPrivate(join(directory, 'resources.json')) }
      catch (error) { if (error.code !== 'ENOENT') resources = 'invalid' }
    }
    if (!boot && file === lastFile && resources === lastResources) return
    let extra = []
    if (file) {
      try {
        const data = JSON.parse(file)
        if (!data || Array.isArray(data) || typeof data !== 'object' || Object.keys(data).length > 64) throw new Error()
        const items = Object.entries(data).filter(([key]) => !reserved.has(key.toLowerCase()))
        configuredSources(Object.fromEntries(items))
        extra = items
        invalidFile = false
      } catch {
        if (!invalidFile) onError('Local project source list is unavailable. Access revoked.')
        invalidFile = true
      }
    }
    const nextPaths = new Map([...Object.entries(sources), ...extra])
    const configured = configuredSources(Object.fromEntries(nextPaths))
    if (resources) {
      try {
        const data = JSON.parse(resources)
        if (!data || Array.isArray(data) || typeof data !== 'object' || Object.keys(data).length > 16) throw new Error()
        const names = new Set(configured.map(r => r.id.toLowerCase()))
        const entries = Object.entries(data).map(([id, spec]) => {
          if (!/^[a-z0-9][a-z0-9_-]{0,63}$/i.test(id) || names.has(id.toLowerCase())) throw new Error()
          names.add(id.toLowerCase())
          return [id, resourceGrant(spec)]
        })
        for (const [id, grant] of entries) {
          configured.push({ id, kind:'mcp', binding:digest(JSON.stringify(grant)) })
          nextPaths.set(id, grant)
        }
        invalidResources = false
      } catch {
        if (!invalidResources) onError('Local MCP resource list unavailable. Resource access revoked.')
        invalidResources = true
      }
    }
    if (JSON.stringify(configured) !== JSON.stringify(store.state.sources) ||
        (boot && store.state.bots.some(b => b.jobs.some(j => j.state === 'running')))) {
      store.change(next => {
        next.sources = configured
        for (const bot of [...next.bots]) {
          for (const watch of bot.watches) {
            if (watch.state === 'stopped' || byID(configured, watch.sourceID)?.binding === watch.binding) continue
            stopWatch(bot, watch)
            post(next, bot, watch.sourceID + ' access was removed or replaced. I’ve stopped watching it and canceled open work.', clock())
          }
          if (boot) for (const job of bot.jobs) if (job.state === 'running') {
            // Only the built-in side-effect-free specialist can be attempted again.
            job.state = 'queued'
            job.version++
          }
        }
      })
    }
    if (paths.size && grants !== configured) {
      for (const bot of store.state.bots) for (const watch of bot.watches) {
        if (watch.state === 'stopped') verified.delete(watch.id)
      }
    }
    paths = nextPaths
    grants = configured
    lastFile = file
    lastResources = resources
    if (!boot) reconcileWorkers()
  }

  async function readGranted(id, watchID, version, botID) {
    const path = paths.get(id)
    if (typeof path === 'string') return read(path)
    if (!path) throw new Error('Unavailable')
    const valid = () => {
      if (closed) return false
      syncSources()
      const current = byID(byID(store.state.bots, botID)?.watches ?? [], watchID)
      return current && current.version === version && ['watching','connecting'].includes(current.state) &&
        current.binding === byID(grants, id)?.binding && current.binding === digest(JSON.stringify(path))
    }
    return readResource(path, { clock, valid, signal:fetching.signal })
  }

  function arm() {
    if (closed || manual) return
    clearTimeout(alarm)
    const due = nextDeadline(store.state)
    if (!Number.isFinite(due)) return
    alarm = setTimeout(() => {
      try { runDue() }
      catch {
        onError('Reminder delivery failed. Retrying.')
        alarm = setTimeout(arm, 5000)
      }
    }, Math.min(60_000, Math.max(1, Math.ceil((due - clock()) * 1000))))
  }

  function runDue() {
    syncSources()
    const at = clock()
    if (!closed && nextDeadline(store.state) <= at) store.change(state => deliver(state, at, verified))
    arm()
  }

  // Cursors only retain counts. All other metadata is projected afresh.
  // A restart or an expired cursor is an ordinary full read, never a replay.
  const cursors = new Map()
  function assertAccess(actor) {
    if (actor.scope === 'worker' || !store.state.bots.some(bot => permitsBot(actor, bot.id))) {
      throw new Reject(401,'No available conversations on this device.')
    }
  }
  function view(cursor, actor = owner) {
    assertAccess(actor)
    computers.sync()
    const prefix = actor.id + '/'
    const base = cursors.get(prefix + cursor)
    const result = models.view(base)
    result.bots = result.bots.filter(bot => permitsBot(actor, bot.id))
    const key = prefix + result.workspaceID + ':' + result.revision
    if (!cursors.has(key)) {
      cursors.set(key, { revision: result.revision, counts: new Map(
        store.state.bots.filter(bot => permitsBot(actor, bot.id)).map(bot => [bot.id, bot.messages.length])) })
      if (cursors.size > 64) cursors.delete(cursors.keys().next().value)
    }
    tasks.project(result,actor)
    computers.project(result,actor)
    return result
  }

  function command(input, cursor, actor = owner) {
    if (closed) throw new Reject(503, 'Router is stopping.')
    if (!input || typeof input !== 'object' || Array.isArray(input) ||
        typeof input.requestID !== 'string' || !/^[A-Za-z0-9_-]{8,128}$/.test(input.requestID) ||
        Object.values(input).some(v => !['string', 'number'].includes(typeof v))) {
      throw new Reject(400, 'A command needs a unique request ID and simple fields.')
    }
    assertAccess(actor)
    if (actor.scope === 'read' || (actor.bots && (input.type === 'create' || !permitsBot(actor,input.botID)))) forbidden()
    syncSources()
    models.sync()
    tasks.sync()
    const id = actor === owner ? input.requestID : actor.id + '/' + input.requestID
    const fingerprint = digest(JSON.stringify(input, Object.keys(input).sort()))
    const receipt = store.receipt(id)
    let selectedID
    if (receipt) {
      if (receipt.fingerprint !== fingerprint) throw new Reject(409, 'This request ID was already used for another command.')
      selectedID = receipt.selectedID
    } else {
      const at = clock()
      const isTask = input.type === 'dispatch' || (input.type === 'control' && jobIn(store.state,input.botID,input.id))
      if (isTask && input.workspaceID !== store.state.workspaceID) throw new Reject(409, 'Workspace changed.')
      selectedID = store.change(next => isTask ? tasks.apply(next, input, actor, at)
        : applyCommand(next, input, at, models), { id, fingerprint })
      if (isTask) { tasks.sync(); tasks.wake() }
      arm()
      models.wake()
      reconcileWorkers()
      if (!manual && store.state.bots.some(b => b.watches.some(w => w.state === 'connecting'))) scheduleScan(0)
    }
    const response = view(cursor,actor)
    if (selectedID) response.selectedID = selectedID
    return response
  }

  // A scan never holds the SQLite writer while waiting for the filesystem.
  // Share reads across bots, but each bot owns its own grant and cursor.
  async function scan() {
    syncSources()
    const reads = new Map()
    for (const bot of store.state.bots) for (const watch of bot.watches) {
      if (!['connecting', 'watching'].includes(watch.state)) continue
      if (closed) return
      syncSources()
      const id = watch.sourceID
      // The scan may have awaited a different source before reaching this one.
      if (byID(byID(store.state.bots, bot.id).watches, watch.id)?.version !== watch.version) continue
      const resource = byID(grants, id)?.kind === 'mcp'
      if (resource && !manual && !reads.has(id) && watch.state === 'watching' && clock() < (nextRead.get(id) ?? 0)) continue
      if (!reads.has(id)) {
        if (resource) nextRead.set(id, clock() + 60)
        reads.set(id, readGranted(id, watch.id, watch.version, bot.id).catch(() => null))
      }
      let source = await reads.get(id)
      if (closed) return
      // Editors can replace the inode between stat and read. Allow one
      // stable retry without advancing the cursor or trusting partial bytes.
      if (!source && !resource) {
        await sleep(60)
        if (closed) return
        syncSources()
        if (byID(byID(store.state.bots, bot.id).watches, watch.id)?.version !== watch.version) continue
        source = await readGranted(id, watch.id, watch.version, bot.id).catch(() => null)
        if (closed) return
        reads.set(id, Promise.resolve(source))
      }
      syncSources()
      const live = byID(byID(store.state.bots, bot.id).watches, watch.id)
      if (!live || live.version !== watch.version || live.binding !== byID(grants, id)?.binding) continue
      const previous = live.cursor
      const at = clock()
      if (source) verified.set(live.id, { version:source.version, at })
      else verified.delete(live.id)
      // Quiet hours and bursts defer a single prompt. Re-read and recheck
      // access before publishing it. An obsolete signal is never replayed.
      const currentBot = byID(store.state.bots, bot.id)
      const quiet = quietUntil(currentBot, at) > at
      const muted = quiet || at < (live.nextPrompt ?? 0)
      if (live.state === 'watching' && source && previous?.version === source.version &&
          (muted || live.deferred == null) && !needsThresholdCheck(currentBot, live, at)) continue
      store.change(state => {
        const owner = byID(state.bots, bot.id)
        const current = byID(owner.watches, watch.id)
        if (!source || (previous && source.updatedAt < previous.updatedAt)) {
          sourceFailure(state, owner, current, at)
          return
        }
        current.state = 'watching'
        current.cursor = source
        current.version++
        evaluateThresholds(state, owner, current, source, at, quiet)
        if (!previous) return
        if (source.version !== previous.version) expireOffers(owner, current)
        const prior = current.deferred ?? previous.text
        const change = summarizeChange(prior, source.text)
        delete current.deferred
        if (!change?.important) return
        if (muted) {
          current.deferred = prior
          return
        }
        current.nextPrompt = at + 300
        const messageID = post(state, owner, id + ' changed · ' + timeOf(source.updatedAt) +
          '\n' + change.summary + '\nWould you like a brief?', at, {
          event: { id, version: source.version, updatedAt: source.updatedAt }
        })
        owner.offers.push({ id: randomUUID(), messageID, watchID: current.id, version: 1,
          state: 'open', sourceVersion: source.version })
      })
      reconcileWorkers()
    }
  }

  function refreshSources() {
    if (closed) return Promise.resolve()
    refresh ??= scan().finally(() => { refresh = undefined })
    return refresh
  }

  function scheduleScan(delay = interval) {
    clearTimeout(sweep)
    if (closed || manual || !store.state.bots.some(bot => bot.watches.some(w =>
      w.state === 'watching' || w.state === 'connecting'))) return
    sweep = setTimeout(async () => {
      try { await refreshSources() } catch { onError('Source check could not be committed.') }
      scheduleScan()
    }, delay)
  }

  function liveJob(task) {
    if (closed) return
    const bot = byID(store.state.bots, task.botID)
    const job = byID(bot.jobs, task.id)
    if (job?.state === 'running' && job.version === task.version) return { bot, job }
  }

  function reconcileWorkers() {
    for (const task of running.values()) if (!liveJob(task)) task.controller.abort()
    if (!manual && !closed && !pump && running.size < 2 && store.state.bots.some(b => b.jobs.some(j => j.state === 'queued'))) {
      // Yield before launching. A command returns its durable acceptance first.
      pump = setImmediate(() => {
        pump = undefined
        try { dispatch() } catch { onError('Could not claim a brief. Restart to retry.') }
      })
    }
  }

  async function execute(task, input) {
    const source = input.source
    const controller = task.controller
    let result, failure
    const checkSource = async () => {
      syncSources()
      if (!liveJob(task)) return false
      if (!source) return true
      const { bot, job } = liveJob(task)
      const watch = byID(bot.watches, job.watchID)
      const fresh = await readGranted(source.id, watch.id, watch.version, bot.id).catch(() => null)
      if (!fresh) failure = 'access'
      else if (fresh.version !== source.version) failure = 'changed'
      return !failure
    }
    try {
      const readable = await checkSource()
      syncSources()
      if (readable && liveJob(task)) {
        result = await worker({
          jobID: task.id, botID: task.botID, topic: task.topic, source,
          notes: input.notes.map(note => note.text)
        }, { signal: controller.signal })
        if (result?.jobID !== task.id || result?.botID !== task.botID ||
            typeof result?.text !== 'string' || !result.text.trim() || result.text.length > 4000) failure = 'invalid'
        if (!liveJob(task)) return
        await checkSource()
      }
    } catch { failure = 'worker' }

    syncSources()
    const live = liveJob(task)
    if (!live) return
    if (inputsKey(input) !== inputsKey(jobInputs(live.bot, live.job))) failure = 'changed'
    const at = clock()
    store.change(state => {
      const owner = byID(state.bots, task.botID)
      const job = byID(owner.jobs, task.id)
      job.version++
      if (failure === 'access') {
        sourceFailure(state, owner, byID(owner.watches, job.watchID), at)
        return
      }
      if (failure) {
        job.state = 'failed'
        const reason = failure === 'changed' ? 'The inputs changed while I was working. Try again with the latest notes.'
          : 'The specialist couldn’t complete this brief. You can retry here.'
        job.messageID = post(state, owner, job.topic + ' · ' + reason, at)
        return
      }
      job.state = 'completed'
      const briefSources = input.notes.map(note => note.index)
      job.messageID = post(state, owner, result.text, at, {
        briefSources,
        receipt: { jobID: job.id, botID: owner.id, attempt: job.attempt, completedAt: at,
          inputs: inputsKey(input), result: digest(result.text),
          source: source ? { id: source.id, version: source.version, updatedAt: source.updatedAt } : null }
      })
    })
  }

  function dispatch() {
    if (closed) return
    for (const bot of store.state.bots) for (const job of bot.jobs) {
      if (running.size >= 2) return
      if (job.state !== 'queued' || running.has(job.id)) continue
      const input = jobInputs(bot, job)
      const task = { id: job.id, topic: job.topic, botID: bot.id, version: job.version + 1, controller: new AbortController() }
      store.change(state => {
        const current = byID(byID(state.bots, bot.id).jobs, job.id)
        current.version++
        current.attempt++
        current.state = 'running'
      })
      running.set(job.id, task)
      task.promise = execute(task, input).catch(() => onError('Brief receipt could not be committed. Restart to retry.'))
        .finally(() => {
          running.delete(job.id)
          reconcileWorkers()
        })
    }
  }

  try {
    syncSources(true)
    models.start()
    tasks.start()
    runDue()
    scheduleScan(0)
    reconcileWorkers()
  } catch (error) {
    closed = true
    computers.close()
    tasks.close()
    models.close()
    store.close()
    throw error
  }

  return {
    get workspaceID() { return store.state.workspaceID },
    get revision() { syncSources(); models.sync(); tasks.sync(); computers.sync(); return store.state.revision },
    snapshot(cursor,actor) { syncSources(); models.sync(); tasks.sync(); return view(cursor,actor) },
    streams(actor = owner) {
      assertAccess(actor)
      const frame = models.streams()
      frame.replies = frame.replies.filter(r => permitsBot(actor, r.botID))
      return frame
    },
    assertAccess, workerRequest: tasks.workerRequest, dispatchTasks:tasks.dispatch,
    computerRequest: computers.request,
    command, runDue, refreshSources, dispatch,
    settled: () => Promise.all([closingTasks, closingModels, ...Array.from(running.values(), task => task.promise)]),
    close() {
      if (closed) return
      closed = true
      fetching.abort()
      computers.close()
      closingTasks = tasks.close()
      closingModels = models.close()
      clearTimeout(alarm)
      clearTimeout(sweep)
      clearImmediate(pump)
      for (const task of running.values()) task.controller.abort()
      store.close()
    }
  }
}
