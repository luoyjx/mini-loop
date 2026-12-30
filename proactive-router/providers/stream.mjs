export class ProviderError extends Error {
  constructor(code) {
    super('Model request failed (' + code + ').')
    this.code = code
  }
}

function check(value) {
  if (!value) throw new ProviderError('protocol')
}

// Decode UTF-8 incrementally. Network chunks can end anywhere, even in a
// multi-byte character or between CR and LF. Only SSE data fields feed JSON.
async function* events(body, signal) {
  const reader = body.getReader()
  const decoder = new TextDecoder('utf-8', { fatal: true })
  const cancel = () => { reader.cancel().catch(() => {}) }
  signal.addEventListener('abort', cancel, { once: true })
  let buffered = '', data = [], size = 0
  try {
    while (true) {
      signal.throwIfAborted()
      const { done, value } = await reader.read()
      if (done) return
      size += value.byteLength
      check(size <= 1024 * 1024)
      buffered += decoder.decode(value, { stream: true })
      let offset = 0
      for (;;) {
        const end = buffered.indexOf('\n', offset)
        if (end < 0) break
        const line = buffered.slice(offset, end).replace(/\r$/, '')
        offset = end + 1
        if (!line) {
          if (data.length) yield data.join('\n')
          data = []
        } else if (line.startsWith('data:')) {
          data.push(line.slice(5).trimStart())
        } else if (line === 'event: error') {
          throw new ProviderError('unavailable')
        }
      }
      buffered = buffered.slice(offset)
    }
  } finally {
    signal.removeEventListener('abort', cancel)
    cancel()
    reader.releaseLock()
  }
}

function count(value) {
  check(Number.isSafeInteger(value) && value >= 0 && value <= 10_000_000)
  return value
}

// The ledger expects total input inclusive of cached tokens. A missing
// final usage record means unknown cost and must never become a free call.
function usageFor(id, usage) {
  const unknown = { inputTokens: null, outputTokens: null, cachedTokens: null }
  if (!usage) return unknown
  let inputTokens, outputTokens, cachedTokens
  if (id === 'anthropic') {
    if (usage.input_tokens == null || usage.output_tokens == null) return unknown
    cachedTokens = count(usage.cache_read_input_tokens ?? 0)
    inputTokens = count(usage.input_tokens) + cachedTokens + count(usage.cache_creation_input_tokens ?? 0)
    outputTokens = count(usage.output_tokens)
  } else {
    if (usage.prompt_tokens == null || usage.completion_tokens == null) return unknown
    inputTokens = count(usage.prompt_tokens)
    outputTokens = count(usage.completion_tokens)
    cachedTokens = count(usage.prompt_tokens_details?.cached_tokens ?? usage.prompt_cache_hit_tokens ?? 0)
    // Some compatible APIs include thinking only in total_tokens.
    if (usage.total_tokens != null) outputTokens = Math.max(outputTokens, count(usage.total_tokens) - inputTokens)
    check(cachedTokens <= inputTokens)
  }
  if (!inputTokens || !outputTokens) return unknown
  return { inputTokens, outputTokens, cachedTokens }
}

function chatStream(append) {
  let finish, usage, model
  return data => {
    if (data === '[DONE]') {
      check(finish)
      return { model, usage, truncated: finish === 'length' }
    }
    const frame = JSON.parse(data)
    if (frame?.error) throw new ProviderError('unavailable')
    check(Array.isArray(frame?.choices) && frame.choices.length <= 1)
    model ??= frame.model
    if (frame.usage != null) usage = frame.usage
    const choice = frame.choices[0]
    if (!choice) {
      check(!frame.choices.length && frame.usage)
      return
    }
    check(!finish && (choice.index == null || choice.index === 0))
    if (choice.finish_reason != null) {
      finish = choice.finish_reason
      // A partial generation can incur charges even when it ends in a
      // refusal or network error. Reserve 'rejected' for HTTP rejections.
      check(finish === 'stop' || finish === 'length')
    }
    const delta = choice.delta
    check(delta != null || finish)
    if (delta != null) {
      check(typeof delta === 'object' && !Array.isArray(delta) && !delta.tool_calls && !delta.function_call)
      if (delta.content != null) append(delta.content)
    }
  }
}

function claudeStream(append) {
  let start, finish, usage, block, index = 0
  return data => {
    const frame = JSON.parse(data)
    switch (frame.type) {
      case 'ping': return
      case 'error': throw new ProviderError('unavailable')
      case 'message_start':
        check(!start && frame.message?.role === 'assistant')
        start = frame.message
        return
      case 'content_block_start':
        check(start && !finish && !block && frame.index === index)
        block = frame.content_block?.type
        check(['text', 'thinking', 'redacted_thinking'].includes(block))
        if (block === 'text') append(frame.content_block.text ?? '')
        return
      case 'content_block_delta':
        check(block && frame.index === index)
        if (block === 'text') {
          check(frame.delta?.type === 'text_delta')
          append(frame.delta.text)
        }
        return
      case 'content_block_stop':
        check(block && frame.index === index)
        index++
        block = null
        return
      case 'message_delta':
        check(start && !block)
        if (frame.usage) usage = { ...start.usage, output_tokens: null, ...usage, ...frame.usage }
        if (frame.delta?.stop_reason != null) {
          finish = frame.delta.stop_reason
          check(['end_turn', 'stop_sequence', 'max_tokens'].includes(finish))
        }
        return
      case 'message_stop':
        check(start && !block && finish)
        return { model: start.model, usage, truncated: finish === 'max_tokens' }
      default: throw new ProviderError('protocol')
    }
  }
}

export async function readReply(response, entry, signal, onText) {
  if (!response.body || !/^text\/event-stream(?:\s*;|$)/i.test(response.headers.get('content-type'))) {
    response.body?.cancel().catch(() => {})
    throw new ProviderError('protocol')
  }
  let text = '', highSurrogate = ''
  const append = delta => {
    check(typeof delta === 'string')
    delta = highSurrogate + delta
    check(text.length + delta.length <= 16000 && !delta.includes('\0'))
    // JSON can escape a single surrogate in each of two adjacent frames.
    // Keep partial UTF-16 out of snapshots consumed by native JSON decoders.
    highSurrogate = /[\uD800-\uDBFF]$/.test(delta) ? delta.slice(-1) : ''
    if (highSurrogate) delta = delta.slice(0, -1)
    check(delta.isWellFormed())
    if (delta) {
      text += delta
      onText(delta)
    }
  }
  const next = entry.id === 'anthropic' ? claudeStream(append) : chatStream(append)
  try {
    for await (const data of events(response.body, signal)) {
      signal.throwIfAborted()
      const end = next(data)
      if (!end) continue
      check(!highSurrogate && text.trim())
      const model = end.model ?? entry.model
      check(typeof model === 'string' && /^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$/.test(model))
      return { model, text, truncated: end.truncated, ...usageFor(entry.id, end.usage) }
    }
    throw new ProviderError('protocol')
  } catch (error) {
    if (error instanceof ProviderError) throw error
    throw new ProviderError('protocol')
  }
}
