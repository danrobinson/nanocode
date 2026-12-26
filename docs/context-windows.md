# Context windows

Codex, Claude and Antigravity report `payload.context_window` on `model.call.started`.
`AgentEvent::model_call_context_window()` returns the configured capacity in `tokens` and the
optional `auto_compact_token_limit`. A compaction threshold can be lower than the capacity:
Antigravity's Gemini models have a 1,048,576-token window and compact at 512,000. Pi emits no
`model.call.started` event, so it reports no window.

Read `usage.input_tokens` on the matching completion for the size of that call's input.
This includes cached tokens. After compaction, the latest sample replaces the previous one.

Older producers may omit the field. A missing threshold leaves the capacity intact.
