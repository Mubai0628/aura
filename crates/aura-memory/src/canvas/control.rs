use super::*;
use crate::{
    GraphHiddenRequest, GraphHiddenResult, GraphLinkId, GraphNodeId, GraphVisibilityRequest,
    GraphVisibilityResult,
};
use serde::{Deserialize, Serialize};

const VERSION: u16 = 1;

pub(super) struct Controls {
    root: PathBuf,
    shards: Mutex<BTreeMap<Option<WorkspaceId>, Arc<Shard>>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Shard {
    version: u16,
    revision: u64,
    pub hidden: BTreeSet<GraphLinkId>,
    #[serde(default)]
    pub direct_days: BTreeMap<aura_domain_common::MemoryId, BTreeSet<i64>>,
    #[serde(default)]
    pub statement_changes: Vec<super::native_history::StatementChange>,
}

impl Default for Shard {
    fn default() -> Self {
        Self {
            version: VERSION,
            revision: 0,
            hidden: BTreeSet::new(),
            direct_days: BTreeMap::new(),
            statement_changes: Vec::new(),
        }
    }
}

impl Controls {
    pub fn new(roots: &crate::VaultRoots) -> Self {
        Self {
            root: roots.cache.with_file_name("memory-association-control"),
            shards: Mutex::default(),
        }
    }

    fn path(&self, workspace: Option<WorkspaceId>) -> PathBuf {
        self.root.join(format!(
            "{}.v1.json",
            workspace.map_or_else(|| "global".into(), |id| id.to_string())
        ))
    }

    fn read(
        &self,
        shards: &mut BTreeMap<Option<WorkspaceId>, Arc<Shard>>,
        workspace: Option<WorkspaceId>,
    ) -> MemoryResult<Arc<Shard>> {
        if let Some(shard) = shards.get(&workspace) {
            return Ok(shard.clone());
        }
        let path = self.path(workspace);
        let shard = if let Some(data) = persistence::read::<Shard>(&path)? {
            if data.version != VERSION {
                return Err(MemoryError::AssociationControl);
            }
            if data.hidden.iter().any(|pair| owner(*pair).ok() != Some(workspace)) {
                return Err(MemoryError::Invalid("memory association control scope mismatch"));
            }
            data
        } else {
            Shard::default()
        };
        let shard = Arc::new(shard);
        shards.insert(workspace, shard.clone());
        Ok(shard)
    }

    pub fn snapshot(&self, workspace: Option<WorkspaceId>) -> MemoryResult<Arc<Shard>> {
        self.read(&mut self.shards.lock().unwrap_or_else(|e| e.into_inner()), workspace)
    }

    pub fn update(
        &self,
        workspace: Option<WorkspaceId>,
        change: impl FnOnce(&mut Shard) -> bool,
    ) -> MemoryResult<bool> {
        let mut shards = self.shards.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = (*self.read(&mut shards, workspace)?).clone();
        if !change(&mut next) {
            return Ok(false);
        }
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or(MemoryError::Invalid("association control revision exhausted"))?;
        persistence::save(&self.path(workspace), &next)?;
        shards.insert(workspace, Arc::new(next));
        Ok(true)
    }

    fn visibility(&self, request: GraphVisibilityRequest) -> MemoryResult<GraphVisibilityResult> {
        let link = canonical(request.link);
        if owner(link)? != request.workspace_id {
            return Err(MemoryError::Invalid("memory link is outside this Vault"));
        }
        let mut shards = self.shards.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = (*self.read(&mut shards, request.workspace_id)?).clone();
        let changed =
            if request.hidden { next.hidden.insert(link) } else { next.hidden.remove(&link) };
        if changed {
            next.revision = next
                .revision
                .checked_add(1)
                .ok_or(MemoryError::Invalid("association control revision exhausted"))?;
            persistence::save(&self.path(request.workspace_id), &next)?;
            shards.insert(request.workspace_id, Arc::new(next));
        }
        Ok(GraphVisibilityResult {
            changed,
            undo: changed.then_some(GraphVisibilityRequest {
                link,
                hidden: !request.hidden,
                ..request
            }),
        })
    }
}

pub(super) fn canonical(link: GraphLinkId) -> GraphLinkId {
    GraphLinkId { a: link.a.min(link.b), b: link.a.max(link.b) }
}

pub(super) fn owner(pair: GraphLinkId) -> MemoryResult<Option<WorkspaceId>> {
    use GraphNodeId::*;
    match (pair.a, pair.b) {
        _ if pair.a == pair.b => {
            Err(MemoryError::Invalid("memory link requires two different notes"))
        }
        (Global { .. }, Global { .. }) => Ok(None),
        (Project { workspace_id, .. }, Global { .. })
        | (Global { .. }, Project { workspace_id, .. }) => Ok(Some(workspace_id)),
        (Project { workspace_id: a, .. }, Project { workspace_id: b, .. }) if a == b => Ok(Some(a)),
        _ => Err(MemoryError::Invalid("memory link requires a single authorized project")),
    }
}

pub(super) fn authorized(
    workspace: Option<WorkspaceId>,
    projects: &[CanvasProject],
) -> MemoryResult<()> {
    if workspace.is_some_and(|id| !projects.iter().any(|p| p.id == id && p.online.is_some())) {
        return Err(MemoryError::Invalid("project is archived or offline"));
    }
    Ok(())
}

impl MemoryService {
    pub fn canvas_hidden(
        &self,
        request: GraphHiddenRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphHiddenResult> {
        authorized(request.workspace_id, projects)?;
        Ok(GraphHiddenResult {
            links: self
                .canvas
                .controls
                .snapshot(request.workspace_id)?
                .hidden
                .iter()
                .copied()
                .collect(),
        })
    }

    pub fn canvas_visibility(
        &self,
        request: GraphVisibilityRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphVisibilityResult> {
        authorized(request.workspace_id, projects)?;
        let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        let link = canonical(request.link);
        if owner(link)? != request.workspace_id {
            return Err(MemoryError::Invalid("memory link is outside this Vault"));
        }
        if request.hidden
            && !self.canvas.controls.snapshot(request.workspace_id)?.hidden.contains(&link)
        {
            let exists = state.projections.get(&request.workspace_id).is_some_and(|projected| {
                projected.graph.edges().any(|edge| {
                    !edge.auto.is_empty()
                        && super::stream::projection::note_id(&edge.pair.0)
                            .zip(super::stream::projection::note_id(&edge.pair.1))
                            .is_some_and(|(a, b)| canonical(GraphLinkId { a, b }) == link)
                })
            });
            if !exists {
                return Err(MemoryError::Invalid(
                    "an automatic link is no longer current; refresh the graph",
                ));
            }
        }
        let result = self.canvas.controls.visibility(request)?;
        if result.changed {
            state.revision += 1;
            state.control_revision += 1;
        }
        Ok(result)
    }

    pub(crate) fn canvas_control_revision(&self) -> u64 {
        self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner()).control_revision
    }
}
