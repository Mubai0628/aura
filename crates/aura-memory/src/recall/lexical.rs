use super::{
    Candidate, MemorySearch, Mode, QueryTerms, RankedCandidate, Reader, RecallFailure, deduplicate,
    failed,
};
use std::collections::BTreeSet;

const AUTOMATIC_DIRECT_SCORE_RATIO: f64 = 0.5;
const ALIAS_CANDIDATES: usize = 16;

#[derive(Clone, Copy)]
pub(super) enum CandidateCap {
    PerVault(usize),
    ToolWindow(usize),
    Total(usize),
}

pub(super) fn candidates(
    readers: &mut [Reader<'_>],
    request: &MemorySearch,
    mode: Mode,
    history_aliases: &[String],
    limit: usize,
    failures: &mut Vec<RecallFailure>,
) -> Option<Vec<Candidate>> {
    let selection = readers
        .iter_mut()
        .map(|reader| {
            if reader.failed {
                return None;
            }
            match reader.index.select_query_terms(request, mode.with_synonyms()) {
                Ok(terms) => (!terms.is_empty()).then_some(terms),
                Err(error) => {
                    failed(reader, error.into(), failures);
                    None
                }
            }
        })
        .collect::<Vec<_>>();
    // A supplied history alias can be indexed even when the literal terms are absent.
    if history_aliases.is_empty() && selection.iter().all(Option::is_none) {
        return None;
    }
    let cap = (limit * 4).max(64);
    let mut direct = rank(
        readers,
        request,
        |slot| selection[slot].as_ref(),
        if matches!(mode, Mode::Tool) {
            CandidateCap::ToolWindow(cap)
        } else {
            CandidateCap::PerVault(cap)
        },
        failures,
    );
    if let Mode::Automatic(policy) = mode {
        direct.retain(|candidate| {
            let terms = selection[candidate.slot].as_ref().expect("ranked terms for this Vault");
            policy.supports(&request.query, terms, candidate)
        });
    }
    let mut aliases = BTreeSet::new();
    for candidate in direct.iter().take(2) {
        let reader = &mut readers[candidate.slot];
        let terms = selection[candidate.slot].as_ref().expect("ranked terms for this Vault");
        match reader.index.candidate_aliases(
            &candidate.ranked.path,
            terms,
            mode.automatic().then_some(request.query.as_str()),
        ) {
            Ok(found) => aliases.extend(found),
            Err(error) => failed(reader, error.into(), failures),
        }
    }
    aliases.extend(history_aliases.iter().cloned());
    direct.retain(|candidate| !readers[candidate.slot].failed);
    let mut expanded = Vec::new();
    for alias in aliases.into_iter().take(2) {
        let alias = QueryTerms::new(&alias);
        if !alias.is_empty() {
            expanded.extend(rank(
                readers,
                request,
                |_| Some(&alias),
                CandidateCap::Total(ALIAS_CANDIDATES),
                failures,
            ));
        }
    }
    let score_floor = if mode.automatic() {
        direct
            .iter()
            .find(|item| !readers[item.slot].failed)
            .map(|item| item.ranked.score * AUTOMATIC_DIRECT_SCORE_RATIO)
    } else {
        None
    };
    let mut direct = direct.into_iter();
    let ranked = direct
        .next()
        .into_iter()
        .chain(expanded)
        .chain(direct.filter(|item| score_floor.is_none_or(|floor| item.ranked.score >= floor)))
        .filter(|item| !readers[item.slot].failed);
    Some(deduplicate(ranked, limit))
}

pub(super) fn rank<'a>(
    readers: &mut [Reader<'_>],
    request: &MemorySearch,
    terms: impl Fn(usize) -> Option<&'a QueryTerms>,
    cap: CandidateCap,
    failures: &mut Vec<RecallFailure>,
) -> Vec<Candidate> {
    let mut ordered = Vec::new();
    let limit = match cap {
        CandidateCap::PerVault(limit)
        | CandidateCap::ToolWindow(limit)
        | CandidateCap::Total(limit) => limit,
    };
    for (slot, reader) in readers.iter_mut().enumerate().filter(|(_, reader)| !reader.failed) {
        let Some(terms) = terms(slot) else { continue };
        let ranked = if matches!(cap, CandidateCap::ToolWindow(_)) {
            reader.index.ranked_tool_candidates(request, terms, limit)
        } else {
            reader.index.ranked_candidates(request, terms, limit)
        };
        match ranked {
            Ok(candidates) => ordered.extend(candidates.into_iter().map(|ranked| Candidate {
                slot,
                ranked,
                semantic_similarity: None,
            })),
            Err(error) => failed(reader, error.into(), failures),
        }
    }
    if readers.len() > 1 {
        ordered.sort_by(|a, b| RankedCandidate::by_relevance(&a.ranked, &b.ranked));
    }
    if let CandidateCap::Total(limit) = cap {
        ordered.truncate(limit);
    }
    ordered
}
