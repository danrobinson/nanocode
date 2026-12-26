# Context windows

Codex and Claude report `payload.context_window` on `model.call.started`.
`AgentEvent::model_call_context_window()` returns the configured capacity in `tokens` and the
optional `auto_compact_token_limit`. A compaction threshold can be lower than the capacity.

Read `usage.input_tokens` on the matching completion for the size of that call's input.
This includes cached tokens. After compaction, the latest sample replaces the previous one.

Older producers may omit the field. A missing threshold leaves the capacity intact.
