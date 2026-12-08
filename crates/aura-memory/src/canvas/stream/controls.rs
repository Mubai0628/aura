use super::*;
use crate::canvas::{control, manual};
use aura_config::CrossVaultLinkOwner;

impl MemoryService {
    pub fn canvas_wiki(
        &self,
        channel: IpcChannelId,
        input: GraphWikiRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphWikiResult> {
        let mut streams = self.canvas_streams.0.lock().unwrap_or_else(|e| e.into_inner());
        let stream = streams.get(channel, input.session, projects).ok_or(MemoryError::NotFound)?;
        stream.current(input.graph_revision)?;
        let view = control::owner(GraphLinkId { a: input.from, b: input.to })?;
        if view != stream.open.workspace_id {
            return Err(MemoryError::Invalid(
                "open the project view before editing its note links",
            ));
        }
        {
            let configured = self.native_association_settings().cross_vault_link_owner;
            let owner = wiki_owner(input.from, input.to, configured);
            let other = if owner == input.from { input.to } else { input.from };
            let (vault, source) = self.canvas_note(owner, projects)?;
            let (_, destination) = self.canvas_note(other, projects)?;
            let target = match (owner, other) {
                (GraphNodeId::Project { .. }, GraphNodeId::Global { .. }) => {
                    format!("global:{}", destination.path)
                }
                (GraphNodeId::Global { .. }, GraphNodeId::Project { workspace_id, .. }) => {
                    format!("project:{workspace_id}:{}", destination.path)
                }
                _ => destination.path.as_str().to_owned(),
            };
            match vault.edit_canvas_wiki(
                source.note.metadata.id,
                &input.expected_hash,
                &target,
                input.present,
            )? {
                manual::Edit::Applied { hash, changed } => Ok(GraphWikiResult::Applied {
                    owner,
                    content_hash: hash.clone(),
                    undo: changed.then_some(GraphWikiRequest {
                        expected_hash: hash,
                        present: !input.present,
                        ..input
                    }),
                }),
                manual::Edit::Conflict(current) => Ok(GraphWikiResult::Conflict { owner, current }),
            }
        }
    }

    fn canvas_note(
        &self,
        id: GraphNodeId,
        projects: &[CanvasProject],
    ) -> MemoryResult<(std::sync::Arc<Vault>, MemoryRead)> {
        let (vault, memory_id) = match id {
            GraphNodeId::Global { memory_id } => (self.global_vault()?, memory_id),
            GraphNodeId::Project { memory_id, workspace_id } => {
                let workspace = projects
                    .iter()
                    .find(|p| p.id == workspace_id)
                    .and_then(|p| p.online.as_ref())
                    .ok_or(MemoryError::NotFound)?;
                (self.vault(MemoryScope::Project, workspace)?, memory_id)
            }
            GraphNodeId::Workspace { .. } => return Err(MemoryError::NotFound),
        };
        let note = vault.read_id(memory_id)?;
        if note.note.metadata.status == MemoryStatus::Forgotten {
            return Err(MemoryError::NotFound);
        }
        Ok((vault, note))
    }

    pub fn canvas_tags(
        &self,
        channel: IpcChannelId,
        input: GraphTagsRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphTagsResult> {
        self.with_snapshot(channel, input.session, input.graph_revision, projects, |_, snapshot| {
            let mut tags = BTreeMap::new();
            for tag in snapshot.rendered.nodes.values().flat_map(|node| &node.tags) {
                tags.entry(&tag.id).or_insert_with(|| tag.clone());
            }
            Ok(GraphTagsResult { tags: tags.into_values().collect(), pending: snapshot.pending })
        })
    }
}

fn wiki_owner(from: GraphNodeId, to: GraphNodeId, configured: CrossVaultLinkOwner) -> GraphNodeId {
    let choose_global = configured == CrossVaultLinkOwner::Global;
    if let Some((global, project)) = match (from, to) {
        (GraphNodeId::Global { .. }, GraphNodeId::Project { .. }) => Some((from, to)),
        (GraphNodeId::Project { .. }, GraphNodeId::Global { .. }) => Some((to, from)),
        _ => None,
    } {
        if choose_global { global } else { project }
    } else {
        from
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_domain_common::MemoryId;

    #[test]
    fn cross_vault_owner_follows_policy_in_both_selection_orders() {
        let global = GraphNodeId::Global { memory_id: MemoryId::new() };
        let project =
            GraphNodeId::Project { workspace_id: WorkspaceId::new(), memory_id: MemoryId::new() };
        for (first, second) in [(global, project), (project, global)] {
            assert_eq!(wiki_owner(first, second, CrossVaultLinkOwner::Project), project);
            assert_eq!(wiki_owner(first, second, CrossVaultLinkOwner::Global), global);
        }
    }
}
