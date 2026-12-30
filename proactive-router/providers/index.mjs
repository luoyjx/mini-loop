import { ProviderError, readReply } from './stream.mjs'

// Only an ID crosses the workspace boundary. A request cannot supply an
// endpoint, headers, tools, model override or deployment configuration.
const catalog = [
  {
    id: 'openai', name: 'OpenAI', model: 'gpt-6-luna', env: 'OPENAI_API_KEY',
    region: 'OpenAI API', url: 'https://api.openai.com/v1/chat/completions',
    price: { input: 0.10, cachedInput: 0.01, output: 0.50 }
  },
  {
    id: 'gemini', name: 'Google', model: 'gemini-3.5-flash-lite', env: 'GEMINI_API_KEY',
    region: 'Gemini API', url: 'https://generativelanguage.googleapis.com/v1beta/openai/chat/completions',
    price: { input: 0.30, cachedInput: 0.03, output: 2.50 }
  },
  {
    id: 'deepseek', name: 'DeepSeek', model: 'deepseek-flash', env: 'DEEPSEEK_API_KEY',
    region: 'DeepSeek API', url: 'https://api.deepseek.com/chat/completions',
    price: { input: 0.30, cachedInput: 0.006, output: 1.20 }
  },
  {
    id: 'qwen', name: 'Alibaba Cloud', model: 'qwen3.7-flash', env: 'DASHSCOPE_API_KEY',
    region: 'Virginia endpoint', url: 'https://dashscope-us.aliyuncs.com/compatible-mode/v1/chat/completions',
    price: { input: 0.03, cachedInput: 0.006, output: 0.13 }
  },
  {
    id: 'glm', name: 'Z.ai', model: 'glm-5.3-flash', env: 'ZAI_API_KEY',
    region: 'Z.ai International', url: 'https://api.z.ai/api/paas/v4/chat/completions',
    price: { input: 0.15, cachedInput: 0.03, output: 0.50 }
  },
  {
    id: 'anthropic', name: 'Anthropic', model: 'claude-haiku-5-5', env: 'ANTHROPIC_API_KEY',
    region: 'Claude API', url: 'https://api.anthropic.com/v1/messages',
    price: { input: 0.10, cachedInput: 0.01, output: 0.50 }
  }
]

export const providers = Object.freeze(catalog.map(({ id, name, model, env, region }) =>
  Object.freeze({ id, name, model, env, region })))

function lookup(id) {
  const entry = catalog.find(row => row.id === id)
  if (!entry) throw new ProviderError('configuration')
  return entry
}

// USD per million tokens for bounded, short requests. Always budget at
// DeepSeek's peak rate because the actual bill depends on server time.
export function rates(id) {
  return { ...lookup(id).price }
}

function request({ id, model }, key, system, history, maxTokens) {
  if (typeof key !== 'string' || !/^[\x21-\x7e]{1,2048}$/.test(key) ||
      !Number.isInteger(maxTokens) || maxTokens < 64 || maxTokens > 2048 ||
      typeof system !== 'string' || !Array.isArray(history) || !history.length || history.length > 128) {
    throw new ProviderError('configuration')
  }
  const messages = history.map(message => {
    if (!['user', 'assistant'].includes(message?.role) ||
        typeof message.content !== 'string' || !message.content.trim()) throw new ProviderError('configuration')
    return { role: message.role, content: message.content }
  })
  const headers = { 'content-type': 'application/json', accept: 'text/event-stream' }
  const body = { model, stream: true, messages }
  if (id === 'anthropic') {
    headers['x-api-key'] = key
    headers['anthropic-version'] = '2026-10-21'
    if (system) body.system = system
    body.thinking = { type: 'disabled' }
    body.max_tokens = maxTokens
  } else {
    headers.authorization = 'Bearer ' + key
    if (system) messages.unshift({ role: 'system', content: system })
    if (id !== 'glm') body.stream_options = { include_usage: true }
    if (id === 'deepseek' || id === 'glm') body.max_tokens = maxTokens
    else body.max_completion_tokens = maxTokens
    switch (id) {
      case 'openai':
        body.reasoning_effort = 'none'
        body.store = false
        break
      case 'deepseek': body.thinking = { type: 'disabled' }; break
      case 'glm': body.reasoning_effort = 'low'; break
      case 'qwen': body.enable_thinking = false; break
      // Gemini 3.5 Flash-Lite defaults to minimal thinking.
    }
  }
  const encoded = JSON.stringify(body)
  if (Buffer.byteLength(encoded) > 131072) throw new ProviderError('configuration')
  return { method: 'POST', headers, body: encoded, redirect: 'error', credentials: 'omit' }
}

function statusCode(status) {
  if (status === 401 || status === 403) return 'auth'
  if (status === 429) return 'rate_limit'
  if (status === 408 || status === 504) return 'timeout'
  return status >= 500 ? 'unavailable' : 'rejected'
}

// One call, no automatic retries. Neither fetch exceptions nor provider
// error bodies can be returned to the bot, logs or usage ledger.
export async function streamReply({
  provider, key, messages, system = '', maxTokens = 512, signal,
  onText = () => {}, fetchImpl = fetch
}) {
  const entry = lookup(provider)
  const options = request(entry, key, system, messages, maxTokens)
  const timeout = AbortSignal.timeout(45000)
  const active = signal ? AbortSignal.any([signal, timeout]) : timeout
  try {
    active.throwIfAborted()
    const response = await fetchImpl(entry.url, { ...options, signal: active })
    if (!response.ok) {
      response.body?.cancel().catch(() => {})
      throw new ProviderError(statusCode(response.status))
    }
    const reply = await readReply(response, entry, active, onText)
    active.throwIfAborted()
    return reply
  } catch (error) {
    if (active.aborted) throw new ProviderError(active.reason?.name === 'TimeoutError' ? 'timeout' : 'aborted')
    if (error instanceof ProviderError) throw error
    throw new ProviderError('unavailable')
  }
}
