//! Human-only file history routes. The store supplies only the application
//! lifecycle facts. The encrypted checkpoint owner owns the underlying data.
use super::*;
use aura_task_checkpoint::{Inventory, Plan};
use aura_windows_platform::{CpuLoad, physical_memory};
use serde_json::{Value, from_value, to_value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const OWNER_SLICE: usize = 64;
const RECLAIM_BATCH: usize = 16;

impl AgentApplication {
    pub async fn file_recovery_request(
        self: &Arc<Self>,
        method: &str,
        body: Value,
    ) -> anyhow::Result<Value> {
        Ok(match method {
            "agent.changes.preview" => to_value(self.change_preview(from_value(body)?).await?)?,
            "agent.changes.restore" => to_value(self.change_restore(from_value(body)?).await?)?,
            "agent.submission.receipt" => {
                to_value(self.submission_receipt(from_value(body)?).await?)?
            }
            "storage.checkpoints.list" => {
                let query: CheckpointQuery = from_value(body)?;
                let plan = self.checkpoint_plan(query.simulate).await?;
                let report = tokio::task::spawn_blocking(move || plan.overview(&query)).await??;
                to_value(report)?
            }
            "storage.checkpoints.apply" => {
                let command: CheckpointCommand = from_value(body)?;
                let draft = match command.change {
                    CheckpointAction::Configure { policy } => Some(policy),
                    _ => None,
                };
                let plan = self.checkpoint_plan(draft).await?;
                let result = tokio::task::spawn_blocking(move || plan.execute(command)).await??;
                to_value(result)?
            }
            _ => anyhow::bail!("checkpoint.unsupported_method"),
        })
    }

    async fn checkpoint_plan(&self, draft: Option<CheckpointPolicy>) -> anyhow::Result<Plan> {
        let persistence = Arc::clone(&self.execution.persistence);
        let (inventory, labels, ids) = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let inventory = Inventory::inspect(persistence.database_path())?;
            let ids = inventory.attempts();
            let labels = if ids.is_empty() {
                aura_workspace_domain::WorkspaceSessionProjection {
                    sessions: vec![],
                    workspaces: vec![],
                    worktrees: vec![],
                }
            } else {
                persistence.workspace_session_projection()?
            };
            Ok((inventory, labels, ids))
        })
        .await??;
        let mut activities = vec![];
        for slice in ids.chunks(OWNER_SLICE) {
            let attempts = slice.to_owned();
            let rows = self
                .store
                .read(StoreStep::operation("checkpoint.owners"), move |db| {
                    aura_persistence_v2::agent::resumption::checkpoint_activity(db, &attempts)
                })
                .await?;
            activities.extend(rows);
        }
        tokio::task::spawn_blocking(move || inventory.plan(labels, &activities, draft)).await?
    }
}

/// Owned by the derived-maintenance loop. No new executor thread or journal
/// connection and no repeated scans in the foreground request path.
pub(super) struct Maintenance {
    cpu: Option<CpuLoad>,
    next: Instant,
    quiet: bool,
}
impl Maintenance {
    pub fn new() -> Self {
        Self { cpu: None, next: Instant::now() + Duration::from_secs(20), quiet: false }
    }

    fn available(&mut self) -> bool {
        let cpu = self.cpu.as_mut().and_then(|counter| counter.busy_percent().ok());
        if cpu.is_none() {
            self.cpu = CpuLoad::start().ok();
        }
        let ok = matches!(cpu, Some(0..=70))
            && physical_memory().is_ok_and(|ram| {
                ram.total > 0 && ram.available > (ram.total / 8).clamp(768 << 20, 2048 << 20)
            });
        std::mem::replace(&mut self.quiet, ok) && ok
    }

    pub async fn when_idle(&mut self, app: &AgentApplication, stop: &Arc<AtomicBool>) {
        if Instant::now() < self.next {
            return;
        }
        self.next = Instant::now() + Duration::from_secs(10);
        if !self.available() {
            return;
        }
        let persistence = Arc::clone(&app.execution.persistence);
        let active = tokio::task::spawn_blocking(move || {
            persistence.database_path().with_file_name("task-checkpoints").try_exists()
        })
        .await;
        if matches!(active, Ok(Ok(false))) {
            self.next = Instant::now() + Duration::from_secs(300);
            return;
        }
        let result = async {
            let plan = app.checkpoint_plan(None).await?;
            let stop = Arc::clone(stop);
            let freed = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                if stop.load(Ordering::Acquire)
                    || aura_core_base::busy::store_waiting_after(Duration::from_millis(200))
                {
                    return Ok(None);
                }
                Ok(Some(plan.sweep(RECLAIM_BATCH)?))
            })
            .await??;
            Ok::<_, anyhow::Error>(freed)
        }
        .await;
        let wait = match result {
            Ok(Some(r)) if r.removed_tasks as usize == RECLAIM_BATCH => 10,
            Ok(Some(_)) => 600,
            Ok(None) => 30,
            Err(error) if error.to_string().contains("checkpoint.stale") => 30,
            Err(_) => {
                append_core_log(
                    "checkpoint_sweep_deferred",
                    serde_json::json!({"reason":"store_unavailable"}),
                );
                600
            }
        };
        self.next = Instant::now() + Duration::from_secs(wait);
    }
}
