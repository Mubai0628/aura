//! `fs.delete` recycles without a second question where the mode allows
//! the deletion, leaves what the bin cannot take, and deleting for good — or from a Shell — asks.
//! The tests' Recycle Bin is a folder beside the file (see `agent_execution::deletion`).
#![allow(clippy::unwrap_used)]
use super::*;
use aura_agent_domain::AgentTaskMode;

async fn run(mode: PermissionMode, calls: &'static [(&'static str, &'static str)]) -> Run {
    run_in_tree(mode, calls, false).await
}

async fn run_in_tree(
    mode: PermissionMode,
    calls: &'static [(&'static str, &'static str)],
    git: bool,
) -> Run {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::Sequence { calls }).await;
    let (runtime, session, model) = waiting::prepare_in_mode(&host, &provider, mode).await;
    let root = host.root.path().join("waiting-workspace");
    for name in ["old.txt", "not-recyclable.txt", "keep.txt"] {
        std::fs::write(root.join(name), name).unwrap();
    }
    if git {
        let program = std::env::var_os("AURA_GIT_TEST_BINARY")
            .unwrap_or_else(|| "C:/Program Files/Git/cmd/git.exe".into());
        let init = std::process::Command::new(program)
            .current_dir(&root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .args(["init", "--initial-branch=main"])
            .output()
            .unwrap();
        assert!(init.status.success());
    }
    let started = waiting::start(&runtime, session, model, AgentTaskMode::Normal).await;
    let request = AgentRunRequest { session_id: session, agent_run_id: started.run.agent_run_id };
    Run { _host: host, root, runtime, provider, request }
}

struct Run {
    _host: crate::r03_tests::Fixture,
    root: std::path::PathBuf,
    runtime: crate::RuntimeState,
    provider: Provider,
    request: AgentRunRequest,
}

fn finished(view: &AgentRunProjection) -> bool {
    view.turn.state.terminal()
}

fn asking(view: &AgentRunProjection) -> bool {
    matches!(view.run.state, AgentRunState::AwaitingApproval { .. })
}

/// What the model was told about its first call.
fn told(provider: &Provider) -> String {
    let requests = provider.requests.lock().unwrap().clone();
    requests
        .iter()
        .flat_map(|request| request["messages"].as_array().cloned().unwrap_or_default())
        .find(|message| message["role"] == "tool")
        .and_then(|message| message["content"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[tokio::test]
async fn a_deletion_goes_to_the_recycle_bin_without_a_second_question() {
    let run =
        run(PermissionMode::WorkspaceReadWrite, &[("fs.delete", r#"{"path":"old.txt"}"#)]).await;
    waiting::wait(&run.runtime, &run.request, finished).await;
    assert!(!run.root.join("old.txt").exists());
    assert!(run.root.join(".test-recycle-bin").join("old.txt").exists());
    assert!(run.root.join("keep.txt").exists());
    let text = told(&run.provider);
    assert!(text.contains("recycled"), "{text}");
}

#[tokio::test]
async fn a_recycled_workspace_file_can_be_reviewed_and_restored_after_cancellation() {
    let run = run_in_tree(
        PermissionMode::WorkspaceReadWrite,
        &[
            ("fs.delete", r#"{"path":"old.txt"}"#),
            ("fs.delete", r#"{"path":"keep.txt","permanent":true}"#),
        ],
        true,
    )
    .await;
    let approval = waiting::wait(&run.runtime, &run.request, asking).await;
    assert!(!run.root.join("old.txt").exists());
    assert!(run.root.join(".test-recycle-bin/old.txt").is_file());
    assert!(run.root.join("keep.txt").is_file());
    crate::r03_tests::success(&run.runtime, "agent.cancel", json!(run.request)).await;
    let mut request = json!({
        "session_id":run.request.session_id, "turn_task_id":approval.turn.turn_task_id,
    });
    let preview =
        crate::r03_tests::success(&run.runtime, "agent.changes.preview", request.clone()).await;
    let entries = preview["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "expected the actual recycle path only: {preview}");
    assert_eq!(entries[0]["path"], "old.txt");
    assert_eq!(entries[0]["kind"], "deleted");
    assert_eq!(entries[0]["can_restore"], true);
    request["paths"] = json!(["old.txt"]);
    request["revision"] = preview["revision"].clone();
    let restored = crate::r03_tests::success(&run.runtime, "agent.changes.restore", request).await;
    assert_eq!(restored["entries"][0]["kind"], "restored", "{restored}");
    assert_eq!(std::fs::read(run.root.join("old.txt")).unwrap(), b"old.txt");
    assert_eq!(std::fs::read(run.root.join("keep.txt")).unwrap(), b"keep.txt");
    assert!(!run.root.join(".git/index").exists());
}

#[tokio::test]
async fn what_the_recycle_bin_cannot_take_stays_where_it_is_and_the_model_is_told() {
    let run = run(
        PermissionMode::WorkspaceReadWrite,
        &[("fs.delete", r#"{"path":"not-recyclable.txt"}"#)],
    )
    .await;
    waiting::wait(&run.runtime, &run.request, finished).await;
    assert!(run.root.join("not-recyclable.txt").exists());
    let text = told(&run.provider);
    assert!(text.contains("not_recyclable") && text.contains("permanent"), "{text}");
}

#[tokio::test]
async fn deleting_for_good_asks_the_user_even_in_full_access() {
    let run =
        run(PermissionMode::FullAccess, &[("fs.delete", r#"{"path":"old.txt","permanent":true}"#)])
            .await;
    waiting::wait(&run.runtime, &run.request, asking).await;
    assert!(run.root.join("old.txt").exists(), "nothing is deleted before the user answers");
    // Its row waits for the user's answer instead of looking queued behind other work.
    let page = crate::r03_tests::success(
        &run.runtime,
        "agent.tool_activity",
        json!({"session_id": run.request.session_id, "before_call_id": null, "limit": 10}),
    )
    .await;
    let statuses: Vec<_> = page["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|call| call["summary"]["status"].clone())
        .collect();
    assert_eq!(statuses, [json!("waiting_approval")], "{page}");
}

#[tokio::test]
async fn a_shell_command_that_deletes_asks_in_a_workspace_the_model_may_write() {
    let run = run(
        PermissionMode::WorkspaceReadWrite,
        &[("shell.powershell", r#"{"script":"Remove-Item old.txt"}"#)],
    )
    .await;
    waiting::wait(&run.runtime, &run.request, asking).await;
    assert!(run.root.join("old.txt").exists());
}
