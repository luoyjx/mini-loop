import { test } from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { createServer } from 'node:http'
import { once } from 'node:events'
import { mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { setTimeout as sleep } from 'node:timers/promises'
import { startService } from './service.mjs'
import { publish } from './store.mjs'
import { providers, rates, streamReply } from './providers/index.mjs'

const targets = {
  openai: ['api.openai.com/v1/chat/completions', 'gpt-6-luna', 0.10, 0.50],
  gemini: ['generativelanguage.googleapis.com/v1beta/openai/chat/completions', 'gemini-3.5-flash-lite', 0.30, 2.50],
  deepseek: ['api.deepseek.com/chat/completions', 'deepseek-flash', 0.30, 1.20],
  qwen: ['dashscope-us.aliyuncs.com/compatible-mode/v1/chat/completions', 'qwen3.7-flash', 0.03, 0.13],
  glm: ['api.z.ai/api/paas/v4/chat/completions', 'glm-5.3-flash', 0.15, 0.50],
  anthropic: ['api.anthropic.com/v1/messages', 'claude-haiku-5-5', 0.10, 0.50]
}

const options = {
  provider: 'openai', key: 'fixture-secret', system: 'Short answers only.',
  messages: [{ role: 'user', content: 'Where are we?', extra: 'never transmitted' }]
}
const data = frame => 'data: ' + JSON.stringify(frame) + '\r\n\r\n'
const done = 'data: [DONE]\r\n\r\n'
const chunk = (delta, finish_reason = null, usage = null) => data({ choices: [{ delta, finish_reason }], usage })
const stop = chunk({}, 'stop') + done
const headers = { 'content-type': 'text/event-stream; charset=utf-8' }
const wire = value => new Response(value, { headers })
const receive = (value, extra) => streamReply({ ...options, ...extra, fetchImpl: async () => wire(value) })

function chat(id, model) {
  const usage = {
    prompt_tokens: 45, completion_tokens: 9, total_tokens: 54,
    ...(id === 'deepseek' ? { prompt_cache_hit_tokens: 12 } : { prompt_tokens_details: { cached_tokens: 12 } })
  }
  const response = ': keepalive\r\n\r\n' +
    data({ model, choices: [{ index: 0, delta: { role: 'assistant', reasoning_content: 'private' } }] }) +
    chunk({ content: 'Review ' }) + chunk({ content: '中' })
  // Some hosts include usage with the final choice. OpenAI sends it separately.
  if (id === 'deepseek' || id === 'glm') return response + chunk({}, 'stop', usage) + done
  return response + chunk({}, 'stop') + data({ choices: [], usage }) + done
}

const messageStart = data({ type: 'message_start', message: {
  model: 'claude-haiku-5-5', role: 'assistant',
  usage: { input_tokens: 33, cache_read_input_tokens: 12, output_tokens: 1 }
} })
const messageStop = data({ type: 'message_stop' })
const claude = 'event: message_start\n' + messageStart +
  data({ type: 'ping' }) +
  data({ type: 'content_block_start', index: 0, content_block: { type: 'thinking' } }) +
  data({ type: 'content_block_delta', index: 0, delta: { type: 'thinking_delta', thinking: 'private' } }) +
  data({ type: 'content_block_stop', index: 0 }) +
  data({ type: 'content_block_start', index: 1, content_block: { type: 'text', text: '' } }) +
  data({ type: 'content_block_delta', index: 1, delta: { type: 'text_delta', text: 'Review ' } }) +
  data({ type: 'content_block_delta', index: 1, delta: { type: 'text_delta', text: '中' } }) +
  data({ type: 'content_block_stop', index: 1 }) +
  data({ type: 'message_delta', delta: { stop_reason: 'end_turn' }, usage: { output_tokens: 9 } }) +
  messageStop

for (const [provider, [target, model, input, output]] of Object.entries(targets)) {
  test(provider + ' sends a bounded text-only request and normalizes UTF-8 SSE with cache usage', async () => {
    const calls = [], deltas = []
    const payload = provider === 'anthropic' ? claude : chat(provider, model)
    const reply = await streamReply({
      ...options, provider, maxTokens: 288, endpoint: 'https://example.invalid', tools: [{ name: 'doSomething' }],
      onText: delta => deltas.push(delta),
      fetchImpl: async (url, init) => {
        calls.push({ url, init })
        const bytes = new TextEncoder().encode(payload)
        let index = 0
        return wire(new ReadableStream({
          pull(controller) {
            if (index === bytes.length) controller.close()
            else controller.enqueue(bytes.slice(index, ++index))
          }
        }))
      }
    })
    assert.deepEqual(deltas, ['Review ', '中'])
    assert.deepEqual(reply, { text: 'Review 中', model, inputTokens: 45, outputTokens: 9, cachedTokens: 12, truncated: false })
    assert.equal(calls.length, 1)
    const [{ url, init }] = calls
    assert.equal(url, 'https://' + target)
    assert.equal(init.method, 'POST')
    assert.equal(init.redirect, 'error')
    assert.equal(init.credentials, 'omit')
    assert.equal(init.headers.accept, 'text/event-stream')
    assert(init.signal instanceof AbortSignal)
    assert.equal(init.body.includes('fixture-secret'), false)
    assert.equal(init.body.includes('never transmitted'), false)
    const request = JSON.parse(init.body)
    assert.equal(request.model, model)
    assert.equal(request.stream, true)
    assert.equal(request.tools, undefined)
    assert.equal(request.max_tokens ?? request.max_completion_tokens, 288)
    assert.deepEqual(request.messages.at(-1), { role: 'user', content: 'Where are we?' })
    if (provider === 'anthropic') {
      assert.equal(init.headers['x-api-key'], options.key)
      assert.equal(init.headers['anthropic-version'], '2026-10-21')
      assert.equal(init.headers.authorization, undefined)
      assert.equal(request.system, options.system)
      assert.equal(request.messages.length, 1)
      assert.equal(request.thinking.type, 'disabled')
    } else {
      assert.equal(init.headers.authorization, 'Bearer ' + options.key)
      assert.deepEqual(request.messages[0], { role: 'system', content: options.system })
      if (provider !== 'glm') assert.equal(request.stream_options.include_usage, true)
    }
    if (provider === 'openai') {
      assert.equal(request.reasoning_effort, 'none')
      assert.equal(request.store, false)
      assert.equal(request.max_completion_tokens, 288)
    }
    if (provider === 'glm') {
      assert.equal(request.reasoning_effort, 'low')
      assert.equal(request.stream_options, undefined)
      assert.equal(request.thinking, undefined)
    }
    if (provider === 'deepseek') assert.equal(request.thinking.type, 'disabled')
    if (provider === 'qwen') assert.equal(request.enable_thinking, false)
    if (provider === 'gemini') assert.equal(request.reasoning_effort, undefined)
    assert.equal(providers.find(row => row.id === provider).model, model)
    assert.equal(rates(provider).input, input)
    assert.equal(rates(provider).output, output)
    assert(rates(provider).cachedInput <= input)
  })
}

test('text streams before completion and the invoice is unknown without final usage', async () => {
  const start = Promise.withResolvers()
  let stream
  const reply = streamReply({
    ...options, onText: start.resolve,
    fetchImpl: async () => wire(new ReadableStream({ start(controller) { stream = controller } }))
  })
  stream.enqueue(Buffer.from(chunk({ content: 'Partial' })))
  assert.equal(await start.promise, 'Partial')
  stream.enqueue(Buffer.from(chunk({}, 'length') + done))
  const result = await reply
  assert.equal(result.truncated, true)
  assert.equal(result.inputTokens, null)
  assert.equal(result.outputTokens, null)
  const partial = await receive(claude.replace(',"usage":{"output_tokens":9}', ''), { provider: 'anthropic' })
  assert.equal(partial.outputTokens, null, 'initial output usage is provisional')
})

test('a provider snapshot and any extra reasoning reflected only in totals are retained', async () => {
  const reply = await receive(chat('gemini', 'gemini-3.5-flash-lite-001').replace('"total_tokens":54', '"total_tokens":59'))
  assert.equal(reply.model, 'gemini-3.5-flash-lite-001')
  assert.equal(reply.outputTokens, 14)
})

test('native readers never receive a lone UTF-16 surrogate from escaped deltas', async () => {
  const parts = []
  const stream = chunk({ content: 'OK\uD83D' }) + chunk({ content: '\uDC4D' }) + stop
  const reply = await receive(stream, { onText: text => parts.push(text) })
  assert.deepEqual(parts, ['OK', '👍'])
  assert.equal(reply.text, 'OK👍')
  await assert.rejects(receive(chunk({ content: 'OK\uD83D' }) + stop), { code: 'protocol' })
})

test('strict stream completion rejects malformed, incomplete, oversized or tool output', async () => {
  const answer = chunk({ content: 'Hello' })
  for (const stream of [
    answer, answer + done, answer + chunk({}, 'stop'), stop,
    'data: not-json\n\n' + answer + stop, Buffer.from([255, 254]),
    answer + chunk({ content: ['hello'] }) + stop, answer + chunk({ tool_calls: [{}] }) + stop,
    answer + chunk({ content: 'a'.repeat(16001) }) + stop,
    answer + ':' + 'x'.repeat(1024 * 1024) + '\n\n' + stop,
    answer + chunk({}, 'stop', { prompt_tokens: 1, prompt_cache_hit_tokens: 2, completion_tokens: 2 }) + done,
    answer + chunk({}, 'stop', { prompt_tokens: -1, completion_tokens: 2 }) + done
  ]) await assert.rejects(receive(stream), { code: 'protocol' })
  for (const reason of ['tool_calls', 'sensitive', 'network_error']) {
    await assert.rejects(receive(answer + chunk({}, reason) + done), { code: 'protocol' })
  }
  for (const stream of [messageStop, claude.replace(messageStop, ''), claude.replace('"index":1', '"index":4')]) {
    await assert.rejects(receive(stream, { provider: 'anthropic' }), { code: 'protocol' })
  }
})

test('HTTP errors, stream errors and fetch failures are sanitized and never retried', async () => {
  const secret = 'fixture-secret'
  const cases = [
    [() => { throw new Error(secret) }, 'unavailable'],
    [() => new Response(secret), 'protocol'],
    [() => wire(data({ error: secret })), 'unavailable'],
    ...[[302, 'rejected'], [401, 'auth'], [403, 'auth'], [429, 'rate_limit'], [500, 'unavailable'], [504, 'timeout']]
      .map(([status, code]) => [() => new Response(secret, { status }), code])
  ]
  for (const [make, code] of cases) {
    let count = 0
    await assert.rejects(streamReply({ ...options, fetchImpl: async () => { count++; return make() } }), error =>
      error.code === code && !String(error.stack).includes(secret) && !JSON.stringify(error).includes(secret))
    assert.equal(count, 1)
  }
})

test('abort cancels the reader even while an upstream stream is idle', async () => {
  const controller = new AbortController()
  const started = Promise.withResolvers()
  let canceled = false
  const result = streamReply({
    ...options, signal: controller.signal, onText: started.resolve,
    fetchImpl: async () => wire(new ReadableStream({
      start(stream) { stream.enqueue(Buffer.from(chunk({ content: 'Start' }))) },
      cancel() { canceled = true }
    }))
  })
  await started.promise
  controller.abort()
  await assert.rejects(result, { code: 'aborted' })
  assert.equal(canceled, true)
})

test('configuration errors and pre-canceled requests never attempt network I/O', async () => {
  let count = 0
  const fetchImpl = async () => { count++ }
  for (const override of [
    { provider: '__proto__' }, { provider: 'https://example.invalid' }, { key: '' }, { key: 'key\nheader' },
    { maxTokens: 63 }, { maxTokens: 2049 }, { messages: [{ role: 'tool', content: 'test' }] },
    { messages: [{ role: 'user', content: 'a'.repeat(132000) }] }
  ]) {
    await assert.rejects(streamReply({ ...options, ...override, fetchImpl }), { code: 'configuration' })
  }
  await assert.rejects(streamReply({ ...options, fetchImpl, signal: AbortSignal.abort() }), { code: 'aborted' })
  const signal = AbortSignal.abort(new DOMException('', 'TimeoutError'))
  await assert.rejects(streamReply({ ...options, fetchImpl, signal }), { code: 'timeout' })
  assert.equal(count, 0)
})

// Exercise both HTTP hops and the production SSE decoder together. Only the
// final network destination changes. The mock can never see a real credential.
test('six providers through the connected service, real loopback streams and durable receipts', async t => {
  const directory = mkdtempSync(join(tmpdir(), 'proactive-wire-'))
  const keys = Object.fromEntries(providers.map(p => [p.id, { key: 'synthetic-' + p.id }]))
  publish(join(directory, 'models.json'), JSON.stringify({
    providers: keys, defaultProvider: 'local', dailyBudgetUSD: 1, maxOutputTokens: 128
  }))
  const seen = []
  let gate
  const upstream = createServer(async (req, res) => {
    const chunks = []
    for await (const chunk of req) chunks.push(chunk)
    const body = JSON.parse(Buffer.concat(chunks))
    const id = providers.find(p => p.model === body.model)?.id
    seen.push({ id, apiKey: req.headers['x-api-key'] || req.headers.authorization, body })
    const payload = id === 'anthropic' ? claude : chat(id, body.model)
    const boundary = payload.indexOf('\r\n\r\n', payload.indexOf('Review ')) + 4
    res.writeHead(200, headers)
    res.write(payload.slice(0, boundary))
    await gate.promise
    res.end(payload.slice(boundary))
  })
  upstream.listen(0, '127.0.0.1')
  await once(upstream, 'listening')
  const service = await startService({
    directory, port: 0,
    streamReply: opts => streamReply({ ...opts, fetchImpl(url, options) {
      assert.equal(url, 'https://' + targets[opts.provider][0])
      return fetch('http://127.0.0.1:' + upstream.address().port, options)
    } })
  })
  t.after(async () => {
    gate?.resolve()
    await service.close()
    upstream.close()
    upstream.closeAllConnections()
    rmSync(directory, { recursive: true })
  })
  const { url, token } = JSON.parse(readFileSync(join(directory, 'connection.json')))
  const get = async (path, data) => {
    const response = await fetch(url + '/v1/' + path, {
      method: data ? 'POST' : 'GET', body: data && JSON.stringify(data),
      headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' }
    })
    assert.equal(response.status, 200)
    return response.json()
  }
  const { workspaceID } = await get('workspace')
  const send = fields => get('commands', {
    workspaceID, requestID: randomUUID(), botID: 'proactive', ...fields
  })
  const until = async (path, predicate) => {
    for (let i = 0; i < 150; i++) {
      const data = await get(path)
      if (predicate(data)) return data
      await sleep(10)
    }
    assert.fail('No expected update on ' + path)
  }
  let previousProvider = 'inherit'
  for (const { id, model } of providers) {
    gate = Promise.withResolvers()
    await send({ type: 'model', previousProvider, provider: id })
    const command = { type: 'send', requestID: randomUUID(), expectedProvider: id, text: 'Review this draft.' }
    await send(command)
    const frame = await until('streams', d => d.replies[0]?.text === 'Review ')
    assert.equal(frame.workspaceID, workspaceID)
    gate.resolve()
    const saved = await until('workspace', d => d.bots[0].messages.at(-1).modelInfo?.provider === id)
    const answer = saved.bots[0].messages.at(-1)
    assert.equal(answer.text, 'Review 中')
    assert.equal(answer.modelInfo.model, model)
    assert.equal(answer.modelInfo.inputTokens, 45)
    assert.equal(answer.modelInfo.outputTokens, 9)
    assert.ok(answer.modelInfo.costUSD > 0)
    assert.deepEqual(await send(command), saved)
    assert.doesNotMatch(JSON.stringify(saved), /synthetic-|private/)
    assert.equal(seen.at(-1).apiKey, (id === 'anthropic' ? '' : 'Bearer ') + keys[id].key)
    assert.equal(seen.at(-1).body.messages.filter(m => m.role === 'user').length, 1)
    previousProvider = id
  }
  assert.equal(seen.length, 6)
  assert.equal((await get('workspace')).models.usage.requests, 6)
})
