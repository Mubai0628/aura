//! Pure batch preparation, shared by publication and consolidation preflight.
use super::*;
pub(super) struct Prepared {
    pub changes: Vec<VaultChange>,
    pub files: Vec<IndexedFile>,
    pub history: Vec<MemoryHistory>,
    pub forget_records: Vec<crate::forgotten::records::ForgetRecord>,
}
pub(super) fn prepare(
    vault: &Vault,
    state: &VaultState,
    writes: &[MemoryWrite],
    actor: &WriteActor,
    mode: WriteMode<'_>,
) -> MemoryResult<Prepared> {
    let maintain_relations = matches!(mode, WriteMode::Legacy);
    if writes.is_empty() || writes.len() > MAX_BATCH {
        return Err(MemoryError::Invalid("batch size must be 1..100"));
    }
    if state.recovery_required {
        return Err(MemoryError::RecoveryRequired);
    }
    let mut expanded = writes.to_vec();
    let superseded = writes
        .iter()
        .filter(|_| maintain_relations)
        .flat_map(|w| w.note.metadata.supersedes_ids.iter().copied())
        .collect::<BTreeSet<_>>();
    for id in superseded {
        if let Some(old) = expanded.iter_mut().find(|w| w.note.metadata.id == id) {
            old.note.metadata.status = crate::MemoryStatus::Superseded;
            old.note.metadata.updated_at = UtcTimestamp::now();
        } else {
            let path = state
                .index
                .path_for_id(&id.to_string())?
                .ok_or(MemoryError::Invalid("superseded note missing or in another Vault"))?;
            let path =
                WorkspacePath::parse(path).map_err(|_| MemoryError::Invalid("indexed path"))?;
            let mut old = read_path(state, &path, vault.scope().scope())?;
            old.note.metadata.status = crate::MemoryStatus::Superseded;
            old.note.metadata.updated_at = UtcTimestamp::now();
            expanded.push(MemoryWrite { path, note: old.note, expected_hash: Some(old.hash) });
        }
    }
    if expanded.len() > MAX_BATCH {
        return Err(MemoryError::Invalid("batch including superseded notes exceeds 100"));
    }
    let writes = expanded.as_slice();
    let mut ids = BTreeSet::new();
    let mut paths = BTreeSet::new();
    let mut changes = vec![];
    let mut files = vec![];
    let mut history = vec![];
    let mut forget_records = Vec::new();
    for (i, write) in writes.iter().enumerate() {
        if !ids.insert(write.note.metadata.id) || !paths.insert(write.path.as_str().to_lowercase())
        {
            return Err(MemoryError::Invalid("duplicate batch entry"));
        }
        if write.note.metadata.scope != vault.scope().scope() || !writable_note_path(&write.path) {
            return Err(MemoryError::Invalid("Vault path or scope"));
        }
        let old = existing(state, &write.path, vault.scope().scope())?;
        let current = old.as_ref().map(|r| r.hash.clone());
        if current != write.expected_hash {
            return Err(MemoryError::Conflict {
                current_hash: current.unwrap_or_else(|| "absent".into()),
            });
        }
        if let Some(old) = &old {
            if old.note.metadata.id != write.note.metadata.id
                || old.note.metadata.created_at != write.note.metadata.created_at
            {
                return Err(MemoryError::Invalid("stable memory identity/creation time"));
            }
        } else if state.index.contains_id(&write.note.metadata.id.to_string())? {
            return Err(MemoryError::Invalid("memory id already exists"));
        }
        let at = UtcTimestamp::now();
        let mut note = write.note.clone();
        if let Some(old) = &old {
            note.metadata.settle_unknown_fields(&old.note.metadata);
        }
        let text = if matches!(mode, WriteMode::Visibility) {
            let old = old.as_ref().ok_or(MemoryError::NotFound)?;
            if (old.note.metadata.status == crate::MemoryStatus::Forgotten)
                == (note.metadata.status == crate::MemoryStatus::Forgotten)
            {
                return Err(MemoryError::ForgetState);
            }
            let raw = state.fs.read(&write.path)?;
            if raw.hash != old.hash {
                return Err(MemoryError::Conflict { current_hash: raw.hash });
            }
            let source =
                std::str::from_utf8(&raw.bytes).map_err(|_| MemoryError::Invalid("note UTF-8"))?;
            crate::replace_status(source, note.metadata.status)?
        } else {
            render_update(state, &write.path, &mut note, old.as_ref(), mode, actor, at)?
        };
        let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
        let origin = match mode {
            WriteMode::Import(origins) => Some(origins[i].clone()),
            _ => None,
        };
        let action = match (old.as_ref().map(|r| r.note.metadata.status), note.metadata.status) {
            (None, _) if origin.is_some() => "import",
            (None, _) => "create",
            (Some(previous), crate::MemoryStatus::Forgotten)
                if previous != crate::MemoryStatus::Forgotten =>
            {
                forget_records.push(crate::forgotten::records::ForgetRecord {
                    id: note.metadata.id,
                    previous,
                    after_hash: hash.clone(),
                    at,
                });
                "forget"
            }
            (Some(crate::MemoryStatus::Forgotten), current)
                if current != crate::MemoryStatus::Forgotten =>
            {
                "restore"
            }
            _ => "update",
        };
        files.push(IndexedFile {
            path: write.path.as_str().into(),
            hash: hash.clone(),
            note: Some(note),
            invalid_reason: None,
            stamp: None,
        });
        changes.push(VaultChange {
            path: write.path.clone(),
            expected_hash: write.expected_hash.clone(),
            bytes: Some(text.into_bytes()),
        });
        history.push(MemoryHistory {
            id: Some(write.note.metadata.id),
            path: write.path.as_str().into(),
            action: action.into(),
            actor: actor.kind.clone(),
            session_id: actor.session_id,
            turn_id: actor.turn_id.clone(),
            before_hash: write.expected_hash.clone(),
            after_hash: Some(hash),
            title: if origin.is_some() {
                crate::import::safe_title(&write.note.title()).to_owned()
            } else {
                write.note.title()
            },
            at,
            import_source: origin,
        });
    }
    if maintain_relations {
        for write in writes {
            validate_relations(state, &write.note, &ids)?;
        }
    }
    let added = changes.iter().filter(|change| change.expected_hash.is_none()).count();
    if added > 0 {
        let maximum = crate::index::MAX_USER_NOTES.saturating_sub(added);
        match state.fs.check_markdown_capacity(maximum) {
            Ok(()) => {}
            Err(VaultFileError::NoteLimit { .. }) => return Err(MemoryError::Capacity),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(Prepared { changes, files, history, forget_records })
}

fn render_update(
    state: &VaultState,
    path: &WorkspacePath,
    note: &mut MemoryDocument,
    old: Option<&crate::MemoryRead>,
    mode: WriteMode<'_>,
    actor: &WriteActor,
    at: UtcTimestamp,
) -> MemoryResult<String> {
    if matches!(mode, WriteMode::Native) {
        actor.stamp(note);
    }
    crate::provenance::stamp(
        note,
        old.map(|read| read.provenance.clone().unwrap_or_default()),
        actor,
        at,
    )?;
    let (importance, recall_weight) = if let Some(prev) = old {
        let raw = state.fs.read(path)?;
        let source =
            std::str::from_utf8(&raw.bytes).map_err(|_| MemoryError::Invalid("note UTF-8"))?;
        let mut header = source.lines().skip(1).take_while(|line| line.trim() != "---");
        let fields = header
            .by_ref()
            .filter_map(|line| line.split_once(':').map(|(key, _)| key.trim()))
            .collect::<BTreeSet<_>>();
        (
            fields.contains("importance")
                || note.metadata.importance != prev.note.metadata.importance,
            fields.contains("recall_weight")
                || note.metadata.recall_weight.to_bits()
                    != prev.note.metadata.recall_weight.to_bits(),
        )
    } else if matches!(mode, WriteMode::Import(_)) {
        (note.metadata.importance != 3, (note.metadata.recall_weight - 1.0).abs() > f64::EPSILON)
    } else {
        let write_legacy = !matches!(mode, WriteMode::Native);
        (write_legacy, write_legacy)
    };
    let text = crate::render_with_weights(note, importance, recall_weight)?;
    if !matches!(mode, WriteMode::Import(_))
        && let Some(kind) = aura_secret_scanner::detect_text(&text)
    {
        return Err(MemoryError::Secret { kind });
    }
    Ok(text)
}
