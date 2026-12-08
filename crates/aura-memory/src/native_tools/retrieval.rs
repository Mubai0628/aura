use super::*;
use crate::canvas::{NoteKey, Scope};
use aura_domain_common::{MemoryId, WorkspacePath};
use std::collections::BTreeSet;

impl MemoryService {
    pub(super) fn annotate_search(
        &self,
        vault: &Vault,
        workspace: &MemoryWorkspace,
        session: SessionId,
        with_related: bool,
        value: &mut Value,
    ) -> MemoryResult<()> {
        let hits = value["hits"]
            .as_array_mut()
            .ok_or(MemoryError::Invalid("memory search returned no hit list"))?;
        let direct = hits
            .iter()
            .map(|hit| {
                let id: MemoryId = hit["metadata"]["id"]
                    .as_str()
                    .and_then(|v| v.parse().ok())
                    .ok_or(MemoryError::NotFound)?;
                let hash = hit["hash"].as_str().ok_or(MemoryError::NotFound)?;
                Ok(Seen::new(vault.scope(), id, hash.into()))
            })
            .collect::<MemoryResult<Vec<_>>>()?;
        #[cfg(feature = "test-fixtures")]
        crate::search_probe::mark("prepare_numbers");
        let references = self.references.show(session, &direct)?;
        #[cfg(feature = "test-fixtures")]
        crate::search_probe::mark("assign_numbers");
        let policy = self.native_association_settings();
        let view = (with_related && policy.search_related)
            .then(|| {
                let project = match vault.scope() {
                    VaultScope::Global => None,
                    VaultScope::Project { workspace_id } => Some(workspace_id),
                };
                // A view read while a watcher batch holds the Vault leaves every note out. An
                // explicit search waits for the batch and tries again, for about 50 ms at most.
                let mut view = None;
                for _ in 0..25 {
                    view = self.request_native_view(project, project.map(|_| workspace));
                    if view.as_ref().is_none_or(|view| !view.busy) {
                        break;
                    }
                    #[cfg(feature = "test-fixtures")]
                    crate::search_probe::mark("view_busy");
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                view
            })
            .flatten();
        #[cfg(feature = "test-fixtures")]
        crate::search_probe::mark("related_view");
        let mut count = 0;
        let mut shown = direct.iter().map(|row| row.subject).collect::<BTreeSet<_>>();
        for ((hit, seen), reference) in hits.iter_mut().zip(direct).zip(references) {
            hit["reference"] = Value::String(reference);
            let Some(view) = &view else { continue };
            let key = view.key_for(vault, seen.id_in(vault.scope())?);
            if view.nodes.get(&key).is_none_or(|node| node.content_hash != seen.hash) {
                continue;
            }
            let mut related = Vec::new();
            for (other, facet) in view.associations(&key) {
                if related.len() >= usize::from(policy.search_related_per_result)
                    || count >= usize::from(policy.search_related_total)
                {
                    break;
                }
                if other.vault != key.vault || other.scope != key.scope {
                    continue;
                }
                let Some(subject) = crate::canvas::id_for(other) else { continue };
                if !shown.insert(subject) {
                    continue;
                }
                let Some((id, note)) = current_neighbor(vault, other, view) else {
                    continue;
                };
                let [reference] = self
                    .references
                    .show(session, &[Seen::new(vault.scope(), id, note.hash)])?
                    .try_into()
                    .expect("one related number");
                related.push(MemoryAssociationReference {
                    reference,
                    score: f64::from(facet.weighted),
                    shared_terms: facet.terms.iter().map(|term| term.term.clone()).collect(),
                });
                count += 1;
            }
            if !related.is_empty() {
                hit["related"] = encode(&related)?;
            }
        }
        Ok(())
    }
}

pub(super) fn tagged(
    vault: &Vault,
    query: &MemorySearchInput,
    tag: &str,
) -> MemoryResult<MemorySearchResult> {
    if tag.is_empty() {
        return Err(MemoryError::Invalid("memory tag query requires a label"));
    }
    // An explicit tool read waits for a watcher batch instead of failing as busy.
    let state = vault.lock();
    vault.require_available()?;
    let paths = state.index.tagged_paths(
        tag,
        query.category.as_deref(),
        query.include_inactive,
        query.limit.unwrap_or(20).clamp(1, 100),
    )?;
    drop(state);
    let mut result = MemorySearchResult {
        hits: Vec::with_capacity(paths.len()),
        incomplete: false,
        withheld_for_credentials: 0,
    };
    for (path, hash) in paths {
        let checked = WorkspacePath::parse(&path).ok().and_then(|p| vault.read_path(&p).ok());
        let Some(note) = checked.filter(|note| {
            note.hash == hash && note.note.metadata.tags.iter().any(|value| value == tag)
        }) else {
            result.incomplete = true;
            continue;
        };
        if !safe_read(&note)? {
            result.withheld_for_credentials += 1;
            continue;
        }
        let title = note.note.title();
        result.hits.push(MemorySearchHit {
            scope: vault.scope().scope(),
            path,
            title,
            hash,
            metadata: note.note.metadata,
            excerpt: note.note.body.chars().take(480).collect(),
            score: 1.0,
        });
    }
    Ok(result)
}

pub(super) fn current_neighbor(
    vault: &Vault,
    key: &NoteKey,
    view: &crate::canvas::CanvasView,
) -> Option<(MemoryId, MemoryRead)> {
    let id = key.id.parse().ok()?;
    let node = view.nodes.get(key)?;
    let note = vault.read_id(id).ok()?;
    (note.hash == node.content_hash
        && matches!(note.note.metadata.status, MemoryStatus::Active | MemoryStatus::Conflicted)
        && (key.scope == Scope::Global) == (vault.scope() == VaultScope::Global)
        && aura_secret_scanner::detect_text(note.path.as_str()).is_none()
        && aura_secret_scanner::detect_text(&note.note.body).is_none())
    .then_some((id, note))
}
