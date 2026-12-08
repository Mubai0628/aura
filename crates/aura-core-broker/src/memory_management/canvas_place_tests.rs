use super::*;
use aura_domain_common::{IpcChannelId, MemoryId, RuntimeInstanceId, WorkspacePath};
use aura_memory::{
    GraphNodeId, MemoryDocument, MemoryError, MemoryMetadata, MemoryScope, MemoryStatus,
    MemoryWrite, WriteActor,
};
use serde_json::json;
use std::path::Path;

struct Fixture {
    memory: MemoryService,
    ids: Vec<MemoryId>,
    authority: RequestAuthority,
    session: Value,
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("isolated data");
        let memory = MemoryService::new(roots(root.path()));
        let authority = RequestAuthority {
            authority: AuthenticatedConfigurationChannelIdentity {
                core_runtime_instance_id: RuntimeInstanceId::new(),
                authenticated_main_runtime_instance_id: RuntimeInstanceId::new(),
                authenticated_channel_id: IpcChannelId::new(),
            },
            command: Some(CommandInvocationId::new()),
        };
        let notes: Vec<_> = (0..3)
            .map(|n| MemoryWrite {
                path: path(n),
                note: MemoryDocument {
                    metadata: MemoryMetadata::new(MemoryScope::Global, "fact".into()),
                    body: format!("# Fixture {n}\n"),
                },
                expected_hash: None,
            })
            .collect();
        let ids = notes.iter().map(|write| write.note.metadata.id).collect();
        memory
            .global_vault()
            .expect("open Vault")
            .write(&notes, &WriteActor::default())
            .expect("seed");
        let mut fixture = Self { root, memory, ids, authority, session: Value::Null };
        fixture.open();
        fixture
    }

    fn call(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        canvas::run(&self.memory, None, &self.authority, method, params)
    }

    fn open(&mut self) {
        self.memory.canvas_view(None, &[]).expect("open fixture view");
        while self.memory.advance_canvas().expect("publish fixture view") {}
        self.session = self.call("memory.canvas.open", json!({})).expect("open canvas");
    }

    fn reopen(&mut self) {
        self.memory = MemoryService::new(roots(self.root.path()));
        self.open();
    }

    fn place(&self, places: &[Value]) -> anyhow::Result<Value> {
        self.call(
            "memory.canvas.place",
            json!({"session":self.session,"graph_revision":"0","places":places}),
        )
    }

    fn positions(&self) -> Vec<Value> {
        let graph = self.memory.canvas_view(None, &[]).expect("read current positions");
        self.ids
            .iter()
            .map(|id| {
                graph
                    .nodes
                    .values()
                    .find(|node| node.key.id == id.to_string())
                    .map_or(Value::Null, |node| json!(node.position))
            })
            .collect()
    }

    fn request(&self, i: usize, revision: u64, at: Value, fixed: bool) -> Value {
        json!({
            "node":GraphNodeId::Global { memory_id: self.ids[i] },
            "expected_pin_revision":revision.to_string(),
            "at":at,"fixed":fixed
        })
    }

    fn file(&self) -> std::path::PathBuf {
        self.root.path().join("memory-canvas-pins.v1.json")
    }
}

fn roots(root: &Path) -> VaultRoots {
    VaultRoots::new(root.join("notes"), root.join("cache"))
}

fn path(n: usize) -> WorkspacePath {
    WorkspacePath::parse(format!("note-{n}.md")).expect("fixture path")
}

#[test]
fn canvas_place_returns_all_three_positions_over_one_request() {
    let mut fixture = Fixture::new();
    let before = fixture.positions();
    let places: Vec<_> = (0..3)
        .rev()
        .map(|i| fixture.request(i, 0, json!({"x":i as f64 + 25.0,"y":40.0}), i == 1))
        .collect();
    let result = fixture.place(&places).expect("one placement request");
    assert_eq!(result["session"], fixture.session);
    let saved = result["places"].as_array().expect("placement receipts");
    assert_eq!(saved.len(), 3);
    for ((receipt, place), home) in saved.iter().zip(&places).zip(before.iter().rev()) {
        assert_eq!(receipt["node"], place["node"]);
        assert_eq!(receipt["position"]["x"], place["at"]["x"]);
        assert_eq!(receipt["position"]["fixed"], place["fixed"]);
        assert_eq!(receipt["position"]["placed"], true);
        assert_eq!(receipt["position"]["pin_revision"], "1");
        assert!(receipt["position"]["home"]["x"].is_number());
        assert_eq!(receipt["position"]["home"], home["home"]);
    }
    fixture.reopen();
    assert_eq!(
        fixture.positions(),
        saved.iter().rev().map(|receipt| receipt["position"].clone()).collect::<Vec<_>>()
    );
}

#[test]
fn stale_revision_or_forgotten_circle_leaves_the_entire_file_unchanged() {
    let fixture = Fixture::new();
    let point = json!({"x":50.0,"y":70.0});
    fixture.place(&[fixture.request(0, 0, point.clone(), true)]).expect("create placement file");
    let bytes = std::fs::read(fixture.file()).expect("original file");
    let before = fixture.positions();
    let invalid = [
        fixture.request(1, 0, point.clone(), false),
        fixture.request(0, 0, point.clone(), false),
        fixture.request(2, 0, point.clone(), false),
    ];
    let stale = fixture.place(&invalid).expect_err("one revision is stale");
    assert!(matches!(
        stale.downcast_ref::<MemoryError>(),
        Some(MemoryError::CanvasPinConflict { current_revision: 1 })
    ));
    assert_eq!(fixture.positions(), before);
    assert_eq!(std::fs::read(fixture.file()).expect("unmodified file"), bytes);

    let vault = fixture.memory.global_vault().expect("fixture Vault");
    let row = vault.read_path(&path(2)).expect("third note");
    let mut note = row.note;
    note.metadata.status = MemoryStatus::Forgotten;
    vault
        .write(
            &[MemoryWrite { path: path(2), note, expected_hash: Some(row.hash) }],
            &WriteActor::default(),
        )
        .expect("forget the third note");
    let missing = fixture
        .place(&[
            fixture.request(0, 1, point.clone(), false),
            fixture.request(1, 0, point.clone(), false),
            fixture.request(2, 0, point, false),
        ])
        .expect_err("a circle has vanished from this view");
    assert!(matches!(missing.downcast_ref::<MemoryError>(), Some(MemoryError::CanvasNodeGone)));
    assert_eq!(fixture.positions()[..2], before[..2]);
    assert_eq!(std::fs::read(fixture.file()).expect("unmodified file"), bytes);
}

#[test]
fn malformed_batches_are_rejected_before_a_file_is_created() {
    let fixture = Fixture::new();
    let first = fixture.request(0, 0, json!({"x":4.0,"y":5.0}), false);
    for invalid in [
        vec![],
        vec![first.clone(), fixture.request(0, 0, Value::Null, false)],
        vec![first; 513],
        vec![fixture.request(0, 0, json!({"x":"NaN","y":5.0}), false)],
        vec![fixture.request(0, 0, Value::Null, true)],
    ] {
        let err = fixture.place(&invalid).expect_err("malformed placements");
        assert!(matches!(err.downcast_ref::<MemoryError>(), Some(MemoryError::Invalid(_))));
        assert!(!fixture.file().exists());
    }
}

#[test]
fn a_legacy_position_is_placed_and_its_revision_survives_a_reset_and_restart() {
    let mut fixture = Fixture::new();
    let old_key = format!("global/Global/{}", fixture.ids[0]);
    let old = json!({(old_key.clone()): {"x":12.0,"y":18.0,"pin_revision":7,"pinned":true}});
    std::fs::write(fixture.file(), old.to_string()).expect("write original position file");
    let position = fixture.positions()[0].clone();
    assert_eq!(position["x"], 12.0);
    assert_eq!(position["placed"], true);
    assert_eq!(position["fixed"], false);
    fixture
        .place(&[fixture.request(1, 0, json!({"x":50.0,"y":70.0}), true)])
        .expect("save another circle alongside the legacy record");
    let file: Value =
        serde_json::from_slice(&std::fs::read(fixture.file()).expect("saved records"))
            .expect("position JSON");
    assert_eq!(file[&old_key]["fixed"], false);
    fixture.reopen();
    assert_eq!(fixture.positions()[0], position);
    let home = &position["home"];
    let reset = fixture.place(&[fixture.request(0, 7, Value::Null, false)]).expect("return home");
    let reset = &reset["places"][0]["position"];
    assert_eq!(reset["pin_revision"], "8");
    assert_eq!(reset["placed"], false);
    assert_eq!(reset["fixed"], false);
    assert_eq!(reset["x"], home["x"]);
    assert_eq!(reset["y"], home["y"]);
    fixture.reopen();
    assert_eq!(&fixture.positions()[0], reset);
    let placed = fixture
        .place(&[fixture.request(0, 8, json!({"x":12.0,"y":18.0}), false)])
        .expect("place again");
    assert_eq!(placed["places"][0]["position"]["pin_revision"], "9");
    fixture.reopen();
    assert_eq!(fixture.positions()[0], placed["places"][0]["position"]);
}
