use super::*;
use aura_memory::{MemoryScope, MemoryWorkspace, Vault, VaultRoots};
use std::{fs, path::PathBuf, time::Duration};

pub(super) struct MemoryFixture {
    pub(super) runtime: crate::RuntimeState,
    pub(super) app: Arc<AgentApplication>,
    pub(super) session: SessionId,
    pub(super) workspace: MemoryWorkspace,
    pub(super) host: crate::r03_tests::Fixture,
    pub(super) model: ModelProfileId,
}

impl MemoryFixture {
    pub(super) async fn new(url: &str, name: &str, mode: PermissionMode) -> Self {
        Self::with_initial_project(url, name, mode, None).await
    }

    pub(super) async fn with_initial_project(
        url: &str,
        name: &str,
        mode: PermissionMode,
        sample: Option<&str>,
    ) -> Self {
        let host = crate::r03_tests::Fixture::new();
        let runtime = host.start().await;
        let model = profile(&runtime, url).await;
        let root = host.root.path().join(name);
        std::fs::create_dir(&root).expect("temporary memory workspace");
        if let Some(sample) = sample {
            copy_sample_vault(sample, &VaultRoots::project(&root));
        }
        let created = crate::r03_tests::success(
            &runtime,
            "workspace.create",
            json!({"selected_root":root,"display_name":"Memory fixture"}),
        )
        .await;
        let workspace_id: WorkspaceId =
            serde_json::from_value(created["workspace"]["workspace_id"].clone())
                .expect("workspace ID");
        let session = create_session(&runtime, workspace_id, mode).await;
        let crate::StartupMode::Ready(services) = &runtime.startup_mode else {
            panic!("Core ready")
        };
        let binding =
            services.persistence.session_model_binding_state(session).expect("session binding");
        crate::r03_tests::success(
            &runtime,
            "models.session.set_binding",
            json!({"session_id":session,"model_profile_id":model,"expected_revision":binding.revision}),
        )
        .await;
        let app = services.agent_required();
        let roots = app.execution.journal.memory().roots();
        assert!(roots.global.starts_with(host.root.path()), "the test Vault is isolated");
        Self {
            runtime,
            app,
            session,
            workspace: MemoryWorkspace { workspace_id, root },
            host,
            model,
        }
    }

    pub(super) fn seed_project_a(&self) {
        copy_sample_vault("project-a", &VaultRoots::project(&self.workspace.root));
    }

    pub(super) fn seed_global(&self) {
        copy_sample_vault("global", &self.app.execution.journal.memory().roots().global);
    }

    pub(super) fn project_vault(&self) -> Arc<Vault> {
        self.app
            .execution
            .journal
            .memory()
            .vault(MemoryScope::Project, &self.workspace)
            .expect("temporary project Vault")
    }

    pub(super) fn cache_path(&self, vault: &Vault) -> PathBuf {
        let root = &self.app.execution.journal.memory().roots().cache;
        assert!(root.starts_with(self.host.root.path()));
        root.join(format!("{}.db", vault.identity()))
    }

    pub(super) async fn include_fixed_tool(&self, name: &str) {
        let view = self.app.tool_settings().expect("settings");
        let id = aura_tool_registry::agent_release::release()
            .expect("release")
            .entry(name)
            .expect("fixture tool")
            .definition
            .tool_id;
        let mut fixed = view.fixed_tool_ids.clone();
        if !fixed.contains(&id) {
            fixed.push(id);
            fixed.sort();
        }
        self.app
            .update_tool_settings(
                CommandInvocationId::new(),
                aura_tool_contract::AgentToolSettingsUpdate {
                    expected_revision: view.revision,
                    fixed_tool_ids: fixed,
                    max_dynamic_tool_schemas: view.max_dynamic_tool_schemas,
                    max_concurrent_tool_calls: view.max_concurrent_tool_calls,
                    default_timeout_ms: view.default_timeout_ms,
                    max_retries: view.max_retries,
                    use_recommended_fixed_tool_ids: false,
                    network_proxy: None,
                    network_proxy_follows_system: None,
                    web_service: None,
                },
            )
            .await
            .expect("explicit fixture tool visibility");
    }

    pub(super) async fn start(&self, text: &str) -> AgentRunId {
        let started = crate::r03_tests::success(
            &self.runtime,
            "agent.start",
            json!(AgentStartRequest {
                computer_mode: None,
                session_id: self.session,
                model_profile_id: self.model,
                text: text.into(),
                mode: AgentTaskMode::Normal,
                goal_budget: None,
                explicit_backend_id: None,
                skill_ids: vec![],
                reasoning_effort: None,
                speed_mode: None,
                attachments: vec![],
                references: vec![],
            }),
        )
        .await;
        serde_json::from_value::<AgentRunProjection>(started)
            .expect("started turn")
            .run
            .agent_run_id
    }

    pub(super) async fn completed(&self, run: AgentRunId) {
        let done = wait_for_terminal(&self.runtime, self.session, run).await;
        assert!(
            matches!(done.turn.state, TurnTaskState::Completed { .. }),
            "{:?}",
            done.turn.state
        );
        // The worker owns completion-time scheduling until its supervision guard is released.
        tokio::time::timeout(Duration::from_secs(20), async {
            while self.app.supervisor().is_active(run) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the completed turn's worker has stopped");
    }
}

fn copy_sample_vault(name: &str, target: &std::path::Path) {
    let source =
        std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/memory/samples"))
            .join(name);
    for category in fs::read_dir(source).expect("fixed Vault categories") {
        let category = category.expect("fixture category");
        let destination = target.join(category.file_name());
        fs::create_dir_all(&destination).expect("temporary fixture category");
        for note in fs::read_dir(category.path()).expect("fixed Vault notes") {
            let note = note.expect("fixture note");
            fs::copy(note.path(), destination.join(note.file_name())).expect("copy sample note");
        }
    }
}

pub(super) fn request_object(request: &Value, key: &str) -> Option<Value> {
    let messages = request["messages"].as_array().expect("scripted Provider request");
    for message in messages.iter().rev() {
        let Some(content) = message["content"].as_str() else { continue };
        let is_state = content.contains("<Current-Task-State>");
        let is_instruction = matches!(message["role"].as_str(), Some("system" | "developer"));
        if !is_state && !is_instruction {
            continue;
        }
        let slice = content.split_once("<Current-Task-State>").map_or(content, |(_, rest)| rest);
        for (position, _) in slice.match_indices('{') {
            let mut stream =
                serde_json::Deserializer::from_str(&slice[position..]).into_iter::<Value>();
            if let Some(Ok(value)) = stream.next()
                && value.get(key).is_some()
            {
                return Some(value);
            }
        }
    }
    None
}

pub(super) fn recalled_notes(request: &Value) -> Vec<Value> {
    request_object(request, "related_background")
        .and_then(|value| value["related_background"]["memory_notes"].as_array().cloned())
        .unwrap_or_default()
}
