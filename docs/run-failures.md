# Run failures

Read `event.run_failure()?` in Rust or `payload.failure` on a `run.failed`
event. Other events and older payloads return `None`. The existing status,
error message and `RunTerminal` decoder are unchanged.

A 503 with an explicit retry veto can produce this payload fragment.

```json
{"failure":{"kind":"service_unavailable","provider_retryable":false}}
```

- `kind` describes the cause. Provider failures can report `auth`, `rate_limit`,
  `service_unavailable`, `request_rejected`, `context_window_exceeded`, `timeout`,
  `transport` or the fallback `provider`. Other kinds include `cancelled`,
  `interrupted`, `execution_policy` and `uncertain`. A replay with only an
  error string reports `unknown`. Some Pi failures also retain only an error
  string. Future kinds decode as `unknown`.
- `provider_retryable` is the backend's decision for the failed provider
  request. Respect `false` even on a 429 or 503. An absent field means the
  backend provided no decision.
- `retry_after_ms` is an optional wait in milliseconds, rounded up. Codex
  reports the time remaining at classification. Claude reports the original
  interval. A veto suppresses the delay.

A turn may already have executed tools or committed effects. Even when the
provider request is retryable, check execution state and budget before
resuming. Reconcile uncertain effects before issuing more work.
