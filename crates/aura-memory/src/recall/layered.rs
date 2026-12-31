use super::{Candidate, Mode, Reader, RecallFailure, RecallFailureKind, deduplicate, run};
use crate::{
    MemoryScope, MemorySearch, Vault,
    recall::{
        ASSOCIATION_MAX_CANDIDATES, CachedRecall, DeliveryFocus, RecallResult,
        intent::strong_literal,
    },
};
use aura_persistence_v2::retrieval::QueryTerms;
use std::{
    cmp::Reverse,
    time::{Duration, Instant},
};

const OPTIONAL_BUDGET: Duration = Duration::from_millis(15);

#[derive(Clone, Copy)]
pub(super) struct Automatic {
    focus: DeliveryFocus,
    filter: bool,
    expand: bool,
    rerank: bool,
    budget: Duration,
}

impl Automatic {
    fn new(focus: DeliveryFocus) -> Self {
        Self { focus, filter: true, expand: true, rerank: true, budget: OPTIONAL_BUDGET }
    }

    pub(super) fn supports(self, query: &str, terms: &QueryTerms, candidate: &Candidate) -> bool {
        let note = &candidate.ranked;
        !self.filter
            || (strong_literal(query, terms, &note.title, &note.path)
                && self.focus.compatible(&note.title, &note.excerpt))
    }

    /// Preserve verified base hits on every optional failure, including deadline expiry.
    /// Added candidates go through the caller's ordinary current-file and revision checks.
    pub(super) fn complete(
        self,
        readers: &[Reader<'_>],
        request: &MemorySearch,
        limit: usize,
        mut base: Vec<Candidate>,
        failures: &mut Vec<RecallFailure>,
    ) -> Vec<Candidate> {
        let evidence =
            |item: &Candidate| self.focus.evidence(&item.ranked.title, &item.ranked.excerpt);
        if self.filter {
            base.retain(|item| self.focus.compatible(&item.ranked.title, &item.ranked.excerpt));
        }
        if !self.expand || !failures.is_empty() || request.include_inactive {
            return base;
        }
        let Some(terms) = self.focus.terms(&request.query) else { return base };
        let supported = |item: &Candidate| {
            let note = &item.ranked;
            item.semantic_similarity.is_some()
                || self.focus.supports_rule(&request.query, &note.title, &note.path, &note.excerpt)
        };
        let covered = |item: &Candidate| {
            if self.rerank {
                self.focus.direct_rule(&item.ranked.title, &item.ranked.excerpt)
            } else {
                evidence(item).is_some()
            }
        };
        if base.iter().any(covered) {
            if self.rerank {
                base.retain(supported);
            }
            return base;
        }
        if base.len() >= limit && (!self.rerank || base.iter().all(supported)) {
            return base;
        }
        let deadline = Instant::now() + self.budget;
        let mut additions = Vec::new();
        for (slot, reader) in readers.iter().enumerate() {
            if reader.failed {
                continue;
            }
            let vault = reader.vault;
            let rows = match reader.index.optional_recall_candidates(
                request,
                &terms,
                ASSOCIATION_MAX_CANDIDATES,
                deadline,
            ) {
                Ok(Some(rows)) => rows,
                Ok(None) => {
                    failures.push(RecallFailure::state(vault, RecallFailureKind::ExpansionTimeout));
                    return base;
                }
                Err(error) => {
                    failures.push(super::vault_error(vault, error.into()));
                    return base;
                }
            };
            for ranked in rows {
                let item = Candidate { slot, ranked, semantic_similarity: None };
                if let Some(agreement) = evidence(&item) {
                    let project = vault.scope().scope() == MemoryScope::Project;
                    additions.push(((agreement, project), item));
                }
            }
            if Instant::now() >= deadline {
                failures.push(RecallFailure::state(vault, RecallFailureKind::ExpansionTimeout));
                return base;
            }
        }
        if self.rerank && !additions.is_empty() {
            base.retain(supported);
            additions.sort_by_key(|(confidence, _)| Reverse(*confidence));
        }
        deduplicate(base.into_iter().chain(additions.into_iter().map(|(_, item)| item)), limit)
    }
}

pub fn search(
    vaults: &[&Vault],
    request: &MemorySearch,
    history_aliases: &[String],
    cached: Option<CachedRecall<'_>>,
) -> RecallResult {
    search_for_task(
        vaults,
        request,
        history_aliases,
        cached,
        DeliveryFocus::current(Some(&request.query), []),
    )
}

pub fn search_for_task(
    vaults: &[&Vault],
    request: &MemorySearch,
    history_aliases: &[String],
    cached: Option<CachedRecall<'_>>,
    focus: DeliveryFocus,
) -> RecallResult {
    let mode = Mode::Automatic(Automatic::new(focus));
    // Inactive revisions are an explicit history-tool capability only.
    let active;
    let request = if request.include_inactive {
        active = MemorySearch { include_inactive: false, ..request.clone() };
        &active
    } else {
        request
    };
    run(vaults, request, history_aliases, mode, cached)
}

#[cfg(feature = "test-fixtures")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecallTrial {
    Legacy,
    Literal,
    Expanded,
    Ranked,
    Expired,
}

#[cfg(feature = "test-fixtures")]
impl RecallTrial {
    pub fn search(
        self,
        vaults: &[&Vault],
        request: &MemorySearch,
        focus: DeliveryFocus,
    ) -> RecallResult {
        let mut settings = Automatic::new(focus);
        settings.filter = self != Self::Legacy;
        settings.expand = !matches!(self, Self::Legacy | Self::Literal);
        settings.rerank = self != Self::Expanded;
        if self == Self::Expired {
            settings.budget = Duration::ZERO;
        }
        run(vaults, request, &[], Mode::Automatic(settings), None)
    }
}

#[cfg(feature = "test-fixtures")]
impl Vault {
    /// Drop only the reader, its SQLite pages and memoized word frequencies. The OS cache,
    /// source files and index stay intact so every trial observes the same revision.
    pub fn reset_test_recall_reader(&self) {
        *self.recall_reader.lock().expect("test reader") = None;
    }
}
