use super::*;
use aura_config::{AuraPaths, NativeAssociationSettings, SettingsFacade, SimilarMemoryPolicy};
use aura_domain_common::WorkspacePath;
use serde_json::json;
use std::{collections::BTreeMap, fs, sync::Arc};

mod credential_withholding;
mod field_search;
mod field_values;
mod forgetting;
mod titles;

struct TestMemory {
    memory: MemoryService,
    workspace: MemoryWorkspace,
    actor: WriteActor,
    settings: Arc<SettingsFacade>,
    _root: tempfile::TempDir,
}

impl TestMemory {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("isolated native memory directory");
        let workspace = MemoryWorkspace {
            workspace_id: WorkspaceId::new(),
            root: root.path().join("workspace"),
        };
        fs::create_dir(&workspace.root).expect("workspace directory");
        let memory = MemoryService::new(VaultRoots::new(
            root.path().join("global"),
            root.path().join("vault-cache"),
        ));
        let settings = SettingsFacade::open(AuraPaths::from_roots(
            root.path().join("config"),
            root.path().join("data"),
        ))
        .expect("settings");
        memory.configure_native_association(&settings, || Some(BTreeMap::new()));
        let actor = WriteActor {
            kind: "model_tool".into(),
            session_id: Some(SessionId::new()),
            ..Default::default()
        };
        Self { memory, workspace, actor, settings, _root: root }
    }

    fn tool(&self, action: &str, value: Value) -> Value {
        self.memory
            .invoke_native(action, &value, &self.workspace, &self.actor)
            .expect("native tool receipt")
    }

    fn create(&self, body: &str, extra: Value) -> Value {
        let mut item = extra;
        item["body"] = Value::String(body.into());
        self.tool("memory.create", json!({"items":[item], "scope":"global"}))
    }

    fn setting(&self, update: impl FnOnce(&mut NativeAssociationSettings)) {
        let snapshot = self.settings.memory_settings();
        let mut config = snapshot.settings;
        update(&mut config.native_association);
        self.settings
            .update_memory_settings(snapshot.revision.unwrap_or(1), &config)
            .expect("save policy");
    }

    fn read(&self, number: &str) -> Value {
        self.tool("memory.read", json!({"target":{"reference":number}}))
    }

    // The watcher can start another batch after settle(). Only repeat a read that
    // explicitly observed a busy view. A ready view with no neighbors is a real result.
    fn augmented(
        &self,
        vault: &Arc<Vault>,
        query: &str,
        seeds: &[crate::recall::RecallHit],
    ) -> Vec<crate::recall::RecallHit> {
        for _ in 0..160 {
            let mut hits = seeds.to_vec();
            let (_, _, stages) = crate::search_probe::measure(|| {
                self.memory.augment_native_recall(
                    self.workspace.workspace_id,
                    std::slice::from_ref(vault),
                    query,
                    &mut hits,
                )
            });
            if !stages.iter().any(|(stage, _)| *stage == "view_busy") {
                return hits;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("fixture Vault stayed busy during association lookup")
    }

    fn settle(&self) -> crate::canvas::CanvasView {
        for _ in 0..160 {
            let view = self.memory.canvas_view(None, &[]).expect("global graph");
            if !view.pending {
                return view;
            }
            self.memory.advance_canvas().expect("advance graph batch");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("graph publication did not finish")
    }
}

#[test]
fn duplicate_creates_support_update_changes_and_confirm_new_then_invalidate_the_action() {
    use crate::canvas::ExplicitKind;
    let f = TestMemory::new();
    assert_eq!(
        f.create("# Service contract\nThe resource uses src/cedar_quota.rs.", json!({}))["entries"]
            [0]["reference"],
        "n1"
    );
    let body = "# Service contract\nThe resource uses src/cedar_quota.rs.";
    let suspended = f.create(body, json!({}));
    let entry = &suspended["entries"][0];
    assert_eq!(entry["state"], "similar");
    assert_eq!(entry["similar"][0]["reference"], "n1");
    let issue = entry["issue"].as_str().expect("next steps");
    for action in ["memory.update", "changes", "confirm_new"] {
        assert!(issue.contains(action));
    }
    let edit = f.tool("memory.update", json!({"scope":"global","items":[{"reference":"n1","body":"# Service contract\nThe resource uses src/cedar_quota.rs and status cache."}]}));
    assert_eq!(edit["entries"][0]["state"], "applied");
    let same = f.read("n1")["note"]["body"].as_str().expect("current body").to_string();
    assert_eq!(f.create(&same, json!({}))["entries"][0]["state"], "similar");
    let change = f.create(&same, json!({"changes":"n1"}));
    assert_eq!(change["entries"][0]["reference"], "n2");
    let graph = f.settle();
    assert!(
        graph.edges.iter().any(|edge| edge
            .explicit
            .iter()
            .any(|(kind, _)| *kind == ExplicitKind::ChangedStatement))
    );
    let find_weight = |graph: &crate::canvas::CanvasView, path: &str| {
        graph
            .nodes
            .values()
            .find(|node| node.path == path)
            .and_then(|node| node.weight.clone())
            .expect("source weight")
    };
    assert_eq!(find_weight(&graph, "experience/Service contract.md").statement_factor, 0.40);
    let update = f.tool("memory.update", json!({"scope":"global","items":[{"reference":"n2","body":"# Revised statement\nA different version."}]}));
    assert_eq!(update["entries"][0]["state"], "applied");
    let graph = f.settle();
    assert!(
        !graph.edges.iter().any(|edge| edge
            .explicit
            .iter()
            .any(|(kind, _)| *kind == ExplicitKind::ChangedStatement))
    );
    assert_eq!(find_weight(&graph, "experience/Service contract.md").statement_factor, 1.0);
    assert_eq!(f.create(&same, json!({"confirm_new":true}))["entries"][0]["state"], "applied");
}

#[test]
fn alternative_similarity_policy_writes_with_a_hint_and_filename_collision_is_case_insensitive() {
    let f = TestMemory::new();
    f.setting(|s| s.similar_memory_policy = SimilarMemoryPolicy::AnnotateWrite);
    let body = "# CON\nA durable rule. [[D:/broken/outside.md]]";
    assert_eq!(f.create(body, json!({}))["entries"][0]["state"], "applied");
    let added = f.create(body, json!({}));
    assert_eq!(added["entries"][0]["state"], "applied");
    assert_eq!(added["entries"][0]["similar"][0]["reference"], "n1");
    assert_eq!(added["entries"][0]["reference"], "n2");
    assert_eq!(
        f.create("# con\nA case-variant title", json!({}))["entries"][0]["state"],
        "applied"
    );
    assert_eq!(f.read("n1")["path"], "experience/memory-CON.md");
    assert_eq!(f.read("n2")["path"], "experience/memory-CON-2.md");
    assert_eq!(f.read("n3")["path"], "experience/memory-con-3.md");
    let bytes = fs::read_to_string(f.memory.roots().global.join("experience/memory-CON.md"))
        .expect("stored note");
    assert!(bytes.contains("[[D:/broken/outside.md]]"));
    assert!(!f.settle().edges.iter().any(|edge| !edge.explicit.is_empty()));
}

#[test]
fn recall_and_explicit_reads_share_daily_usage_while_search_does_not_count() {
    let f = TestMemory::new();
    assert_eq!(
        f.create("# Routing\nUse src/arc_wait.rs.", json!({}))["entries"][0]["reference"],
        "n1"
    );
    let vault = f.memory.global_vault().expect("global");
    let search = f.tool(
        "memory.search",
        json!({"scope":"global","queries":[{"fields":["body"],"query":"arc_wait.rs"}]}),
    )["results"][0]
        .clone();
    assert_eq!(search["hits"][0]["reference"], "n1");
    let id = search["hits"][0]["metadata"]["id"].as_str().expect("fixture identity");
    let receipts =
        f.memory.roots().cache.with_file_name("memory-association-control").join("global.v1.json");
    assert!(!receipts.exists(), "search is not a direct read");
    let _ = f.read("n1");
    let hits = crate::recall::search(
        &[vault.as_ref()],
        &MemorySearch { query: "arc_wait.rs".into(), ..Default::default() },
        &[],
        None,
    )
    .hits;
    assert_eq!(hits.len(), 1);
    let mut associated = hits.clone();
    associated[0].associated = true;
    let session = f.actor.session_id.expect("test owner");
    let before = fs::read(&receipts).expect("first usage");
    for matched in [&hits, &associated] {
        let numbers = f
            .memory
            .recall_references(session, f.workspace.workspace_id, matched)
            .expect("preview");
        assert_eq!(numbers, ["n1"]);
        f.memory
            .publish_recall_references(session, f.workspace.workspace_id, matched, &numbers)
            .expect("publish");
    }
    let after = fs::read(&receipts).expect("daily usage");
    let control: Value = serde_json::from_slice(&after).expect("control record");
    assert_eq!(control["direct_days"][id].as_array().expect("days").len(), 1);
    assert_eq!(before, after);
}

#[test]
fn related_search_respects_switch_both_caps_and_hidden_pairs() {
    let f = TestMemory::new();
    for group in 0..4 {
        let seed =
            format!("# Auditsearchkey {group}\nSystem relies on src/clover_route_{group}.rs.");
        assert_eq!(f.create(&seed, json!({}))["entries"][0]["state"], "applied");
        for peer in 0..3 {
            let body = format!("# Peer {group} {peer}\nUses src/clover_route_{group}.rs.");
            assert_eq!(f.create(&body, json!({}))["entries"][0]["state"], "applied");
        }
    }
    let graph = f.settle();
    let search = || {
        f.tool("memory.search", json!({"scope":"global","queries":[{"fields":["body"],"query":"Auditsearchkey", "include_related": true}]}))["results"][0].clone()
    };
    let result = search();
    let hits = result["hits"].as_array().expect("seeds");
    assert_eq!(hits.len(), 4);
    let sizes =
        hits.iter().map(|item| item["related"].as_array().map_or(0, Vec::len)).collect::<Vec<_>>();
    assert_eq!(sizes, [2, 2, 2, 0], "{result}");
    let key = |number: &Value| {
        f.memory
            .references
            .resolve(
                f.actor.session_id.expect("test actor"),
                number.as_str().expect("short number"),
            )
            .expect("shown target")
            .subject
    };
    let pair =
        GraphLinkId { a: key(&hits[0]["reference"]), b: key(&hits[0]["related"][0]["reference"]) };
    assert!(graph.edges.iter().any(|edge| {
        crate::canvas::id_for(&edge.pair.0)
            .zip(crate::canvas::id_for(&edge.pair.1))
            .is_some_and(|(a, b)| (a == pair.a && b == pair.b) || (a == pair.b && b == pair.a))
    }));
    f.memory
        .canvas_visibility(
            GraphVisibilityRequest { workspace_id: None, link: pair, hidden: true },
            &[],
        )
        .expect("hide edge");
    f.setting(|s| {
        s.search_related_per_result = 1;
        s.search_related_total = 2;
    });
    let result = search();
    let hits = result["hits"].as_array().expect("seeds");
    assert_eq!(
        hits.iter().map(|item| item["related"].as_array().map_or(0, Vec::len)).collect::<Vec<_>>(),
        [1, 1, 0, 0]
    );
    assert_ne!(key(&hits[0]["related"][0]["reference"]), pair.b);
    f.setting(|s| s.search_related = false);
    assert!(
        search()["hits"]
            .as_array()
            .expect("seeds")
            .iter()
            .all(|item| item.get("related").is_none())
    );
}

#[test]
fn weighted_order_tracks_archive_restore_and_a_current_changed_statement() {
    use crate::{canvas::SourceState, recall};
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut f = TestMemory::new();
    let state = Arc::new(AtomicBool::new(false));
    let archived = state.clone();
    let source = SessionId::new();
    let paths = f.memory.roots().clone();
    f.memory = MemoryService::new(paths);
    f.memory.configure_native_association(&f.settings, move || {
        Some(BTreeMap::from([(
            source.to_string(),
            if archived.load(Ordering::Acquire) {
                SourceState::Archived
            } else {
                SourceState::Active
            },
        )]))
    });
    f.setting(|s| s.weighted_recall = true);
    let vault = f.memory.global_vault().expect("fixture");
    let left = "# A service policy\nRequires src/service_iris.rs for the fixture.";
    let right = "# B service policy\nTracks src/service_iris.rs for a separate fixture.";
    for (file, body, sessions) in [("left.md", left, vec![source]), ("right.md", right, vec![])] {
        let mut metadata = MemoryMetadata::new(MemoryScope::Global, "experience".into());
        metadata.source_sessions = sessions;
        vault
            .write(
                &[MemoryWrite {
                    path: WorkspacePath::parse(file).expect("test path"),
                    note: MemoryDocument { metadata, body: body.into() },
                    expected_hash: None,
                }],
                &WriteActor::default(),
            )
            .expect("stage synthetic recall");
    }
    f.settle();
    let query = "src/service_iris.rs";
    let seeds = recall::search(
        &[vault.as_ref()],
        &MemorySearch { query: query.into(), ..Default::default() },
        &[],
        None,
    )
    .hits;
    assert_eq!(seeds.len(), 2);
    let ranked = || {
        let mut hits = seeds.clone();
        for hit in &mut hits {
            hit.note.score = if hit.note.path == "left.md" { 1.0 } else { 0.995 };
        }
        f.augmented(&vault, query, &hits)
            .into_iter()
            .map(|hit| (hit.note.path, hit.note.score))
            .collect::<Vec<_>>()
    };
    let baseline = ranked();
    assert_eq!(baseline[0].0, "left.md");
    state.store(true, Ordering::Release);
    f.memory.native_archive_changed();
    f.settle();
    let archived = ranked();
    assert_eq!(archived[0].0, "right.md");
    state.store(false, Ordering::Release);
    f.memory.native_archive_changed();
    f.settle();
    assert_eq!(ranked(), baseline);
    let shown =
        f.tool("memory.read", json!({"target":{"kind":"path","scope":"global","path":"left.md"}}));
    let change = f.create(
        "# Updated service policy\nRequires a second check of src/service_iris.rs.",
        json!({"changes":shown["reference"]}),
    );
    assert_eq!(change["entries"][0]["state"], "applied");
    f.settle();
    let changed = ranked();
    assert_eq!(changed[0].0, "right.md");
    let previous = vault
        .read_path(&WorkspacePath::parse("left.md").expect("older-note path"))
        .expect("older wording");
    let user = WriteActor { kind: "user".into(), ..Default::default() };
    let id = previous.note.metadata.id;
    let (hash, _) = vault
        .change_forgotten(id, &previous.hash, MemoryForgetAction::Forget, &user)
        .expect("forget old wording");
    f.settle();
    vault
        .change_forgotten(id, &hash, MemoryForgetAction::Restore, &user)
        .expect("restore old wording");
    f.settle();
    assert_eq!(
        ranked(),
        changed,
        "restoring an older statement preserves its A6 rank and D65 discount"
    );
    println!(
        "n11_ordering {}",
        json!({"before":baseline,"archived":archived,"changed_statement":changed})
    );
}

#[test]
fn automatic_one_hop_keeps_the_seed_and_requires_visible_query_relevant_neighbors() {
    let f = TestMemory::new();
    let anchor = "src/lantern_roster.rs";
    for label in ["Seed", "First neighbor", "Second neighbor"] {
        let body = format!("# {label}\nRequires {anchor} and {0}.", "src/lantern_calendar.rs");
        assert_eq!(f.create(&body, json!({}))["entries"][0]["state"], "applied");
    }
    for index in 0..8 {
        let body = format!("# Unrelated fixture {index}\nRequires fixture/{index}.rs.");
        assert_eq!(f.create(&body, json!({}))["entries"][0]["state"], "applied");
    }
    let snapshot = f.settle();
    assert!(
        snapshot
            .edges
            .iter()
            .flat_map(|edge| edge.auto.values())
            .any(|edge| f64::from(edge.weighted) >= edge.enter)
    );
    let vault = f.memory.global_vault().expect("fixture");
    let hits = crate::recall::search(
        &[vault.as_ref()],
        &MemorySearch { query: anchor.into(), limit: Some(1), ..Default::default() },
        &[],
        None,
    )
    .hits;
    assert_eq!(hits.len(), 1);
    let augment = |query| f.augmented(&vault, query, &hits);
    assert_eq!(augment(anchor).len(), 1);
    f.setting(|s| s.associated_recall = true);
    let augmented = augment(anchor);
    assert_eq!(augmented.len(), 2);
    assert_eq!(augmented[0].note.hash, hits[0].note.hash);
    assert!(augmented[1].associated);
    assert_eq!(augment("unrelated fixture weather").len(), 1);
    let pair = GraphLinkId {
        a: GraphNodeId::Global { memory_id: augmented[0].note.metadata.id },
        b: GraphNodeId::Global { memory_id: augmented[1].note.metadata.id },
    };
    f.memory
        .canvas_visibility(
            GraphVisibilityRequest { workspace_id: None, link: pair, hidden: true },
            &[],
        )
        .expect("hide first neighbor");
    assert!(
        augment(anchor).iter().all(|hit| hit.note.metadata.id != augmented[1].note.metadata.id)
    );
}

#[test]
fn model_forget_preserves_the_content_clock() {
    let f = TestMemory::new();
    let created = f.create("# Juniper gauge\nCheck the pressure.", json!({}));
    assert_eq!(created["entries"][0]["state"], "applied");
    let before = f.read("n1");
    let id =
        serde_json::from_value(before["note"]["metadata"]["id"].clone()).expect("shown memory ID");
    let vault = f.memory.global_vault().expect("fixture Vault");
    let original = vault.read_id(id).expect("created note");
    let forgotten = f.tool("memory.forget", json!({"scope":"global","targets":["n1"]}));
    assert_eq!(forgotten["entries"][0]["state"], "applied");
    let current = vault.read_id(id).expect("file retained");
    assert_eq!(current.note.metadata.status, MemoryStatus::Forgotten);
    assert_eq!(current.note.metadata.updated_at, original.note.metadata.updated_at);
    assert_eq!(current.note.body, original.note.body);
}

#[test]
fn search_by_tag_returns_verified_notes_with_conversation_numbers() {
    let f = TestMemory::new();
    let vault = f.memory.global_vault().expect("fixture");
    let mut metadata = MemoryMetadata::new(MemoryScope::Global, "experience".into());
    metadata.tags = vec!["iris-routed".into()];
    let path = WorkspacePath::parse("manual.md").expect("fixture path");
    vault
        .write(
            &[MemoryWrite {
                path: path.clone(),
                note: MemoryDocument {
                    metadata,
                    body: "# Handoff\nKeep the signed document.".into(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("tagged fixture");
    let hits = f.tool(
        "memory.search",
        json!({"scope":"global","queries":[{"fields":["tag"],"query":"iris-routed"}]}),
    )["results"][0]
        .clone();
    assert_eq!(hits["hits"].as_array().expect("tag matches").len(), 1);
    assert_eq!(hits["hits"][0]["path"], path.as_str());
    assert_eq!(hits["hits"][0]["reference"], "n1");
    assert_eq!(f.read("n1")["path"], path.as_str());
    let other = f.tool(
        "memory.search",
        json!({"scope":"global","queries":[{"fields":["tag"],"query":"unlisted"}]}),
    )["results"][0]
        .clone();
    assert_eq!(other["hits"], json!([]));
}

#[test]
fn updates_preserve_legacy_weights_and_add_only_the_modifying_conversation() {
    let f = TestMemory::new();
    let vault = f.memory.global_vault().expect("global fixture");
    let initial = SessionId::new();
    let path = WorkspacePath::parse("legacy.md").expect("fixture path");
    let mut metadata = MemoryMetadata::new(MemoryScope::Global, "rules".into());
    metadata.importance = 5;
    metadata.recall_weight = 1.5;
    metadata.source_sessions = vec![initial];
    vault
        .write(
            &[MemoryWrite {
                path: path.clone(),
                note: MemoryDocument {
                    metadata,
                    body: "# Legacy note\nStable instructions.".into(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("old format");
    let read =
        f.tool("memory.read", json!({"target":{"kind":"path","scope":"global","path":path}}));
    let changed = f.tool("memory.update", json!({"scope":"global","items":[{"reference":read["reference"],"body":"# Legacy note\nRevised instructions."}]}));
    assert_eq!(changed["entries"][0]["state"], "applied");
    let note = vault.read_path(&path).expect("same file").note;
    assert_eq!(note.metadata.importance, 5);
    assert_eq!(note.metadata.recall_weight, 1.5);
    assert_eq!(note.metadata.category, "rules");
    let mut sessions = vec![initial, f.actor.session_id.expect("model session")];
    sessions.sort();
    let mut actual = note.metadata.source_sessions;
    actual.sort();
    assert_eq!(actual, sessions);
}
