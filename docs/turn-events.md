# Turn events

The SDK and `nanocode exec --json` share the same events. Existing readers can ignore optional
payload fields. A missing field means the producer did not supply it.

## Call charges

Codex, Claude and Antigravity attach `payload.billing` to `model.call.completed`. Read it in
Rust with `AgentEvent::model_call_billing()`. The service tier reflects the rate the backend
applied, including provider overrides. The existing `speed` field can describe the request.

```json
{
  "service_tier": "priority",
  "cost_status": "estimated_from_usage",
  "cost_nano_usd": 1680000000
}
```

Each amount covers one call. One dollar equals 1,000,000,000 nano-USD.

| Cost status | Meaning |
| --- | --- |
| `reported_by_provider` | The provider supplied the amount. Zero is a valid price. |
| `estimated_from_usage` | The backend applied its rates to the usage. |
| `unpriced` | The backend lacks a price. The amount is absent. |
| `usage_not_reported` | The backend lacks usage. The amount is absent. |

Scope `call_index` to the agent and turn. Keep calls marked `outside_turn_usage` separate.
A replay can repeat a call with a different event sequence. Record the charge once per key.
Use a stable caller scope when the event lacks a turn ID.

Treat call sums as provisional. A priced `run.completed` or `run.failed` replaces the turn sum
with `estimated_cost.usd`, an exact decimal string. Warmups can contribute to that total.
Keep charges outside the turn separate. An absent terminal price leaves the provisional sum
unsettled.

## Context limits

Codex and Claude report `payload.context_window` on `model.call.started`.
`AgentEvent::model_call_context_window()` returns the configured capacity in `tokens` and the
optional `auto_compact_token_limit`. A compaction threshold can be lower than the capacity.

Read `usage.input_tokens` on the matching completion for the size of that call's input.
This includes cached tokens. After compaction, use the latest sample instead of a running sum.

## Run failures

Read `payload.failure_kind` on `run.failed` with `AgentEvent::run_failure_kind()`.
Older producers can omit the field. Keep `run.error` notices separate from terminal outcomes.

| Category | Source |
| --- | --- |
| `auth`, `rate_limit`, `service_unavailable` | Credentials, limits or provider availability |
| `timeout`, `transport` | Request deadlines or transport failures |
| `request_rejected`, `context_window_exceeded` | Rejected requests or oversized contexts |
| `cancelled`, `interrupted` | Explicit cancellation or interruption |
| `execution_policy`, `uncertain` | Execution policy errors or some operations with unknown delivery |
| `provider`, `unknown` | Other provider errors or failures without a typed cause |

These categories describe the final error. No category guarantees a safe retry. Check the
durable record before repeating any operation with possible side effects. A replay that
preserves only an error message reports `unknown`.

## Cost ledger

Register the agent before recording its calls. `Step::from_model_call` in `nanocode-cost-fold`
converts a completion to a keyed step. It returns `Ok(None)` for other event types.
It requires a nonempty agent, turn ID and model, plus a call index.

```rust
if let Some(step) = Step::from_model_call(agent, &event)? {
    ledger.apply(CostEvent::Step(step))?;
}
```

Use a distinct agent key per session. Repeated steps return `Applied::Duplicate`.
The ledger rejects conflicting values under one key. Missing prices contribute an unpriced
step. The ledger counts cached input once. Reconcile terminal totals separately.
