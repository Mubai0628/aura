//! Gentle drift checks for the user-visible TODO list.
//! Keeps the list alive during multi-step execution without breaking prefix caching.
use aura_agent_domain::{TodoState, TodoStatus};
use aura_model_domain::LogicalConversationItem as Item;
use std::collections::BTreeSet;

const BOOKKEEPING_TOOLS: [&str; 5] =
    ["todo.get", "todo.replace", "todo.update", "tools.search", "tools.describe"];

const STALE_WORK_STEP_THRESHOLD: usize = 5;

pub(super) fn observation(todo: &TodoState, items: &[Item]) -> Option<String> {
    if todo.items.is_empty() || !todo.unfinished() {
        return None;
    }
    let has_pending = todo.items.iter().any(|item| item.status == TodoStatus::Pending);
    let has_in_progress = todo.items.iter().any(|item| item.status == TodoStatus::InProgress);

    let mut failed_calls = BTreeSet::new();
    let mut work_steps_since_todo = 0_usize;

    for item in items.iter().rev() {
        match item {
            Item::User { .. } => break,
            Item::ToolResult { tool_call_id, is_error: true, .. } => {
                failed_calls.insert(*tool_call_id);
            }
            Item::ToolResult { .. } => {}
            Item::Assistant { tool_calls, .. } => {
                let synced_todo = tool_calls.iter().any(|call| {
                    matches!(call.canonical_name.as_str(), "todo.replace" | "todo.update")
                        && !failed_calls.contains(&call.tool_call_id)
                });
                if synced_todo {
                    break;
                }
                let did_work = tool_calls
                    .iter()
                    .any(|call| !BOOKKEEPING_TOOLS.contains(&call.canonical_name.as_str()));
                if did_work {
                    work_steps_since_todo += 1;
                }
            }
        }
    }

    if has_pending && !has_in_progress && work_steps_since_todo >= 1 {
        Some(format!(
            "Your user-visible TODO list still has pending items with none marked in_progress while work continues (current todo revision is \"{}\"). Update the TODO list now (todo.update supports an updates array to transition multiple items atomically) so the item you are actively executing is marked in_progress, or mark no-longer-needed items cancelled.",
            todo.revision
        ))
    } else if work_steps_since_todo >= STALE_WORK_STEP_THRESHOLD {
        Some(format!(
            "Several tool steps have run since your last TODO update while unfinished items remain (current todo revision is \"{}\"). Sync the TODO list with your real progress (mark completed steps completed and the active step in_progress using todo.update's updates array) so the user can see live status.",
            todo.revision
        ))
    } else {
        None
    }
}
