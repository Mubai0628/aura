use super::*;
use aura_config::SimilarMemoryPolicy;
use aura_domain_common::{MemoryId, UtcTimestamp};
use aura_fs_tools::vault::VaultFileError;

pub(super) enum Mutation {
    Status(MemoryStatus),
    Delete,
}

fn rejected(item: usize, issue: &'static str) -> NativeMemoryMutation {
    NativeMemoryMutation {
        item: item as u32,
        state: NativeMemoryMutationState::Rejected,
        note: None,
        reference: None,
        issue: Some(issue.into()),
        similar: Vec::new(),
    }
}

pub(super) fn create(
    memory: &MemoryService,
    vault: &Vault,
    session: SessionId,
    actor: &WriteActor,
    input: NativeMemoryCreateInput,
    defaulted_scope: bool,
) -> MemoryResult<NativeMemoryMutationResult> {
    let mut result = result(vault, input.items.len(), defaulted_scope)?;
    let policy = memory.native_association_settings().similar_memory_policy;
    let seen = input
        .items
        .iter()
        .map(|item| {
            item.changes.as_ref().map(|reference| memory.references.resolve(session, reference))
        })
        .collect::<Vec<_>>();
    for (item, (request, seen)) in input.items.into_iter().zip(seen).enumerate() {
        let mut row = rejected(item, "unknown or stale memory number");
        if request.changes.is_some() && request.confirm_new {
            row.issue = Some("choose either changes or confirm_new".into());
            result.entries.push(row);
            continue;
        }
        let old = if let Some(seen) = seen {
            match target(vault, seen) {
                Ok(Target::Current(old)) => Some(old),
                Ok(Target::Changed(current)) => {
                    result.entries.push(conflict(memory, vault, session, item, *current)?);
                    continue;
                }
                Err(MemoryError::NotFound) => {
                    result.entries.push(row);
                    continue;
                }
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        let mut note = MemoryDocument {
            metadata: MemoryMetadata::new(
                vault.scope().scope(),
                crate::writer::placement::CATEGORY.into(),
            ),
            body: request.body,
        };
        confidence(&mut note, request.confidence.as_ref(), &mut result.notices, item);
        if !request.confirm_new && old.is_none() {
            row.similar = super::similar::find(memory, vault, session, &note.body, None)?;
        }
        if !row.similar.is_empty() && policy == SimilarMemoryPolicy::BlockCreate {
            row.state = NativeMemoryMutationState::Similar;
            row.issue = Some("Use memory.update for the same note, retry create with changes set to the old memory number to keep both statements, or retry with confirm_new=true for a different matter.".into());
            result.entries.push(row);
            continue;
        }
        let id = note.metadata.id;
        match save_new(vault, &note, actor, old.as_deref()) {
            Ok(hash) => {
                memory.record_content_weight_day();
                acknowledge(memory, vault, session, id, &hash, &mut row);
                if let Some(old) = old
                    && let Err(error) =
                        memory.record_statement_change(vault.scope(), session, &old, id, &hash)
                {
                    memory.record_native_control_failure(error);
                    result.notices.push(format!("Item {} saved. The change-of-statement link could not be recorded. Check Memory settings before retrying the link.", item + 1));
                }
            }
            Err(MemoryError::Conflict { .. }) if old.is_some() => {
                if let Some(old) = old {
                    row = conflict(
                        memory,
                        vault,
                        session,
                        item,
                        vault.read_id(old.note.metadata.id)?,
                    )?;
                }
            }
            Err(error) => classify(error, &mut row)?,
        }
        result.entries.push(row);
    }
    Ok(result)
}

pub(super) fn update(
    memory: &MemoryService,
    vault: &Vault,
    session: SessionId,
    actor: &WriteActor,
    input: NativeMemoryUpdateInput,
    defaulted_scope: bool,
) -> MemoryResult<NativeMemoryMutationResult> {
    let mut result = result(vault, input.items.len(), defaulted_scope)?;
    let seen = input
        .items
        .iter()
        .map(|item| memory.references.resolve(session, &item.reference))
        .collect::<Vec<_>>();
    for (item, (patch, seen)) in input.items.into_iter().zip(seen).enumerate() {
        let mut row = rejected(item, "unknown or stale memory number");
        let mut current = match target(vault, seen) {
            Ok(Target::Current(note)) => note,
            Ok(Target::Changed(current)) => {
                result.entries.push(conflict(memory, vault, session, item, *current)?);
                continue;
            }
            Err(MemoryError::NotFound) => {
                result.entries.push(row);
                continue;
            }
            Err(error) => return Err(error),
        };
        let id = current.note.metadata.id;
        let changed_body = patch.body.filter(|body| *body != current.note.body);
        if let Some(body) = &changed_body {
            current.note.body.clone_from(body);
        }
        let old_confidence = current.note.metadata.confidence;
        if let Some(status) = patch.status {
            current.note.metadata.status = status.into();
        }
        confidence(&mut current.note, patch.confidence.as_ref(), &mut result.notices, item);
        let visibility_only = current.note.metadata.status == MemoryStatus::Forgotten
            && changed_body.is_none()
            && current.note.metadata.confidence == old_confidence;
        if !visibility_only {
            current.note.metadata.updated_at = UtcTimestamp::now();
        }
        let write = MemoryWrite {
            path: current.path,
            note: current.note,
            expected_hash: Some(current.hash),
        };
        let active =
            matches!(write.note.metadata.status, MemoryStatus::Active | MemoryStatus::Conflicted);
        let written = if visibility_only {
            vault
                .change_forgotten(
                    id,
                    write.expected_hash.as_deref().expect("existing note"),
                    MemoryForgetAction::Forget,
                    actor,
                )
                .map(|(hash, _)| hash)
        } else {
            vault.write_native(write, actor, None)
        };
        match written {
            Ok(hash) => {
                if !visibility_only {
                    memory.record_content_weight_day();
                }
                acknowledge(memory, vault, session, id, &hash, &mut row);
                if let Some(body) = changed_body.filter(|_| active) {
                    match super::similar::find(memory, vault, session, &body, Some(id)) {
                        Ok(hints) => row.similar = hints,
                        Err(error) => {
                            memory.record_native_control_failure(error);
                            result.notices.push(format!(
                                "Item {} saved. Similar memories could not be checked.",
                                item + 1
                            ));
                        }
                    }
                }
            }
            Err(MemoryError::Conflict { .. }) => {
                row = conflict(memory, vault, session, item, vault.read_id(id)?)?
            }
            Err(error) => classify(error, &mut row)?,
        }
        result.entries.push(row);
    }
    Ok(result)
}

pub(super) fn targets(
    memory: &MemoryService,
    vault: &Vault,
    session: SessionId,
    actor: &WriteActor,
    input: NativeMemoryTargets,
    edit: Mutation,
    defaulted_scope: bool,
) -> MemoryResult<NativeMemoryMutationResult> {
    let mut result = result(vault, input.targets.len(), defaulted_scope)?;
    let seen = input
        .targets
        .iter()
        .map(|reference| memory.references.resolve(session, reference))
        .collect::<Vec<_>>();
    for (item, (reference, seen)) in input.targets.into_iter().zip(seen).enumerate() {
        let mut row = rejected(item, "unknown or stale memory number");
        let mut current = match target(vault, seen) {
            Ok(Target::Current(note)) => note,
            Ok(Target::Changed(current)) => {
                result.entries.push(conflict(memory, vault, session, item, *current)?);
                continue;
            }
            Err(MemoryError::NotFound) => {
                result.entries.push(row);
                continue;
            }
            Err(error) => return Err(error),
        };
        let id = current.note.metadata.id;
        let commit = match edit {
            Mutation::Delete => vault.delete(&[(id, current.hash)], actor),
            Mutation::Status(MemoryStatus::Forgotten) => vault
                .change_forgotten(id, &current.hash, MemoryForgetAction::Forget, actor)
                .map(|_| ()),
            Mutation::Status(status) => {
                current.note.metadata.status = status;
                current.note.metadata.updated_at = UtcTimestamp::now();
                vault
                    .write_native(
                        MemoryWrite {
                            path: current.path,
                            note: current.note,
                            expected_hash: Some(current.hash),
                        },
                        actor,
                        None,
                    )
                    .map(|_| ())
            }
        };
        match commit {
            Ok(()) => {
                row.state = NativeMemoryMutationState::Applied;
                row.issue = None;
                row.reference = Some(reference);
            }
            Err(MemoryError::Conflict { .. }) => {
                row = conflict(memory, vault, session, item, vault.read_id(id)?)?
            }
            Err(error) => classify(error, &mut row)?,
        }
        result.entries.push(row);
    }
    Ok(result)
}

enum Target {
    Current(Box<MemoryRead>),
    Changed(Box<MemoryRead>),
}

fn target(vault: &Vault, seen: MemoryResult<Seen>) -> MemoryResult<Target> {
    let seen = seen?;
    let read = match vault.read_id(seen.id_in(vault.scope())?) {
        Err(MemoryError::File(VaultFileError::Io(error)))
            if error.kind() == std::io::ErrorKind::NotFound =>
        {
            return Err(MemoryError::NotFound);
        }
        result => result?,
    };
    if read.note.metadata.status == MemoryStatus::Forgotten {
        return Err(MemoryError::NotFound);
    }
    if read.hash == seen.hash {
        Ok(Target::Current(Box::new(read)))
    } else {
        Ok(Target::Changed(Box::new(read)))
    }
}

fn conflict(
    memory: &MemoryService,
    vault: &Vault,
    session: SessionId,
    item: usize,
    current: MemoryRead,
) -> MemoryResult<NativeMemoryMutation> {
    let note = memory.show(session, vault.scope(), current)?;
    Ok(NativeMemoryMutation {
        item: item as u32,
        state: NativeMemoryMutationState::Conflict,
        reference: Some(note.reference.clone()),
        note: Some(note),
        issue: Some(
            "The note changed after it was shown. Use the current version before retrying.".into(),
        ),
        similar: Vec::new(),
    })
}

fn result(
    vault: &Vault,
    count: usize,
    defaulted: bool,
) -> MemoryResult<NativeMemoryMutationResult> {
    if count == 0 || count > MAX_BATCH {
        return Err(MemoryError::Invalid("batch size must be 1..100"));
    }
    Ok(NativeMemoryMutationResult {
        scope: vault.scope().scope(),
        entries: Vec::with_capacity(count),
        notices: if defaulted {
            vec!["Unrecognized scope; used the conversation's project Vault.".into()]
        } else {
            Vec::new()
        },
    })
}

fn confidence(
    note: &mut MemoryDocument,
    raw: Option<&Value>,
    notices: &mut Vec<String>,
    index: usize,
) {
    let Some(raw) = raw.filter(|value| !value.is_null()) else { return };
    if let Some(value) = raw.as_f64().filter(|value| value.is_finite()) {
        let clamped = value.clamp(0.0, 1.0);
        if clamped != value {
            notices.push(format!("Item {}: confidence clipped to 0–1.", index + 1));
        }
        note.metadata.confidence = clamped;
    } else {
        notices.push(format!("Item {}: ignored invalid confidence.", index + 1));
    }
}

fn classify(error: MemoryError, row: &mut NativeMemoryMutation) -> MemoryResult<()> {
    row.issue = Some(
        match error {
            MemoryError::Capacity => {
                "Vault capacity is 10,000 notes. Move some notes out of this Vault and retry."
            }
            MemoryError::ForgetState => {
                "memory status changed; reread the current note before retrying"
            }
            MemoryError::Format(_) => "invalid note body",
            MemoryError::Secret { .. } => "note may contain a credential; remove it before saving",
            MemoryError::NotFound => "memory no longer exists",
            MemoryError::Conflict { .. } => "memory file changed; try again",
            MemoryError::RolledBack { .. } => "file write failed and rolled back; try again",
            MemoryError::Invalid(reason) => reason,
            other => return Err(other),
        }
        .into(),
    );
    Ok(())
}

fn acknowledge(
    memory: &MemoryService,
    vault: &Vault,
    session: SessionId,
    id: MemoryId,
    hash: &str,
    row: &mut NativeMemoryMutation,
) {
    row.state = NativeMemoryMutationState::Applied;
    row.issue = None;
    match memory.references.show(session, &[Seen::new(vault.scope(), id, hash.into())]) {
        Ok(numbers) => row.reference = numbers.into_iter().next(),
        Err(error) => {
            memory.record_native_control_failure(error);
            row.issue = Some("The note was saved. Its conversation number could not be recorded. Search for the saved note after restoring the memory data.".into());
        }
    }
}

fn save_new(
    vault: &Vault,
    note: &MemoryDocument,
    actor: &WriteActor,
    old: Option<&MemoryRead>,
) -> MemoryResult<String> {
    let mut used = crate::writer::placement::used_filenames(vault)?;
    let title = crate::shown_title(note);
    let compare = old.map(|read| (read.note.metadata.id, read.hash.as_str()));
    for _ in 0..8 {
        let (name, path) = crate::writer::placement::native_path(&title, &used)?;
        let result = vault.write_native(
            MemoryWrite { path, note: note.clone(), expected_hash: None },
            actor,
            compare,
        );
        if !matches!(
            &result,
            Err(MemoryError::Conflict { .. } | MemoryError::File(VaultFileError::Conflict { .. }))
        ) {
            return result;
        }
        if let Some((id, expected)) = compare
            && vault.read_id(id)?.hash != expected
        {
            return result;
        }
        used.insert(name);
    }
    Err(MemoryError::Invalid("memory filename changed repeatedly; retry creating the note"))
}
