use super::*;
use aura_memory_embedding::EmbeddingGuard;
use std::collections::BTreeSet;

type RemotePlan = (Vec<NoteUpdate>, BTreeMap<String, EncodedInput>);

impl VaultVectors {
    pub(super) fn prepare_remote(
        &self,
        vault: &Vault,
        source: &dyn EmbeddingSource,
        db: &VectorStore,
        work: &Work,
        budget: Budget,
    ) -> Result<RemotePlan, EmbeddingError> {
        let current = || {
            self.engine.epoch.load(Ordering::Acquire) == work.epoch
                && vault.active_project_generation() == Some(work.project_generation)
        };
        let mut pending = BTreeMap::new();
        let mut notes = Vec::new();
        // Finish a single transport batch before checking pressure again.
        let limit = budget.remote_limit(source.space().spec().batch);
        'notes: for (path, revision) in work.pending.iter().take(budget.notes) {
            if !notes.is_empty() && budget.spent() {
                break;
            }
            if !current() {
                return Err(EmbeddingError::SelectionChanged);
            }
            let relative = WorkspacePath::parse(path).map_err(|_| EmbeddingError::Pending)?;
            let (_, note) = crate::recall::read_current_document(vault, &relative, Some(revision))
                .map_err(|_| EmbeddingError::Pending)?
                .ok_or(EmbeddingError::Pending)?;
            let mut row = NoteUpdate {
                path: path.clone(),
                revision: revision.clone(),
                segments: Vec::new(),
                withheld: None,
            };
            if !matches!(
                note.metadata.status,
                crate::MemoryStatus::Active | crate::MemoryStatus::Conflicted
            ) {
                return Err(EmbeddingError::Pending);
            }
            if aura_secret_scanner::detect_text(&note.body).is_some() {
                row.withheld = Some(EmbeddingError::Credentials);
            } else {
                let (body, _) =
                    aura_memory_association_core::text::strip_managed_wikilink_lines(&note.body);
                for segment in split(&body, source.space().spec().max_input_bytes) {
                    let input = EmbeddingInput { text: segment, kind: EmbeddingKind::Note };
                    let key = input.revision().to_string();
                    if !pending.contains_key(&key) && !db.has_vector(&key)? {
                        if pending.len() >= limit {
                            break 'notes;
                        }
                        pending.insert(
                            key.clone(),
                            (segment.to_owned(), relative.clone(), revision.clone()),
                        );
                    }
                    row.segments.push(key);
                }
            }
            notes.push(row);
        }
        let pending = pending.iter().collect::<Vec<_>>();
        let mut added = BTreeMap::new();
        for rows in pending.chunks(source.space().spec().batch) {
            let inputs = rows
                .iter()
                .map(|(_, (text, _, _))| EmbeddingInput { text, kind: EmbeddingKind::Note })
                .collect::<Vec<_>>();
            let origins = rows
                .iter()
                .map(|(_, (_, path, hash))| (path.clone(), hash.clone()))
                .collect::<BTreeSet<_>>();
            let owner = self.vault.clone();
            let engine = Arc::clone(&self.engine);
            let epoch = work.epoch;
            let generation = work.project_generation;
            let guard = EmbeddingGuard::new(move || {
                let vault = owner.upgrade().ok_or(EmbeddingError::SelectionChanged)?;
                if engine.epoch.load(Ordering::Acquire) != epoch
                    || vault.active_project_generation() != Some(generation)
                {
                    return Err(EmbeddingError::SelectionChanged);
                }
                for (path, hash) in &origins {
                    let (_, note) = crate::recall::read_current_document(&vault, path, Some(hash))
                        .map_err(|_| EmbeddingError::Pending)?
                        .ok_or(EmbeddingError::Pending)?;
                    if !matches!(
                        note.metadata.status,
                        crate::MemoryStatus::Active | crate::MemoryStatus::Conflicted
                    ) {
                        return Err(EmbeddingError::Pending);
                    }
                }
                Ok(())
            });
            let batch = self.engine.scheduler.encode_guarded(
                source,
                &inputs,
                Priority::Background,
                guard,
            )?;
            for ((key, _), vector) in rows.iter().zip(batch.inputs) {
                if vector.truncated {
                    return Err(EmbeddingError::InputLimit);
                }
                added.insert((*key).clone(), vector);
            }
        }
        Ok((notes, added))
    }
}
