//! Which provider failures pass on their own, and how long a run waits before it asks
//! the failed step again (`aura_persistence_v2::model::transient_retry`). Decided by the
//! transport's own fields, never by message text.
use std::time::Duration;

use aura_domain_common::{AgentRunId, ModelStepId};
use aura_model_domain::{ModelFailureCategory, ModelRetryClass, NormalizedModelFailure};
use aura_model_transport::ModelCancellationToken;

/// Steps asked again in a row before the turn stops and says why.
pub(super) const MAX_RETRIES: u32 = 2;

/// Steps a sub-agent asks again in a row after its provider limited the rate: several
/// sub-agents send to the same provider at once, and none of them has a user watching it.
pub(super) const RATE_LIMIT_RETRIES: u32 = 4;

/// The longest a provider's own Retry-After is waited out.
const RETRY_AFTER_MAX: Duration = Duration::from_secs(300);

/// Codes a provider or its gateway sends for a failure that passes on its own.
const PASSING: &[&str] = &[
    "server_is_overloaded",
    "overloaded_error",
    "service_unavailable",
    "server_error",
    "internal_server_error",
    "request_timeout",
];

/// Only known service or stream failures warrant delaying the next optional
/// summary. A local size, validation or authorization failure has a different remedy.
pub(super) fn summary_outage(code: &str) -> bool {
    PASSING.contains(&code)
        || matches!(
            code,
            "model_transport_firstevent_timeout"
                | aura_persistence_v2::model::transient_retry::STREAM_IDLE
                | "model_transport_total_timeout"
        )
}

/// Whether the provider failed the step for a reason that passes on its own.
pub(super) fn passing(failure: &NormalizedModelFailure) -> bool {
    if failure.partial_output_ref.is_some() {
        return false;
    }
    match failure.category {
        ModelFailureCategory::StreamInterrupted => true,
        ModelFailureCategory::Transport => {
            matches!(failure.retry_class, ModelRetryClass::TransparentRetry { .. })
        }
        ModelFailureCategory::Protocol => {
            PASSING.contains(&failure.code.as_str())
                || failure.provider_status.is_some_and(|status| status == 408 || status >= 500)
        }
        _ => false,
    }
}

/// Whether a step retry triggered after `asked_again_after` should send a single attempt per step
/// so transport/5xx outages follow a monotonic backoff schedule instead of multiplying attempts.
pub(super) fn is_step_retry_single_attempt(asked_again_after: Option<&str>) -> bool {
    match asked_again_after {
        Some(code) => !matches!(
            code,
            aura_persistence_v2::model::transient_retry::STREAM_IDLE
                | "model_reasoning_loop"
                | aura_model_transport::LEAKED_TOOL_MARKUP
                | "model_transport_total_timeout"
        ),
        None => false,
    }
}

/// Human-safe concise Chinese label describing why an automatic retry is happening.
pub(super) fn retry_reason_label(failure: &NormalizedModelFailure) -> &'static str {
    if rate_limited(failure) {
        if PASSING.contains(&failure.code.as_str()) {
            "模型服务繁忙（过载/限流）"
        } else {
            "请求频率受限"
        }
    } else if failure.category == ModelFailureCategory::StreamInterrupted {
        "响应流中途中断"
    } else if failure.provider_status.is_some_and(|status| status == 408 || status >= 500) {
        "模型服务暂时不可用"
    } else {
        "连接模型服务波动"
    }
}

/// User-facing `(next_attempt, max_attempts)` pair for a step-level retry wait.
pub(super) fn display_attempt_progress(
    streak: u32,
    limit: u32,
    failure: &NormalizedModelFailure,
) -> (u32, u32) {
    if matches!(failure.retry_class, ModelRetryClass::TransparentRetry { .. })
        && matches!(
            failure.category,
            ModelFailureCategory::Transport | ModelFailureCategory::RateLimit
        )
    {
        let base = aura_model_transport::MAX_TRANSPORT_ATTEMPTS;
        (base.saturating_add(streak).saturating_add(1), base.saturating_add(limit))
    } else {
        (streak.saturating_add(1), limit)
    }
}

/// Whether the provider refused the step for its rate of requests (not for quota or balance).
pub(super) fn rate_limited(failure: &NormalizedModelFailure) -> bool {
    failure.category == ModelFailureCategory::RateLimit
}

/// Whether the provider refused the step for a retryable rate limit or overload (never quota).
pub(super) fn retryable_rate_limited(failure: &NormalizedModelFailure) -> bool {
    failure.partial_output_ref.is_none()
        && rate_limited(failure)
        && matches!(failure.retry_class, ModelRetryClass::TransparentRetry { .. })
}

/// How many steps in a row the run asks again after `failure`; none when it does not.
pub(super) fn retries(failure: &NormalizedModelFailure, sub_agent: bool) -> Option<u32> {
    if passing(failure) {
        return Some(MAX_RETRIES);
    }
    retryable_rate_limited(failure).then_some(if sub_agent {
        RATE_LIMIT_RETRIES
    } else {
        MAX_RETRIES
    })
}

/// Computes how long the run waits before asking again after `streak` earlier retries.
pub(super) fn wait_duration(streak: u32, failure: &NormalizedModelFailure) -> Duration {
    if cfg!(any(test, feature = "test-hooks")) {
        Duration::from_millis(50)
    } else if rate_limited(failure) {
        let schedule = Duration::from_secs(15 << streak.min(3));
        match failure.retry_class {
            ModelRetryClass::TransparentRetry { retry_after_ms: Some(after) } => {
                Duration::from_millis(after).min(RETRY_AFTER_MAX).max(schedule)
            }
            _ => schedule,
        }
    } else if failure.code == aura_model_transport::LEAKED_TOOL_MARKUP {
        Duration::from_secs(if streak == 0 { 1 } else { 3 })
    } else {
        Duration::from_secs(if streak == 0 { 5 } else { 20 })
    }
}

/// Waits before asking again after `streak` earlier retries; a stop ends the wait at once. A
/// rate limit is waited out longer each time, or for the provider's own Retry-After.
pub(super) async fn wait(
    streak: u32,
    failure: &NormalizedModelFailure,
    cancel: &ModelCancellationToken,
) {
    let delay = wait_duration(streak, failure);
    tokio::select! {
        () = tokio::time::sleep(delay) => {}
        () = cancel.cancelled() => {}
    }
}

/// One line in Core's log for each step asked again: the conversation keeps only the answer that
/// came after it, so this line is what tells later which failure it was. The provider's request id
/// matches the gateway's own records; nothing the model or the provider wrote is in the line.
/// `streak` is how many steps in a row were asked again before this one, or none when the step
/// goes to a backup connection instead.
pub(super) fn log_asked_again(
    run_id: AgentRunId,
    step: ModelStepId,
    failure: &NormalizedModelFailure,
    streak: Option<u32>,
) {
    aura_core_base::append_core_log(
        "model.step_asked_again",
        serde_json::json!({
            "agent_run_id": run_id,
            "model_step_id": step,
            "code": failure.code,
            "category": failure.category,
            "provider_status": failure.provider_status,
            "provider_request_id": failure.provider_request_id,
            "transport_attempt_id": failure.transport_attempt_id,
            "streak": streak,
            "backup_connection": streak.is_none(),
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_domain_common::ArtifactId;

    fn failure(
        category: ModelFailureCategory,
        code: &str,
        status: Option<u16>,
        retryable: bool,
    ) -> NormalizedModelFailure {
        NormalizedModelFailure {
            category,
            code: code.to_owned(),
            message: "synthetic".to_owned(),
            retry_class: if retryable {
                ModelRetryClass::TransparentRetry { retry_after_ms: None }
            } else {
                ModelRetryClass::NotRetryable
            },
            provider_status: status,
            provider_request_id: None,
            provider_error_ref: None,
            partial_output_ref: None,
            transport_attempt_id: None,
        }
    }

    #[test]
    fn transport_503_408_timeouts_and_disconnects_are_passing_while_hard_errors_are_not() {
        assert!(passing(&failure(
            ModelFailureCategory::Transport,
            "server_error",
            Some(503),
            true
        )));
        assert!(passing(&failure(
            ModelFailureCategory::Transport,
            "request_timeout",
            Some(408),
            true
        )));
        assert!(passing(&failure(
            ModelFailureCategory::Transport,
            "model_transport_failed",
            None,
            true
        )));
        assert!(passing(&failure(
            ModelFailureCategory::StreamInterrupted,
            "model_transport_failed",
            None,
            false
        )));

        assert!(!passing(&failure(
            ModelFailureCategory::Transport,
            "transport.request_too_large",
            None,
            false
        )));
        assert!(!passing(&failure(
            ModelFailureCategory::Transport,
            "model_transport_failed",
            None,
            false
        )));
        let mut with_partial =
            failure(ModelFailureCategory::Transport, "server_error", Some(503), true);
        with_partial.partial_output_ref = Some(ArtifactId::new());
        assert!(!passing(&with_partial));
    }

    #[test]
    fn step_retry_single_attempt_and_display_progress_match_transport_schedule() {
        assert!(is_step_retry_single_attempt(Some("model_transport_failed")));
        assert!(is_step_retry_single_attempt(Some("server_error")));
        assert!(!is_step_retry_single_attempt(Some(
            aura_persistence_v2::model::transient_retry::STREAM_IDLE
        )));
        assert!(!is_step_retry_single_attempt(None));

        let transport_err =
            failure(ModelFailureCategory::Transport, "model_transport_failed", None, true);
        assert_eq!(display_attempt_progress(0, 2, &transport_err), (4, 5));
        assert_eq!(display_attempt_progress(1, 2, &transport_err), (5, 5));
        assert_eq!(retry_reason_label(&transport_err), "连接模型服务波动");

        let server_err = failure(ModelFailureCategory::Transport, "server_error", Some(503), true);
        assert_eq!(retry_reason_label(&server_err), "模型服务暂时不可用");
    }

    #[test]
    fn retryable_429_rate_limit_retries_for_parent_and_sub_agent_with_overload_label() {
        let mut overloaded_429 =
            failure(ModelFailureCategory::RateLimit, "server_error", Some(429), true);
        overloaded_429.retry_class =
            ModelRetryClass::TransparentRetry { retry_after_ms: Some(6000) };
        assert_eq!(retries(&overloaded_429, false), Some(MAX_RETRIES));
        assert_eq!(retries(&overloaded_429, true), Some(RATE_LIMIT_RETRIES));
        assert_eq!(display_attempt_progress(0, 2, &overloaded_429), (4, 5));
        assert_eq!(display_attempt_progress(1, 2, &overloaded_429), (5, 5));
        assert_eq!(retry_reason_label(&overloaded_429), "模型服务繁忙（过载/限流）");

        let plain_rate_limit =
            failure(ModelFailureCategory::RateLimit, "rate_limit_exceeded", Some(429), true);
        assert_eq!(retry_reason_label(&plain_rate_limit), "请求频率受限");

        let quota_429 =
            failure(ModelFailureCategory::QuotaOrBalance, "insufficient_quota", Some(429), false);
        assert_eq!(retries(&quota_429, false), None);

        let not_retryable_rate_limit =
            failure(ModelFailureCategory::RateLimit, "server_error", Some(429), false);
        assert_eq!(retries(&not_retryable_rate_limit, false), None);

        let mut partial_rate_limit = overloaded_429.clone();
        partial_rate_limit.partial_output_ref = Some(ArtifactId::new());
        assert_eq!(retries(&partial_rate_limit, false), None);
    }
}
