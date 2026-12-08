#[path = "hybrid.rs"]
mod hybrid;

use super::{
    connection::RecallReader,
    result::{
        CachedRecall, RecallFailure, RecallFailureKind, RecallHit, RecallPartners, RecallResult,
    },
    verify::{read_document_with, read_matching},
};
use crate::{MemoryError, MemoryResult, MemorySearch, MemorySearchHit, MemorySearchResult, Vault};
use aura_domain_common::WorkspacePath;
use aura_persistence_v2::{memory::RankedCandidate, retrieval::QueryTerms};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::Ordering,
};

const AUTOMATIC_DEFAULT_LIMIT: u32 = 3;
const AUTOMATIC_DIRECT_SCORE_RATIO: f64 = 0.5;
const ALIAS_CANDIDATES: usize = 16;
const MAINTENANCE_RECENT: usize = 3;

#[derive(Clone, Copy)]
enum Mode {
    Automatic,
    Tool,
    Recent,
    Maintenance,
}
impl Mode {
    fn automatic(self) -> bool {
        matches!(self, Self::Automatic)
    }

    fn with_synonyms(self) -> bool {
        matches!(self, Self::Automatic | Self::Maintenance)
    }

    fn body_prefix(self) -> Option<usize> {
        match self {
            Self::Recent => Some(400),
            Self::Maintenance => Some(1000),
            Self::Automatic | Self::Tool => None,
        }
    }
}

struct Reader<'a> {
    vault: &'a Vault,
    index: RecallReader<'a>,
    files: aura_fs_tools::vault::VaultReadBatch<'a>,
    failed: bool,
}

#[derive(Clone)]
struct Candidate {
    slot: usize,
    ranked: RankedCandidate,
    semantic_similarity: Option<f32>,
}

#[derive(Clone, Copy)]
enum CandidateCap {
    PerVault(usize),
    ToolWindow(usize),
    Total(usize),
}

pub fn search(
    vaults: &[&Vault],
    request: &MemorySearch,
    history_aliases: &[String],
    cached: Option<CachedRecall<'_>>,
) -> RecallResult {
    run(vaults, request, history_aliases, Mode::Automatic, cached)
}

impl Vault {
    pub fn search(&self, request: &MemorySearch) -> MemoryResult<MemorySearchResult> {
        project(run(&[self], request, &[], Mode::Tool, None))
    }

    pub fn search_related(&self, request: &MemorySearch) -> MemoryResult<MemorySearchResult> {
        project(search(&[self], request, &[], None))
    }

    pub fn recent(&self, limit: Option<u32>) -> MemoryResult<MemorySearchResult> {
        let request = MemorySearch { limit, ..Default::default() };
        project(run(&[self], &request, &[], Mode::Recent, None))
    }
}

pub(super) fn maintenance_search(vault: &Vault, query: &str) -> MemoryResult<MemorySearchResult> {
    let request = MemorySearch { query: query.into(), limit: Some(8), ..Default::default() };
    project(run(&[vault], &request, &[], Mode::Maintenance, None))
}

pub(super) fn tool_search(vault: &Vault, request: &MemorySearch) -> MemoryResult<RecallResult> {
    checked(run(&[vault], request, &[], Mode::Tool, None))
}

fn checked(mut result: RecallResult) -> MemoryResult<RecallResult> {
    if result.hits.is_empty()
        && let Some(index) = result.failures.iter().position(|failure| failure.error.is_some())
    {
        return Err(result.failures.swap_remove(index).error.expect("failed recall had an error"));
    }
    Ok(result)
}

fn project(result: RecallResult) -> MemoryResult<MemorySearchResult> {
    let result = checked(result)?;
    Ok(MemorySearchResult {
        withheld_for_credentials: result.withheld_revisions.len() as u32,
        hits: result.hits.into_iter().map(|hit| hit.note).collect(),
        incomplete: result.incomplete,
    })
}

fn run(
    vaults: &[&Vault],
    request: &MemorySearch,
    history_aliases: &[String],
    mode: Mode,
    cached: Option<CachedRecall<'_>>,
) -> RecallResult {
    let mut result = RecallResult::default();
    let mut readers =
        vaults.iter().filter_map(|vault| connect(vault, &mut result.failures)).collect::<Vec<_>>();
    let (default, maximum) = if mode.automatic() {
        (AUTOMATIC_DEFAULT_LIMIT, super::ASSOCIATION_MAX_CANDIDATES as u32)
    } else {
        (20, 100)
    };
    let limit = request.limit.unwrap_or(default).clamp(1, maximum) as usize;
    let blank = request.query.trim().is_empty();
    let revision = (mode.automatic() && !blank && result.failures.is_empty())
        .then(|| crate::semantic::vector_cache_revision(vaults))
        .flatten();
    if let Some(cached) = cached
        && revision.as_ref() == Some(cached.vectors)
        && cached.hits.len() <= limit
        && cache_current(&readers, cached.hits, cached.partners, request.include_inactive)
        && crate::semantic::vector_cache_revision(vaults) == revision
    {
        return RecallResult {
            hits: cached.hits.to_vec(),
            partners: cached.partners.to_vec(),
            semantic_requested: matches!(
                cached.vectors,
                crate::semantic::VectorCacheRevision::Hybrid { .. }
            ),
            vector_revision: revision,
            ..result
        };
    }
    let semantic = (!blank
        && !matches!(mode, Mode::Recent)
        && readers.iter().any(|reader| reader.vault.semantic.get().is_some()))
    .then(|| {
        crate::semantic::semantic_recall(
            &readers.iter().map(|reader| reader.vault).collect::<Vec<_>>(),
            &request.query,
        )
    })
    .flatten();
    if let Some(semantic) = &semantic {
        result.semantic_requested = true;
        result.semantic_ranking_time = semantic.cosine_time;
        for &(slot, failure) in &semantic.failures {
            let vault = readers[slot].vault;
            if let Some(vectors) = vault.semantic.get() {
                vectors.record_failure(failure);
            }
            result
                .failures
                .push(RecallFailure::state(vault, RecallFailureKind::Embedding(failure)));
        }
    }
    if mode.automatic() && blank {
        result.incomplete = !result.failures.is_empty();
        return result;
    }
    let recent = QueryTerms::new("");
    for may_refresh in [true, false] {
        let failures = &mut result.failures;
        let elapsed = &mut result.semantic_ranking_time;
        let ordered = match mode {
            Mode::Recent => rank(
                &mut readers,
                request,
                |_| Some(&recent),
                CandidateCap::PerVault(limit),
                failures,
            ),
            Mode::Maintenance => {
                let related = if blank {
                    Some(Vec::new())
                } else {
                    candidates(&mut readers, request, mode, &[], limit, failures)
                };
                related.map_or_else(Vec::new, |related| {
                    let recent = rank(
                        &mut readers,
                        request,
                        |_| Some(&recent),
                        CandidateCap::PerVault(MAINTENANCE_RECENT),
                        failures,
                    );
                    let related = hybrid::fuse(
                        &mut readers,
                        request,
                        limit,
                        related,
                        semantic.as_ref(),
                        failures,
                        elapsed,
                    );
                    deduplicate(related.into_iter().chain(recent), limit + MAINTENANCE_RECENT)
                })
            }
            Mode::Tool if blank => {
                let ranked = rank(
                    &mut readers,
                    request,
                    |_| Some(&recent),
                    CandidateCap::PerVault(limit),
                    failures,
                );
                deduplicate(ranked, limit)
            }
            Mode::Automatic | Mode::Tool => {
                let literal =
                    candidates(&mut readers, request, mode, history_aliases, limit, failures)
                        .unwrap_or_default();
                deduplicate(
                    hybrid::fuse(
                        &mut readers,
                        request,
                        limit,
                        literal,
                        semantic.as_ref(),
                        failures,
                        elapsed,
                    ),
                    limit,
                )
            }
        };
        #[cfg(feature = "test-fixtures")]
        crate::search_probe::mark("ranking");
        let mut stale = BTreeMap::<usize, BTreeSet<WorkspacePath>>::new();
        result.withheld_revisions.clear();
        result.hits.clear();
        result.partners.clear();
        for candidate in ordered {
            let reader = &mut readers[candidate.slot];
            if reader.failed {
                continue;
            }
            if let Err(error) =
                materialize(reader, request, mode, candidate, &mut stale, &mut result)
            {
                failed(reader, error, &mut result.failures);
            }
        }
        #[cfg(feature = "test-fixtures")]
        crate::search_probe::mark("verify_files");
        if stale.is_empty() {
            break;
        }
        let mut refreshed = false;
        for (slot, paths) in stale {
            let reader = &mut readers[slot];
            if reader.failed {
                continue;
            }
            if !may_refresh {
                result
                    .failures
                    .push(RecallFailure::state(reader.vault, RecallFailureKind::Changed));
                continue;
            }
            match reader.vault.refresh_recalled_paths(&paths.into_iter().collect::<Vec<_>>()) {
                Ok(()) => refreshed = true,
                Err(error) => failed(reader, error, &mut result.failures),
            }
        }
        if !refreshed {
            break;
        }
    }
    result.incomplete = !result.failures.is_empty();
    if !result.incomplete
        && revision.is_some()
        && crate::semantic::vector_cache_revision(vaults) == revision
    {
        result.vector_revision = revision;
    }
    result
}

fn connect<'a>(vault: &'a Vault, failures: &mut Vec<RecallFailure>) -> Option<Reader<'a>> {
    let open = || -> MemoryResult<_> {
        let index = RecallReader::open(vault)?;
        let state = index.recall_readiness(vault.identity(), vault.scope())?;
        Ok((index, state))
    };
    match open() {
        Ok((index, state)) => {
            let rebuilding = state == "rebuilding" || vault.rebuilding.load(Ordering::Acquire);
            let ready = state == "ready" && !rebuilding;
            if !ready {
                let failure = if rebuilding {
                    RecallFailureKind::Rebuilding
                } else {
                    RecallFailureKind::IndexNotReady
                };
                failures.push(RecallFailure::state(vault, failure));
            }
            Some(Reader { vault, index, files: vault.fs.read_batch(), failed: false })
        }
        Err(error) => {
            failures.push(vault_error(vault, error));
            None
        }
    }
}

fn candidates(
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
    let mut aliases = BTreeSet::new();
    for candidate in direct.iter().take(2) {
        let reader = &mut readers[candidate.slot];
        let terms = selection[candidate.slot].as_ref().expect("ranked terms for this Vault");
        match reader.index.candidate_aliases(&candidate.ranked.path, terms) {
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

fn rank<'a>(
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

fn deduplicate(ordered: impl IntoIterator<Item = Candidate>, limit: usize) -> Vec<Candidate> {
    let mut hashes = BTreeSet::new();
    let mut bodies = BTreeSet::new();
    ordered
        .into_iter()
        .filter(|item| {
            hashes.insert(item.ranked.hash.clone()) && bodies.insert(item.ranked.body_hash.clone())
        })
        .take(limit)
        .collect()
}

fn materialize(
    reader: &mut Reader<'_>,
    request: &MemorySearch,
    mode: Mode,
    candidate: Candidate,
    stale: &mut BTreeMap<usize, BTreeSet<WorkspacePath>>,
    result: &mut RecallResult,
) -> MemoryResult<()> {
    let Candidate { slot, mut ranked, semantic_similarity } = candidate;
    let vault = reader.vault;
    if mode.automatic() && !safe([&ranked.title, &ranked.path, &ranked.excerpt]) {
        return Ok(());
    }
    let Some(document) = read_document_with(
        vault,
        &ranked.path,
        Some(&ranked.hash),
        request.include_inactive,
        |path| reader.files.read(path),
    )?
    else {
        mark_changed(stale, slot, &ranked.path)?;
        return Ok(());
    };
    if let Some(limit) = mode.body_prefix() {
        ranked.excerpt = document.body.chars().take(limit).collect();
    }
    if matches!(mode, Mode::Tool | Mode::Recent)
        && (!safe([&ranked.title, &ranked.excerpt])
            || !safe_tool_document(&document, &ranked.path)?)
    {
        result.withheld_revisions.insert(ranked.hash);
        return Ok(());
    }
    let metadata = document.metadata;
    if mode.automatic() {
        let mut references = Vec::new();
        for partner in
            reader.index.related_notes(&ranked.path, metadata.id, request.include_inactive)?
        {
            if read_matching(vault, &partner.path, &partner.version, request.include_inactive)?
                .is_none_or(|live| live.id != partner.id || live.status != partner.status)
            {
                mark_changed(stale, slot, &partner.path)?;
                continue;
            }
            if safe([&partner.title, &partner.path]) {
                references.push(partner);
            }
        }
        if !references.is_empty() {
            result.partners.push(RecallPartners {
                vault_id: vault.identity().into(),
                source_path: ranked.path.clone(),
                references,
            });
        }
    }
    let note = MemorySearchHit {
        scope: metadata.scope,
        path: ranked.path,
        metadata,
        title: ranked.title,
        hash: ranked.hash,
        excerpt: ranked.excerpt,
        score: ranked.score,
    };
    result.hits.push(RecallHit {
        vault_id: vault.identity().into(),
        note,
        semantic_similarity,
        associated: false,
    });
    Ok(())
}

fn mark_changed(
    stale: &mut BTreeMap<usize, BTreeSet<WorkspacePath>>,
    slot: usize,
    path: &str,
) -> MemoryResult<()> {
    let path = WorkspacePath::parse(path).map_err(|_| MemoryError::Invalid("indexed path"))?;
    stale.entry(slot).or_default().insert(path);
    Ok(())
}

fn cache_current(
    readers: &[Reader<'_>],
    hits: &[RecallHit],
    partners: &[RecallPartners],
    include_inactive: bool,
) -> bool {
    let still_matches = |identity: &str, path: &str, hash: &str| {
        readers.iter().find(|reader| reader.vault.identity() == identity).is_some_and(|reader| {
            read_matching(reader.vault, path, hash, include_inactive)
                .is_ok_and(|note| note.is_some())
        })
    };
    hits.iter().all(|hit| still_matches(&hit.vault_id, &hit.note.path, &hit.note.hash))
        && partners.iter().all(|row| {
            row.references
                .iter()
                .all(|partner| still_matches(&row.vault_id, &partner.path, &partner.version))
        })
}

fn failed(reader: &mut Reader<'_>, error: MemoryError, failures: &mut Vec<RecallFailure>) {
    reader.failed = true;
    failures.push(vault_error(reader.vault, error));
}

fn vault_error(vault: &Vault, error: MemoryError) -> RecallFailure {
    RecallFailure::read(vault.scope().scope(), Some(vault.identity().into()), error)
}

pub(super) fn safe_tool_document(note: &crate::MemoryDocument, path: &str) -> MemoryResult<bool> {
    let metadata = serde_json::to_string(&note.metadata)
        .map_err(|_| MemoryError::Invalid("memory search metadata"))?;
    Ok(safe([path, &note.body, &metadata]))
}

pub(super) fn safe<const N: usize>(texts: [&str; N]) -> bool {
    texts.into_iter().all(|text| aura_secret_scanner::detect_text(text).is_none())
}
