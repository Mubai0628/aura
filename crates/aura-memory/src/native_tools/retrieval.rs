use super::*;
use crate::canvas::{NoteKey, Scope};
use aura_domain_common::MemoryId;
use std::collections::BTreeSet;

impl MemoryService {
    pub(super) fn number_recent(
        &self,
        vault: &Vault,
        session: SessionId,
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
        for (hit, reference) in hits.iter_mut().zip(references) {
            hit["reference"] = Value::String(reference);
        }
        Ok(())
    }

    pub(super) fn number_groups(
        &self,
        vault: &Vault,
        workspace: &MemoryWorkspace,
        session: SessionId,
        input: &MemorySearchInput,
        results: &mut [MemoryQueryResult],
        direct: &[Seen],
    ) -> MemoryResult<()> {
        #[cfg(feature = "test-fixtures")]
        crate::search_probe::mark("field_search");
        let references = self.references.show(session, direct)?;
        #[cfg(feature = "test-fixtures")]
        crate::search_probe::mark("assign_numbers");
        let policy = self.native_association_settings();
        let with_related = input
            .queries
            .iter()
            .zip(results.iter())
            .any(|(q, r)| q.include_related && !r.hits.is_empty());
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
        let hits = results
            .iter_mut()
            .zip(input.queries.iter())
            .flat_map(|(group, q)| group.hits.iter_mut().map(move |hit| (hit, q.include_related)));
        for (((hit, include_related), seen), reference) in hits.zip(direct).zip(references) {
            hit.reference = reference;
            if !include_related {
                continue;
            }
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
            hit.related = related;
        }
        Ok(())
    }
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
