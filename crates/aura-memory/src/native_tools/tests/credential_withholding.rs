use super::*;

#[test]
fn model_search_and_recent_withhold_sensitive_notes_before_numbering_them() {
    let fixture = TestMemory::new();
    fixture.setting(|settings| settings.search_related = false);
    // The first open indexes these files synchronously before it starts the watcher.
    let root = &fixture.memory.roots().global;
    fs::create_dir_all(root).expect("fixture root");
    let suspect = format!("{}{}", "ghp_", "f0XQ91vZ".repeat(5));
    for (filename, body) in [
        ("ordinary.md", "# Amber ordinary\nAn amber log.".to_owned()),
        ("private-marker.md", format!("# Amber sidecar\n{}\n{suspect}", "amber folio ".repeat(90))),
    ] {
        let note = MemoryDocument {
            metadata: MemoryMetadata::new(MemoryScope::Global, "fact".into()),
            body,
        };
        fs::write(root.join(filename), crate::render(&note).expect("fixture note"))
            .expect("external note");
    }
    fixture.memory.global_vault().expect("index both fixture notes");
    for (action, input) in [
        (
            "memory.search",
            json!({"scope":"global","queries":[{"fields":["body"],"query":"amber"}]}),
        ),
        ("memory.list_recent", json!({"scope":"global"})),
    ] {
        let result = fixture.tool(action, input);
        let value = if action == "memory.search" { &result["results"][0] } else { &result };
        let hits =
            value["hits"].as_array().unwrap_or_else(|| panic!("{action} returned {value:#}"));
        assert_eq!(hits.len(), 1, "expected one safe hit, {action} returned {value:#}");
        assert_eq!(value["incomplete"], false, "{action} returned {value:#}");
        assert_eq!(hits[0]["path"], "ordinary.md", "{action} returned {value:#}");
        assert_eq!(hits[0]["reference"], "n1", "{action} returned {value:#}");
        assert_eq!(value["withheld_for_credentials"], 1, "{action} returned {value:#}");
        assert!(
            value["notice"].as_str().is_some_and(|notice| notice.contains("Memory settings")),
            "{action} returned {value:#}"
        );
        let wire = value.to_string();
        assert!(
            !wire.contains(&suspect)
                && !wire.contains("private-marker")
                && !wire.contains("sidecar"),
            "{action} returned {value:#}"
        );
    }
}
