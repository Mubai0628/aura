use super::*;
use aura_tool_contract::CompiledToolSchemaV1;
use serde_json::json;

#[test]
fn search_publishes_field_evidence_numbers_optional_history_and_associations() {
    let entries = definitions::entries("2026-09-09T00:00:00Z".parse().expect("release time"))
        .expect("memory tool definitions");
    let entry =
        entries.iter().find(|entry| entry.handler.name() == "memory.search").expect("search");
    let definition = &entry.definition;
    let original = revisions::all()
        .find(|row| row.name == "memory.search" && row.revision == 1)
        .expect("release identity");
    assert_eq!(definition.tool_id.to_string(), original.tool);
    assert_ne!(entry.instance.tool_instance_id.to_string(), original.instance);
    assert_eq!(definition.tool_version.definition_revision.value(), 6);
    assert_eq!(
        definition.definition_fingerprint.hex(),
        revisions::current("memory.search").expect("released").fingerprint
    );

    let result = serde_json::to_value(&definition.result_contract).expect("search result contract");
    let defs = &result["result_schema"]["document"]["$defs"];
    let hit = &defs["MemorySearchToolHit"];
    let required = hit["required"].as_array().expect("required hit fields");
    assert!(required.contains(&json!("reference")));
    assert!(required.contains(&json!("matches")));
    assert!(defs["MemoryQueryResult"]["properties"].get("more").is_some());
    for optional in ["superseded_by", "related", "subject_matches"] {
        assert!(
            !required.contains(&json!(optional)) && hit["properties"].get(optional).is_some(),
            "{optional}"
        );
    }
    let replacement = &defs["MemoryReplacementReference"]["properties"];
    assert_eq!(
        replacement.as_object().expect("replacement properties").keys().collect::<Vec<_>>(),
        ["id", "path", "status", "title", "version"]
    );
    let related = &defs["MemoryAssociationReference"]["properties"];
    assert_eq!(
        related.as_object().expect("related properties").keys().collect::<Vec<_>>(),
        ["reference", "score", "shared_terms"]
    );
}

#[test]
fn native_memory_writes_publish_only_content_and_conversation_numbers() {
    let at = "2026-09-09T00:00:00Z".parse().expect("release timestamp");
    let entries = definitions::entries(at).expect("memory tool definitions");
    assert!(!entries.iter().any(|entry| entry.handler.name() == "memory.link"));
    let schema = |name| {
        let entry = entries
            .iter()
            .find(|entry| entry.handler.name() == name)
            .expect("registered write tool");
        CompiledToolSchemaV1::for_tool_input(
            &entry.definition.input_schema,
            entry.definition.source_kind,
        )
        .expect("tool input schema")
    };
    let create = schema("memory.create");
    let update = schema("memory.update");
    for field in [
        "structured_evidence",
        "related_ids",
        "supersedes_ids",
        "conflicts_with_ids",
        "tags",
        "path",
        "category",
        "importance",
        "recall_weight",
        "expected_hash",
    ] {
        for (schema, mut item) in [
            (&create, json!({"body":"A durable instruction"})),
            (&update, json!({"reference":"n2"})),
        ] {
            item[field] = json!(true);
            assert!(!schema.validate(&json!({"items":[item]})).valid, "{field}");
        }
    }
    assert!(
        create
            .validate(&json!({"items":[{"body":"A durable instruction","scope":null}]}))
            .errors
            .iter()
            .any(|e| e.issue_kind.contains("scope"))
    );
    assert!(create.validate(&json!({"scope":"unknown","items":[{"body":"An instruction","confidence":"bad","changes":"n1"}]})).valid);
    assert!(
        create
            .validate(&json!({"items":[{"body":"Another instruction","confirm_new":true}]}))
            .valid
    );
    for status in ["superseded", "conflicted"] {
        assert!(!update.validate(&json!({"items":[{"reference":"n2","status":status}]})).valid);
    }
    assert!(
        update
            .validate(
                &json!({"items":[{"reference":"n2","body":"Updated instruction","confidence":1.0}]})
            )
            .valid
    );
    for action in ["memory.forget", "memory.archive", "memory.delete"] {
        let targets = schema(action);
        assert!(
            targets.validate(&json!({"scope":"global","targets":["n2","n4"]})).valid,
            "{action}"
        );
        assert!(
            !targets.validate(&json!({"targets":[{"kind":"id","id":"old"}]})).valid,
            "{action}"
        );
    }
}

#[test]
fn the_model_that_writes_a_note_is_asked_to_title_it() {
    let entries = definitions::entries("2026-09-09T00:00:00Z".parse().expect("release time"))
        .expect("memory tool definitions");
    for (name, revision, guidance) in [
        ("memory.create", 7, "Start the body with a short `# ` title that sums up the whole note."),
        ("memory.update", 6, "Start new body text with a short `# ` title that sums up the whole"),
    ] {
        let definition = &entries
            .iter()
            .find(|entry| entry.handler.name() == name)
            .expect("registered write tool")
            .definition;
        assert_eq!(definition.tool_version.definition_revision.value(), revision, "{name}");
        assert!(definition.model_description.contains(guidance), "{name}");
    }
}

#[test]
fn memory_queries_must_choose_one_or_more_fields_per_item() {
    let entries = definitions::entries("2026-09-09T00:00:00Z".parse().expect("release time"))
        .expect("memory tool definitions");
    let def = &entries
        .iter()
        .find(|e| e.handler.name() == "memory.search")
        .expect("memory.search definition")
        .definition;
    let schema = CompiledToolSchemaV1::compile(def.input_schema.canonical_document())
        .expect("compile memory search input schema");
    let valid = |q| schema.validate(&q).valid;
    assert!(!valid(json!({"scope":"project","query":"2026"})));
    assert!(!valid(json!({"scope":"project","queries":[{"fields":[],"query":"2026"}]})));
    assert!(!valid(
        json!({"scope":"project","queries":[{"fields":["body"],"query":"页眉","subject":{"query":"文档"}}]})
    ));
    assert!(valid(
        json!({"scope":"project","queries":[{"fields":["body"],"query":"页眉","subject":{"fields":["title","tag"],"query":"文档"}}]})
    ));
    assert!(!valid(
        json!({"scope":"project","queries":[{"fields":["body"],"query":"月报"},{"query":"green"}]})
    ));
    assert!(!valid(json!({"scope":"project","queries":[{"fields":["all"],"query":"green"}]})));
    assert!(valid(
        json!({"scope":"project","queries":[{"fields":["body","filename"],"query":"月报"},{"fields":["created_at"],"query":"2026-09"}]})
    ));
}
