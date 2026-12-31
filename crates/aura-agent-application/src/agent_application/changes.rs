use super::*;
use aura_persistence_v2::agent::resumption::FileRestoreClaim;
use aura_security_contract::PermissionMode;
use aura_task_checkpoint::Ledger;

impl AgentApplication {
    pub(super) async fn reserve_changes(&self, id: SessionId) -> anyhow::Result<FileRestoreClaim> {
        Ok(self
            .store
            .write(StoreStep::operation("agent.changes.reserve"), move |_| {
                FileRestoreClaim::acquire(id)
            })
            .await?)
    }

    pub async fn change_preview(
        self: &Arc<Self>,
        input: AgentChangeRequest,
    ) -> anyhow::Result<AgentChangePreview> {
        self.task_changes(input, None).await
    }

    pub async fn change_restore(
        self: &Arc<Self>,
        input: AgentChangeRestore,
    ) -> anyhow::Result<AgentChangePreview> {
        self.task_changes(
            AgentChangeRequest {
                session_id: input.session_id,
                turn_task_id: input.turn_task_id,
                since_user_event_id: input.since_user_event_id,
            },
            Some(input),
        )
        .await
    }

    async fn task_changes(
        self: &Arc<Self>,
        request: AgentChangeRequest,
        restore: Option<AgentChangeRestore>,
    ) -> anyhow::Result<AgentChangePreview> {
        let id = request.session_id;
        self.ensure_session(id).await?;
        let write = restore.is_some();
        let confirmed = restore.as_ref().and_then(|input| input.confirmed_through);
        // Enter on the same writer as submissions and peer deliveries. Any earlier admission
        // has settled before the read below. Subsequent starts see the reservation at commit.
        let claim = if write { Some(self.reserve_changes(id).await?) } else { None };
        let core_started_at = Self::core_process_started_at();
        let scope = self
            .store
            .read(StoreStep::operation("agent.changes.scope"), move |db| {
                aura_persistence_v2::agent::resumption::change_scope_with_runtime(
                    db,
                    &request,
                    write,
                    confirmed,
                    Some(core_started_at),
                )
            })
            .await?;
        let aura_persistence_v2::agent::resumption::ChangeScope {
            workspace,
            chain,
            gaps,
            writes,
            mut review,
            interruption,
            observed_commands,
            live_operations,
            restore_blocked,
        } = scope;
        let app = Arc::clone(self);
        let result = tokio::task::spawn_blocking(move || -> anyhow::Result<AgentChangePreview> {
            // Cancelling the RPC cannot release this while the blocking worker is writing.
            let _claim = claim;
            let persistence = &app.execution.persistence;
            let profile = persistence.workspace_session_projection()?;
            anyhow::ensure!(
                profile.sessions.iter().any(|s| s.session_id == id && s.workspace_id == workspace),
                "checkpoint.session_changed"
            );
            let workspace = persistence.workspace(workspace)?;
            let resolver = aura_workspace::SecurePathResolver::from_workspace(&workspace)?;
            let ledger = Ledger::new(persistence.database_path(), id, workspace.workspace_id)
                .expecting(writes);
            let mut result = persistence.with_session_permission_authority(
                id,
                |permission| -> anyhow::Result<AgentChangePreview> {
                    let writable = matches!(
                        permission.mode,
                        PermissionMode::WorkspaceReadWrite | PermissionMode::FullAccess
                    );
                    if let Some(input) = restore {
                        anyhow::ensure!(writable, "checkpoint.read_only");
                        ledger.restore(&resolver, &app.execution.fs, &chain, &gaps, &input)
                    } else {
                        let mut result = ledger.preview(&resolver, &chain, &gaps)?;
                        if restore_blocked || !writable {
                            let reason = if writable {
                                "仍有操作未结束或写入结果待核对，暂时不能回退。"
                            } else {
                                "当前会话只读。"
                            };
                            for item in &mut result.entries {
                                item.can_restore = false;
                                item.can_reapply = false;
                                item.reason.get_or_insert_with(|| reason.into());
                            }
                        }
                        Ok(result)
                    }
                },
            )??;
            if let Some(pending) = interruption {
                let mut view =
                    pending.view(review.confirmed_through, &result.revision, observe_process)?;
                if !live_operations.is_empty() {
                    view.revision = None;
                    view.active_operations = live_operations
                        .into_iter()
                        .map(|op| AgentLiveOperation {
                            operation_id: op.operation,
                            tool_call_id: op.call,
                            kind: op.kind,
                            state: op.state,
                            summary: op.summary,
                            started_at: op.started_at,
                        })
                        .collect();
                }
                review.interruption = Some(view);
            } else if let Some(active) =
                aura_persistence_v2::agent::resumption::interruption::active_review(
                    &observed_commands,
                    &live_operations,
                    observe_process,
                )
            {
                review.interruption = Some(active);
            }
            result.review = Some(review);
            Ok(result)
        })
        .await??;
        Ok(result)
    }
}

pub(super) fn observe_process(
    pid: u32,
    started: UtcTimestamp,
) -> (InterruptedProcessState, Option<String>) {
    use InterruptedProcessState::{Ended, Running, Unverified};
    match aura_windows_platform::running_process_info(pid) {
        Ok(None) => (Ended, None),
        Ok(Some(info)) => {
            // The runner recorded the start after CreateProcess. A newer owner of the
            // PID is unrelated. Leave a margin for clock precision around the launch.
            const FILETIME_EPOCH_TICKS: i128 = 116_444_736_000_000_000;
            let recorded = started.value().unix_timestamp_nanos() / 100 + FILETIME_EPOCH_TICKS;
            if i128::from(info.creation_time_100ns) > recorded + 10_000_000 {
                (Ended, None)
            } else {
                (Running, info.executable_name)
            }
        }
        Err(_) => (Unverified, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_interruption_requires_a_stopped_process_and_distinguishes_reused_pids() {
        let pid = std::process::id();
        let now = UtcTimestamp::now();
        let (state, name) = observe_process(pid, now);
        assert_eq!(state, InterruptedProcessState::Running);
        assert!(name.is_some());
        assert_eq!(observe_process(0, now), (InterruptedProcessState::Unverified, None));
        let old = UtcTimestamp::from_value(time::OffsetDateTime::UNIX_EPOCH);
        assert_eq!(observe_process(pid, old), (InterruptedProcessState::Ended, None));
    }
}
