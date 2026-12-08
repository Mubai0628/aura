use super::*;

#[test]
fn bad_optional_values_affect_only_their_own_field_in_a_memory_batch() {
    let fixture = TestMemory::new();
    let result = fixture.tool(
        "memory.create",
        json!({
            "scope": "unspecified",
            "items": [
                {"body": "# Amber register\nOne.", "confidence": -0.3},
                {"body": "# Indigo log\nTwo.", "confidence": 1.8},
                {"body": "# Silver index\nThree.", "confidence": "unrated"},
                {"body": "# Green atlas\nFour.", "confidence": 0.44}
            ]
        }),
    );
    assert_eq!(result["scope"], "project");
    let notices = result["notices"].as_array().expect("field notices");
    assert_eq!(notices.len(), 4, "one scope and three confidence notices");
    let project = fixture.memory.vault(MemoryScope::Project, &fixture.workspace).expect("project");
    let entries = result["entries"].as_array().expect("per-item outcome");
    assert_eq!(entries.len(), 4);
    for ((entry, path), expected) in entries
        .iter()
        .zip(["Amber register", "Indigo log", "Silver index", "Green atlas"])
        .zip([0.0, 1.0, 1.0, 0.44])
    {
        assert_eq!(entry["state"], "applied");
        let path = WorkspacePath::parse(format!("experience/{path}.md")).expect("generated path");
        let saved = project.read_path(&path).expect("stored note");
        assert_eq!(saved.note.metadata.confidence, expected);
    }
}
