//! Desktop management is authenticated independently of model tool permissions.
//! All roots come from Core's fixed Memory owner and verified workspace resolver.
use crate::*;
use aura_core_base::sync_boundary::{SyncSection, SyncSubject};
use aura_core_broker::memory_management::errors::{classify, error, write_may_have_committed};
pub(crate) async fn dispatch(
    state: &RuntimeState,
    queue: &AsyncPriorityQueue,
    request: &JsonRpcRequest,
) -> Result<IpcRequestTerminal> {
    let result = handle(state, request).await;
    let (terminal, response) = match result {
        Ok(value) => (IpcRequestTerminal::Succeeded, JsonRpcResponse::success(request.id, value)),
        Err(error) => (error.terminal, JsonRpcResponse::failure(request.id, error)),
    };
    send_recorded_response(state, queue, request, response).await?;
    Ok(terminal)
}
async fn handle(
    state: &RuntimeState,
    request: &JsonRpcRequest,
) -> std::result::Result<Value, IpcErrorEnvelope> {
    let authority = authenticated_configuration_channel_identity(state).map_err(|_| {
        error(
            request.id,
            "memory.not_authorized",
            ErrorCategory::Permission,
            "记忆管理只能由 Aura 主界面发起。",
        )
    })?;
    let StartupMode::Ready(services) = &state.startup_mode else {
        return Err(error(
            request.id,
            "memory.unavailable",
            ErrorCategory::Unavailable,
            "请先完成数据恢复。",
        ));
    };
    let mutation = aura_ipc::routes::side_effecting(&request.method);
    if mutation && request.command_invocation_id.is_none() {
        return Err(error(
            request.id,
            "ipc.command_invocation_id_required",
            ErrorCategory::Validation,
            "缺少操作标识。",
        ));
    }
    let (memory, settings) = (services.broker.memory().clone(), services._settings.clone());
    let (ws, params) = (services.p03().ok().map(|s| s.workspace.clone()), request.params.clone());
    let (command, method) = (request.command_invocation_id, request.method.clone());
    if let Ok(agent) = services.agent()
        && let Some(value) = agent
            .try_handle_memory_route(
                services.p05().ok().as_deref(),
                &memory,
                ws.as_deref(),
                authority,
                command,
                request.id,
                &method,
                &params,
            )
            .await
            .map_err(|cause| classify(request.id, &cause))?
    {
        return Ok(value);
    }
    match state
        .sync
        .run(
            SyncSection::MemoryVault,
            SyncSubject::new().request(request.id).method(&request.method),
            move || {
                aura_core_broker::memory_management::run(
                    &memory,
                    &settings,
                    ws.as_deref(),
                    aura_core_broker::memory_management::RequestAuthority { authority, command },
                    &method,
                    params,
                )
            },
        )
        .await
    {
        aura_core_base::blocking_pool::BlockingAdmission::Completed(Ok(value)) => Ok(value),
        aura_core_base::blocking_pool::BlockingAdmission::Completed(Err(cause))
            if mutation && write_may_have_committed(&cause) =>
        {
            append_core_log(
                "memory.management_outcome_unknown",
                json!({"correlation_id":request.id}),
            );
            Err(aura_core_base::command_settlement::outcome_unknown_envelope(request.id,request.command_invocation_id,
                "记忆文件或设置可能已经写入，后续记录未完成。请刷新、校验并检查文件；不要重复提交原操作。".into()))
        }
        aura_core_base::blocking_pool::BlockingAdmission::Completed(Err(cause)) => {
            Err(classify(request.id, &cause))
        }
        aura_core_base::blocking_pool::BlockingAdmission::Refused { .. } => Err(error(
            request.id,
            "memory.busy",
            ErrorCategory::Unavailable,
            "记忆操作尚未开始，Aura 正忙，请稍后重试。",
        )),
        _ if mutation => Err(aura_core_base::command_settlement::outcome_unknown_envelope(
            request.id,
            request.command_invocation_id,
            "记忆操作的结果尚未确认；请刷新查看，不要重复提交。".into(),
        )),
        _ => Err(error(
            request.id,
            "memory.timeout",
            ErrorCategory::Unavailable,
            "读取记忆超时，请稍后刷新。",
        )),
    }
}
