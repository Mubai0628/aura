use super::*;

mod performance;
use aura_domain_common::WorkspacePath;
use std::path::Path;

fn roots(root: &Path, global: &Path) -> VaultRoots {
    VaultRoots::new(global.to_owned(), root.join("memory-vaults"))
}

fn note(memory: &MemoryService, name: &str) -> GraphNodeId {
    let metadata = MemoryMetadata::new(MemoryScope::Global, "fact".into());
    let id = metadata.id;
    memory
        .global_vault()
        .expect("fixture Vault")
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse(format!("{name}.md")).expect("fixture path"),
                note: MemoryDocument { metadata, body: format!("# {name}\n") },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("write fixture note");
    GraphNodeId::Global { memory_id: id }
}

struct View {
    channel: IpcChannelId,
    session: GraphSession,
    revision: GraphCounter,
    through: GraphCounter,
}

impl View {
    fn open(memory: &MemoryService, projects: &[CanvasProject]) -> Self {
        memory.canvas_view(None, projects).expect("fixture view");
        for _ in 0..8 {
            memory.advance_canvas().expect("publish fixture graph");
        }
        let mut view = Self::attach(memory, projects, GraphOpenRequest::default());
        view.pull(memory, projects);
        view
    }

    fn attach(
        memory: &MemoryService,
        projects: &[CanvasProject],
        request: GraphOpenRequest,
    ) -> Self {
        let channel = IpcChannelId::new();
        let session = memory.canvas_open(channel, request, projects).expect("stream");
        Self { channel, session, revision: GraphCounter::new(0), through: GraphCounter::new(0) }
    }

    fn pull(&mut self, memory: &MemoryService, projects: &[CanvasProject]) -> usize {
        let base = (self.through.value() > 0).then_some(self.revision);
        let mut nodes = 0;
        for _ in 0..200 {
            let next = memory
                .canvas_pull(
                    self.channel,
                    GraphPullRequest {
                        interacting: None,
                        session: self.session,
                        acknowledge_through: self.through,
                        base_graph_revision: base,
                    },
                    projects,
                )
                .expect("pull fixture");
            assert!(next.resync.is_none(), "{:?}", next.resync);
            if let Some(last) = next.envelopes.last() {
                for envelope in &next.envelopes {
                    if let GraphPayload::Chunk { items } = &envelope.payload {
                        nodes += items
                            .iter()
                            .filter(|item| matches!(item, GraphItem::PutNode { .. }))
                            .count();
                    }
                }
                self.through = last.sequence;
                if matches!(last.payload, GraphPayload::End { .. }) {
                    self.revision = last.graph_revision;
                    let acknowledged = memory
                        .canvas_pull(
                            self.channel,
                            GraphPullRequest {
                                interacting: None,
                                session: self.session,
                                acknowledge_through: self.through,
                                base_graph_revision: Some(self.revision),
                            },
                            projects,
                        )
                        .expect("acknowledge");
                    assert!(acknowledged.resync.is_none(), "{:?}", acknowledged.resync);
                    return nodes;
                }
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        panic!("fixture stream did not publish");
    }

    fn place(
        &self,
        memory: &MemoryService,
        projects: &[CanvasProject],
        places: Vec<GraphPlace>,
    ) -> MemoryResult<GraphPlaceResult> {
        memory.canvas_stream_place(
            self.channel,
            GraphPlaceRequest { session: self.session, graph_revision: self.revision, places },
            projects,
        )
    }

    fn place_one(
        &self,
        memory: &MemoryService,
        projects: &[CanvasProject],
        place: GraphPlace,
    ) -> MemoryResult<GraphPosition> {
        self.place(memory, projects, vec![place]).map(|receipt| receipt.places[0].position)
    }
}

fn at(node: GraphNodeId, revision: u64, x: f64, y: f64, fixed: bool) -> GraphPlace {
    GraphPlace {
        node,
        expected_pin_revision: GraphCounter::new(revision),
        at: Some(GraphPoint { x, y }),
        fixed,
    }
}

#[test]
fn unchanged_view_is_reusable_until_a_pin_or_vault_head_moves() {
    let temp = tempfile::tempdir().expect("temporary Vault");
    let memory = MemoryService::new(roots(temp.path(), &temp.path().join("notes")));
    let first = note(&memory, "lunar");
    let mut view = View::open(&memory, &[]);
    let reusable = || {
        let channels = memory.canvas_streams.0.lock().expect("stream registry");
        let state = channels.by_owner[&view.channel].ready.as_ref().expect("accepted snapshot");
        memory.projection_current(state, &[])
    };
    assert!(reusable());
    view.place_one(&memory, &[], at(first, 0, 60., 30., false)).expect("place");
    assert!(!reusable());
    view.pull(&memory, &[]);
    let vault = memory.global_vault().expect("Vault");
    let entry = vault.read_path(&WorkspacePath::parse("lunar.md").expect("path")).expect("read");
    vault.delete(&[(entry.note.metadata.id, entry.hash)], &WriteActor::default()).expect("remove");
    let channels = memory.canvas_streams.0.lock().expect("stream registry");
    let saved = channels.by_owner[&view.channel].ready.as_ref().expect("accepted snapshot");
    assert!(!memory.projection_current(saved, &[]));
}

fn reset(node: GraphNodeId, revision: u64) -> GraphPlace {
    GraphPlace { at: None, ..at(node, revision, 0., 0., false) }
}

impl MemoryService {
    pub(crate) fn canvas_place_fixture(
        &self,
        key: &aura_memory_canvas_core::NoteKey,
        revision: GraphCounter,
        at: Option<GraphPoint>,
        fixed: bool,
    ) -> MemoryResult<GraphPosition> {
        let view = View::open(self, &[]);
        let node = projection::note_id(key).expect("visible fixture note");
        view.place_one(self, &[], GraphPlace { node, expected_pin_revision: revision, at, fixed })
    }
}

fn position(
    memory: &MemoryService,
    projects: &[CanvasProject],
    node: GraphNodeId,
) -> GraphPosition {
    let view = memory.canvas_view(None, projects).expect("positions");
    projection::render(&view, projects, &GraphOpenRequest::default()).positions[&node]
}

#[test]
fn placement_rejects_non_finite_points_even_from_a_typed_caller() {
    let temp = tempfile::tempdir().expect("isolated state");
    let memory = MemoryService::new(roots(temp.path(), &temp.path().join("notes")));
    let first = note(&memory, "Folio");
    let second = note(&memory, "Ledger");
    let view = View::open(&memory, &[]);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(
            view.place(
                &memory,
                &[],
                vec![at(first, 0, 4., 5., false), at(second, 0, bad, 9., false)]
            ),
            Err(MemoryError::Invalid(_))
        ));
        assert!(!temp.path().join("memory-canvas-pins.v1.json").exists());
    }
}

#[test]
fn a_circle_hidden_by_the_current_filter_cannot_be_placed() {
    let temp = tempfile::tempdir().expect("isolated state");
    let memory = MemoryService::new(roots(temp.path(), &temp.path().join("notes")));
    let first = note(&memory, "Folio");
    let other = note(&memory, "Ledger");
    View::open(&memory, &[]);
    let request = GraphOpenRequest {
        filter: GraphFilter { search: Some("ledger".into()), ..Default::default() },
        ..Default::default()
    };
    let mut view = View::attach(&memory, &[], request);
    assert_eq!(view.pull(&memory, &[]), 1);
    assert!(matches!(
        view.place(&memory, &[], vec![at(other, 0, 4., 5., false), at(first, 0, 8., 9., false)]),
        Err(MemoryError::CanvasNodeGone)
    ));
    assert!(!temp.path().join("memory-canvas-pins.v1.json").exists());
}

#[test]
fn a_project_circle_can_be_placed_fixed_and_reset_across_reopen() {
    let temp = tempfile::tempdir().expect("isolated state");
    let data = roots(temp.path(), &temp.path().join("notes"));
    let id = WorkspaceId::new();
    let project_root = temp.path().join("workspace");
    std::fs::create_dir(&project_root).expect("make fixture workspace");
    let projects = [CanvasProject {
        id,
        name: "Fixture project".into(),
        online: Some(MemoryWorkspace { workspace_id: id, root: project_root }),
        epoch: 1,
    }];
    let node = GraphNodeId::Workspace { workspace_id: id };
    let memory = MemoryService::new(data.clone());
    let view = View::open(&memory, &projects);
    let saved = view
        .place_one(&memory, &projects, at(node, 0, 64., 80., true))
        .expect("save project position");
    assert!(saved.placed && saved.fixed);
    drop(memory);
    let memory = MemoryService::new(data.clone());
    let view = View::open(&memory, &projects);
    assert_eq!(position(&memory, &projects, node), saved);
    let home = view
        .place_one(&memory, &projects, reset(node, saved.pin_revision.value()))
        .expect("reset project position");
    assert!(!home.placed && !home.fixed);
    assert_eq!(home.pin_revision.value(), 2);
    drop(memory);
    let memory = MemoryService::new(data);
    View::open(&memory, &projects);
    assert_eq!(position(&memory, &projects, node), home);
}

#[test]
fn stale_graph_versions_allow_placement_but_a_forgotten_circle_is_gone() {
    let temp = tempfile::tempdir().expect("isolated state");
    let memory = MemoryService::new(roots(temp.path(), &temp.path().join("notes")));
    let node = note(&memory, "Folio");
    let mut view = View::open(&memory, &[]);
    let previous = view.revision;
    note(&memory, "Other page");
    view.pull(&memory, &[]);
    assert!(view.revision.value() > previous.value());
    view.revision = previous;
    assert!(
        view.place_one(&memory, &[], at(node, 0, 64., 80., false))
            .expect("stale graph can save this position")
            .placed
    );
    let vault = memory.global_vault().expect("fixture Vault");
    let path = WorkspacePath::parse("Folio.md").expect("fixture path");
    let row = vault.read_path(&path).expect("note still present");
    let mut forgotten = row.note;
    forgotten.metadata.status = MemoryStatus::Forgotten;
    vault
        .write(
            &[MemoryWrite { path, note: forgotten, expected_hash: Some(row.hash) }],
            &WriteActor::default(),
        )
        .expect("forget fixture note");
    assert!(matches!(
        view.place_one(&memory, &[], reset(node, 1)),
        Err(MemoryError::CanvasNodeGone)
    ));
}

#[test]
fn placement_files_follow_the_data_folder_even_with_the_same_global_vault() {
    let temp = tempfile::tempdir().expect("isolated state");
    let global = temp.path().join("shared").join("notes");
    let parent = global.parent().expect("fixture parent");
    std::fs::create_dir_all(parent).expect("shared directory");
    let legacy = parent.join("memory-canvas-pins.v1.json");
    std::fs::write(&legacy, b"old pin file").expect("legacy fixture");
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    let memory = MemoryService::new(roots(&first, &global));
    let node = note(&memory, "Map");
    let view = View::open(&memory, &[]);
    let saved = view.place_one(&memory, &[], at(node, 0, 135., 46., false)).expect("save");
    drop(memory);
    let second = MemoryService::new(roots(&second, &global));
    View::open(&second, &[]);
    assert!(!position(&second, &[], node).placed, "another data folder has no placement");
    assert!(first.join("memory-canvas-pins.v1.json").is_file());
    let first = MemoryService::new(roots(&first, &global));
    View::open(&first, &[]);
    assert_eq!(position(&first, &[], node), saved);
    assert_eq!(std::fs::read(legacy).expect("retained old file"), b"old pin file");
}

#[test]
fn placement_waits_briefly_for_a_vault_and_can_be_retried_after_a_busy_reply() {
    let temp = tempfile::tempdir().expect("isolated state");
    let memory = MemoryService::new(roots(temp.path(), &temp.path().join("notes")));
    let node = note(&memory, "Ledger");
    let view = View::open(&memory, &[]);
    let vault = memory.global_vault().expect("fixture Vault");
    let locked = vault.lock();
    assert!(matches!(
        view.place_one(&memory, &[], at(node, 0, 3., 4., false)),
        Err(MemoryError::CanvasBusy)
    ));
    drop(locked);
    std::thread::scope(|threads| {
        let (held, wait) = std::sync::mpsc::channel();
        let (go, release) = std::sync::mpsc::channel();
        threads.spawn(move || {
            let _locked = vault.lock();
            held.send(()).expect("fixture channel");
            release.recv().expect("fixture start");
            std::thread::sleep(Duration::from_millis(12));
        });
        wait.recv().expect("worker holds Vault");
        go.send(()).expect("start bounded wait");
        assert_eq!(
            view.place_one(&memory, &[], at(node, 0, 3., 4., false))
                .expect("placement waited for Vault")
                .pin_revision
                .value(),
            1
        );
    });
}
