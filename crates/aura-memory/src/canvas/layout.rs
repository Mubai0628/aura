use super::{CanvasProject, CanvasView, persistence, stream::projection::note_id};
use crate::{
    GraphCounter, GraphNodeId, GraphPlace, GraphPlaced, GraphPoint, GraphPosition, MemoryError,
    MemoryResult,
};
use aura_domain_common::WorkspaceId;
use aura_memory_canvas_core::{
    Edge,
    layout::{self, Link, Pin, Vec2},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::SystemTime,
};

const LAYOUT_VERSION: u16 = 3;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct SavedPosition {
    x: f64,
    y: f64,
    pin_revision: u64,
    // The original file name and field also describe a placement from earlier builds.
    pinned: bool,
    #[serde(default)]
    fixed: bool,
}

type PinStamp = (u64, SystemTime, SystemTime);

#[derive(Default)]
pub(super) struct Layouts {
    views: BTreeMap<Option<WorkspaceId>, Layout>,
    saved: Option<BTreeMap<String, SavedPosition>>,
    saved_hash: Option<String>,
    stamp: Option<PinStamp>,
}

#[derive(Default)]
struct Layout {
    /// Where each circle goes while it is not placed.
    homes: BTreeMap<GraphNodeId, Vec2>,
    /// How many circles there were when all of them were last laid out together.
    arranged: usize,
    loaded: bool,
    settled: bool,
    dirty: bool,
    with_pins: bool,
}

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    version: u16,
    arranged: usize,
    homes: Vec<(GraphNodeId, f64, f64)>,
    #[serde(default)]
    with_pins: bool,
}

impl Layouts {
    pub(super) fn matches_saved(&mut self, file: &Path, hash: Option<&str>) -> bool {
        self.reload(file).is_ok() && self.saved_hash.as_deref() == hash
    }

    pub fn place(
        &mut self,
        file: &Path,
        automatic: &Path,
        workspace: Option<WorkspaceId>,
        view: &mut CanvasView,
        projects: &[CanvasProject],
    ) -> bool {
        let available = self.reload(file).is_ok();
        if !available {
            self.saved = None;
            self.saved_hash = None;
            self.stamp = None;
        }
        let layout = self.views.entry(workspace).or_default();
        view.pins = self.saved_hash.clone();
        let projects = projects.iter().filter(|_| workspace.is_none());
        let visible = view
            .nodes
            .values_mut()
            .filter_map(|node| Some((note_id(&node.key)?, node)))
            .collect::<Vec<_>>();
        let keys = visible
            .iter()
            .map(|(id, _)| *id)
            .chain(
                projects.clone().map(|project| GraphNodeId::Workspace { workspace_id: project.id }),
            )
            .collect::<BTreeSet<_>>();
        let links = || {
            view.edges
                .iter()
                .filter_map(|edge| {
                    Some((note_id(&edge.pair.0)?, note_id(&edge.pair.1)?, pull(edge)))
                })
                .chain(view.cross.iter().flat_map(|(&id, pairs)| {
                    pairs.iter().filter(|pair| pair.active).filter_map(move |pair| {
                        let note = note_id(&pair.edge.pair.0)?;
                        Some((note, GraphNodeId::Workspace { workspace_id: id }, pull(&pair.edge)))
                    })
                }))
                .collect()
        };
        let pins = self.saved.as_ref().filter(|pins| !pins.is_empty());
        let pinned = Pins { workspace, at: pins };
        layout.arrange(automatic, &keys, links, &pinned, view.pending || view.busy);
        let at =
            |id| layout.position(workspace, id, pins).expect("every visible circle has a home");
        for (id, node) in visible {
            node.position = at(id);
        }
        view.project_positions.extend(
            projects.map(|project| {
                (project.id, at(GraphNodeId::Workspace { workspace_id: project.id }))
            }),
        );
        available
    }

    fn reload(&mut self, file: &Path) -> MemoryResult<()> {
        let stamp = pin_stamp(file)?;
        if self.saved.is_none() || self.stamp != stamp {
            let current = persistence::read_versioned::<BTreeMap<String, SavedPosition>>(file)
                .map_err(|_| MemoryError::CanvasPositions)?;
            let (positions, hash) = current.unzip();
            let positions = positions.unwrap_or_default();
            if positions
                .values()
                .any(|p| !(GraphPoint { x: p.x, y: p.y }).is_valid() || (p.fixed && !p.pinned))
            {
                return Err(MemoryError::CanvasPositions);
            }
            self.saved = Some(positions);
            self.saved_hash = hash;
            self.stamp = stamp;
        }
        Ok(())
    }

    pub fn save_placements(
        &mut self,
        file: &Path,
        workspace: Option<WorkspaceId>,
        places: &[GraphPlace],
    ) -> MemoryResult<Vec<GraphPlaced>> {
        self.reload(file)?;
        let layout = self.views.get(&workspace).ok_or(MemoryError::CanvasNodeGone)?;
        let saved = self.saved.as_ref().ok_or(MemoryError::CanvasPositions)?;
        let mut receipts = Vec::with_capacity(places.len());
        let mut updates = Vec::with_capacity(places.len());
        for place in places {
            let id = place.node;
            let home = layout.homes.get(&id).copied().ok_or(MemoryError::CanvasNodeGone)?;
            let home = GraphPoint { x: home.x, y: home.y };
            let key = disk_key(workspace, id);
            let current_revision = saved.get(&key).map_or(0, |position| position.pin_revision);
            if current_revision != place.expected_pin_revision.value() {
                return Err(MemoryError::CanvasPinConflict { current_revision });
            }
            let revision = current_revision
                .checked_add(1)
                .ok_or(MemoryError::Invalid("canvas pin revision"))?;
            let at = place.at.unwrap_or_default();
            let next = SavedPosition {
                x: at.x,
                y: at.y,
                pin_revision: revision,
                pinned: place.at.is_some(),
                fixed: place.fixed,
            };
            receipts.push(GraphPlaced { node: id, position: projected(home, Some(&next)) });
            updates.push((key, next));
        }
        let mut next = saved.clone();
        next.extend(updates);
        let hash = match persistence::save_if_current(file, self.saved_hash.clone(), &next) {
            Ok(hash) => hash,
            Err(error) => {
                self.saved = None;
                return Err(error);
            }
        };
        self.saved_hash = Some(hash);
        // Once the atomic replace succeeded, a metadata read failure only invalidates the cache.
        self.stamp = pin_stamp(file).ok().flatten();
        self.saved = self.stamp.map(|_| next);
        Ok(receipts)
    }
}

/// Saved positions act as obstacles when a circle needs a new home.
struct Pins<'a> {
    workspace: Option<WorkspaceId>,
    at: Option<&'a BTreeMap<String, SavedPosition>>,
}

impl Layout {
    fn position(
        &self,
        workspace: Option<WorkspaceId>,
        id: GraphNodeId,
        pins: Option<&BTreeMap<String, SavedPosition>>,
    ) -> Option<GraphPosition> {
        let home = *self.homes.get(&id)?;
        let saved = pins.and_then(|pins| pins.get(&disk_key(workspace, id)));
        Some(projected(GraphPoint { x: home.x, y: home.y }, saved))
    }

    fn load(&mut self, file: &Path) {
        self.loaded = true;
        if let Some(saved) = persistence::load::<Checkpoint>(file)
            && saved.version == LAYOUT_VERSION
            && saved.homes.iter().all(|&(_, x, y)| (GraphPoint { x, y }).is_valid())
        {
            self.homes = saved.homes.into_iter().map(|(id, x, y)| (id, Vec2::new(x, y))).collect();
            self.arranged = saved.arranged;
            self.with_pins = saved.with_pins;
            self.settled = true;
        }
    }

    fn arrange(
        &mut self,
        file: &Path,
        visible: &BTreeSet<GraphNodeId>,
        links: impl FnOnce() -> Vec<(GraphNodeId, GraphNodeId, f64)>,
        pins: &Pins,
        pending: bool,
    ) {
        if !self.loaded {
            self.load(file);
        }
        // An incomplete projection can temporarily omit an old circle. It keeps its home until
        // the graph has settled and proves that it is really gone.
        if !pending && self.homes.keys().any(|key| !visible.contains(key)) {
            self.homes.retain(|key, _| visible.contains(key));
            self.dirty = true;
        }
        let new = visible.iter().any(|key| !self.homes.contains_key(key));
        let has_pins = pins.at.is_some_and(|at| {
            visible
                .iter()
                .chain(self.homes.keys())
                .any(|id| at.get(&disk_key(pins.workspace, *id)).is_some_and(|pin| pin.pinned))
        });
        let pins_cleared = !pending && self.with_pins && !has_pins;
        // The first whole graph is laid out together, and so is one that has since doubled or
        // halved. In between the picture stays, and new circles join it.
        let count = self.homes.len().max(visible.len());
        let outgrown = count > 2 * self.arranged + 8 || 2 * count + 8 < self.arranged;
        let whole = count > 0 && (outgrown || pins_cleared || !(pending || self.settled));
        if whole || new {
            self.lay_out(visible, links(), pins, whole);
            if whole {
                self.arranged = count;
            }
        }
        if !pending {
            self.settled = true;
            if self.dirty {
                let homes = self.homes.iter().map(|(&id, at)| (id, at.x, at.y)).collect();
                let saved = Checkpoint {
                    version: LAYOUT_VERSION,
                    arranged: self.arranged,
                    homes,
                    with_pins: self.with_pins,
                };
                self.dirty = persistence::save(file, &saved).is_err();
            }
        }
    }

    fn lay_out(
        &mut self,
        visible: &BTreeSet<GraphNodeId>,
        links: Vec<(GraphNodeId, GraphNodeId, f64)>,
        pins: &Pins,
        whole: bool,
    ) {
        let keys: Vec<_> = self
            .homes
            .keys()
            .chain(visible)
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let index = |id| keys.binary_search(&id).ok();
        // Several associations between a note and a project are one line here, its strongest.
        let mut lines = BTreeMap::<(usize, usize), f64>::new();
        for (a, b, weight) in links {
            if let (Some(a), Some(b)) = (index(a), index(b)) {
                let line = lines.entry((a.min(b), a.max(b))).or_default();
                *line = line.max(weight);
            }
        }
        let lines: Vec<_> =
            lines.into_iter().map(|((a, b), weight)| Link { a, b, weight }).collect();
        let pinned: Vec<_> = pins
            .at
            .into_iter()
            .flat_map(|at| {
                keys.iter().enumerate().filter_map(|(of, &id)| {
                    let pin = at.get(&disk_key(pins.workspace, id)).filter(|pin| pin.pinned)?;
                    Some(Pin { of, at: Vec2::new(pin.x, pin.y) })
                })
            })
            .collect();
        let points = if whole {
            layout::arrange(keys.len(), &lines, &pinned)
        } else {
            let new: Vec<_> =
                (0..keys.len()).filter(|&i| !self.homes.contains_key(&keys[i])).collect();
            let mut points: Vec<_> =
                keys.iter().map(|key| self.homes.get(key).copied().unwrap_or_default()).collect();
            layout::join(&mut points, &new, &lines, &pinned);
            points
        };
        if whole {
            self.with_pins = !pinned.is_empty();
        } else {
            self.with_pins |= !pinned.is_empty();
        }
        let homes: BTreeMap<_, _> = keys.into_iter().zip(points).collect();
        self.dirty |= self.homes != homes;
        self.homes = homes;
    }
}

/// How strongly a line draws its ends together: what the user or a note says counts in full.
fn pull(edge: &Edge) -> f64 {
    if !edge.explicit.is_empty() {
        return 1.0;
    }
    let strongest = edge.auto.values().map(|facet| f64::from(facet.strength)).fold(0.0, f64::max);
    strongest.clamp(0.05, 1.0)
}

fn pin_stamp(path: &Path) -> MemoryResult<Option<PinStamp>> {
    match std::fs::symlink_metadata(path) {
        Ok(file) if file.is_file() => Ok(Some((
            file.len(),
            file.created().map_err(|_| MemoryError::CanvasPositions)?,
            file.modified().map_err(|_| MemoryError::CanvasPositions)?,
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => Err(MemoryError::CanvasPositions),
    }
}

fn projected(home: GraphPoint, saved: Option<&SavedPosition>) -> GraphPosition {
    let placement = saved.filter(|pin| pin.pinned);
    let at = placement.map_or(home, |pin| GraphPoint { x: pin.x, y: pin.y });
    GraphPosition {
        x: at.x,
        y: at.y,
        pin_revision: GraphCounter::new(saved.map_or(0, |pin| pin.pin_revision)),
        placed: placement.is_some(),
        fixed: placement.is_some_and(|pin| pin.fixed),
        home,
    }
}

fn disk_key(workspace: Option<WorkspaceId>, key: GraphNodeId) -> String {
    let view = workspace.map_or_else(|| "global".into(), |id| format!("project:{id}"));
    match key {
        GraphNodeId::Global { memory_id } => format!("{view}/Global/{memory_id}"),
        GraphNodeId::Project { workspace_id, memory_id } => {
            format!("{view}/Project({workspace_id:?})/{memory_id}")
        }
        GraphNodeId::Workspace { workspace_id } => format!("{view}/Workspace/{workspace_id}"),
    }
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
