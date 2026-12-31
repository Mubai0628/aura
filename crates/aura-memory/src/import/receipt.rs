use super::*;

/// The previous desktop rejects additional fields in both receipts and entries. Keep
/// progress and recheck flags in a disposable supplement, scoped to one task. A scan is
/// inert to that desktop; only a fully checked preview may be confirmed there.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Progress {
    id: ArtifactId,
    scanning: bool,
    review: Vec<u32>,
}

impl Vault {
    fn progress_path(&self) -> PathBuf {
        self.import_path().with_extension("progress.json")
    }

    pub(super) fn read_import(&self) -> MemoryResult<Option<Task>> {
        self.require_available()?;
        let Some(mut task) = persistence::read::<Task>(&self.import_path())? else {
            return Ok(None);
        };
        if task.owner != self.scope()
            || task.candidates.len() > MAX_USER_NOTES
            || task.candidates.iter().enumerate().any(|(i, c)| i != c.entry.index as usize)
        {
            return Err(MemoryError::ImportState);
        }
        if matches!(task.phase, MemoryImportPhase::Preview | MemoryImportPhase::Cancelled)
            && let Some(progress) = persistence::read::<Progress>(&self.progress_path())?
            && progress.id == task.id
        {
            if progress.scanning && task.phase == MemoryImportPhase::Cancelled {
                task.phase = MemoryImportPhase::Scanning;
            }
            for index in progress.review {
                let row =
                    task.candidates.get_mut(index as usize).ok_or(MemoryError::ImportState)?;
                row.entry.review = Some(true);
            }
        }
        Ok(Some(task))
    }

    pub(super) fn save_import(&self, task: &Task) -> MemoryResult<()> {
        let scanning = task.phase == MemoryImportPhase::Scanning;
        let review = task
            .candidates
            .iter()
            .filter(|c| c.entry.review == Some(true))
            .map(|c| c.entry.index)
            .collect::<Vec<_>>();
        let has_review = !review.is_empty();
        if scanning
            || matches!(task.phase, MemoryImportPhase::Preview | MemoryImportPhase::Cancelled)
        {
            persistence::save(&self.progress_path(), &Progress { id: task.id, scanning, review })?;
        }
        if !scanning && !has_review {
            return persistence::save(&self.import_path(), task);
        }
        let mut legacy = task.clone();
        if scanning {
            legacy.phase = MemoryImportPhase::Cancelled;
        }
        for candidate in &mut legacy.candidates {
            candidate.entry.review = None;
        }
        persistence::save(&self.import_path(), &legacy)
    }
}
