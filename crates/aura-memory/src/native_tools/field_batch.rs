use super::*;
use crate::recall::{self, RecallReader};
use aura_domain_common::WorkspacePath;
use std::collections::{BTreeMap, BTreeSet};

impl MemoryService {
    pub(super) fn search_fields(
        &self,
        vault: &Vault,
        workspace: &MemoryWorkspace,
        session: SessionId,
        input: &MemorySearchInput,
    ) -> MemoryResult<MemorySearchToolResult> {
        let mut batch = read_batch(vault, input)?;
        if !batch.stale.is_empty() {
            // Discard every group before retrying. Do not publish conversation numbers
            // from a partial attempt or combine revisions from different attempts.
            let paths = batch.stale.iter().cloned().collect::<Vec<_>>();
            if vault.refresh_recalled_paths(&paths).is_ok() {
                batch = read_batch(vault, input)?;
            }
        }
        vault.require_available()?;
        // Only displayed revisions can acquire numbers in the session.
        let direct = batch
            .results
            .iter()
            .flat_map(|group| &group.hits)
            .map(|hit| Seen::new(vault.scope(), hit.metadata.id, hit.hash.clone()))
            .collect::<Vec<_>>();
        self.number_groups(vault, workspace, session, input, &mut batch.results, &direct)?;
        Ok(MemorySearchToolResult { scope: input.scope, results: batch.results })
    }
}

#[derive(Default)]
struct Batch {
    results: Vec<MemoryQueryResult>,
    stale: BTreeSet<WorkspacePath>,
}

/// Protect each group's best hits. Only verified, visible results compete for the
/// shared budget. At equal depth, the earlier query wins the last slot.
fn make_room(previous: &mut [MemoryQueryResult], count: usize) -> bool {
    if previous.iter().map(|g| g.hits.len()).sum::<usize>() + count < 100 {
        return true;
    }
    // The last group of maximum size loses its lowest-ranked result. If it would
    // be this group, a later candidate from this query cannot fit either.
    let Some(longest) = previous.iter_mut().max_by_key(|g| g.hits.len()) else {
        return false;
    };
    if longest.hits.len() <= count + 1 {
        return false;
    }
    longest.hits.pop();
    longest.more = true;
    true
}

fn read_batch(vault: &Vault, input: &MemorySearchInput) -> MemoryResult<Batch> {
    vault.require_available()?;
    let reader = RecallReader::open(vault)?;
    let ready = reader.recall_readiness(vault.identity(), vault.scope())? == "ready"
        && !vault.rebuilding.load(std::sync::atomic::Ordering::Acquire);
    let mut files = vault.fs.read_batch();
    let mut batch = Batch::default();
    let mut published = BTreeMap::new();
    for q in &input.queries {
        let mut group = MemoryQueryResult { incomplete: !ready, ..Default::default() };
        let mut withheld = BTreeSet::new();
        let mut failure = None;
        reader.visit_field_candidates(q, |path, hash| {
            let document =
                recall::read_document_with(vault, &path, Some(&hash), q.status.is_some(), |p| {
                    files.read(p)
                });
            let note = match document {
                Ok(Some(note)) => note,
                Ok(None) => {
                    group.incomplete = true;
                    if let Ok(p) = WorkspacePath::parse(&path) {
                        batch.stale.insert(p);
                    }
                    return true;
                }
                Err(error) => {
                    failure = Some(error);
                    return false;
                }
            };
            if q.status.is_some_and(|status| status != note.metadata.status)
                || q.category.as_ref().is_some_and(|c| c != &note.metadata.category)
            {
                return true;
            }
            let matches = fields::matches(&q.fields, &q.query, &path, &note);
            if matches.is_empty() {
                return true;
            }
            let subject_matches = if let Some(subject) = &q.subject {
                let evidence = fields::matches(&subject.fields, &subject.query, &path, &note);
                if evidence.is_empty() {
                    return true;
                }
                evidence
            } else {
                Vec::new()
            };
            match recall::safe_tool_document(&note, &path) {
                Ok(true) => {}
                Ok(false) => {
                    withheld.insert(hash);
                    return true;
                }
                Err(error) => {
                    failure = Some(error);
                    return false;
                }
            }
            if group.hits.len() == q.hit_limit() || !make_room(&mut batch.results, group.hits.len())
            {
                group.more = true;
                return false;
            }
            let id = note.metadata.id;
            if let Some(other) = published.insert(id, hash.clone())
                && other != hash
            {
                failure = Some(MemoryError::Invalid("memory revision changed during batch search"));
                return false;
            }
            let mut superseded_by = Vec::new();
            if note.metadata.status == MemoryStatus::Superseded
                && recall::history::replacements(
                    vault,
                    &reader,
                    id,
                    &mut superseded_by,
                    &mut withheld,
                )
                .is_err()
            {
                group.incomplete = true;
            }
            group.hits.push(MemorySearchToolHit {
                reference: String::new(),
                path,
                title: note.title(),
                metadata: MemoryHitMetadata {
                    id,
                    status: note.metadata.status,
                    conflicts_with_ids: note.metadata.conflicts_with_ids,
                },
                hash,
                matches,
                subject_matches,
                superseded_by,
                related: Vec::new(),
            });
            true
        })?;
        if let Some(error) = failure {
            return Err(error);
        }
        group.withheld_for_credentials = withheld.len() as u32;
        if !withheld.is_empty() {
            group.notice = Some(WITHHELD.into());
        }
        batch.results.push(group);
    }
    Ok(batch)
}
