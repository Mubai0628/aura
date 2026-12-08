use aura_domain_common::{MemoryId, WorkspaceId, WorkspacePath};
use aura_memory::*;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

struct Fixture {
    _temp: tempfile::TempDir,
    service: MemoryService,
    workspace: MemoryWorkspace,
    actor: WriteActor,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("isolated Vaults");
        let root = temp.path().join("project");
        fs::create_dir(&root).expect("project");
        let service = MemoryService::new(VaultRoots::new(
            temp.path().join("global"),
            temp.path().join("cache"),
        ));
        Self {
            _temp: temp,
            service,
            workspace: MemoryWorkspace { workspace_id: WorkspaceId::new(), root },
            actor: WriteActor { kind: "model_tool".into(), ..Default::default() },
        }
    }

    fn invoke(&self, action: &str, input: Value) -> Value {
        self.service.invoke(action, &input, &self.workspace, &self.actor).expect("tool")
    }

    fn path(&self) -> PathBuf {
        self.workspace.root.join(".memories/rules/synthetic.md")
    }
}

fn receipt_id(receipt: &Value) -> MemoryId {
    receipt["entries"][0]["id"].as_str().expect("written note ID").parse().expect("typed note ID")
}

fn indexed(vault: &Vault, id: MemoryId) -> IndexedStructuredNote {
    vault.indexed_structure(id).expect("structure index").expect("current note")
}

const BODY: &str = "# 打包记录\n雪鸮负责产物。请检查 crates/fern/src/lib.rs。\n检查；检查。\n";

fn declaration() -> Value {
    json!({
        "subjects": [
            {"local_mention_id":"owl","kind_hint":"person","label":"雪鸮","role":"primary",
             "evidence":[{"field":"body","quote":"雪鸮负责产物"}]},
            {"local_mention_id":"missing","kind_hint":"person","label":"松鸦","role":"mentioned",
             "evidence":[{"field":"body","quote":"松鸦从未出现"}]},
            {"local_mention_id":"broken","role":3,"label":"坏字段"}
        ],
        "engineering_mentions": [
            {"path_or_symbol":"crates/fern/src/lib.rs","evidence":[{"field":"body","quote":"crates/fern/src/lib.rs"}]},
            {"path_or_symbol":"检查","evidence":[{"field":"body","quote":"检查"}]}
        ]
    })
}

#[test]
fn structured_fields_partial_keeps_valid_maintenance_candidate_and_reports_each_drop() {
    let fixture = Fixture::new();
    let output = parse_maintenance_output(
        &json!({"schema_version":2,"candidates":[{"action":"create","scope":"project",
            "path":"rules/synthetic.md","content":{"category":"rules","body":BODY,
            "basis":"Disposable test evidence","structured_evidence":declaration()}}],"events":[]})
        .to_string(),
    )
    .expect("the candidate's independent structured items can be validated after decoding");
    let result = fixture
        .service
        .apply_maintenance(&output, &fixture.workspace, &fixture.actor, "synthetic-run", 30, || {
            true
        })
        .expect("one invalid item must not abort maintenance");
    assert_eq!(result.created, 1);
    let result = serde_json::to_value(result).expect("maintenance result");
    let issues = result["structured_evidence_issues"].as_array().expect("item diagnostics");
    assert_eq!(issues.len(), 2);
    assert!(issues.iter().any(|issue| issue["field"] == "subjects[1]"));
    assert!(issues.iter().any(|issue| issue["field"] == "subjects[2]"));
    let file = fs::read_to_string(fixture.path()).expect("written source note");
    assert!(file.contains("aura_structured_evidence: \""));
    let note = parse(&file).expect("valid v1 source note");
    assert_eq!(note.metadata.schema_version, 1);
    assert_eq!(note.body, BODY);
    let scope = VaultScope::Project { workspace_id: fixture.workspace.workspace_id };
    let view = note.structured_evidence(scope);
    assert_eq!(view.state, StructureState::Bound);
    let valid = view.declaration.expect("verified declarations");
    assert_eq!(valid.producer.maintenance_run_id.as_deref(), Some("synthetic-run"));
    let excerpt = &valid.subjects[0].evidence[0];
    let bytes = excerpt.span.expect("unique UTF-8 excerpt");
    assert_eq!(&BODY[bytes.utf8_start as usize..bytes.utf8_end as usize], "雪鸮负责产物");
    assert_eq!(valid.engineering_mentions[0].workspace_id, Some(fixture.workspace.workspace_id));
    assert_eq!(valid.engineering_mentions[1].evidence[0].span, None, "repeated excerpt is unbound");
}

#[test]
fn memory_tools_report_partial_structure_and_leave_old_annotations_stale_after_plain_edit() {
    let fixture = Fixture::new();
    let receipt = fixture.invoke("memory.create", json!({"scope":"project","items":[{
        "path":"rules/synthetic.md","category":"rules","body":BODY,"structured_evidence":declaration()
    }]}));
    assert_eq!(
        receipt["structured_evidence_issues"].as_array().expect("item diagnostics").len(),
        2
    );
    let id = receipt_id(&receipt);
    let hash = &receipt["entries"][0]["hash"];
    let before = fs::read_to_string(fixture.path()).expect("created note");
    let field = |text: &str| {
        text.lines()
            .find(|line| line.starts_with("aura_structured_evidence: "))
            .expect("structure")
            .to_owned()
    };
    fixture.invoke(
        "memory.update",
        json!({"scope":"project","items":[{
            "target":{"kind":"path","path":"rules/synthetic.md"},"expected_hash":hash,
            "body":format!("{BODY}这次只补了一句。\n")
        }]}),
    );
    let after = fs::read_to_string(fixture.path()).expect("updated note");
    assert_eq!(field(&before), field(&after), "plain edits must not rebind old quotes");

    let vault = fixture.service.vault(MemoryScope::Project, &fixture.workspace).expect("Vault");
    vault.rebuild().expect("derived rebuild");
    assert_eq!(fs::read_to_string(fixture.path()).expect("source after rebuild"), after);
    let relative = WorkspacePath::parse("rules/synthetic.md").expect("path");
    assert!(
        vault.read_path(&relative).expect("old memory still readable").note.body.contains("雪鸮")
    );
    let cached = vault.indexed_structure(id).expect("index").expect("current row");
    assert_eq!(cached.evidence.state, StructureState::Stale);
    assert!(cached.evidence.declaration.is_none(), "stale quotes cannot supply matches");

    let updated = fixture.invoke(
        "memory.update",
        json!({"scope":"project","items":[{
            "target":{"kind":"id","id":id},"expected_hash":cached.source_revision,
            "structured_evidence":declaration()
        }]}),
    );
    assert_eq!(
        updated["structured_evidence_issues"].as_array().expect("structure issues").len(),
        2
    );
    assert_eq!(indexed(&vault, id).evidence.state, StructureState::Bound);

    let source = fs::read_to_string(fixture.path()).expect("fixture Markdown");
    let old_property = field(&source);
    let json: String =
        serde_json::from_str(old_property.split_once(": ").expect("attribute value").1)
            .expect("quoted JSON attribute");
    let mut declaration: Value = serde_json::from_str(&json).expect("source structure JSON");
    declaration["subjects"][0]["new_nested_field"] = json!({"nested":["opaque", 3]});
    let updated_property = format!(
        "aura_structured_evidence: {}",
        serde_json::to_string(&declaration.to_string()).expect("quote structure JSON")
    );
    fs::write(fixture.path(), source.replace(&old_property, &updated_property))
        .expect("external metadata edit");
    let read = vault.read_path(&relative).expect("source note");
    assert_eq!(read.structured_evidence.expect("source structure").state, StructureState::Bound);
    fixture.invoke(
        "memory.update",
        json!({"scope":"project","items":[{
            "target":{"kind":"path","path":"rules/synthetic.md"},"expected_hash":read.hash,
            "tags":["changed-metadata"]
        }]}),
    );
    assert_eq!(
        field(&fs::read_to_string(fixture.path()).expect("fixture Markdown")),
        updated_property
    );
}

#[test]
fn cache_loss_changes_generation_but_keeps_source_evidence_and_delete_cannot_revive_it() {
    let fixture = Fixture::new();
    let receipt = fixture.invoke("memory.create", json!({"scope":"project","items":[{
        "path":"rules/synthetic.md","category":"rules","body":BODY,"structured_evidence":declaration()
    }]}));
    let id = receipt_id(&receipt);
    let before_bytes = fs::read(fixture.path()).expect("fixture bytes");
    fixture
        .service
        .desktop_snapshot(Some(&fixture.workspace))
        .expect("read-only settings projection");
    assert_eq!(fs::read(fixture.path()).expect("fixture bytes"), before_bytes);
    let vault =
        fixture.service.vault(MemoryScope::Project, &fixture.workspace).expect("project Vault");
    let before = indexed(&vault, id);
    let roots = fixture.service.roots().clone();
    let cache = roots.cache.join(format!("{}.db", vault.identity()));
    let path = fixture.path();
    let Fixture { _temp, service, workspace, actor } = fixture;
    drop(vault);
    drop(service);
    fs::remove_file(cache).expect("remove only derived SQLite");
    let service = MemoryService::new(roots);
    let vault = service.vault(MemoryScope::Project, &workspace).expect("reopened project Vault");
    let after = indexed(&vault, id);
    assert_eq!(after.source_revision, before.source_revision);
    assert_eq!(after.evidence, before.evidence);
    assert_ne!(after.source_generation, before.source_generation);
    assert_eq!(fs::read(path).expect("unchanged source bytes"), before_bytes);
    vault.delete(&[(id, after.source_revision)], &actor).expect("authorized delete");
    vault.rebuild().expect("rebuild with deleted note");
    assert!(vault.indexed_structure(id).expect("index").is_none());
}

#[test]
fn event_fields_resolve_locally_and_bad_intervals_do_not_discard_valid_events() {
    let fixture = Fixture::new();
    let receipt = fixture.invoke("memory.create", json!({"scope":"global","items":[{
        "path":"rules/synthetic.md","category":"rules","body":"# Demo\r\nFern runs src/fern.rs after review.\r\n",
        "structured_evidence":{
            "subjects":[{"local_mention_id":"fern","kind_hint":"person","label":"Fern",
              "role":"participant","evidence":[{"field":"body","quote":"Fern runs"}]}],
            "events":[
                {"local_event_id":"run","event_kind_hint":"demo","granularity_hint":"parent_process",
                 "occurrence_interval":{"start":"2026-01-01T02:00:00+02:00","end":"2026-01-01T03:00:00+02:00"},
                 "evidence":[{"field":"body","quote":"Fern runs src/fern.rs"}]},
                {"local_event_id":"phase","parent_event_local_ref":"run","participant_mentions":["fern","external"],
                 "event_kind_hint":"execution","granularity_hint":"phase",
                 "phase_time":{"start":"2026-01-01 00:00:00","end":"2026-01-01T01:00:00Z"},
                 "conditions":[{"label":"review","evidence":[{"field":"body","quote":"after review"}]}],
                 "evidence":[{"field":"body","quote":"# Demo\r\nFern runs"}]}
            ],
            "engineering_mentions":[{"path_or_symbol":"src/fern.rs","repository_hint":"unverified repo",
              "evidence":[{"field":"body","quote":"src/fern.rs"}]}]
        }
    }]}));
    let issues = receipt["structured_evidence_issues"].as_array().expect("structure issues");
    assert_eq!(issues.len(), 2);
    assert!(issues.iter().any(|issue| issue["reason"] == "invalid_interval"));
    assert!(issues.iter().any(|issue| issue["reason"] == "unknown_reference"));
    let id = receipt_id(&receipt);
    let read = indexed(&fixture.service.global_vault().expect("global Vault"), id);
    let source = read.evidence.declaration.expect("verified source structure");
    assert_eq!(
        source.events[0].occurrence_interval.as_ref().expect("known interval").start.to_string(),
        "2026-01-01T00:00:00Z"
    );
    assert_eq!(source.events[1].participant_mentions, ["fern"]);
    assert_eq!(source.events[1].parent_event_local_ref.as_deref(), Some("run"));
    assert_eq!(source.events[1].conditions[0].label, "review");
    assert!(source.events[1].phase_time.is_none());
    assert!(source.engineering_mentions[0].workspace_id.is_none());
    assert_eq!(source.events[1].evidence[0].quote, "# Demo\nFern runs");
}

#[test]
fn structure_attribute_size_is_bounded_without_discarding_the_note() {
    let fixture = Fixture::new();
    let quotes = (0..4)
        .map(|n| format!("Synthetic excerpt {n}: {}", "green fern ".repeat(43)))
        .collect::<Vec<_>>();
    let body = quotes.join("\n\n");
    let evidence =
        quotes.iter().map(|quote| json!({"field":"body","quote":quote})).collect::<Vec<_>>();
    let subjects = (0..16)
        .map(|n| {
            json!({"local_mention_id":format!("subject{n}"),
        "kind_hint":"person","label":format!("Substitute subject {n}"),"role":"mentioned",
        "evidence":evidence})
        })
        .collect::<Vec<_>>();
    let receipt = fixture.invoke(
        "memory.create",
        json!({"scope":"project","items":[{
            "path":"rules/synthetic.md","category":"rules","body":body,
            "structured_evidence":{"subjects":subjects}
        }]}),
    );
    assert!(
        receipt["structured_evidence_issues"]
            .as_array()
            .expect("structure issues")
            .iter()
            .any(|issue| issue["reason"] == "limit")
    );
    let file = fs::read_to_string(fixture.path()).expect("fixture Markdown");
    let property = file
        .lines()
        .find(|line| line.starts_with("aura_structured_evidence: "))
        .expect("bounded attribute");
    assert!(property.len() <= MAX_STRUCTURED_EVIDENCE_BYTES);
    assert_eq!(parse(&file).expect("valid Markdown").body, body);
}

#[test]
fn legacy_aliases_times_unknown_fields_and_cross_vault_ids_remain_source_scoped() {
    let fixture = Fixture::new();
    let project =
        fixture.service.vault(MemoryScope::Project, &fixture.workspace).expect("project Vault");
    let global = fixture.service.global_vault().expect("global Vault");
    let relative = WorkspacePath::parse("rules/synthetic.md").expect("fixture note path");
    let (mut legacy, _) = repair_missing_fields(BODY, MemoryScope::Project, "rules")
        .expect("repair plan")
        .expect("missing metadata");
    let id = legacy.metadata.id;
    let raw = r#"{"schema_version":9,"future":{"deep":[1,{"kind":"synthetic"}]}}"#;
    let property = format!(
        "aura_structured_evidence: {} # preserve",
        serde_json::to_string(raw).expect("quote future attribute")
    );
    legacy
        .metadata
        .user_properties
        .extend([property.clone(), r#"aliases: ["Sable", "sable", "Pine"]"#.into()]);
    let note_bytes = render(&legacy).expect("render legacy note");
    let parsed = parse(&note_bytes).expect("parse legacy note");
    assert_eq!(
        render(&parsed).expect("render reparsed note"),
        note_bytes,
        "old flat properties round-trip verbatim"
    );
    assert!(note_bytes.contains(&property));

    // Repair placeholders are already present, but still unknown to association.
    project
        .write(
            &[MemoryWrite { path: relative.clone(), note: legacy.clone(), expected_hash: None }],
            &fixture.actor,
        )
        .expect("write the project note");
    legacy.metadata.scope = MemoryScope::Global;
    global
        .write(
            &[MemoryWrite { path: relative.clone(), note: legacy, expected_hash: None }],
            &fixture.actor,
        )
        .expect("write the global note");
    let p = indexed(&project, id);
    let g = indexed(&global, id);
    assert_ne!(p.vault_id, g.vault_id);
    assert_eq!(p.memory_id, g.memory_id);
    assert_eq!(p.evidence.state, StructureState::UnsupportedVersion);
    assert_eq!(p.legacy_aliases, ["Sable", "Pine"]);
    assert_eq!(p.times.created_at, None);
    assert_eq!(p.times.last_confirmed_at, None);
    assert!(
        fixture.service.selector_scope(&MemorySelector::Id { id }, &fixture.workspace).is_err()
    );

    let invalid = project.root().join(relative.as_str());
    let unknown_scope = fs::read_to_string(&invalid)
        .expect("metadata before unknown scope")
        .replace("scope: \"project\"", "scope: \"external\"");
    fs::write(&invalid, &unknown_scope).expect("unknown-scope fixture");
    assert!(project.indexed_structure(id).expect("structure index").is_none());
    project.rebuild().expect("rebuild around invalid note");
    assert_eq!(project.status().expect("Vault status").invalid, 1);
    assert!(project.indexed_structure(id).expect("structure index").is_none());
    assert_eq!(fs::read_to_string(invalid).expect("unchanged invalid note"), unknown_scope);
}
