//! Query shaping and limits shared by automatic recall and offline evaluation.
use super::{PartnerKind, RecallHit, RecallPartners};
use aura_persistence_v2::retrieval::{QUERY_CHARACTER_LIMIT, QueryTerms};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub const ASSOCIATION_RECENT_ROUNDS: usize = 3;
pub const ASSOCIATION_MAX_CANDIDATES: usize = 12;
const ASSOCIATION_REMAINDER_DIVISOR: u64 = 10;
const ASSOCIATION_MAX_TOKENS: u64 = 8_000;

pub fn association_token_budget(remaining: u64) -> u64 {
    (remaining / ASSOCIATION_REMAINDER_DIVISOR).min(ASSOCIATION_MAX_TOKENS)
}

pub fn association_query<'a>(
    latest: Option<&'a str>,
    task: impl IntoIterator<Item = &'a str>,
    recent: impl IntoIterator<Item = &'a str>,
) -> String {
    let mut seen = BTreeSet::new();
    let parts = [
        query_part(latest, &mut seen),
        query_part(task, &mut seen),
        query_part(recent.into_iter().take(ASSOCIATION_RECENT_ROUNDS), &mut seen),
    ];
    let sizes = parts.each_ref().map(|part| part.chars().count());
    let mut ordered = sizes.into_iter().filter(|&size| size > 0).collect::<Vec<_>>();
    ordered.sort_unstable();
    let mut room = QUERY_CHARACTER_LIMIT.saturating_sub(ordered.len().saturating_sub(1));
    // Preserve each source under the tokenizer's shared character limit, reusing any space
    // a shorter source leaves. Term frequencies still determine selection and scoring.
    let (mut share, mut extra) = (QUERY_CHARACTER_LIMIT, 0);
    for (index, &size) in ordered.iter().enumerate() {
        let remaining = ordered.len() - index;
        if size > room / remaining {
            share = room / remaining;
            extra = room % remaining;
            break;
        }
        room -= size;
    }
    parts
        .iter()
        .zip(sizes)
        .filter(|(_, size)| *size > 0)
        .map(|(part, size)| {
            let take = if size > share && extra > 0 {
                extra -= 1;
                share + 1
            } else {
                size.min(share)
            };
            part.chars().take(take).collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn query_part<'a>(
    values: impl IntoIterator<Item = &'a str>,
    seen: &mut BTreeSet<&'a str>,
) -> String {
    let mut part = String::new();
    let mut left = QUERY_CHARACTER_LIMIT;
    for value in values {
        let text = value.trim();
        if !seen.insert(text) || QueryTerms::new(text).is_empty() {
            continue;
        }
        if !part.is_empty() {
            part.push('\n');
            left -= 1;
        }
        let chars = text.chars().take(left);
        let used = chars.clone().count();
        part.extend(chars);
        left -= used;
        if left <= 1 {
            break;
        }
    }
    part
}

pub fn association_note_fragments(hits: &[RecallHit], partners: &[RecallPartners]) -> Vec<Value> {
    hits.iter()
        .map(|hit| {
            let note = &hit.note;
            let conflicts = partners
                .iter()
                .find(|row| row.vault_id == hit.vault_id && row.source_path == note.path)
                .into_iter()
                .flat_map(|row| &row.references)
                .filter(|partner| partner.kind == PartnerKind::Conflict)
                .map(|partner| {
                    json!({
                        "id": partner.id, "path": partner.path, "title": partner.title,
                        "version": partner.version, "status": partner.status,
                    })
                })
                .collect::<Vec<_>>();
            json!({
                "scope": note.scope, "path": note.path, "version": note.hash,
                "title": note.title, "quote": note.excerpt, "status": note.metadata.status,
                "conflicts_with": conflicts,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn courtesy_only_is_empty_and_context_keeps_its_source_order() {
        assert!(association_query(Some("你好"), [], ["你好"]).is_empty());
        assert_eq!(
            association_query(Some("谢谢"), ["ledger.tsv"], ["Check column order"]),
            "ledger.tsv\nCheck column order"
        );
        assert_eq!(
            association_query(
                Some("review"),
                ["ledger.tsv"],
                ["review", "latest", "earlier", "oldest"]
            ),
            "review\nledger.tsv\nlatest\nearlier"
        );
    }

    #[test]
    fn the_existing_character_limit_keeps_all_three_sources_available() {
        let latest = format!("Latest {}", "词".repeat(QUERY_CHARACTER_LIMIT));
        let goal = format!("Goal {}", "文".repeat(QUERY_CHARACTER_LIMIT));
        let earlier = format!("Earlier {}", "行".repeat(QUERY_CHARACTER_LIMIT));
        let query = association_query(Some(&latest), [goal.as_str()], [earlier.as_str()]);
        assert_eq!(query.chars().count(), QUERY_CHARACTER_LIMIT);
        assert!(
            query.starts_with("Latest") && query.contains("\nGoal") && query.contains("\nEarlier")
        );
        assert_eq!(association_token_budget(19_000), 1_900);
        assert_eq!(association_token_budget(200_000), 8_000);
    }
}
