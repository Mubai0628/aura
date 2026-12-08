use super::search_index::{eligibility_filter, ineligible_filter};
use super::{MemoryIndex, MemorySearch};
use crate::retrieval::{QueryTerms, fts_word, han};
use aura_persistence_core::StoreResult;
use rusqlite::Connection;
use std::collections::HashMap;

const COUNT: &str = "SELECT count(*) FROM memory_fts WHERE memory_fts MATCH ?1";
const EXISTS: &str = "SELECT EXISTS(SELECT 1 FROM memory_fts WHERE memory_fts MATCH ?1)";
const FREQUENCY_CACHE_LIMIT: usize = 1_024;

#[derive(Default)]
pub(super) struct TermFrequencies {
    revision: Option<(i64, u64)>,
    eligible: [Option<u32>; 2],
    matches: HashMap<(bool, String), u32>,
}

impl MemoryIndex {
    /// Select the indexed words of a Vault query before the ranked candidate window.
    pub fn select_query_terms(
        &self,
        request: &MemorySearch,
        with_synonyms: bool,
    ) -> StoreResult<QueryTerms> {
        let terms = QueryTerms::for_vault(&request.query, with_synonyms);
        if terms.is_empty() {
            return Ok(terms);
        }
        let revision = self.read_revision()?;
        let mut frequencies = self.term_frequencies.borrow_mut();
        if frequencies.revision != Some(revision) {
            *frequencies = TermFrequencies { revision: Some(revision), ..Default::default() };
        }
        let selected =
            select_snapshot(&self.connection, terms, request.include_inactive, &mut frequencies)?;
        if self.read_revision()? == revision {
            return Ok(selected);
        }

        // A writer may commit between the revision check and the start of the read snapshot.
        // Repeat with fresh exact counts, leaving the cache empty for the next request.
        *frequencies = TermFrequencies::default();
        let terms = QueryTerms::for_vault(&request.query, with_synonyms);
        select_snapshot(
            &self.connection,
            terms,
            request.include_inactive,
            &mut TermFrequencies::default(),
        )
    }

    pub(super) fn read_revision(&self) -> StoreResult<(i64, u64)> {
        let external =
            self.connection.pragma_query_value(None, "data_version", |row| row.get(0))?;
        Ok((external, self.connection.total_changes()))
    }
}

fn select_snapshot(
    db: &Connection,
    terms: QueryTerms,
    include_inactive: bool,
    frequencies: &mut TermFrequencies,
) -> StoreResult<QueryTerms> {
    let snapshot = db.unchecked_transaction()?;
    let selected = select(&snapshot, terms, include_inactive, frequencies)?;
    snapshot.commit()?;
    Ok(selected)
}

fn select(
    db: &Connection,
    terms: QueryTerms,
    include_inactive: bool,
    frequencies: &mut TermFrequencies,
) -> StoreResult<QueryTerms> {
    let mut vocab = db.prepare("SELECT EXISTS(SELECT 1 FROM memory_fts_vocab WHERE term=?1)")?;
    let mut count = db.prepare(COUNT)?;
    let eligible = &mut frequencies.eligible[usize::from(include_inactive)];
    let active = match *eligible {
        Some(active) => active,
        None => {
            let active =
                count.query_row([eligibility_filter(include_inactive)], |row| row.get(0))?;
            *eligible = Some(active);
            active
        }
    };
    let ineligible = ineligible_filter(include_inactive);
    let mut exists = db.prepare(EXISTS)?;
    let mut known = HashMap::new();
    terms.select(active, |word, aliases, sole_term| {
        let mut alternatives = Vec::new();
        for word in std::iter::once(word).chain(aliases.iter().copied()) {
            // A matching phrase must contain this indexed trigram. Skip impossible
            // phrases before opening their posting lists, even for long instructions.
            let key = required_trigram(word);
            let possible = match known.get(&key) {
                Some(&possible) => possible,
                None if key.chars().all(|c| c.is_ascii() || han(c)) => {
                    let possible = vocab.query_row([&key], |row| row.get::<_, bool>(0))?;
                    known.insert(key, possible);
                    possible
                }
                // Other Unicode words can fold differently in the SQLite tokenizer.
                None => true,
            };
            if possible {
                alternatives.push(fts_word(word));
            }
        }
        if alternatives.is_empty() {
            return Ok(0);
        }
        // MATCH counts each note once across all aliases and indexed columns.
        // Subtracting ineligible rows avoids intersecting the dense active posting list.
        // The 320-character tokenizer bounds the number of these indexed lookups.
        let key = (sole_term, format!("({}) NOT {ineligible}", alternatives.join(" OR ")));
        if let Some(&matched) = frequencies.matches.get(&key) {
            return Ok(matched);
        }
        let lookup = if sole_term { &mut exists } else { &mut count };
        let matched = lookup.query_row([&key.1], |row| row.get(0))?;
        if frequencies.matches.len() == FREQUENCY_CACHE_LIMIT {
            frequencies.matches.clear();
        }
        frequencies.matches.insert(key, matched);
        Ok(matched)
    })
}

fn required_trigram(word: &str) -> String {
    word.char_indices()
        .rev()
        .nth(2)
        .map_or_else(|| format!("_{word}"), |(start, _)| word[start..].to_owned())
}
