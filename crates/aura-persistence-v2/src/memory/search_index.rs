use crate::retrieval::{lower, related_name_pairs};
use aura_persistence_core::StoreResult;
use rusqlite::{Connection, Statement, params};
use std::collections::BTreeSet;

pub(super) const SCHEMA: &str = include_str!("search_index.sql");

const ACTIVE: &str = "act";
const INACTIVE: &str = "old";
const INVALID: &str = "dup";

pub(super) fn eligibility(valid: bool, status: &str) -> &'static str {
    if !valid {
        INVALID
    } else if matches!(status, "forgotten" | "archived" | "superseded") {
        INACTIVE
    } else {
        ACTIVE
    }
}

pub(super) fn eligibility_filter(include_inactive: bool) -> String {
    if include_inactive {
        format!("eligibility:({ACTIVE} OR {INACTIVE})")
    } else {
        format!("eligibility:{ACTIVE}")
    }
}

pub(super) fn ineligible_filter(include_inactive: bool) -> String {
    if include_inactive {
        format!("eligibility:{INVALID}")
    } else {
        format!("eligibility:({INACTIVE} OR {INVALID})")
    }
}

pub(super) struct TextIndex<'a> {
    fulltext: Statement<'a>,
    aliases: Statement<'a>,
}

impl<'a> TextIndex<'a> {
    pub(super) fn new(db: &'a Connection) -> StoreResult<Self> {
        Ok(Self {
            fulltext: db.prepare(
                "INSERT INTO memory_fts(rowid,relative_path,title,body,short_terms,eligibility)
                 VALUES(?1,?2,?3,?4,?5,?6)",
            )?,
            aliases: db.prepare(
                "INSERT OR IGNORE INTO memory_aliases (name_norm,relative_path,name) VALUES(?1,?2,?3)",
            )?,
        })
    }

    pub(super) fn insert(
        &mut self,
        rowid: i64,
        path: &str,
        title: &str,
        body: &str,
        status: &str,
    ) -> StoreResult<()> {
        self.fulltext.execute(params![
            rowid,
            path,
            title,
            body,
            short_terms(path, title, body),
            eligibility(true, status)
        ])?;
        // A row links one normalized source name to its alternate spelling.
        for (left, right) in related_name_pairs(body) {
            for (seed, alias) in [(left, right), (right, left)] {
                if !seed.is_empty() && (2..=36).contains(&alias.chars().count()) {
                    self.aliases.execute(params![lower(seed), path, alias])?;
                }
            }
        }
        Ok(())
    }
}

fn short_terms(path: &str, title: &str, body: &str) -> String {
    // SQLite's trigram tokenizer needs a third character to index a two-character lookup.
    // The prefixed pairs live in their own column, separate from the returned original text.
    let mut pairs = BTreeSet::new();
    for source in [path, title, body] {
        let mut previous = None;
        for ch in source.chars() {
            if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.') {
                let ch = ch.to_lowercase().next().unwrap_or(ch);
                if let Some(first) = previous {
                    pairs.insert((first, ch));
                }
                previous = Some(ch);
            } else {
                previous = None;
            }
        }
    }
    let mut terms = String::new();
    for (a, b) in pairs {
        terms.extend(['_', a, b, ' ']);
    }
    terms
}

pub fn body_hash(body: &str) -> String {
    let normalized;
    let body = if body.contains('\r') {
        normalized = body.replace("\r\n", "\n").replace('\r', "\n");
        &normalized
    } else {
        body
    };
    blake3::hash(body.as_bytes()).to_hex().to_string()
}
