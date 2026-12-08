use super::*;
use std::fs;

#[tokio::test]
async fn personal_agents_precedes_workspace_agents_in_the_stable_prefix() {
    const PERSONAL_RULE: &str = "Use the greeting Flintmere in the reply.";
    const WORKSPACE_RULE: &str = "Use the greeting Brackenlume in the reply.";
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture = MemoryFixture::new(&provider.url, "brackenlume", PermissionMode::ReadOnly).await;
    let data_root = &fixture.app.settings.paths().locations.data_root;
    assert!(data_root.starts_with(fixture.host.root.path()), "isolated data folder");
    // Write at the resolved data root to exercise the assembly boundary directly.
    fs::write(data_root.join("AGENTS.md"), PERSONAL_RULE).expect("personal AGENTS.md");
    fs::write(fixture.workspace.root.join("AGENTS.md"), WORKSPACE_RULE)
        .expect("workspace AGENTS.md");

    let run = fixture.start("检查这段校验逻辑。").await;
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("loopback requests");
    let prefix = stable_instructions(requests.first().expect("first request"));
    let workspace = prefix.find(WORKSPACE_RULE).expect("workspace AGENTS.md is in the prefix");
    let personal =
        prefix.find(PERSONAL_RULE).expect("data-root AGENTS.md is missing from the stable prefix");
    assert!(personal < workspace, "personal AGENTS.md must appear before workspace AGENTS.md");
}
