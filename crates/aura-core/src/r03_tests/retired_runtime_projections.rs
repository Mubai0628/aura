use super::*;

const MODEL_COMMAND: &str = "models.provider.create";
const TOOL_COMMAND: &str = "tools.pin.workspace.set";

async fn original_receipt(
    state: &RuntimeState,
    method: &str,
    request: &Value,
    command: CommandInvocationId,
) -> Value {
    let answer = request_with_invocation(state, method, request.clone(), Some(command)).await;
    answer["result"].get("value").unwrap_or_else(|| panic!("{method} receipt: {answer}")).clone()
}

async fn model_receipt(
    state: &RuntimeState,
    request: &Value,
    command: CommandInvocationId,
) -> aura_model_service::p05::P05CommandDispatch {
    let StartupMode::Ready(services) = &state.startup_mode else { panic!("Core must start") };
    services
        .p05()
        .expect("model service")
        .dispatch_main_command(
            MODEL_COMMAND,
            request,
            Some(command),
            CorrelationId::new(),
            crate::authenticated_configuration_channel_identity(state).expect("authenticated Main"),
        )
        .await
        .expect("model command is routed")
        .expect("model configuration journal receipt")
}

fn tool_receipt(
    state: &RuntimeState,
    request: &Value,
    command: CommandInvocationId,
) -> aura_tool_service::p07_commands::ToolMutationDispatchV1 {
    let StartupMode::Ready(services) = &state.startup_mode else { panic!("Core must start") };
    let correlation = CorrelationId::new();
    let identity = services
        .p04()
        .expect("security service")
        .authorize_authenticated_main_tool_mutation(
            TOOL_COMMAND,
            request,
            command,
            correlation,
            crate::authenticated_configuration_channel_identity(state).expect("authenticated Main"),
        )
        .expect("tool mutation is authorized");
    aura_tool_service::p07_commands::ToolMutationControlServiceV1
        .dispatch_main_command(
            &services.persistence,
            TOOL_COMMAND,
            request,
            command,
            correlation,
            identity,
        )
        .expect("tool pin mutation receipt")
}

fn runtime_projection_counts(state: &RuntimeState, run: RuntimeInstanceId) -> (i64, i64) {
    let StartupMode::Ready(services) = &state.startup_mode else { panic!("Core must start") };
    let db = rusqlite::Connection::open(services.persistence.database_path()).expect("database");
    let count = |table| {
        db.query_row(
            &format!(
                "SELECT count(*) FROM {table} WHERE projection_kind='tool_package_list'
                 AND instr(projection_key, ?1)>0"
            ),
            [run.to_string()],
            |row| row.get(0),
        )
        .expect("count scoped projections")
    };
    (count("projection_outbox"), count("projection_revisions"))
}

#[tokio::test]
async fn retired_runtime_core_cleans_previous_runs_after_ready_and_reads_the_current_projection() {
    let mut fixture = Fixture::new();
    let mut state = fixture.start().await;
    let model_command = CommandInvocationId::new();
    let model_request = json!({
        "expected_revision":"1",
        "input":{"display_name":"Retention fixture","source":{"type":"custom","catalog_provider_id":null}}
    });
    let before_model = original_receipt(&state, MODEL_COMMAND, &model_request, model_command).await;
    let directory = fixture.root.path().join("tool-workspace");
    fs::create_dir(&directory).expect("isolated workspace");
    let workspace = success(
        &state,
        method::WORKSPACE_CREATE,
        json!({"selected_root":directory,"display_name":"Tool receipt fixture"}),
    )
    .await;
    let StartupMode::Ready(services) = &state.startup_mode else { panic!("Core must start") };
    let builtin = services
        .persistence
        .tool_authority_snapshot(None, None, None)
        .expect("tool definitions")
        .definitions
        .into_iter()
        .find(|definition| definition.tool_package_id.is_none())
        .expect("a built-in that can be pinned");
    let tool_request = json!({
        "workspace_id":workspace["workspace"]["workspace_id"],
        "tool_id":builtin.tool_id,
        "tool_version":builtin.tool_version,
        "expected_entity_revision":null
    });
    let tool_command = CommandInvocationId::new();
    let before_tool = original_receipt(&state, TOOL_COMMAND, &tool_request, tool_command).await;
    for _ in 0..2 {
        let prior = state.options.runtime_instance_id;
        assert_eq!(runtime_projection_counts(&state, prior), (1, 1));
        fixture.stop(state).await;
        fixture.renew_runtime_instance();
        let next = Arc::new(fixture.start().await);
        let current = next.options.runtime_instance_id;
        assert_eq!(runtime_projection_counts(&next, prior), (1, 1), "before ready notification");
        spawn_startup(Arc::clone(&next), AsyncPriorityQueue::new()).await.expect("ready task");
        let snapshot = || {
            success(
                &next,
                method::PROJECTION_SNAPSHOT,
                json!({"projection_kind":"tool_package_list","projection_scope":{"type":"global"}}),
            )
        };
        let first = snapshot().await;
        let done = time::timeout(Duration::from_secs(4), async {
            while runtime_projection_counts(&next, prior) != (0, 0) {
                time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await;
        assert!(done.is_ok(), "previous runtime outbox and revision still present after ready");
        assert_eq!(runtime_projection_counts(&next, current), (1, 1));
        assert_eq!(snapshot().await, first, "a fresh snapshot request reads the current run");
        assert_eq!(first["runtime_instance_id"], json!(current));
        // The IPC Broker binds a config operation to the invocation it admitted.
        // Recovery reads the domain journal instead of admitting it under a new identity.
        let duplicate = request_with_invocation(
            &next,
            MODEL_COMMAND,
            model_request.clone(),
            Some(model_command),
        )
        .await;
        assert_eq!(duplicate["error"]["data"]["code"], "broker.dispatch_unavailable");
        let repeated_model = model_receipt(&next, &model_request, model_command).await;
        assert_eq!(repeated_model.value, before_model);
        assert!(repeated_model.projection_changes.is_empty());
        let repeated_tool = tool_receipt(&next, &tool_request, tool_command);
        assert_eq!(repeated_tool.value, before_tool);
        assert!(repeated_tool.projection_changes.is_empty());
        state = Arc::into_inner(next).expect("no remaining runtime owners");
    }
    fixture.stop(state).await;
}
