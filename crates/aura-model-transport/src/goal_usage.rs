//! Provider-facing checkpoints. The durable history keeps the complete state at every step.
//! A delta is sufficient only when its declared fields reconstruct the control
//! line byte for byte and every other line is identical.
use aura_model_domain::{ModelExecutionSnapshot, TaskStateReplay, TaskStateUpdate};
use serde_json::Value;
use std::borrow::Cow;

fn split(state: &str) -> Option<(&str, &str)> {
    let (line, rest) = state.strip_prefix("<Current-Task-State>\n  ")?.split_once('\n')?;
    rest.ends_with("</Current-Task-State>").then_some((line, rest))
}

fn usage_change(previous: &str, current: &str) -> Option<String> {
    let (before, tail) = split(previous)?;
    let (after, rest) = split(current)?;
    if tail != rest {
        return None;
    }
    let mut previous: Value = serde_json::from_str(before).ok()?;
    let current: Value = serde_json::from_str(after).ok()?;
    let goal = previous.get_mut("goal")?.as_object_mut()?;
    let new = current.get("goal")?.as_object()?;
    let tokens = new.get("consumed_tokens")?.as_u64()?;
    let turns = new.get("consumed_turns")?.as_u64()?;
    if turns <= goal.get("consumed_turns")?.as_u64()?
        || tokens < goal.get("consumed_tokens")?.as_u64()?
    {
        return None;
    }
    goal.insert("consumed_tokens".into(), tokens.into());
    goal.insert("consumed_turns".into(), turns.into());
    if serde_json::to_string(&previous).ok()? != after {
        return None;
    }
    Some(format!(
        r#"Update only the current Goal's cumulative usage. Keep all other checkpoint fields unchanged. {{"consumed_tokens":{tokens},"consumed_turns":{turns}}}"#
    ))
}

/// Only added Core observation fields are eligible. A changed permission,
/// source, instruction, goal or working set requires a complete checkpoint.
#[must_use]
pub fn read_observation_update(previous: &str, current: &str) -> Option<String> {
    const OBSERVATION_KEYS: [&str; 2] = ["repeated_read_observation", "todo_progress_observation"];
    let (before, tail) = split(previous)?;
    let (after, rest) = split(current)?;
    if tail != rest || !OBSERVATION_KEYS.iter().any(|key| after.contains(&format!("\"{key}\":"))) {
        return None;
    }
    let mut state: Value = serde_json::from_str(after).ok()?;
    if serde_json::to_string(&state).ok()? != after {
        return None;
    }
    let obj = state.as_object_mut()?;
    let mut added = serde_json::Map::new();
    for key in OBSERVATION_KEYS {
        if let Some(observation) = obj.remove(key) {
            if !observation.is_string() {
                return None;
            }
            added.insert(key.to_owned(), observation);
        }
    }
    if added.is_empty() || serde_json::to_string(&state).ok()? != before {
        return None;
    }
    let patch = serde_json::to_string(&Value::Object(added)).ok()?;
    Some(format!(r#"Add only this observation to the current task checkpoint. {patch}"#))
}

/// Use the same representation in request budgets, history, authorization evidence and
/// commitments to native reasoning. No other route pays for cloning its checkpoints.
pub fn checkpoint_updates<'a>(
    route: Option<&ModelExecutionSnapshot>,
    replay: &'a TaskStateReplay,
) -> Cow<'a, [TaskStateUpdate]> {
    let mut projected = Cow::Borrowed(replay.updates.as_slice());
    if route.is_some_and(aura_provider_profile::supports_flash_checkpoints) {
        for (index, (previous, current)) in replay.messages().zip(&replay.updates).enumerate() {
            if let Some(text) = usage_change(previous, &current.content)
                .or_else(|| read_observation_update(previous, &current.content))
            {
                projected.to_mut()[index].content = text;
            }
        }
    }
    projected
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_observations_cannot_cover_up_a_permission_or_source_change() {
        let first = "<Current-Task-State>\n  {\"permission\":\"read\"}\n  visible source\n</Current-Task-State>";
        let second =
            first.replace("\"read\"", "\"read\",\"repeated_read_observation\":\"unchanged\"");
        let note = read_observation_update(first, &second).expect("one new observation");
        assert!(note.contains("unchanged"));
        assert!(!note.contains("visible source"));
        assert!(read_observation_update(&second, first).is_none());
        for changed in [
            second.replace("\"read\"", "\"write\""),
            second.replace("visible source", "different source"),
            second.replace("\"unchanged\"", "null"),
            second.replace("\"unchanged\"", "\"changed\",\"repeated_read_observation\":\"x\""),
        ] {
            assert!(read_observation_update(first, &changed).is_none());
        }
        let todo_second =
            first.replace("\"read\"", "\"read\",\"todo_progress_observation\":\"sync todo\"");
        let todo_note = read_observation_update(first, &todo_second).expect("todo observation");
        assert!(todo_note.contains("todo_progress_observation"));
        assert!(todo_note.contains("sync todo"));
        assert!(!todo_note.contains("visible source"));
        assert!(read_observation_update(&todo_second, first).is_none());
        assert!(
            read_observation_update(first, &todo_second.replace("\"read\"", "\"write\"")).is_none()
        );
    }

    #[test]
    fn no_counter_shortcut_for_new_scope_rules_or_other_state() {
        let first = "<Current-Task-State>\n  {\"goal\":{\"consumed_tokens\":10,\"consumed_turns\":1,\"revision\":\"1\"},\"guard\":1}\n  policy A\n</Current-Task-State>";
        let second = first.replace("tokens\":10", "tokens\":32").replace("turns\":1", "turns\":2");
        assert!(usage_change(first, &second).is_some());
        for changed in [
            second.replace("policy A", "policy B"),
            second.replace("guard\":1", "guard\":2"),
            second.replace("revision\":\"1\"", "revision\":\"2\""),
            second.replace("tokens\":32", "tokens\":3"),
            second.replace("goal", "text"),
            second.replace("tokens\":32", "tokens\":32,\"tokens\":12"),
        ] {
            assert!(usage_change(first, &changed).is_none());
        }
        assert!(usage_change(&second, first).is_none());
    }
}
