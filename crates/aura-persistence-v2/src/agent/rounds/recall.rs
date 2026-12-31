use super::{entries, rows::Reader};
use crate::retrieval::{QueryTerms, related_names};
use aura_context_domain::HistoryEntryKind;
use aura_domain_common::{ContentHash, SessionId, UtcTimestamp};
use aura_persistence_core::StoreResult;
use rusqlite::Connection;
use serde::Serialize;
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

const MAX_ROUNDS: usize = 256;
const MAX_DETAILED_ROUNDS: usize = 16;
const DETAIL_BUDGET: Duration = Duration::from_millis(150);

#[derive(Clone, Serialize)]
pub struct RecallHistoryHit {
    pub entry: String,
    pub version: ContentHash,
    pub at: UtcTimestamp,
    pub quote: String,
    #[serde(skip)]
    pub aliases: Vec<String>,
}

/// First user messages in the latest rounds, newest first.
pub fn recall_round_openings(
    db: &Connection,
    session: SessionId,
    count: usize,
) -> StoreResult<Vec<String>> {
    Ok(super::context_index::recent(
        db,
        session,
        count,
        None,
        crate::retrieval::QUERY_CHARACTER_LIMIT,
    )?
    .into_iter()
    .rev()
    .map(|head| head.round.first_message)
    .collect())
}

/// Only user-supplied source text is automatically recalled. Other entries remain
/// accessible through the explicit history tools, with their original authority.
/// A round opening used to build the query needs a match in the latest user's words
/// before it can return as evidence itself. Otherwise a bounded or compacted message
/// could reappear just because its own words were used to look for related material.
pub fn recall_user_sources(
    db: &Connection,
    session: SessionId,
    input: &str,
    latest_input: Option<&str>,
    query_rounds: usize,
) -> StoreResult<Vec<RecallHistoryHit>> {
    let query = QueryTerms::new(input).with_synonyms();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let rounds = super::context_index::recent(db, session, MAX_ROUNDS, None, 4096)?;
    let latest = QueryTerms::new(latest_input.unwrap_or_default()).with_synonyms();
    let mut found = Vec::new();
    // A new output name can displace the user's terms from the bounded
    // contextual query. Match the original words first in that case. The
    // contextual fallback still finds task files in this same database pass.
    let clipped = !query.includes_words_of(&latest);
    let mut consider =
        |recent_opening: bool, entry, at, text: &str, version: Option<&ContentHash>| {
            let direct = if recent_opening || clipped {
                latest.passage("", text, 420).map(|hit| (&latest, hit))
            } else {
                None
            };
            let evidence = match direct {
                None if !recent_opening => query.passage("", text, 420).map(|hit| (&query, hit)),
                other => other,
            };
            if let Some((terms, hit)) = evidence {
                found.push((
                    hit.score,
                    RecallHistoryHit {
                        entry,
                        version: version
                            .cloned()
                            .unwrap_or_else(|| ContentHash::sha256(text.as_bytes())),
                        at,
                        quote: hit.excerpt,
                        aliases: related_names(text, terms),
                    },
                ));
            }
        };
    let mut reader = Reader::new(db, session).without_tool_results();
    let started = Instant::now();
    for (age, head) in rounds.iter().rev().enumerate() {
        let round = &head.round;
        // Opening messages can be searched even after the detailed scan has reached its budget.
        consider(
            age < query_rounds,
            format!("T{}.1", round.number),
            round.sent_at,
            &round.first_message,
            Some(&head.hash),
        );
        if head.more_users
            && age < MAX_DETAILED_ROUNDS
            && started.elapsed() < DETAIL_BUDGET
            && let Ok(rows) = reader.rows(round)
        {
            for entry in entries::of(&rows) {
                if entry.number > 1 && entry.kind == HistoryEntryKind::UserMessage {
                    consider(false, entry.id(round.number), entry.at, &entry.text, None);
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.at.cmp(&a.1.at)));
    let mut seen = BTreeSet::new();
    Ok(found
        .into_iter()
        .map(|(_, hit)| hit)
        .filter(|hit| seen.insert(hit.version.to_string()))
        .take(8)
        .collect())
}
