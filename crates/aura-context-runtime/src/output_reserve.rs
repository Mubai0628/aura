//! The rule: a request is compacted only when this input and the next output do not
//! fit the window. What "the next output" means is refined: not the model's whole output limit, which
//! most steps never come near, but at least [`OUTPUT_RESERVE_FLOOR_TOKENS`]; a request that fits is
//! then sent with all the room the window has left for its output, up to the limit.
use aura_context_domain::{
    CHARACTER_CLASS_ESTIMATOR_ID, ContextBudgetError, ContextBudgetSnapshot, TokenEstimateExactness,
};

/// The output every request keeps room for. A model whose limit is lower keeps its own limit.
pub const OUTPUT_RESERVE_FLOOR_TOKENS: u64 = 32_000;

/// The output a request must leave room for before it may be sent without compacting.
#[must_use]
pub fn trigger_output_reserve(configured_max_output_tokens: u64) -> u64 {
    configured_max_output_tokens.min(OUTPUT_RESERVE_FLOOR_TOKENS)
}

/// Room for request growth between successive context projections.
#[must_use]
pub fn context_growth_reserve(window: u64) -> u64 {
    (window / 20).clamp(2_048, 16_384)
}

/// Computes the wire output limit for a request that already fits inside the compaction threshold.
///
/// `request_input_budget_tokens` stays pinned to the model's compaction threshold (e.g. 85% of the
/// window) and is never shrunk down to `window - max_output`. The outgoing output limit is clamped
/// to the room left in the window so strict providers do not reject near-threshold requests.
pub fn with_room_for_output(
    budget: ContextBudgetSnapshot,
    configured_max_output_tokens: u64,
) -> Result<ContextBudgetSnapshot, ContextBudgetError> {
    let room = budget
        .runtime_effective_window_tokens
        .checked_sub(budget.estimated_input_tokens)
        .filter(|&left| left > 0)
        .ok_or(ContextBudgetError::RequestBudgetExceeded)?;
    // Keep extra output slack for coarse character-class counts without letting it collapse the
    // request below a usable output floor when the window genuinely has room left.
    let configured = configured_max_output_tokens.max(1);
    let floor = trigger_output_reserve(configured).min(room);
    let available_output = room.saturating_sub(approximate_slack(&budget)).max(floor).min(room);
    let output = configured.min(available_output);
    Ok(ContextBudgetSnapshot {
        effective_max_output_tokens: output,
        output_reserve_tokens: output,
        safety_reserve_tokens: 0,
        ..budget
    })
}

/// Extra slack only for coarse character-class counts. Native reasoning blocks carry provider
/// usage or reference-BPE counts and are excluded so they are not subtracted twice.
fn approximate_slack(budget: &ContextBudgetSnapshot) -> u64 {
    budget
        .item_estimates
        .iter()
        .filter(|item| {
            item.estimator.exactness == TokenEstimateExactness::Approximate
                && item.estimator.estimator_id == CHARACTER_CLASS_ESTIMATOR_ID
        })
        .map(|item| {
            item.estimated_tokens.min(item.byte_length.saturating_sub(item.estimated_tokens))
        })
        .fold(0, u64::saturating_add)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_context_domain::{
        CONTEXT_BUDGET_POLICY_V1, ContextItemEstimate, TokenEstimatorIdentity,
        request_input_budget_for_threshold,
    };
    use aura_domain_common::ContentHash;

    fn fitting(window: u64, input: u64, threshold_percent: u8) -> ContextBudgetSnapshot {
        let (safety, budget) =
            request_input_budget_for_threshold(window, threshold_percent).expect("budget");
        ContextBudgetSnapshot {
            policy: CONTEXT_BUDGET_POLICY_V1.to_owned(),
            runtime_effective_window_tokens: window,
            estimated_input_tokens: input,
            effective_max_output_tokens: 1,
            output_reserve_tokens: 1,
            safety_reserve_tokens: safety,
            request_input_budget_tokens: budget,
            item_estimates: Vec::new(),
        }
    }

    #[test]
    fn the_trigger_keeps_the_floor_or_a_lower_limit() {
        assert_eq!(trigger_output_reserve(64_000), 32_000);
        assert_eq!(trigger_output_reserve(1_024), 1_024);
    }

    #[test]
    fn a_fitting_request_gets_the_room_left_up_to_its_limit_without_shrinking_input_budget() {
        let budget = fitting(256_000, 200_000, 85);
        let sent = with_room_for_output(budget, 64_000).expect("fits");
        assert_eq!(sent.output_reserve_tokens, 256_000 - 200_000);
        assert_eq!(sent.effective_max_output_tokens, sent.output_reserve_tokens);
        assert_eq!(sent.safety_reserve_tokens, 0);
        assert_eq!(sent.request_input_budget_tokens, 256_000 * 85 / 100);
        let sent = with_room_for_output(fitting(256_000, 100_000, 85), 64_000).expect("fits");
        assert_eq!(sent.output_reserve_tokens, 64_000, "never above the limit");
        assert_eq!(sent.request_input_budget_tokens, 256_000 * 85 / 100);
    }

    fn approximate(tokens: u64, bytes: u64) -> ContextItemEstimate {
        ContextItemEstimate {
            ordinal: 1,
            content_hash: ContentHash::sha256(b"records"),
            byte_length: bytes,
            estimated_tokens: tokens,
            estimator: TokenEstimatorIdentity {
                estimator_id: CHARACTER_CLASS_ESTIMATOR_ID.to_owned(),
                estimator_version: 1,
                exactness: TokenEstimateExactness::Approximate,
            },
        }
    }

    #[test]
    fn a_request_counted_by_the_rule_asks_for_output_as_if_twice_as_long() {
        let mut budget = fitting(256_000, 60_000, 85);
        budget.item_estimates = vec![approximate(60_000, 180_000)];
        let sent = with_room_for_output(budget, 200_000).expect("fits");
        assert_eq!(sent.effective_max_output_tokens, 256_000 - 120_000);
        let mut tight = fitting(256_000, 200_000, 85);
        tight.item_estimates = vec![approximate(200_000, 600_000)];
        assert_eq!(
            with_room_for_output(tight, 64_000).expect("fits").effective_max_output_tokens,
            32_000
        );
        let mut dense = fitting(256_000, 60_000, 85);
        dense.item_estimates = vec![approximate(60_000, 70_000)];
        let sent = with_room_for_output(dense, 200_000).expect("fits");
        assert_eq!(sent.effective_max_output_tokens, 256_000 - 70_000);
    }

    #[test]
    fn native_reasoning_blocks_never_shrink_remaining_output_room() {
        let mut budget = fitting(1_000_000, 799_374, 85);
        budget.item_estimates = vec![ContextItemEstimate {
            ordinal: 1,
            content_hash: ContentHash::sha256(b"reasoning"),
            byte_length: 792_545,
            estimated_tokens: 225_962,
            estimator: TokenEstimatorIdentity {
                estimator_id: crate::estimator::NATIVE_REASONING_ESTIMATOR_ID.to_owned(),
                estimator_version: 1,
                exactness: TokenEstimateExactness::Approximate,
            },
        }];
        let sent = with_room_for_output(budget, 800_000).expect("fits");
        assert_eq!(sent.effective_max_output_tokens, 200_626);
    }

    #[test]
    fn a_request_with_no_room_left_in_the_window_does_not_fit() {
        let budget = fitting(256_000, 256_000, 85);
        assert_eq!(
            with_room_for_output(budget, 64_000),
            Err(ContextBudgetError::RequestBudgetExceeded)
        );
    }
}
