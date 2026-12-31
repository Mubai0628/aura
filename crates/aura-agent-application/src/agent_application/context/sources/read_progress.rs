//! A read-only search can revisit an unchanged result under a different
//! purpose. Keep all the evidence and allow verification and polling.
use aura_domain_common::EventId;
use aura_model_domain::LogicalConversationItem as Item;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const MEMORY_OBSERVATION: &str = "Recent memory searches keep returning a note revision you have already read. If it resolves the question, use its evidence and proceed with the requested work. Search further for a specific missing fact, a change, or requested verification.";

const OBSERVATION: &str = "Several lookups in this turn repeated the same inputs and results. Use the evidence you already have to advance the requested work. Recheck when something may have changed, evidence is missing, or verification is requested. If blocked, identify the specific missing fact.";

pub(super) fn observation(items: &[Item]) -> Option<&'static str> {
    let mut memory = MemoryLookups::default();
    let mut replies = BTreeMap::new();
    let mut seen = BTreeMap::new();
    let mut repeats = 0;
    // Use only a bounded suffix after the most recent user input or possible
    // mutation. The first repeated read can be an ordinary verification.
    for item in items.iter().rev().take(72) {
        match item {
            Item::User { .. } => break,
            Item::ToolResult { tool_call_id, tool_name, is_error, content, .. } => {
                match tool_name.as_str() {
                    "fs.read" | "fs.list" | "memory.read" | "memory.search" => {
                        if !is_error && !aura_context_domain::is_tool_result_reference(content) {
                            replies.insert(*tool_call_id, (tool_name.as_str(), content.as_str()));
                        }
                    }
                    "fs.find"
                    | "fs.search"
                    | "fs.stat"
                    | "memory.list_recent"
                    | "history.read"
                    | "history.search"
                    | "history.list_turns"
                    | "tools.search"
                    | "tools.describe"
                    | "context.read_tool_result"
                    | "todo.get" => {}
                    _ => break,
                }
            }
            Item::Assistant { tool_calls, source_event_id, .. } => {
                for call in tool_calls {
                    let Some((name, content)) = replies.remove(&call.tool_call_id) else {
                        continue;
                    };
                    if name != call.canonical_name || call.arguments_json.len() > 4096 {
                        continue;
                    }
                    if matches!(name, "memory.read" | "memory.search") {
                        if memory.revisited(name, *source_event_id, content) {
                            return Some(MEMORY_OBSERVATION);
                        }
                        continue;
                    }
                    let Ok(mut args) = serde_json::from_str::<serde_json::Map<String, Value>>(
                        &call.arguments_json,
                    ) else {
                        continue;
                    };
                    args.remove("aura_purpose");
                    let Ok(key) = serde_json::to_string(&args) else { continue };
                    if let Some((step, newer)) =
                        seen.insert((name, key), (source_event_id, content))
                        && step != source_event_id
                    {
                        if !unchanged(name, newer, content) {
                            return None;
                        }
                        repeats += 1;
                        if repeats >= 2 {
                            return Some(OBSERVATION);
                        }
                    }
                }
            }
        }
    }
    None
}

fn unchanged(name: &str, newer: &str, older: &str) -> bool {
    if newer == older {
        return true;
    }
    // Listing envelopes have a new receipt ID on every call. Compare the
    // actual directory page, including its catalog revision and cursor.
    if name != "fs.list" || newer.len().max(older.len()) > 16 * 1024 {
        return false;
    }
    let page = |raw: &str| {
        let mut view: Value = serde_json::from_str(raw).ok()?;
        let value = view.pointer_mut("/outcome/payload/value")?;
        value.get("catalog_revision")?;
        value.get("entries")?.as_array()?;
        Some(value.take())
    };
    page(newer).zip(page(older)).is_some_and(|(a, b)| a == b)
}

// The model can try different terms and still keep returning to a note it has read.
// Only a complete search with the same top hit on two subsequent steps counts.
// A changed version or a parallel batch is not evidence of another verification.
#[derive(Default)]
struct MemoryLookups(BTreeMap<String, SearchHit>);

struct SearchHit {
    reference: String,
    hash: String,
    steps: BTreeSet<EventId>,
    changed: bool,
}

impl MemoryLookups {
    fn revisited(&mut self, name: &str, step: EventId, content: &str) -> bool {
        if content.len() > 32 * 1024 {
            return false;
        }
        let Ok(response) = serde_json::from_str::<Value>(content) else { return false };
        if response["outcome"]["type"] != "succeeded" {
            return false;
        }
        let value = &response["outcome"]["payload"]["value"];
        let hit = if name == "memory.search" {
            // A batch can be checking several distinct facts. An incomplete page may
            // lead to the requested note only on a later lookup.
            let Some([group]) = value["results"].as_array().map(Vec::as_slice) else {
                return false;
            };
            if group["incomplete"] != false || group["more"] != false {
                return false;
            }
            &group["hits"][0]
        } else {
            value
        };
        let (Some(path), Some(reference), Some(hash)) =
            (hit["path"].as_str(), hit["reference"].as_str(), hit["hash"].as_str())
        else {
            return false;
        };
        if path.is_empty()
            || reference.is_empty()
            || hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return false;
        }
        // Visits are examined newest first. Count only searches after the full read.
        let visits = self.0.entry(path.to_owned()).or_insert_with(|| SearchHit {
            reference: reference.to_owned(),
            hash: hash.to_owned(),
            steps: BTreeSet::new(),
            changed: false,
        });
        visits.changed |= visits.reference != reference || visits.hash != hash;
        if name == "memory.search" {
            visits.steps.insert(step);
            return false;
        }
        !visits.changed && visits.steps.iter().filter(|id| **id != step).nth(1).is_some()
    }
}
