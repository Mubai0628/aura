use super::*;
use std::fs;

#[tokio::test]
async fn instruction_order_and_stable_prefix_follow_each_revision() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture = MemoryFixture::new(&provider.url, "thimblefern", PermissionMode::ReadOnly).await;
    let path = fixture.app.settings.paths().locations.data_root.join("AGENTS.md");
    fs::write(&path, "Personal rule fern-amber").expect("personal rule");
    let root = fixture.workspace.root.join("AGENTS.md");
    fs::write(root, "Workspace rule fern-indigo").expect("workspace rule");
    let global = seed_standing_greeting(&fixture);
    let first = request_prefix(&fixture, &provider).await;
    let personal = first.find("<Personal-AGENTS-Instructions>").expect("personal section");
    let workspace = first.find("<Workspace-AGENTS-Instructions>").expect("workspace section");
    let standing = first.find("<Standing-Memory>").expect("standing section");
    assert!(personal < workspace && workspace < standing);
    assert_eq!(
        &first[standing - "</Workspace-AGENTS-Instructions>\n".len()..standing],
        "</Workspace-AGENTS-Instructions>\n"
    );
    assert!(first.contains(
        "the user's current request, personal instructions, workspace AGENTS.md (root and applicable subdirectories), then standing and recalled memory"
    ));
    assert!(first.contains("fern-amber"));
    assert!(first.contains(GREETING_NAME));
    assert_inspector_token_counts(&fixture).await;
    assert_eq!(request_prefix(&fixture, &provider).await, first);

    fs::write(&path, "Personal rule fern-ochre").expect("edit personal rule");
    let after_personal = request_prefix(&fixture, &provider).await;
    assert!(after_personal.contains("fern-ochre") && !after_personal.contains("fern-amber"));
    assert_ne!(after_personal, first);
    assert_eq!(request_prefix(&fixture, &provider).await, after_personal);

    let updated =
        fs::read_to_string(&global).expect("marked note").replace(GREETING_NAME, "雾簇雀");
    fs::write(global, updated).expect("edit marked note");
    let after_standing = request_prefix(&fixture, &provider).await;
    assert!(after_standing.contains("雾簇雀") && !after_standing.contains(GREETING_NAME));
    assert_ne!(after_standing, after_personal);
    assert_eq!(request_prefix(&fixture, &provider).await, after_standing);
}

#[tokio::test]
async fn user_agents_assembly_omits_absence_and_explains_unusable_content() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture = MemoryFixture::new(&provider.url, "wrenwake", PermissionMode::ReadOnly).await;
    let settings = fixture.app.settings.paths();
    assert!(settings.locations.data_root.starts_with(fixture.host.root.path()));
    let file = settings.locations.data_root.join("AGENTS.md");
    fs::write(settings.config_root.join("AGENTS.md"), "Wrong root briarpool").expect("decoy");
    let missing = request_prefix(&fixture, &provider).await;
    assert!(!missing.contains("<Personal-AGENTS-Instructions>") && !missing.contains("briarpool"));

    fs::write(&file, "  \n").expect("empty personal instructions");
    let empty = request_prefix(&fixture, &provider).await;
    assert!(!empty.contains("<Personal-AGENTS-Instructions>"));
    fs::write(&file, format!("oversize-wrenwake\n{}", "x".repeat(128 * 1024))).expect("large file");
    let large = request_prefix(&fixture, &provider).await;
    assert!(large.contains("larger than 131072 bytes and was not loaded"));
    assert!(!large.contains("oversize-wrenwake"));

    let synthetic = format!("{}{}", "ghp_", &"aB1cD2eF3g".repeat(4)[..36]);
    fs::write(&file, format!("scrub-wrenwake {synthetic}")).expect("scanner fixture");
    let secret = request_prefix(&fixture, &provider).await;
    assert!(secret.contains("looks like it contains") && secret.contains("remove the credential"));
    assert!(!secret.contains(&synthetic) && !secret.contains("scrub-wrenwake"));

    fs::remove_file(&file).expect("replace the fixture file with a directory");
    fs::create_dir(&file).expect("wrong file kind");
    let unreadable = request_prefix(&fixture, &provider).await;
    assert!(unreadable.contains("was not loaded because it could not be read"));
    assert!(unreadable.contains("unsafe Vault path or file identity"));
}

async fn assert_inspector_token_counts(fixture: &MemoryFixture) {
    let history: aura_projection_contract::AgentSessionProjection = serde_json::from_value(
        crate::r03_tests::success(
            &fixture.runtime,
            "agent.history",
            serde_json::json!({
                "session_id": fixture.session, "limit": 1
            }),
        )
        .await,
    )
    .expect("session history");
    let step = history.turns[0].assistant_messages.last().expect("model step").model_step_id;
    let inspection: aura_context_domain::AgentPromptInspection = serde_json::from_value(
        crate::r03_tests::success(
            &fixture.runtime,
            "agent.inspector",
            serde_json::json!({
                "session_id": fixture.session, "model_step_id": step
            }),
        )
        .await,
    )
    .expect("prompt inspector");
    let section = inspection
        .projection
        .sections
        .iter()
        .find(|section| {
            section.kind == aura_context_domain::ContextSectionKind::WorkspaceAgentsInstructions
        })
        .expect("stable instruction partition");
    let personal = section.personal_instructions_tokens.expect("personal tokens");
    let standing = section.standing_memory_tokens.expect("standing tokens");
    assert!(personal > 0 && standing > 0);
    assert!(
        section.estimated_tokens > personal + standing,
        "the workspace instructions have their own tokens"
    );
}

async fn request_prefix(fixture: &MemoryFixture, provider: &Provider) -> String {
    let turn = fixture.start("Check the colour of a synthetic swatch.").await;
    fixture.completed(turn).await;
    let requests = provider.requests.lock().expect("loopback request");
    stable_instructions(requests.last().expect("request reached loopback")).to_owned()
}
