//! Read-only graph views over verified Vaults and their derived vector matrices.
mod control;
mod labels;
mod layout;
#[cfg(test)]
mod local_mutation_tests;
mod manual;
mod native_history;
mod native_query;
#[cfg(test)]
mod weight_day_tests;
pub(crate) use native_query::id_for;
mod options;
pub(crate) mod persistence;
mod projection;
mod snapshot;
mod source;
mod stream;
pub(crate) mod tag_sources;
mod tiers;
mod weight_day;
mod weights;
mod wiki;
pub(crate) use stream::Streams;

use self::{layout::Layouts, projection::StoredProjection, source::Source};
use crate::{
    GraphPosition, MemoryError, MemoryResult, MemoryService, MemoryStatus, MemoryWorkspace,
    semantic::canvas_vectors,
};
use aura_domain_common::{ArtifactId, UtcTimestamp, WorkspaceId};
pub use aura_memory_canvas_core::{
    Edge, ExplicitKind, Facet, NoteKey, Pair, Relation, Scope, radius,
};
pub use options::SourceState;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, Weak, atomic::AtomicBool},
};

pub struct CanvasProject {
    pub id: WorkspaceId,
    pub name: String,
    pub online: Option<MemoryWorkspace>,
    pub epoch: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CanvasNode {
    pub key: NoteKey,
    pub path: String,
    pub title: String,
    pub category: String,
    pub status: MemoryStatus,
    pub updated_at: Option<UtcTimestamp>,
    pub content_hash: String,
    pub degree: usize,
    pub standing: bool,
    pub pending: bool,
    pub radius: f64,
    pub position: GraphPosition,
    pub search: String,
    pub weight: Option<crate::GraphWeight>,
    pub tags: Vec<crate::GraphTag>,
}

pub struct CanvasView {
    pub generation: ArtifactId,
    pub revision: u64,
    pub pending: bool,
    pub positions_unavailable: Option<&'static str>,
    pins: Option<String>,
    /// A Vault was busy, so this view left out notes it could not prove current.
    pub busy: bool,
    pub nodes: BTreeMap<NoteKey, CanvasNode>,
    pub(crate) project_positions: BTreeMap<WorkspaceId, GraphPosition>,
    pub edges: Vec<Edge>,
    /// Cross pairs used to build the global project's aggregate lines.
    pub cross: BTreeMap<WorkspaceId, Vec<CanvasCrossPair>>,
    pub pending_projects: BTreeSet<WorkspaceId>,
    pub(crate) heads: BTreeMap<Option<WorkspaceId>, u64>,
    pub(crate) control_revision: u64,
    placement_settings: Option<aura_config::NativeAssociationSettings>,
    tiers: Option<Arc<tiers::PublishedTiers>>,
}

pub struct CanvasCrossPair {
    pub edge: Edge,
    pub active: bool,
    pub historical: bool,
    pub project_event: bool,
}

impl CanvasView {
    pub fn explain(
        &self,
        revision: u64,
        pair: &Pair,
        relation: Relation,
    ) -> MemoryResult<Option<&Facet>> {
        if revision != self.revision {
            return Err(MemoryError::Invalid("canvas graph changed; refresh explanation"));
        }
        Ok(self
            .edges
            .iter()
            .find(|edge| &edge.pair == pair)
            .and_then(|edge| edge.auto.get(&relation)))
    }

    pub fn neighbors<'a>(
        &'a self,
        note: &NoteKey,
        after: Option<&NoteKey>,
        limit: usize,
    ) -> MemoryResult<Vec<(&'a CanvasNode, &'a Edge)>> {
        if !self.nodes.contains_key(note) {
            return Err(MemoryError::NotFound);
        }
        let mut rows = self
            .edges
            .iter()
            .filter_map(|edge| {
                if &edge.pair.0 != note && &edge.pair.1 != note {
                    return None;
                }
                let other = edge.pair.other(note);
                if after.is_some_and(|after| other <= after) {
                    return None;
                }
                self.nodes.get(other).map(|node| (node, edge))
            })
            .collect::<Vec<_>>();
        rows.sort_by(|(a, _), (b, _)| a.key.cmp(&b.key));
        rows.truncate(limit.clamp(1, 128));
        Ok(rows)
    }
}

type ArchiveLookup = dyn Fn() -> Option<BTreeMap<String, aura_memory_association_core::weights::SourceState>>
    + Send
    + Sync;

pub(crate) struct CanvasService {
    generation: ArtifactId,
    pins: PathBuf,
    layouts: PathBuf,
    graph: Mutex<State>,
    controls: control::Controls,
    settings: OnceLock<Weak<aura_config::SettingsFacade>>,
    archive_lookup: OnceLock<Box<ArchiveLookup>>,
    archive_dirty: AtomicBool,
    weight_day_path: PathBuf,
}

#[derive(Default)]
struct State {
    evaluation_day: i64,
    weight_day_recovery: Option<crate::MemoryWeightDayRecovery>,
    archives: BTreeMap<String, aura_memory_association_core::weights::SourceState>,
    control_revision: u64,
    control_issue: Option<String>,
    requested_global: bool,
    global_open_error: bool,
    global: Option<Arc<crate::Vault>>,
    projects: BTreeMap<WorkspaceId, Arc<crate::Vault>>,
    requested: BTreeMap<WorkspaceId, Option<MemoryWorkspace>>,
    projections: BTreeMap<Option<WorkspaceId>, StoredProjection>,
    last: Option<Option<WorkspaceId>>,
    revision: u64,
    layouts: Layouts,
    tiers: BTreeMap<Option<WorkspaceId>, Arc<tiers::PublishedTiers>>,
}

impl CanvasService {
    pub fn new(roots: &crate::VaultRoots) -> Self {
        let weight_day_path =
            roots.cache.with_file_name("memory-association-control").join("weight-day.v1.json");
        let today = UtcTimestamp::now().value().unix_timestamp().div_euclid(86_400);
        let (evaluation_day, weight_day_recovery) =
            weight_day::load(&weight_day_path, today, false);
        Self {
            generation: ArtifactId::new(),
            pins: roots.cache.with_file_name("memory-canvas-pins.v1.json"),
            layouts: roots.cache.with_file_name("memory-canvas-layouts"),
            graph: Mutex::new(State { evaluation_day, weight_day_recovery, ..Default::default() }),
            controls: control::Controls::new(roots),
            settings: OnceLock::new(),
            archive_lookup: OnceLock::new(),
            archive_dirty: AtomicBool::new(true),
            weight_day_path,
        }
    }

    fn place(
        &self,
        state: &mut State,
        workspace: Option<WorkspaceId>,
        view: &mut CanvasView,
        projects: &[CanvasProject],
    ) -> bool {
        let name = workspace.map_or_else(|| "global.json".into(), |id| format!("{id}.json"));
        state.layouts.place(&self.pins, &self.layouts.join(name), workspace, view, projects)
    }

    pub(crate) fn weight_day_recovery(&self) -> Option<crate::MemoryWeightDayRecovery> {
        self.graph.lock().unwrap_or_else(|e| e.into_inner()).weight_day_recovery.clone()
    }

    pub(crate) fn retire(&self, id: WorkspaceId) {
        let mut state = self.graph.lock().unwrap_or_else(|e| e.into_inner());
        if state.projects.remove(&id).is_some() {
            state.projections.remove(&Some(id));
            state.tiers.remove(&Some(id));
            state.requested.remove(&id);
            state.revision += 1;
        }
    }
}

fn source(vault: Arc<crate::Vault>) -> Source {
    let vectors = canvas_vectors(&vault);
    Source { vault, vectors }
}

impl State {
    fn heads(&self, view: Option<WorkspaceId>) -> BTreeMap<Option<WorkspaceId>, u64> {
        self.read_heads(view).0
    }

    /// The head revisions, or `None` while a Vault is busy: a missing head would look changed.
    fn current_heads(
        &self,
        view: Option<WorkspaceId>,
    ) -> Option<BTreeMap<Option<WorkspaceId>, u64>> {
        let (revisions, busy) = self.read_heads(view);
        (!busy).then_some(revisions)
    }

    fn read_heads(&self, view: Option<WorkspaceId>) -> (BTreeMap<Option<WorkspaceId>, u64>, bool) {
        let mut revisions = BTreeMap::new();
        let mut busy = false;
        let mut insert = |key, vault: &crate::Vault| match vault.try_recall_lock() {
            Ok(state)
                if !state.recovery_required
                    && state.index.readiness().is_ok_and(|quality| quality == "ready") =>
            {
                revisions.insert(key, state.index.canvas_revision());
            }
            Err(MemoryError::ReadBusy) => busy = true,
            _ => {}
        };
        if let Some(vault) = &self.global {
            insert(None, vault);
        }
        for (&id, vault) in &self.projects {
            if view.is_none_or(|view| view == id) {
                insert(Some(id), vault);
            }
        }
        (revisions, busy)
    }
    fn advance(
        &mut self,
        id: Option<WorkspaceId>,
        options: aura_config::NativeAssociationSettings,
        budget: usize,
    ) -> MemoryResult<(bool, bool)> {
        let Some(left) = self.global.clone().map(source) else { return Ok((false, true)) };
        let right = id.and_then(|id| self.projects.get(&id).cloned()).map(source);
        if id.is_some() && right.is_none() {
            return Ok((false, true));
        }
        let projection = self
            .projections
            .entry(id)
            .or_insert_with(|| StoredProjection::new(&left, right.as_ref(), options));
        if !projection.matches(&left, right.as_ref(), options) {
            *projection = StoredProjection::new(&left, right.as_ref(), options);
            self.revision += 1;
        }
        let previous = projection.revision;
        let outcome = projection.advance(&left, right.as_ref(), options, budget)?;
        if projection.revision != previous {
            self.revision += 1;
        }
        Ok(outcome)
    }

    fn read(
        &mut self,
        view: Option<WorkspaceId>,
        generation: ArtifactId,
        options: aura_config::NativeAssociationSettings,
        controls: &control::Controls,
    ) -> CanvasView {
        let mut nodes = BTreeMap::new();
        let mut edges = Vec::new();
        let mut cross = BTreeMap::<WorkspaceId, Vec<CanvasCrossPair>>::new();
        let mut pending = self.global.is_none()
            || !self.projections.contains_key(&view)
            || self.control_issue.is_some();
        let mut busy = false;
        let mut neighbors = BTreeMap::<_, BTreeSet<_>>::new();
        if let Some(left) = self.global.clone().map(source) {
            for (id, projected) in &self.projections {
                if view.is_some() && view != *id {
                    continue;
                }
                let right = id
                    .and_then(|id| self.projects.get(&id).cloned())
                    .filter(|v| v.require_available().is_ok())
                    .map(source);
                if id.is_some() && right.is_none() {
                    pending = true;
                    continue;
                }
                if !projected.matches(&left, right.as_ref(), options) {
                    pending = true;
                    continue;
                }
                let (records, freshness) = projected.records(&left, right.as_ref());
                pending |= freshness.waiting;
                busy |= freshness.busy;
                let eligible =
                    records.map(|record| (&record.note.key, record)).collect::<BTreeMap<_, _>>();
                let global_controls = controls.snapshot(None);
                let project_controls = id.map(|id| controls.snapshot(Some(id)));
                let readable = std::iter::once((None, &global_controls))
                    .chain(id.zip(project_controls.as_ref()).map(|(id, shard)| (Some(id), shard)))
                    .filter_map(|(id, shard)| Some((id, Arc::as_ref(shard.as_ref().ok()?))))
                    .collect::<BTreeMap<_, _>>();
                let weights = weights::derive(
                    &eligible,
                    projected.graph.edges().cloned(),
                    projected.graph.inferred_changes(),
                    &self.archives,
                    self.evaluation_day,
                    &readable,
                );
                pending |= global_controls.is_err()
                    || project_controls.as_ref().is_some_and(Result::is_err);
                let mut connected_global = BTreeSet::new();
                let changes = weights::active_statement_changes(&eligible, &readable);
                let notes_by_id = eligible
                    .values()
                    .filter_map(|row| Some((stream::projection::note_id(&row.note.key)?, row)))
                    .collect::<BTreeMap<_, _>>();
                let mut raw_edges = projected
                    .graph
                    .edges()
                    .map(|edge| (edge.pair.clone(), edge.clone()))
                    .collect::<BTreeMap<_, _>>();
                for action in changes.values() {
                    let (Some(new), Some(old)) =
                        (notes_by_id.get(&action.new), notes_by_id.get(&action.old))
                    else {
                        continue;
                    };
                    let pair = Pair::new(&new.note.key, &old.note.key);
                    let (a, b) = if new.note.key == pair.0 {
                        (&new.note, &old.note)
                    } else {
                        (&old.note, &new.note)
                    };
                    let edge = raw_edges.entry(pair.clone()).or_insert_with(|| Edge {
                        pair,
                        left_hash: a.content_hash.clone(),
                        right_hash: b.content_hash.clone(),
                        vector_stamps: [
                            a.vector.revision().to_owned(),
                            b.vector.revision().to_owned(),
                        ],
                        fingerprint: String::new(),
                        auto: BTreeMap::new(),
                        explicit: BTreeSet::new(),
                    });
                    edge.explicit
                        .insert((ExplicitKind::ChangedStatement, new.note.key == edge.pair.0));
                }
                for base in raw_edges.into_values() {
                    let mut edge = weights::apply(base, &weights);
                    if !edge.auto.is_empty() {
                        let pair = stream::projection::note_id(&edge.pair.0)
                            .zip(stream::projection::note_id(&edge.pair.1))
                            .map(|(a, b)| control::canonical(crate::GraphLinkId { a, b }));
                        let shard = if edge.pair.0.scope == Scope::Global
                            && edge.pair.1.scope == Scope::Global
                        {
                            Some(&global_controls)
                        } else {
                            project_controls.as_ref()
                        };
                        if !pair.is_some_and(|pair| {
                            shard.is_some_and(|shard| {
                                shard.as_ref().is_ok_and(|data| !data.hidden.contains(&pair))
                            })
                        }) {
                            edge.auto.clear();
                        }
                    }
                    if edge.auto.is_empty() && edge.explicit.is_empty() {
                        continue;
                    }
                    let Some(a) = eligible.get(&edge.pair.0) else { continue };
                    let Some(b) = eligible.get(&edge.pair.1) else { continue };
                    let historical = !a.note.active || !b.note.active;
                    let project_event = (a.note.key.scope != Scope::Global
                        && a.category == "events")
                        || (b.note.key.scope != Scope::Global && b.category == "events");
                    let active = !historical && !project_event;
                    if active {
                        neighbors.entry(a.note.key.clone()).or_default().insert(b.note.key.clone());
                        neighbors.entry(b.note.key.clone()).or_default().insert(a.note.key.clone());
                    }
                    if a.note.key.scope == Scope::Global && b.note.key.scope != Scope::Global {
                        connected_global.insert(&a.note.key);
                        if let Some(id) = id {
                            cross.entry(*id).or_default().push(CanvasCrossPair {
                                edge: edge.clone(),
                                active,
                                historical,
                                project_event,
                            });
                        }
                    }
                    if view == *id {
                        edges.push(edge.clone());
                    }
                }
                pending |= projected.pending();
                if view == *id {
                    nodes.extend(
                        eligible
                            .into_iter()
                            .filter(|(key, _)| {
                                view.is_none()
                                    || key.scope != Scope::Global
                                    || connected_global.contains(key)
                            })
                            .map(|(key, record)| {
                                (
                                    key.clone(),
                                    CanvasNode {
                                        key: key.clone(),
                                        path: record.path.clone(),
                                        title: record.title.clone(),
                                        category: record.category.clone(),
                                        status: record.status,
                                        updated_at: record.updated_at,
                                        content_hash: record.note.content_hash.clone(),
                                        degree: 0,
                                        standing: record.standing,
                                        pending: projected.is_node_pending(key),
                                        radius: radius(0),
                                        search: record.search.clone(),
                                        weight: weights.get(key).map(|w| w.public.clone()),
                                        tags: record
                                            .tags
                                            .iter()
                                            .chain(projected.labels.get(key))
                                            .cloned()
                                            .collect(),
                                        position: GraphPosition::default(),
                                    },
                                )
                            }),
                    );
                }
            }
        }
        for node in nodes.values_mut() {
            node.degree = neighbors.get(&node.key).map_or(0, BTreeSet::len);
            node.radius = radius(node.degree);
        }
        if !pending && self.tiers.get(&view).is_none_or(|t| t.revision != self.revision) {
            self.tiers.insert(
                view,
                Arc::new(tiers::PublishedTiers::build(
                    self.revision,
                    &edges,
                    &cross,
                    view.is_none(),
                )),
            );
        }
        let tiers = self.tiers.get(&view).cloned();
        let pending_projects = self
            .requested
            .iter()
            .filter(|(id, workspace)| {
                workspace.is_some()
                    && (!self.projects.contains_key(id)
                        || self.projections.get(&Some(**id)).is_none_or(StoredProjection::pending))
            })
            .map(|(id, _)| *id)
            .collect();
        CanvasView {
            generation,
            revision: self.revision,
            pending: pending || busy,
            positions_unavailable: None,
            pins: None,
            busy,
            nodes,
            project_positions: BTreeMap::new(),
            edges,
            cross,
            pending_projects,
            heads: self.heads(view),
            control_revision: self.control_revision,
            placement_settings: None,
            tiers,
        }
    }
}

impl MemoryService {
    /// The head revisions for snapshot checks. A watcher batch holds a Vault only briefly, so
    /// this waits up to about 50 ms before reporting the Vault busy.
    fn canvas_heads(
        &self,
        view: Option<WorkspaceId>,
    ) -> Option<BTreeMap<Option<WorkspaceId>, u64>> {
        for _ in 0..25 {
            let heads =
                self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner()).current_heads(view);
            if heads.is_some() {
                return heads;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        None
    }

    pub fn canvas_view(
        &self,
        view: Option<WorkspaceId>,
        projects: &[CanvasProject],
    ) -> MemoryResult<CanvasView> {
        self.refresh_source_archive();
        let worker = self.semantic.get().filter(|engine| engine.drives_canvas());
        let authorized: BTreeMap<_, _> =
            projects.iter().map(|p| (p.id, p.online.clone())).collect();
        if let Some(id) = view
            && authorized.get(&id).is_none_or(Option::is_none)
        {
            return Err(MemoryError::Invalid("project is archived or offline"));
        }
        let global = if worker.is_none() {
            let vault = self.global_vault()?;
            vault.hydrate_vectors_if_current();
            Some(vault)
        } else {
            None
        };
        {
            let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
            state.requested_global = true;
            if let Some(global) = global {
                state.global = Some(global);
            }
            let removed = state
                .projects
                .keys()
                .filter(|id| {
                    authorized.get(*id).is_none_or(Option::is_none)
                        || state.requested.get(*id).and_then(Option::as_ref).map(|ws| &ws.root)
                            != authorized.get(*id).and_then(Option::as_ref).map(|ws| &ws.root)
                })
                .copied()
                .collect::<Vec<_>>();
            for id in removed {
                state.projects.remove(&id);
                state.projections.remove(&Some(id));
                state.revision += 1;
            }
            state.requested = authorized;
        }
        if let Some(engine) = worker {
            engine.start();
            engine.wake();
        } else if let Some(id) = view {
            self.open_canvas_project(id)?;
        }
        let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        if state.global_open_error {
            return Err(MemoryError::Invalid(
                "global Vault could not be opened for the canvas; check Vault status and retry",
            ));
        }
        let options = self.native_association_settings();
        let pending =
            worker.is_none() && state.advance(view, options, 64).map_or(true, |(more, _)| more);
        let heads_before_read = state.current_heads(view);
        let mut result = state.read(view, self.canvas.generation, options, &self.canvas.controls);
        result.pending |= pending || !result.pending_projects.is_empty();
        if !result.pending && heads_before_read.as_ref() == Some(&result.heads) {
            result.placement_settings = Some(options);
        }
        if !self.canvas.place(&mut state, view, &mut result, projects) {
            result.positions_unavailable = Some(
                "无法读取已保存的位置。当前画布使用自动布局，暂时不能移动或固定记忆。请检查数据文件夹中的 memory-canvas-pins.v1.json，修复权限或从备份恢复后刷新。",
            );
        }
        Ok(result)
    }

    fn open_canvas_project(&self, id: WorkspaceId) -> MemoryResult<()> {
        let requested = {
            let state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
            if state.projects.contains_key(&id) {
                return Ok(());
            }
            state.requested.get(&id).and_then(Option::as_ref).cloned()
        };
        if let Some(requested) = requested {
            let vault = self.vault(crate::MemoryScope::Project, &requested)?;
            vault.hydrate_vectors_if_current();
            let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
            if state
                .requested
                .get(&id)
                .and_then(Option::as_ref)
                .is_some_and(|ws| ws.root == requested.root)
                && vault.require_available().is_ok()
            {
                state.projects.insert(id, vault);
            }
        }
        Ok(())
    }

    pub fn advance_canvas(&self) -> MemoryResult<bool> {
        self.advance_canvas_batch(64)
    }

    /// Synchronously applies pending metadata-only changes across live canvas projections.
    /// Non-metadata changes and busy locks are left for the background canvas worker.
    pub fn sync_canvas_metadata_only(&self) -> MemoryResult<bool> {
        let options = self.native_association_settings();
        let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        let Some(global) = state.global.clone() else {
            return Ok(false);
        };
        let left = source(global);
        let ids: Vec<Option<WorkspaceId>> = state.projections.keys().copied().collect();
        let mut applied = false;
        for id in ids {
            let right = id.and_then(|wid| state.projects.get(&wid).cloned()).map(source);
            if id.is_some() && right.is_none() {
                continue;
            }
            let vectors_waiting =
                left.vectors.is_waiting() || right.as_ref().is_some_and(|r| r.vectors.is_waiting());
            let Some(projected) = state.projections.get_mut(&id) else {
                continue;
            };
            match projected.try_apply_metadata_only(
                &left,
                right.as_ref(),
                options.auto_tags,
                vectors_waiting,
                64,
            ) {
                Ok(Some(_)) => {
                    state.revision += 1;
                    applied = true;
                }
                Ok(None) | Err(MemoryError::ReadBusy) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(applied)
    }

    pub(crate) fn advance_canvas_batch(&self, budget: usize) -> MemoryResult<bool> {
        self.refresh_source_archive();
        let cold = {
            let state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
            if !state.requested_global {
                return Ok(false);
            }
            state.global.is_none()
        };
        if cold {
            let opened = self.global_vault();
            if let Ok(vault) = &opened {
                vault.hydrate_vectors_if_current();
            }
            let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
            match opened {
                Ok(vault) => {
                    state.global = Some(vault);
                    state.global_open_error = false;
                }
                Err(MemoryError::ReadBusy) => return Ok(false),
                Err(error) => {
                    state.global_open_error = true;
                    return Err(error);
                }
            }
        }

        let options = self.native_association_settings();
        let max_steps = {
            let state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
            1 + state.requested.values().filter(|ws| ws.is_some()).count()
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(25);
        let mut more = false;
        for _ in 0..max_steps {
            let next = {
                let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
                let ids = std::iter::once(None).chain(
                    state
                        .requested
                        .iter()
                        .filter_map(|(id, workspace)| workspace.as_ref().map(|_| Some(*id))),
                );
                let next =
                    state.last.and_then(|last| ids.clone().find(|id| *id > last)).unwrap_or(None);
                state.last = Some(next);
                next
            };
            if let Some(id) = next {
                self.open_canvas_project(id)?;
            }
            let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
            let (step_more, fast_or_idle) = match state.advance(next, options, budget.clamp(1, 64))
            {
                Ok(outcome) => outcome,
                Err(MemoryError::ReadBusy) => {
                    more = true;
                    break;
                }
                Err(error) => return Err(error),
            };
            if step_more {
                more = true;
                break;
            }
            if !fast_or_idle || std::time::Instant::now() >= deadline {
                break;
            }
        }
        let state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        let remaining = more
            || state.projections.get(&None).is_none_or(StoredProjection::pending)
            || state.requested.iter().any(|(id, workspace)| {
                workspace.is_some()
                    && (!state.projects.contains_key(id)
                        || state.projections.get(&Some(*id)).is_none_or(StoredProjection::pending))
            });
        Ok(remaining)
    }
}
