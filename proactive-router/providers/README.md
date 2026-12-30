# Proactive model connections

The [Router](../README.md) sends authorized text to one configured provider. [The catalog](index.mjs) fixes the model, HTTPS destination and request parameters. No client request can supply a base URL, issue tool calls or select a fallback host. Credentials come from the Router’s private settings. The adapter reads no environment variables or workspace files.

## Short chat prices and request format

Reviewed on 2026-12-30. The numbers below are public USD estimates per million tokens for short prompts. Follow each provider name for the official price table. Only identified cache reads receive a discount. There is no explicit cache creation request.

| Provider and model | Input | Cached input | Output | Streaming request |
| --- | ---: | ---: | ---: | --- |
| [OpenAI](https://developers.openai.com/api/docs/pricing) `gpt-6-luna` | 0.10 | 0.01 | 0.50 | [Chat Completions](https://developers.openai.com/api/docs/models/gpt-6-luna) with `reasoning_effort=none`, `store=false` and `max_completion_tokens` |
| [Google](https://aistudio.google.com/docs/pricing#gemini-3.5-flash-lite) `gemini-3.5-flash-lite` | 0.30 | 0.03 | 2.50 | [OpenAI compatibility](https://aistudio.google.com/docs/openai) with `max_completion_tokens` and the model’s [default minimal thinking](https://aistudio.google.com/docs/thinking) |
| [DeepSeek](https://api-docs.deepseek.com/quick_start/pricing/) `deepseek-flash` | 0.30 | 0.006 | 1.20 | [Chat Completions](https://api-docs.deepseek.com/api/create-chat-completion/) with `thinking.type=disabled` and `max_tokens`. Usage arrives with the last choice. |
| [Alibaba Cloud](https://www.alibabacloud.com/help/en/model-studio/model-pricing) `qwen3.7-flash` | 0.03 | 0.006 | 0.13 | [Chat Completions](https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions/) with `enable_thinking=false`, `max_completion_tokens` and [implicit cache](https://www.alibabacloud.com/help/en/model-studio/context-cache) |
| [Z.ai](https://docs.z.ai/guides/overview/pricing) `glm-5.3-flash` | 0.15 | 0.03 | 0.50 | [International Chat Completions](https://docs.z.ai/api-reference/llm/chat-completion) with `max_tokens`. This model requires thinking. The adapter selects `reasoning_effort=low`. |
| [Anthropic](https://platform.claude.com/docs/en/models/haiku-5-5/overview) `claude-haiku-5-5` | 0.10 | 0.01 | 0.50 | [Messages](https://platform.claude.com/docs/en/build-with-claude/streaming) with [API version 2026-10-21](https://platform.claude.com/docs/en/api/migration-2026-10-21), `max_tokens` and [thinking disabled](https://platform.claude.com/docs/en/build-with-claude/effort) |

Use a Virginia-region Qwen key for a workspace configured with the **United States** deployment scope. The [Virginia endpoint](https://www.alibabacloud.com/help/en/model-studio/usa-virginia-global) also accepts workspaces configured for global inference. The Router cannot infer deployment scope from the key. The table uses the United States price for prompts up to 32K tokens. An endpoint name alone provides no data residency guarantee.

DeepSeek’s discounted off-peak rates are half the figures above. The Router uses peak rates for both reservation and estimates. Actual charges vary with provider-side caching, thinking, region, account terms and pricing changes.

## What reaches the conversation

- One request streams through Node’s built-in `fetch`. It refuses redirects, has a 45-second timeout and honors cancellation. No retry is performed by this adapter. A provider may have billed a request even if the stream failed.
- The default output limit is 512 tokens, configurable from 64 to 2,048. The parser caps total event traffic at 1 MiB and visible output at 16,000 UTF-16 code units. Only text deltas reach the conversation. Thinking blocks and reasoning fields stay out of it.
- [OpenAI-style streams](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create/) must include a valid finish reason and `[DONE]`. Claude must finish its content blocks, report a stop reason and emit `message_stop`. A token limit marks a reply as truncated. The adapter rejects unexpected tool output or missing termination.
- Usage includes billed reasoning when the provider reports it in total tokens. A stream without complete accounting returns unknown counts. The [usage ledger](../model-settings.mjs) keeps a conservative estimate. Never treat the initial Claude output count as a final invoice.

Run `node --test --test-concurrency=1 proactive-router/providers.test.mjs` from the repository root. The fixtures in [the test suite](../providers.test.mjs) use synthetic keys and in-memory streaming responses for all six hosts. They check request construction and response handling. Live model availability, regional permissions, latency and actual invoices require a provisioned account.
