use super::*;
use aura_domain_common::{MemoryId, WorkspacePath};
use aura_memory_canvas_core::{Note, NoteKey, Scope};
mod literal;
pub(crate) use literal::{LiteralMatches, import_body_hash};

pub(super) fn find(
    service: &MemoryService,
    vault: &Vault,
    session: SessionId,
    body: &str,
    excluding: Option<MemoryId>,
) -> MemoryResult<Vec<MemorySimilarReference>> {
    if aura_secret_scanner::detect_text(body).is_some() {
        return Ok(Vec::new());
    }
    let literal_paths = vault.lock().index.active_exact_body_paths(body, 8)?;
    let encoded = crate::semantic::encode_for_update(vault, body).ok().flatten();
    let mut found = Vec::new();
    for path in literal_paths {
        let Ok(path) = WorkspacePath::parse(path) else { continue };
        let Ok(note) = vault.read_path(&path) else { continue };
        if excluding != Some(note.note.metadata.id)
            && matches!(note.note.metadata.status, MemoryStatus::Active | MemoryStatus::Conflicted)
            && normalized_lines(&note.note.body) == normalized_lines(body)
            && safe_read(&note)?
        {
            found.push((note, 1.0, preview(body, None), preview(body, None)));
        }
    }
    if let Some((snapshot, vector, paths)) = encoded {
        let profile = snapshot.topic.as_ref().expect("calibrated update source");
        let scope = match vault.scope() {
            VaultScope::Global => Scope::Global,
            VaultScope::Project { workspace_id } => Scope::Project(workspace_id.to_string()),
        };
        let key = |id: String| NoteKey { scope: scope.clone(), vault: vault.identity().into(), id };
        let mut incoming = Note::new(
            key("incoming".into()),
            blake3::hash(body.as_bytes()).to_hex().to_string(),
            true,
        );
        incoming.extract(body.lines().next().unwrap_or_default(), body);
        incoming.vector = vector;
        for path in paths {
            let Ok(path) = WorkspacePath::parse(path) else { continue };
            let Ok(note) = vault.read_path(&path) else { continue };
            if excluding == Some(note.note.metadata.id)
                || found.iter().any(|(old, ..)| old.note.metadata.id == note.note.metadata.id)
                || !matches!(
                    note.note.metadata.status,
                    MemoryStatus::Active | MemoryStatus::Conflicted
                )
                || !safe_read(&note)?
            {
                continue;
            }
            let mut existing =
                Note::new(key(note.note.metadata.id.to_string()), note.hash.clone(), true);
            existing.extract(&note.note.title(), &note.note.body);
            existing.vector = snapshot.evidence(path.as_str(), &note.hash, &note.note.body);
            if let Some(hint) =
                aura_memory_canvas_core::recommend_revision(&incoming, &existing, profile)
            {
                let left = hint.best_pair.as_ref().and_then(|p| p.left_span);
                let right = hint.best_pair.as_ref().and_then(|p| p.right_span);
                let closest_new = preview(body, left.map(|s| (s.start, s.end)));
                let closest_existing = preview(&note.note.body, right.map(|s| (s.start, s.end)));
                found.push((note, hint.rank_score, closest_new, closest_existing));
            }
        }
    }
    found.sort_by(|(a, s, ..), (b, t, ..)| {
        t.total_cmp(s).then(a.path.as_str().cmp(b.path.as_str()))
    });
    found.truncate(3);
    let seen = found
        .iter()
        .map(|(note, ..)| Seen::new(vault.scope(), note.note.metadata.id, note.hash.clone()))
        .collect::<Vec<_>>();
    let numbers = service.references.show(session, &seen)?;
    Ok(found
        .into_iter()
        .zip(numbers)
        .map(|((_, score, closest_new_passage, closest_existing_passage), reference)| {
            MemorySimilarReference {
                reference,
                score,
                closest_existing_passage,
                closest_new_passage,
            }
        })
        .collect())
}

fn normalized_lines(body: &str) -> std::borrow::Cow<'_, str> {
    if body.contains('\r') {
        body.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        body.into()
    }
}

fn preview(text: &str, span: Option<(usize, usize)>) -> String {
    span.and_then(|(from, to)| text.get(from..to)).unwrap_or(text).chars().take(320).collect()
}
