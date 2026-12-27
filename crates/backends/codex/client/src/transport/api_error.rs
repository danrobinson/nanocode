use super::{RetryAfter, RetryReceipt};
use std::collections::HashMap;

use nanocode_http::layer::retry;
use nanocode_types::events::RunFailureKind;
use serde::Deserialize;

pub(super) fn retryable_api_error(event: &str) -> Option<(&'static str, Option<RetryAfter>)> {
    retryable_api_error_received(event, RetryReceipt::now())
}

pub(super) fn retryable_api_error_received(
    event: &str,
    received: RetryReceipt,
) -> Option<(&'static str, Option<RetryAfter>)> {
    let raw_event = event;
    let event: ApiErrorEnvelope = serde_json::from_str(event).ok()?;
    let error = event.error();
    let code = event.code();
    let discriminator = code.or_else(|| error.and_then(|error| error.kind.as_deref()));

    if event.is_terminal() || event.should_retry() == Some(false) {
        return None;
    }
    if event.event_type.as_deref() == Some("response.incomplete")
        && event.incomplete_reason() == Some("max_output_tokens")
    {
        if super::error::is_empty_incomplete_event(raw_event)
            || super::error::cut_output_event(raw_event).is_some()
        {
            return None;
        }
        return Some(("incomplete_max_output_tokens", None));
    }
    let server_delay = error
        .and_then(|error| error.retry_after)
        .and_then(|seconds| std::time::Duration::try_from_secs_f64(seconds).ok())
        .and_then(|delay| RetryAfter::from_delay_received(delay, received))
        .or_else(|| retry_after_header(&event.headers, received))
        .or_else(|| {
            error
                .and_then(|error| error.message.as_deref())
                .and_then(parse_try_again_delay)
                .and_then(|delay| RetryAfter::from_delay_received(delay, received))
        });
    let class = match (event.event_type.as_deref(), discriminator) {
        (Some("response.incomplete"), _) => "api_incomplete",
        (_, Some("server_is_overloaded" | "slow_down" | "policy_capacity_unavailable")) => {
            "api_overload"
        }
        (_, Some("rate_limit_exceeded")) => "api_rate_limit",
        (_, Some("turn_rate_limit_exceeded"))
            if !crate::sim::mutated(crate::sim::Mutation::TurnRateLimitUnclassified) =>
        {
            "api_rate_limit"
        }
        (_, Some("server_error" | "websocket_connection_limit_reached")) => "api_server",
        (Some("error" | "response.failed"), _)
            if event.status.is_some_and(retry::retryable_status) =>
        {
            match event.status {
                Some(429) => "api_rate_limit",
                Some(500..=599) => "api_server",
                _ => "api_error",
            }
        }
        (Some("response.failed" | "error"), _)
            if event.should_retry() == Some(true) || server_delay.is_some() =>
        {
            "api_failed"
        }
        _ => return None,
    };
    Some((class, server_delay))
}

pub(super) fn api_error_is_response_failure(event: &str) -> bool {
    serde_json::from_str::<ApiErrorEnvelope>(event)
        .ok()
        .is_some_and(|event| {
            matches!(
                event.event_type.as_deref(),
                Some("response.failed" | "error")
            )
        })
}

pub(super) fn api_error_code_message(event: &str) -> Option<(String, String)> {
    let event: ApiErrorEnvelope = serde_json::from_str(event).ok()?;
    let code = event
        .error()
        .and_then(|error| error.code.as_deref())
        .or(event.code.as_deref())?
        .to_owned();
    let message = event
        .error()
        .and_then(|error| error.message.as_deref())
        .or(event.detail.as_deref())?
        .to_owned();
    Some((code, message))
}

pub(super) fn failure(
    event: &str,
    status: Option<u16>,
) -> (RunFailureKind, Option<std::time::Duration>) {
    let fallback = status.map_or(RunFailureKind::Provider, RunFailureKind::from_http_status);
    let Ok(event) = serde_json::from_str::<ApiErrorEnvelope>(event) else {
        return (fallback, None);
    };
    if !crate::sim::mutated(crate::sim::Mutation::UsageLimitUnclassified)
        && event.matches_code(is_usage_limit)
    {
        return (RunFailureKind::UsageLimit, event.limit_reset());
    }
    if status.is_some() {
        return (fallback, None);
    }
    let kind = match event.code().or_else(|| event.error()?.kind.as_deref()) {
        Some("rate_limit_exceeded" | "turn_rate_limit_exceeded") => RunFailureKind::RateLimit,
        Some(
            "server_is_overloaded"
            | "slow_down"
            | "policy_capacity_unavailable"
            | "server_error"
            | "websocket_connection_limit_reached",
        ) => RunFailureKind::ServiceUnavailable,
        Some("context_length_exceeded") => RunFailureKind::ContextWindowExceeded,
        Some("invalid_api_key" | "authentication_error") => RunFailureKind::Auth,
        Some("invalid_request_error") => RunFailureKind::RequestRejected,
        _ => event
            .status
            .map_or(RunFailureKind::Provider, RunFailureKind::from_http_status),
    };
    (kind, None)
}

pub(super) fn api_error_status(event: &str) -> Option<u16> {
    serde_json::from_str::<ApiErrorEnvelope>(event).ok()?.status
}

pub(super) fn api_error_has_code(event: &str, expected: &str) -> bool {
    let Ok(event) = serde_json::from_str::<ApiErrorEnvelope>(event) else {
        return false;
    };
    event.code() == Some(expected)
}

pub(super) fn api_error_is_content_filter(event: &str) -> bool {
    serde_json::from_str::<ApiErrorEnvelope>(event)
        .ok()
        .is_some_and(|event| event.is_content_filter())
}

pub(super) fn api_error_throttle(event: &str) -> Option<Option<std::time::Duration>> {
    let event: ApiErrorEnvelope = serde_json::from_str(event).ok()?;
    let error = event.error();
    let throttled = [event.code(), error.and_then(|error| error.kind.as_deref())]
        .into_iter()
        .flatten()
        .any(|code| {
            matches!(
                code,
                "usage_limit_reached" | "rate_limit_exceeded" | "insufficient_quota"
            )
        });
    throttled.then(|| event.limit_reset())
}

pub(super) fn http_429_reset(body: &str) -> Option<std::time::Duration> {
    serde_json::from_str::<ApiErrorEnvelope>(body)
        .ok()?
        .limit_reset()
}

fn is_usage_limit(code: &str) -> bool {
    matches!(
        code,
        "usage_limit_reached"
            | "insufficient_quota"
            | "credit_balance_exhausted"
            | "api_key_spend_limit_exceeded"
            | "project_spend_limit_exceeded"
            | "organization_spend_limit_exceeded"
    )
}

pub(super) fn api_error_is_connection_expired(event: &str) -> bool {
    let Ok(event) = serde_json::from_str::<ApiErrorEnvelope>(event) else {
        return false;
    };
    event.event_type.as_deref() == Some("error")
        && !event.is_terminal()
        && event.code() == Some("websocket_connection_limit_reached")
}

pub(super) fn invalid_tool_schema_path(event: &str) -> Option<Vec<usize>> {
    let event: ApiErrorEnvelope = serde_json::from_str(event).ok()?;
    let (code, param) = if event.code.is_some() {
        (event.code.as_deref(), event.param.as_deref())
    } else {
        let error = event.error()?;
        (error.code.as_deref(), error.param.as_deref())
    };
    if code != Some("invalid_function_parameters") {
        return None;
    }
    let (input, mut rest) = path_index(param?.strip_prefix("input[")?)?;
    let mut indices = vec![input];
    while let Some(suffix) = rest.strip_prefix(".tools[") {
        let (index, suffix) = path_index(suffix)?;
        indices.push(index);
        rest = suffix;
    }
    let suffix = rest.strip_prefix(".parameters")?;
    (indices.len() >= 2
        && (suffix.is_empty() || suffix.starts_with('.') || suffix.starts_with('[')))
    .then_some(indices)
}

fn path_index(path: &str) -> Option<(usize, &str)> {
    let (index, rest) = path.split_once(']')?;
    if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((index.parse().ok()?, rest))
}

pub(super) fn api_error_is_checkpoint_missing(event: &str) -> bool {
    let Ok(event) = serde_json::from_str::<ApiErrorEnvelope>(event) else {
        return false;
    };
    let Some(error) = event.error() else {
        return false;
    };
    if error.code.as_deref() == Some("previous_response_not_found") {
        return true;
    }
    error.kind.as_deref() == Some("invalid_request_error")
        && error
            .message
            .as_deref()
            .is_some_and(|message| message.eq_ignore_ascii_case("Invalid `previous_response_id`."))
}

pub(super) fn is_terminal_response_failure(code: &str) -> bool {
    matches!(
        code,
        "context_length_exceeded"
            | "usage_not_included"
            | "flex_unavailable"
            | "content_policy_violation"
            | "inference_hook_denied"
            | "budget_reached"
            | "model_not_found"
            | "invalid_access_program"
            | "unsupported_access_program"
            | "access_program_not_enabled"
            | "cyber_policy"
            | "misalignment_policy_violation"
            | "invalid_prompt"
            | "bio_policy"
    ) || is_usage_limit(code)
}

pub(super) fn api_error_is_terminal(event: &str) -> bool {
    serde_json::from_str::<ApiErrorEnvelope>(event)
        .ok()
        .is_some_and(|event| event.is_terminal())
}

fn upstream_client_error(detail: &str) -> bool {
    detail
        .split_once(": ")
        .filter(|(code, _)| !code.is_empty() && code.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|(_, upstream)| serde_json::from_str::<UpstreamError>(upstream).ok())
        .is_some_and(|upstream| {
            matches!(upstream.code, 400..=499) && !retry::retryable_status(upstream.code)
        })
}

fn retry_after_header(
    headers: &HashMap<String, RetryAfterValue>,
    received: RetryReceipt,
) -> Option<RetryAfter> {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("retry-after"))
        .and_then(|(_, value)| match value {
            RetryAfterValue::Number(seconds) => std::time::Duration::try_from_secs_f64(*seconds)
                .ok()
                .and_then(|delay| RetryAfter::from_delay_received(delay, received)),
            RetryAfterValue::String(value) => RetryAfter::from_header_received(value, received),
        })
}

fn parse_try_again_delay(message: &str) -> Option<std::time::Duration> {
    let lower = message.to_ascii_lowercase();
    let (_, rest) = lower.split_once("try again in ")?;
    let rest = rest.trim_start();
    let end = rest
        .find(|ch: char| !(ch.is_ascii_digit() || ch == '.'))
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let amount: f64 = rest[..end].parse().ok()?;
    if !amount.is_finite() || amount < 0.0 {
        return None;
    }
    let unit = rest[end..].trim_start();
    if unit.starts_with("ms") || unit.starts_with("millisecond") {
        std::time::Duration::try_from_secs_f64(amount / 1000.0).ok()
    } else if unit.starts_with("min") {
        std::time::Duration::try_from_secs_f64(amount * 60.0).ok()
    } else if unit.starts_with('s') {
        std::time::Duration::try_from_secs_f64(amount).ok()
    } else {
        None
    }
}

#[derive(Deserialize)]
struct ApiErrorEnvelope {
    #[serde(default, rename = "type")]
    event_type: Option<Box<str>>,
    #[serde(default, alias = "status_code")]
    status: Option<u16>,
    #[serde(default)]
    code: Option<Box<str>>,
    #[serde(default)]
    detail: Option<Box<str>>,
    #[serde(default)]
    param: Option<Box<str>>,
    #[serde(default)]
    error: Option<ApiErrorDetail>,
    #[serde(default)]
    response: Option<ApiErrorResponse>,
    #[serde(default)]
    headers: HashMap<String, RetryAfterValue>,
    #[serde(default)]
    resets_in_seconds: serde_json::Value,
    #[serde(default)]
    resets_at: serde_json::Value,
}

impl ApiErrorEnvelope {
    fn should_retry(&self) -> Option<bool> {
        self.headers.iter().find_map(|(name, value)| {
            if !name.eq_ignore_ascii_case("x-should-retry") {
                return None;
            }
            match value {
                RetryAfterValue::String(value) if value.eq_ignore_ascii_case("true") => Some(true),
                RetryAfterValue::String(value) if value.eq_ignore_ascii_case("false") => {
                    Some(false)
                }
                _ => None,
            }
        })
    }

    fn details(&self) -> impl Iterator<Item = &ApiErrorDetail> {
        self.error.iter().chain(
            self.response
                .iter()
                .filter_map(|response| response.error.as_ref()),
        )
    }

    fn matching_detail(&self, matches: fn(&str) -> bool) -> Option<&ApiErrorDetail> {
        self.details().find(|error| {
            [error.code.as_deref(), error.kind.as_deref()]
                .into_iter()
                .flatten()
                .any(matches)
        })
    }

    fn matches_code(&self, matches: fn(&str) -> bool) -> bool {
        [self.code.as_deref(), self.event_type.as_deref()]
            .into_iter()
            .flatten()
            .any(matches)
            || self.matching_detail(matches).is_some()
    }

    fn limit_reset(&self) -> Option<std::time::Duration> {
        self.matching_detail(is_usage_limit)
            .or_else(|| self.error())
            .and_then(|error| limit_reset(&error.resets_in_seconds, &error.resets_at))
            .or_else(|| limit_reset(&self.resets_in_seconds, &self.resets_at))
    }

    fn is_terminal(&self) -> bool {
        self.is_content_filter()
            || self.matches_code(is_terminal_response_failure)
            || self.detail.as_deref().is_some_and(upstream_client_error)
            || self
                .details()
                .filter_map(|error| error.message.as_deref())
                .any(upstream_client_error)
    }

    fn error(&self) -> Option<&ApiErrorDetail> {
        self.details().next()
    }

    fn code(&self) -> Option<&str> {
        self.code
            .as_deref()
            .or_else(|| self.error().and_then(|error| error.code.as_deref()))
    }

    fn incomplete_reason(&self) -> Option<&str> {
        self.response
            .as_ref()?
            .incomplete_details
            .as_ref()?
            .reason
            .as_deref()
    }

    fn is_content_filter(&self) -> bool {
        self.event_type.as_deref() == Some("response.incomplete")
            && self.incomplete_reason() == Some("content_filter")
    }
}

#[derive(Deserialize)]
struct ApiErrorResponse {
    #[serde(default)]
    error: Option<ApiErrorDetail>,
    #[serde(default)]
    incomplete_details: Option<ApiIncompleteDetails>,
}

#[derive(Deserialize)]
struct ApiIncompleteDetails {
    #[serde(default)]
    reason: Option<Box<str>>,
}

#[derive(Deserialize)]
struct ApiErrorDetail {
    #[serde(default, rename = "type")]
    kind: Option<Box<str>>,
    #[serde(default)]
    code: Option<Box<str>>,
    #[serde(default)]
    param: Option<Box<str>>,
    #[serde(default)]
    message: Option<Box<str>>,
    #[serde(default)]
    retry_after: Option<f64>,
    #[serde(default)]
    resets_in_seconds: serde_json::Value,
    #[serde(default)]
    resets_at: serde_json::Value,
}

fn limit_reset(
    seconds: &serde_json::Value,
    timestamp: &serde_json::Value,
) -> Option<std::time::Duration> {
    let millis = |value: &serde_json::Value| {
        u64::try_from(std::time::Duration::from_secs(value.as_u64()?).as_millis()).ok()
    };
    let now = nanocode_platform::unix_millis();
    millis(seconds)
        .filter(|delay| now.checked_add(*delay).is_some())
        .or_else(|| millis(timestamp)?.checked_sub(now))
        .map(std::time::Duration::from_millis)
}

#[derive(Deserialize)]
struct UpstreamError {
    code: u16,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RetryAfterValue {
    Number(f64),
    String(Box<str>),
}
