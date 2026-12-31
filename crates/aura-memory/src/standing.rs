use crate::{
    recall::{RecallFailure, read_current_document},
    *,
};
use aura_domain_common::{ContentHash, MemoryId, WorkspacePath};
use aura_persistence_v2::memory::StandingPath;

pub const STANDING_BODY_MAX_BYTES: usize = 16 * 1024;
pub const STANDING_CONTEXT_MAX_NOTES: usize = 12;
const PAGE: u32 = 50;

#[derive(Default)]
pub struct StandingContext {
    pub notes: Vec<StandingMemory>,
    pub withheld_credentials: usize,
    pub over_limit: usize,
    pub failures: Vec<RecallFailure>,
}

pub struct StandingMemory {
    pub scope: MemoryScope,
    pub note: MemoryStandingNote,
    pub body: Option<String>,
}

struct StandingCandidate {
    scope: MemoryScope,
    note: MemoryStandingNote,
    importance: u8,
    confidence: f64,
    body: String,
}

#[derive(Default)]
struct StandingCandidates {
    notes: Vec<StandingCandidate>,
    withheld: usize,
    indexed_total: usize,
}

impl MemoryService {
    pub fn standing_for_context(&self, workspace: Option<&MemoryWorkspace>) -> StandingContext {
        let mut result = StandingContext::default();
        let project = workspace
            .map(|workspace| self.vault_for_recall(MemoryScope::Project, workspace))
            .transpose()
            .map(Option::flatten);
        let mut vaults = Vec::new();
        for (scope, opened) in
            [(MemoryScope::Project, project), (MemoryScope::Global, self.global_vault_for_recall())]
        {
            match opened {
                Ok(Some(vault)) => vaults.push(vault),
                Ok(None) => {}
                Err(error) => result.failures.push(RecallFailure::read(scope, None, error)),
            }
        }

        let mut selected = Vec::new();
        let mut total = 0;
        for vault in &vaults {
            match vault.standing_candidates() {
                Ok(entries) => {
                    selected.extend(entries.notes);
                    result.withheld_credentials += entries.withheld;
                    total += entries.indexed_total;
                }
                Err(error) => result.failures.push(standing_failure(vault, error)),
            }
        }
        selected.sort_by(|a, b| {
            b.importance
                .cmp(&a.importance)
                .then_with(|| b.confidence.total_cmp(&a.confidence))
                .then_with(|| a.note.path.cmp(&b.note.path))
                .then_with(|| {
                    (a.scope == MemoryScope::Global).cmp(&(b.scope == MemoryScope::Global))
                })
        });
        result.over_limit = total.saturating_sub(STANDING_CONTEXT_MAX_NOTES);
        let mut left = STANDING_BODY_MAX_BYTES;
        for candidate in selected.into_iter().take(STANDING_CONTEXT_MAX_NOTES) {
            // Only verified Markdown supplies a body or reference. Keeping the bounded snapshot
            // here avoids opening the same file twice during one context preparation.
            let body = if candidate.body.len() <= left {
                left -= candidate.body.len();
                Some(candidate.body)
            } else {
                None
            };
            result.notes.push(StandingMemory {
                scope: candidate.scope,
                note: candidate.note,
                body,
            });
        }
        result
    }
}

fn standing_failure(vault: &Vault, error: MemoryError) -> RecallFailure {
    RecallFailure::read(vault.scope().scope(), Some(vault.identity().into()), error)
}

impl Vault {
    fn standing_candidates(&self) -> MemoryResult<StandingCandidates> {
        let rows = self.standing_index()?.ranked_standing_paths(STANDING_CONTEXT_MAX_NOTES)?;
        let mut result = StandingCandidates {
            indexed_total: rows.first().map_or(0, |row| row.indexed_total),
            ..Default::default()
        };
        for indexed in rows {
            let Some((note, document)) = self.current_standing(indexed.path, false)? else {
                continue;
            };
            if note.withheld_for_credentials == Some(true) {
                result.withheld += 1;
                continue;
            }
            result.notes.push(StandingCandidate {
                scope: self.scope().scope(),
                note,
                importance: document.metadata.importance,
                confidence: document.metadata.confidence,
                body: document.body,
            });
        }
        Ok(result)
    }

    pub fn standing_page(&self, after: Option<&WorkspacePath>) -> MemoryResult<MemoryStandingPage> {
        let rows = self.standing_index()?.standing_paths(
            after.map_or("", WorkspacePath::as_str),
            PAGE + 1,
            true,
        )?;
        let after = if rows.len() > PAGE as usize {
            Some(
                WorkspacePath::parse(&rows[PAGE as usize - 1].path)
                    .map_err(|_| MemoryError::Invalid("indexed standing note path"))?,
            )
        } else {
            None
        };
        let mut notes = Vec::new();
        for row in rows.into_iter().take(PAGE as usize) {
            if let Some((note, document)) = self.current_standing(row, true)? {
                notes.push(desktop_note(note, &document));
            }
        }
        Ok(MemoryStandingPage { notes, after })
    }

    pub fn set_standing(
        &self,
        id: MemoryId,
        expected_hash: &str,
        enabled: bool,
    ) -> MemoryResult<MemoryStandingNote> {
        if !ContentHash::is_valid_hex(expected_hash) {
            return Err(MemoryError::Invalid(
                "expected_hash must be a lowercase BLAKE3 hex digest",
            ));
        }
        let mut read = self.read_id(id)?;
        if read.hash != expected_hash {
            return Err(MemoryError::Conflict { current_hash: read.hash });
        }
        if enabled && !active(read.note.metadata.status) {
            return Err(MemoryError::Invalid("only active or conflicted notes can apply always"));
        }
        if read.note.metadata.always_applies() != enabled {
            let before_recall_rev = Some(self.recall_revision_blocking());
            let old_hash = read.hash.clone();
            read.note.metadata.set_always_applies(enabled);
            let update = MemoryWrite {
                path: read.path.clone(),
                note: read.note.clone(),
                expected_hash: Some(read.hash),
            };
            read.hash = self.write_standing(update)?;
            self.rebind_vectors_for_metadata_edit(
                read.path.as_str(),
                &old_hash,
                &read.hash,
                before_recall_rev,
            );
        }
        Ok(desktop_note(note_view(read.path, read.hash, &read.note), &read.note))
    }

    fn standing_index(&self) -> MemoryResult<crate::recall::RecallReader<'_>> {
        let index = crate::recall::RecallReader::open(self)?;
        if index.recall_readiness(self.identity(), self.scope())? != "ready" {
            return Err(MemoryError::ReadBusy);
        }
        Ok(index)
    }

    fn current_standing(
        &self,
        candidate: StandingPath,
        show_superseded: bool,
    ) -> MemoryResult<Option<(MemoryStandingNote, MemoryDocument)>> {
        let path = WorkspacePath::parse(&candidate.path)
            .map_err(|_| MemoryError::Invalid("indexed standing note path"))?;
        let Some((hash, document)) = read_current_document(self, &path, None)? else {
            return Ok(None);
        };
        // A changed file may still be the same standing note. Only its verified current bytes
        // can supply the body or reference while the watcher catches up.
        if (hash != candidate.hash && document.metadata.id.to_string() != candidate.id)
            || !document.metadata.always_applies()
            || !(active(document.metadata.status)
                || show_superseded && document.metadata.status == MemoryStatus::Superseded)
        {
            return Ok(None);
        }
        Ok(Some((note_view(path, hash, &document), document)))
    }
}

fn active(status: MemoryStatus) -> bool {
    matches!(status, MemoryStatus::Active | MemoryStatus::Conflicted)
}

fn desktop_note(mut view: MemoryStandingNote, document: &MemoryDocument) -> MemoryStandingNote {
    if view.withheld_for_credentials != Some(true) {
        view.title = crate::display::from_safe_body(document, &view.title);
    }
    view
}

fn note_view(path: WorkspacePath, hash: String, document: &MemoryDocument) -> MemoryStandingNote {
    let title = document.title();
    let suspected = [document.body.as_str(), title.as_str(), path.as_str()]
        .into_iter()
        .any(|text| aura_secret_scanner::detect_text(text).is_some());
    MemoryStandingNote {
        id: document.metadata.id,
        title,
        path,
        hash,
        status: document.metadata.status,
        enabled: document.metadata.always_applies(),
        withheld_for_credentials: suspected.then_some(true),
    }
}
