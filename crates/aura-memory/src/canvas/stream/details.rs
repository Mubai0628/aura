use super::*;
use aura_memory_canvas_core::geometry::{Camera, Point, Rect};

impl MemoryService {
    pub fn canvas_list(
        &self,
        channel: IpcChannelId,
        input: GraphListRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphList> {
        self.with_snapshot(channel, input.session, input.graph_revision, projects, |_, snapshot| {
            let mut rows = snapshot
                .rendered
                .nodes
                .iter()
                .filter(|(id, _)| input.after.is_none_or(|last| **id > last))
                .take(input.limit.clamp(1, 128) as usize + 1)
                .map(|(_, node)| node.clone())
                .collect::<Vec<_>>();
            let next = if rows.len() > input.limit.clamp(1, 128) as usize {
                rows.pop();
                rows.last().map(|node| node.id)
            } else {
                None
            };
            Ok(GraphList {
                session: input.session,
                graph_revision: input.graph_revision,
                rows,
                next,
                selected: snapshot.rendered.selected,
            })
        })
    }

    pub fn canvas_neighbors(
        &self,
        channel: IpcChannelId,
        input: GraphNeighborsRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphNeighbors> {
        self.with_snapshot(channel, input.session, input.graph_revision, projects, |_, snapshot| {
            let view = &snapshot.rendered;
            if !view.nodes.contains_key(&input.node) {
                return Err(MemoryError::CanvasNodeGone);
            }
            let mut links = view
                .edges
                .values()
                .filter_map(|link| {
                    let other = if link.id.a == input.node {
                        link.id.b
                    } else if link.id.b == input.node {
                        link.id.a
                    } else {
                        return None;
                    };
                    input.after.is_none_or(|last| other > last).then_some((other, link))
                })
                .collect::<Vec<_>>();
            links.sort_by_key(|(id, _)| *id);
            let limit = input.limit.clamp(1, 128) as usize;
            let more = links.len() > limit;
            links.truncate(limit);
            let next = if more { links.last().map(|(id, _)| *id) } else { None };
            Ok(GraphNeighbors {
                session: input.session,
                graph_revision: input.graph_revision,
                nodes: links.iter().map(|(id, _)| view.nodes[id].clone()).collect(),
                links: links.into_iter().map(|(_, link)| link.clone()).collect(),
                next,
            })
        })
    }

    pub fn canvas_explain(
        &self,
        channel: IpcChannelId,
        input: GraphExplainRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphExplanation> {
        self.with_snapshot(channel, input.session, input.graph_revision, projects, |_, snapshot| {
            let view = &snapshot.rendered;
            let link = view.edges.get(&input.link).ok_or(MemoryError::NotFound)?;
            let direction =
                link.facets.iter().find(|f| f.facet == input.facet).ok_or(MemoryError::NotFound)?;
            let raw = view.raw.get(&input.link);
            let facet = raw.and_then(|edge| edge.auto.get(&projection::as_relation(input.facet)?));
            Ok(GraphExplanation {
                session: input.session,
                graph_revision: input.graph_revision,
                facet: input.facet,
                explicit_source: direction.from,
                core: facet.map(|f| f.core),
                strength: facet.map(|f| f.strength),
                time: facet.map(|f| f.context[0]),
                path: facet.map(|f| f.context[1]),
                tags: facet.map(|f| f.context[3]),
                source: facet.map(|f| f.context[2]),
                shared_key: facet.and_then(|f| f.terms.first().map(|term| term.term.clone())),
                association: facet.map(|f| {
                    let span = |s: &aura_memory_canvas_core::EvidenceSpan| GraphEvidenceSpan {
                        title: s.title,
                        start: s.start,
                        end: s.end,
                    };
                    GraphAssociationExplanation {
                        shared_words: f
                            .terms
                            .iter()
                            .map(|word| GraphSharedWord {
                                term: word.term.clone(),
                                left: word.left.iter().map(span).collect(),
                                right: word.right.iter().map(span).collect(),
                            })
                            .collect(),
                        r: f.shared_strength,
                        s: f.similarity,
                        coverage: f.coverage,
                        q: f.core,
                        weighted_q: f.weighted,
                        display: f.strength,
                        best_segments: f.best_segments.as_ref().map(|pair| GraphSegmentPair {
                            left: span(&pair.left),
                            right: span(&pair.right),
                            cosine: pair.cosine,
                        }),
                        sampled: f.sampled,
                        semantic_status: f.health.clone(),
                        left_weight: view
                            .nodes
                            .get(&input.link.a)
                            .and_then(|node| node.weight.clone()),
                        right_weight: view
                            .nodes
                            .get(&input.link.b)
                            .and_then(|node| node.weight.clone()),
                    }
                }),
                endpoint_hashes: raw.map(|e| [e.left_hash.clone(), e.right_hash.clone()]),
                aggregate: link.aggregate,
                pending: snapshot.pending,
            })
        })
    }

    pub fn canvas_fit(
        &self,
        channel: IpcChannelId,
        input: GraphFitRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphFit> {
        self.with_snapshot(channel, input.session, input.graph_revision, projects, |_, snapshot| {
            let view = &snapshot.rendered;
            let bounds = view.nodes.values().fold(None::<Rect>, |bounds, node| {
                let Some(at) = view.positions.get(&node.id) else { return bounds };
                let lo = Point::new(at.x - node.radius, at.y - node.radius);
                let hi = Point::new(at.x + node.radius, at.y + node.radius);
                Some(bounds.map_or(Rect { min: lo, max: hi }, |rect| Rect {
                    min: Point::new(rect.min.x.min(lo.x), rect.min.y.min(lo.y)),
                    max: Point::new(rect.max.x.max(hi.x), rect.max.y.max(hi.y)),
                }))
            });
            let camera = Camera::fit_all(bounds, Point::new(input.width, input.height), 24.0, 8.0)
                .map_err(|_| MemoryError::Invalid("canvas cannot fit those bounds"))?
                .map(|fit| GraphCamera {
                    x: fit.camera.center.x,
                    y: fit.camera.center.y,
                    zoom: fit.camera.zoom,
                });
            Ok(GraphFit { session: input.session, graph_revision: input.graph_revision, camera })
        })
    }

    pub fn canvas_details(
        &self,
        channel: IpcChannelId,
        input: GraphDetailsRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphDetails> {
        self.with_snapshot(channel, input.session, input.graph_revision, projects, |_, snapshot| {
            let expected = snapshot
                .rendered
                .nodes
                .get(&input.node)
                .and_then(|n| n.content_hash.as_ref())
                .or_else(|| {
                    snapshot
                        .rendered
                        .hidden_selection
                        .as_ref()
                        .filter(|(id, _)| id == &input.node)
                        .map(|(_, hash)| hash)
                })
                .ok_or(MemoryError::CanvasNodeGone)?;
            let (vault, id) = match input.node {
                GraphNodeId::Global { memory_id } => (self.global_vault()?, memory_id),
                GraphNodeId::Project { workspace_id, memory_id } => {
                    let workspace = projects
                        .iter()
                        .find(|project| project.id == workspace_id)
                        .and_then(|project| project.online.as_ref())
                        .ok_or(MemoryError::NotFound)?;
                    (self.vault(MemoryScope::Project, workspace)?, memory_id)
                }
                GraphNodeId::Workspace { .. } => return Err(MemoryError::NotFound),
            };
            let note = vault.read_id(id)?;
            if &note.hash != expected || note.note.metadata.status == MemoryStatus::Forgotten {
                return Err(MemoryError::Invalid("canvas note changed; refresh details"));
            }
            Ok(GraphDetails {
                session: input.session,
                graph_revision: input.graph_revision,
                vault: vault.scope(),
                note,
            })
        })
    }

    pub(super) fn with_snapshot<T>(
        &self,
        channel: IpcChannelId,
        session: GraphSession,
        version: GraphCounter,
        projects: &[CanvasProject],
        read: impl FnOnce(&GraphOpenRequest, &Snapshot) -> MemoryResult<T>,
    ) -> MemoryResult<T> {
        let mut channels = self.canvas_streams.0.lock().unwrap_or_else(|e| e.into_inner());
        let stream =
            channels.get(channel, session, projects).ok_or(MemoryError::CanvasViewChanged)?;
        let snapshot = stream.current(version)?;
        let heads = self.canvas_heads(stream.open.workspace_id).ok_or(MemoryError::CanvasBusy)?;
        if snapshot.control_revision != self.canvas_control_revision()
            || snapshot.heads.iter().any(|(id, revision)| heads.get(id) != Some(revision))
        {
            return Err(MemoryError::CanvasViewChanged);
        }
        read(&stream.open, snapshot)
    }
}
