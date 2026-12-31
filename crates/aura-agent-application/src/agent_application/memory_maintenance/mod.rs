//! Ephemeral, bounded background lanes that organize durable memories after a completed turn.
mod dispatch;
pub(super) mod facts;
mod loop_runner;
mod model;
mod staging;
mod tools;
mod turn_evidence;

use super::*;
use aura_core_base::append_core_log;
use aura_memory::{
    AppliedMemoryItem, AppliedMemoryKind, MemoryMaintenanceRun, MemoryMaintenanceState,
    MemoryScope, MemoryWorkspace,
};
use aura_projection_contract::{
    AgentTurnMemoryOrganizationAction, AgentTurnMemoryOrganizationItem,
    AgentTurnMemoryOrganizationState, AgentTurnMemoryOrganizationView,
};
use std::collections::VecDeque;
use std::sync::{OnceLock, Weak, atomic::Ordering};

const EVENT_RETENTION_DAYS: u32 = 30;
const MAX_TURN_ITEMS: usize = 20;
const MAX_CORRECTION_RETRIES: usize = 3;
const MAX_READ_ONLY_STEPS: usize = 2;
const MAX_TOTAL_STEPS: usize = 7;

#[derive(Default)]
pub struct Maintenance {
    lanes: Mutex<BTreeMap<WorkspaceId, Lane>>,
    stopped: std::sync::atomic::AtomicBool,
    #[cfg(any(test, feature = "test-hooks"))]
    pub enabled: std::sync::atomic::AtomicBool,
}

struct Lane {
    queue: VecDeque<facts::Pending>,
    cancel: ModelCancellationToken,
    running: bool,
    active_turn: Option<TurnTaskId>,
}

impl Maintenance {
    pub fn for_runtime(runtime: RuntimeInstanceId) -> Arc<Self> {
        type Owners = Mutex<BTreeMap<RuntimeInstanceId, Weak<Maintenance>>>;
        static OWNERS: OnceLock<Owners> = OnceLock::new();
        let mut owners =
            OWNERS.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner());
        owners.retain(|_, owner| owner.strong_count() > 0);
        if let Some(owner) = owners.get(&runtime).and_then(Weak::upgrade) {
            return owner;
        }
        let owner = Arc::new(Self::default());
        owners.insert(runtime, Arc::downgrade(&owner));
        owner
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        for lane in self.lanes.lock().unwrap_or_else(|e| e.into_inner()).values() {
            lane.cancel.cancel();
        }
    }
}

impl AgentApplication {
    fn memory_scheduling_enabled(&self) -> bool {
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.memory_maintenance.enabled.load(Ordering::Acquire)
        }
        #[cfg(not(any(test, feature = "test-hooks")))]
        {
            true
        }
    }

    pub(in crate::agent_application) async fn schedule_memory(
        self: &Arc<Self>,
        run: AgentRunId,
    ) -> anyhow::Result<()> {
        if !self.memory_scheduling_enabled() {
            return Ok(());
        }
        if !self.settings.memory_settings().settings.auto_organize {
            return Ok(());
        }
        if let Some(pending) = self.memory_facts(run).await? {
            let _ = self.enqueue_memory(pending).await?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn try_handle_memory_route(
        self: &Arc<Self>,
        p05: Option<&aura_model_service::p05::P05Services>,
        memory: &aura_memory::MemoryService,
        workspace: Option<&aura_workspace::WorkspaceRuntime>,
        channel: aura_network_control::AuthenticatedConfigurationChannelIdentity,
        command_invocation_id: Option<CommandInvocationId>,
        correlation_id: CorrelationId,
        method: &str,
        params: &serde_json::Value,
    ) -> anyhow::Result<Option<serde_json::Value>> {
        if method == "memory.maintenance.retry" {
            let request: aura_memory::MemoryMaintenanceRetryRequest =
                serde_json::from_value(params.clone())?;
            let result = self.retry_turn_memory(request).await?;
            return Ok(Some(serde_json::to_value(result)?));
        }
        self.memory_import
            .try_handle_route(
                p05,
                memory,
                workspace,
                channel,
                command_invocation_id,
                correlation_id,
                method,
                params,
            )
            .await
    }

    pub async fn retry_turn_memory(
        self: &Arc<Self>,
        request: aura_memory::MemoryMaintenanceRetryRequest,
    ) -> anyhow::Result<aura_memory::MemoryDesktopActionResult> {
        let refused = |message: &str| {
            Ok(aura_memory::MemoryDesktopActionResult {
                completed: false,
                message: message.to_owned(),
            })
        };
        if self.memory_maintenance.stopped.load(Ordering::Acquire) {
            return refused("Aura 正在关闭，当前无法重试记忆整理。");
        }
        let session_id = request.session_id;
        let turn_id = request.turn_task_id;
        let runtime = self.execution.runtime;
        let eligible = self
            .store
            .read(StoreStep::operation("memory.retry.check"), move |db| {
                let Some(turn) = turns::try_load(db, turn_id)? else {
                    return Ok(Err("找不到对应的会话轮次。"));
                };
                if turn.session_id != session_id {
                    return Ok(Err("找不到对应的会话轮次。"));
                }
                if !matches!(turn.state, TurnTaskState::Completed { .. }) {
                    return Ok(Err("只有已完成的轮次可以重试记忆整理。"));
                }
                let run = turns::load_run(db, turn.agent_run_id)?;
                if run.parent_agent_run_id.is_some()
                    || !store::purpose(db, run.agent_run_id)?.is_conversation()
                {
                    return Ok(Err("只有主对话轮次支持重试记忆整理。"));
                }
                let view = aura_persistence_v2::agent::memory_organization::view(
                    db,
                    turn_id,
                    Some(runtime),
                )?;
                match view.as_ref().map(|v| v.state) {
                    Some(AgentTurnMemoryOrganizationState::Running) => {
                        Ok(Err("本轮记忆整理正在进行中。"))
                    }
                    Some(AgentTurnMemoryOrganizationState::Completed) => {
                        Ok(Err("本轮记忆已完成整理，无需重试。"))
                    }
                    Some(
                        AgentTurnMemoryOrganizationState::Failed
                        | AgentTurnMemoryOrganizationState::Interrupted,
                    ) => Ok(Ok(turn.agent_run_id)),
                    _ => Ok(Err("本轮当前没有可重试的失败整理记录。")),
                }
            })
            .await?;
        let run = match eligible {
            Ok(run) => run,
            Err(message) => return refused(message),
        };
        if self.execution.persistence.session_permission_state(session_id)?.mode
            == aura_security_contract::PermissionMode::ReadOnly
        {
            return refused("只读会话不允许写入记忆。");
        }
        let Some(pending) = self.memory_facts_for_retry(run).await? else {
            return refused("本轮记忆已完成整理，无需重试。");
        };
        if self.enqueue_memory(pending).await? {
            Ok(aura_memory::MemoryDesktopActionResult {
                completed: true,
                message: "已开始重新整理本轮记忆。".to_owned(),
            })
        } else {
            refused("本轮记忆整理已在队列中或队列已满，请稍后再试。")
        }
    }

    async fn record_turn_memory_view(
        &self,
        run: AgentRunId,
        turn_id: TurnTaskId,
        view: AgentTurnMemoryOrganizationView,
    ) {
        let runtime = self.execution.runtime;
        let result = self
            .store
            .write(StoreStep::run(run, "memory.turn_summary"), move |journal| {
                journal.database.unit_of_work(|tx| {
                    aura_persistence_v2::agent::memory_organization::record(
                        tx,
                        turn_id,
                        runtime,
                        &view,
                        view.updated_at,
                    )
                })
            })
            .await;
        if let Err(error) = result {
            append_core_log(
                "memory.turn_summary_write_failed",
                serde_json::json!({ "turn": turn_id, "error": error.to_string() }),
            );
        }
    }

    async fn begin_memory_run(
        &self,
        mut pending: facts::Pending,
    ) -> anyhow::Result<Option<facts::Pending>> {
        let settings = self.settings.memory_settings();
        let mode =
            self.execution.persistence.session_permission_state(pending.record.session_id)?.mode;
        let skip = if self.memory_maintenance.stopped.load(Ordering::Acquire) {
            Some("关机中；未整理")
        } else if mode == aura_security_contract::PermissionMode::ReadOnly {
            Some("只读会话未整理")
        } else if !pending.manual && !settings.settings.auto_organize {
            Some("自动整理已关闭")
        } else {
            None
        };
        if let Some(reason) = skip {
            skip_run(&mut pending.record, reason);
        }
        let record = pending.record.clone();
        let admitted = self
            .with_project_vault(&pending.model.workspace, move |vault| {
                vault.begin_maintenance_run(&record, None)
            })
            .await?;
        Ok((admitted && skip.is_none()).then_some(pending))
    }

    async fn enqueue_memory(self: &Arc<Self>, pending: facts::Pending) -> anyhow::Result<bool> {
        let Some(pending) = self.begin_memory_run(pending).await? else { return Ok(false) };
        let workspace_id = pending.model.turn.workspace_id;
        let turn_id = pending.model.turn.turn_task_id;
        let run_id = pending.model.run;
        let workspace = pending.model.workspace.clone();
        let mut record = pending.record.clone();
        let (admitted, should_spawn, duplicate) = {
            let mut lanes = self.memory_maintenance.lanes.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = lanes.get(&workspace_id)
                && (existing.active_turn == Some(turn_id)
                    || existing.queue.iter().any(|item| item.model.turn.turn_task_id == turn_id))
            {
                (false, false, true)
            } else if lanes.values().map(|lane| lane.queue.len()).sum::<usize>() >= 64
                || (!lanes.contains_key(&workspace_id) && lanes.len() >= 32)
            {
                (false, false, false)
            } else {
                let lane = lanes.entry(workspace_id).or_insert_with(|| Lane {
                    queue: VecDeque::new(),
                    cancel: ModelCancellationToken::default(),
                    running: false,
                    active_turn: None,
                });
                if self.memory_maintenance.stopped.load(Ordering::Acquire) {
                    lane.cancel.cancel();
                }
                if lane.queue.len() >= 8 {
                    (false, false, false)
                } else {
                    lane.queue.push_back(pending);
                    let spawn = !lane.running;
                    lane.running = true;
                    (true, spawn, false)
                }
            }
        };
        if !admitted {
            skip_run(
                &mut record,
                if duplicate {
                    "本轮已在整理队列中"
                } else {
                    "整理队列已满（工作区8、全局64、工作区并行32）"
                },
            );
            self.save_memory_run(&workspace, record).await?;
            return Ok(false);
        }
        self.record_turn_memory_view(
            run_id,
            turn_id,
            AgentTurnMemoryOrganizationView {
                state: AgentTurnMemoryOrganizationState::Running,
                created: 0,
                updated: 0,
                events: 0,
                ignored: 0,
                items: Vec::new(),
                reason: None,
                updated_at: UtcTimestamp::now(),
            },
        )
        .await;
        if !should_spawn {
            return Ok(true);
        }
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some(app) = weak.upgrade() {
                let (pending, cancel) = {
                    let mut lanes =
                        app.memory_maintenance.lanes.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(lane) = lanes.get_mut(&workspace_id) else { break };
                    let Some(pending) = lane.queue.pop_front() else {
                        lane.active_turn = None;
                        lanes.remove(&workspace_id);
                        break;
                    };
                    lane.active_turn = Some(pending.model.turn.turn_task_id);
                    (pending, lane.cancel.clone())
                };
                if let Err(error) = app.run_maintenance(pending, &cancel).await {
                    append_core_log(
                        "memory.maintenance_record_failed",
                        serde_json::json!({"workspace": workspace_id, "error": error.to_string()}),
                    );
                }
                let mut lanes =
                    app.memory_maintenance.lanes.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(lane) = lanes.get_mut(&workspace_id) {
                    lane.active_turn = None;
                }
            }
        });
        Ok(true)
    }

    async fn run_maintenance(
        &self,
        pending: facts::Pending,
        cancel: &ModelCancellationToken,
    ) -> anyhow::Result<()> {
        let mut record = pending.record.clone();
        let turn_id = pending.model.turn.turn_task_id;
        let run_id = pending.model.run;
        let mut applied_items = Vec::new();
        let mut counts = (0u32, 0u32, 0u32, 0u32);
        let outcome = crate::agent_supervision::CatchUnwind::new(async {
            anyhow::ensure!(!cancel.is_cancelled(), "memory.cancelled");
            if self.has_organized_sources(&pending).await? {
                skip_run(&mut record, "该轮已整理");
                Ok(None)
            } else {
                self.consolidate_memory(&pending, cancel, &mut record).await
            }
        })
        .await;
        match outcome {
            Ok(Ok(Some((result, items)))) => {
                counts = (result.created, result.updated, result.events, result.ignored);
                applied_items = items;
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => {
                append_core_log(
                    "memory.maintenance_failed",
                    serde_json::json!({"run": run_id, "reason": error.to_string()}),
                );
                if cancel.is_cancelled() {
                    record.state = MemoryMaintenanceState::Interrupted;
                    record.reason =
                        Some(failure_reason(&anyhow::anyhow!("memory.maintenance_stopped")));
                } else {
                    record.state = MemoryMaintenanceState::Failed;
                    record.reason = Some(failure_reason(&error));
                }
            }
            Err(_) => {
                record.state = MemoryMaintenanceState::Failed;
                record.reason = Some("整理没有完成（内部异常）；原任务结果不变。".into());
            }
        }
        record.finished_at = Some(UtcTimestamp::now());
        self.save_memory_run(&pending.model.workspace, record.clone()).await?;
        let view_state = match record.state {
            MemoryMaintenanceState::Completed => AgentTurnMemoryOrganizationState::Completed,
            MemoryMaintenanceState::Skipped => AgentTurnMemoryOrganizationState::Skipped,
            MemoryMaintenanceState::Interrupted => AgentTurnMemoryOrganizationState::Interrupted,
            MemoryMaintenanceState::Failed
            | MemoryMaintenanceState::Queued
            | MemoryMaintenanceState::Running => AgentTurnMemoryOrganizationState::Failed,
        };
        let items =
            applied_items.into_iter().take(MAX_TURN_ITEMS).map(project_item).collect::<Vec<_>>();
        self.record_turn_memory_view(
            run_id,
            turn_id,
            AgentTurnMemoryOrganizationView {
                state: view_state,
                created: counts.0,
                updated: counts.1,
                events: counts.2,
                ignored: counts.3,
                items,
                reason: record.reason,
                updated_at: UtcTimestamp::now(),
            },
        )
        .await;
        Ok(())
    }

    async fn has_organized_sources(&self, pending: &facts::Pending) -> anyhow::Result<bool> {
        let session = pending.record.session_id;
        let turns = pending.turns.iter().map(|row| row.turn_id).collect::<Vec<_>>();
        self.with_project_vault(&pending.model.workspace, move |vault| {
            let organized = vault.organized_turns(session)?;
            Ok(turns.iter().any(|id| organized.contains_key(id)))
        })
        .await
    }

    async fn save_memory_run(
        &self,
        workspace: &MemoryWorkspace,
        record: MemoryMaintenanceRun,
    ) -> anyhow::Result<()> {
        self.with_project_vault(workspace, move |vault| vault.record_maintenance_run(&record)).await
    }

    fn memory_write_allowed(&self, session: SessionId, manual: bool) -> anyhow::Result<bool> {
        Ok((manual || self.settings.memory_settings().settings.auto_organize)
            && self.execution.persistence.session_permission_state(session)?.mode
                != aura_security_contract::PermissionMode::ReadOnly)
    }
}

fn project_item(item: AppliedMemoryItem) -> AgentTurnMemoryOrganizationItem {
    let action = match item.kind {
        AppliedMemoryKind::Created => AgentTurnMemoryOrganizationAction::Created,
        AppliedMemoryKind::Updated => AgentTurnMemoryOrganizationAction::Updated,
        AppliedMemoryKind::Superseded => AgentTurnMemoryOrganizationAction::Superseded,
        AppliedMemoryKind::Conflicted => AgentTurnMemoryOrganizationAction::Conflicted,
        AppliedMemoryKind::Event => AgentTurnMemoryOrganizationAction::Event,
    };
    let scope = match item.scope {
        MemoryScope::Global => "global",
        MemoryScope::Project => "project",
    }
    .to_owned();
    AgentTurnMemoryOrganizationItem {
        action,
        scope,
        title: item.title,
        path: item.path,
        summary: item.summary,
    }
}

fn skip_run(record: &mut MemoryMaintenanceRun, reason: &str) {
    record.state = MemoryMaintenanceState::Skipped;
    record.reason = Some(reason.into());
    record.finished_at = Some(UtcTimestamp::now());
}

fn failure_reason(error: &anyhow::Error) -> String {
    let text = error.to_string();
    let (code, cause) = text.split_once(':').unwrap_or((text.as_str(), ""));
    match code.split(' ').next().unwrap_or_default() {
        "memory.model_unavailable" | "memory.current_model_required" => {
            "整理没有完成：当前没有可用的模型；原任务结果不变。".into()
        }
        "memory.model_timed_out" => format!(
            "整理没有完成：模型 {} 分钟内没有答完，已停下；原任务结果不变。",
            model::MAINTENANCE_LIMIT.as_secs() / 60
        ),
        "memory.model_failed" if !cause.trim().is_empty() => {
            format!("整理没有完成：{}；原任务结果不变。", cause.trim())
        }
        "memory.model_failed" => "整理没有完成：模型服务出错；原任务结果不变。".into(),
        "memory.maintenance_stopped" => {
            "整理被停下：Aura 正在关闭；原任务结果不变，这次整理不会自动重做。".into()
        }
        "memory.output_truncated" => "整理没有完成：模型输出过长被截断；原任务结果不变。".into(),
        "memory.incomplete_output"
        | "memory.invalid_structured_output"
        | "memory.output_bound"
        | "memory.conflict_unresolved" => {
            "整理没有完成：模型给出的整理结果不完整或格式不对；原任务结果不变。".into()
        }
        "memory.usage_out_of_range" => {
            "整理没有完成：模型服务报的用量不合常理；原任务结果不变。".into()
        }
        _ => "整理没有完成（原因已记入 Core 日志）；原任务结果不变。".into(),
    }
}
