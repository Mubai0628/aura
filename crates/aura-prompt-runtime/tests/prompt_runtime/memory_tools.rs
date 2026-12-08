use aura_prompt_runtime::ValidatedPromptBundle;

#[test]
fn published_memory_guidance_uses_conversation_numbers_and_per_item_results() {
    let bundle = ValidatedPromptBundle::embedded().expect("release bundle");
    let guidance = &bundle
        .modules
        .iter()
        .find(|m| m.module_id == "capabilities.memory")
        .expect("memory guidance")
        .normalized_content;
    for current in [
        "conversation number",
        "n1",
        "confirm_new",
        "changes",
        "each item",
        "ReadOnly",
        "WorkspaceReadWrite",
        "FullAccess",
        "fresh confirmation",
        "Always include",
        "Personal Instructions",
        "short `# ` title that sums up the whole note",
    ] {
        assert!(guidance.contains(current), "missing {current}");
    }
    for obsolete in ["expected_hash", "supersedes_ids", "atomic batches"] {
        assert!(!guidance.contains(obsolete), "obsolete tool instruction {obsolete}");
    }
}
