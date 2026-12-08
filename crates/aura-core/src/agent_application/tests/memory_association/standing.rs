use super::*;

#[tokio::test]
async fn standing_credentials_are_withheld_with_a_count_and_no_note_details() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture =
        MemoryFixture::new(&provider.url, "cerulean-current", PermissionMode::ReadOnly).await;
    let safe = seed_standing_greeting(&fixture);
    let path = safe.parent().expect("global note category").join("cerulean-sidecar.md");
    let mut note = aura_memory::parse(&std::fs::read_to_string(safe).expect("marked note"))
        .expect("valid note");
    note.metadata.id = aura_domain_common::MemoryId::new();
    let synthetic = format!("{}{}", "ghp_", "f0XQ91vZ".repeat(4));
    note.body = format!("# Cerulean Sidecar\nWithheld body marker.\n{synthetic}\n");
    std::fs::write(path, aura_memory::render(&note).expect("fixture Markdown"))
        .expect("externally edited marked note");

    let run = fixture.start("Explain a checksum failure.").await;
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("loopback requests");
    let request = requests.first().expect("first request");
    let wire = request.to_string();
    for withheld in ["Cerulean Sidecar", "cerulean-sidecar.md", "Withheld body marker.", &synthetic]
    {
        assert!(!wire.contains(withheld), "a withheld note detail reached the provider");
    }
    let prefix = stable_instructions(request);
    assert!(prefix.contains(GREETING_NAME), "a safe standing note remains in scope");
    assert!(prefix.contains(
        "1 standing note was not sent because it may contain credentials. Ask the user to check Memory settings."
    ), "missing the credential-withholding notice");
}

#[tokio::test]
async fn a_project_recovery_notice_does_not_remove_global_standing_notes() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture = MemoryFixture::new(&provider.url, "merlin-brook", PermissionMode::ReadOnly).await;
    fixture.seed_project_a();
    seed_standing_greeting(&fixture);
    let roots = fixture.app.execution.journal.memory().roots().clone();
    {
        let setup = aura_memory::MemoryService::new(roots);
        let project = setup
            .vault(aura_memory::MemoryScope::Project, &fixture.workspace)
            .expect("isolated project Vault");
        let pending = fixture.cache_path(&project).with_extension("records").join("pending");
        std::fs::create_dir_all(&pending).expect("journal directory");
        std::fs::write(pending.join("unfinished.json"), "{").expect("damaged journal");
    }
    let project = fixture.project_vault();
    let status = project.status().expect("project recovery state");
    assert!(
        status
            .watcher_error
            .as_deref()
            .is_some_and(|reason| reason.starts_with("上次中断的记忆写入")),
        "project should need recovery"
    );

    let run = fixture.start("Explain a checksum failure.").await;
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("loopback requests");
    let prefix = stable_instructions(requests.first().expect("first request"));
    assert!(prefix.contains(GREETING_NAME), "the ready global Vault lost its standing note");
    assert!(prefix.contains(
        "Standing notes from the project Vault could not be checked in this step. Ask the user to check its status in Memory settings."
    ), "missing the scoped failure notice");
}

#[tokio::test]
async fn an_unrelated_error_still_carries_the_marked_greeting_instructions() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture =
        MemoryFixture::new(&provider.url, "standing-note", PermissionMode::ReadOnly).await;
    fixture.include_fixed_tool("memory.read").await;
    seed_standing_greeting(&fixture);

    let run = fixture.start("Why did checksum verification return E734?").await;
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("loopback requests");
    let prefix = stable_instructions(requests.first().expect("first request"));
    assert!(
        prefix.contains(GREETING_NAME),
        "the marked greeting note was absent from the stable prefix"
    );
}

#[tokio::test]
async fn standing_note_markup_stays_literal_in_the_assembled_request() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture = MemoryFixture::new(&provider.url, "vellum", PermissionMode::ReadOnly).await;
    let path = seed_standing_greeting(&fixture);
    let mut note = std::fs::read_to_string(&path).expect("fixture note");
    note.push_str("\nFor typesetting, use A < B & C > D and <folio> as printed.\n");
    std::fs::write(path, note).expect("edit the isolated note");

    let run = fixture.start("How should I format a chart?").await;
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("loopback requests");
    let prefix = stable_instructions(requests.first().expect("first request"));
    let (_, rest) = prefix.split_once("<Standing-Memory>").expect("standing layer");
    let (standing, _) = rest.split_once("</Standing-Memory>").expect("standing layer end");
    assert!(standing.contains("A &lt; B &amp; C &gt; D and &lt;folio&gt;"));
    assert!(!prefix.contains("<folio>"));
}
