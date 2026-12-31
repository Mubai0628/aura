//! Pick a bounded set of tool bodies after a summary could not make room.
//! Keep the uninterrupted beginning of the provider request as long as possible.
use super::*;
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// When the last successful input already filled the growth reserve, a small
/// arrival will not remove the need for a summary. Let the model see the new
/// evidence intact if the older results alone can make room.
pub(in crate::agent_application::context) fn prefer_history(
    input: &ContextPreparationInput,
    budget: &ContextBudgetSnapshot,
    arrival_tokens: u64,
) -> bool {
    let reserve = context_growth_reserve(budget.runtime_effective_window_tokens);
    if arrival_tokens > reserve
        || !input.previous_snapshot.as_ref().is_some_and(|old| {
            old.model_profile_id == input.request.model_profile_id
                && old.budget.runtime_effective_window_tokens
                    == budget.runtime_effective_window_tokens
                && old.budget.estimated_input_tokens.saturating_add(reserve)
                    >= budget.request_input_budget_tokens
        })
    {
        return false;
    }
    let image_sources = input.attachments.iter().map(|image| image.source_event_id).collect();
    let mut needed = minimum_release(budget);
    for portion in candidates(input, budget, &image_sources) {
        if portion.tier == Tier::History {
            needed = needed.saturating_sub(portion.saved);
            if needed == 0 {
                return true;
            }
        }
    }
    false
}

fn minimum_release(budget: &ContextBudgetSnapshot) -> u64 {
    budget
        .estimated_input_tokens
        .saturating_sub(budget.request_input_budget_tokens)
        .saturating_add(256)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    History,
    Small,
    Recent,
    Diagnostic,
    Pending,
}

struct Candidate {
    tier: Tier,
    position: usize,
    id: ToolCallId,
    saved: u64,
}

fn candidates(
    input: &ContextPreparationInput,
    budget: &ContextBudgetSnapshot,
    images: &BTreeSet<EventId>,
) -> Vec<Candidate> {
    let items = &input.recent_history_items;
    let boundaries = items.iter().enumerate().rev().filter_map(|(i, item)| {
        matches!(item, LogicalConversationItem::Assistant { .. }).then_some(i)
    });
    let latest = boundaries.clone().next().unwrap_or(0);
    let recent = boundaries.take(KEPT_TOOL_STEPS).last().unwrap_or(0);
    let estimates: BTreeMap<_, _> = budget
        .item_estimates
        .iter()
        .map(|e| (e.content_hash.hex.as_str(), e.estimated_tokens))
        .collect();
    let mut results = Vec::new();
    for (position, item) in items.iter().enumerate() {
        let LogicalConversationItem::ToolResult {
            source_event_id,
            tool_call_id,
            tool_name,
            content,
            content_hash,
            is_error,
        } = item
        else {
            continue;
        };
        if images.contains(source_event_id)
            || content.len() < 512
            || is_cleared_tool_result(content)
        {
            continue;
        }
        let cost = estimates
            .get(content_hash.hex.as_str())
            .copied()
            .unwrap_or_else(|| reference_text_tokens(content));
        // Counting even the reference at a byte per token is conservative. The
        // next compilation still verifies every section and the actual output reserve.
        let receipt = cleared_tool_result(tool_name, content.len(), *tool_call_id);
        let saved = cost.saturating_sub(receipt.len() as u64);
        if saved == 0 {
            continue;
        }
        let tier = if position >= latest {
            Tier::Pending
        } else if *is_error {
            Tier::Diagnostic
        } else if position >= recent {
            Tier::Recent
        } else if content.len() < 4096 {
            Tier::Small
        } else {
            Tier::History
        };
        results.push(Candidate { tier, position, id: *tool_call_id, saved });
    }
    results
}

/// The batch absorbs ordinary growth for the protected steps, capped at a
/// fifth of the input allowance. Small changes to the estimate on a retry
/// then leave the boundary stable. Spend recent evidence only for a real gap.
pub(super) fn select(
    input: &ContextPreparationInput,
    budget: &ContextBudgetSnapshot,
    images: &BTreeSet<EventId>,
) -> BTreeSet<ToolCallId> {
    let minimum = minimum_release(budget);
    let batch = context_growth_reserve(budget.runtime_effective_window_tokens)
        .saturating_mul(KEPT_TOOL_STEPS as u64)
        .min(budget.request_input_budget_tokens / 5)
        .max(minimum);
    let mut candidates = candidates(input, budget, images);
    candidates.sort_unstable_by_key(|c| (c.tier, Reverse(c.position)));
    let mut saved = 0u64;
    let mut results = BTreeSet::new();
    for entry in candidates {
        let target = if entry.tier == Tier::History { batch } else { minimum };
        if saved >= target {
            break;
        }
        saved = saved.saturating_add(entry.saved);
        results.insert(entry.id);
    }
    results
}
