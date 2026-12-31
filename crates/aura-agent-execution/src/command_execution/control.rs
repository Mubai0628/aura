use super::*;

impl CommandExecution {
    pub async fn stop_call(
        &self,
        session: SessionId,
        call: aura_domain_common::ToolCallId,
    ) -> anyhow::Result<()> {
        let operation = self.persistence.with_session_permission_authority(
            session,
            |_| -> anyhow::Result<_> {
                Ok(self.journal.lock()?.database.unit_of_work(|tx| {
                    aura_persistence_v2::execution::shell::request_stop(
                        tx,
                        session,
                        call,
                        aura_domain_common::UtcTimestamp::now(),
                    )
                })?)
            },
        )??;
        if let Some(operation) = operation {
            self.stop_operation(operation).await?;
        }
        Ok(())
    }
    pub async fn stop_operation(
        &self,
        id: aura_domain_common::SecurityOperationId,
    ) -> anyhow::Result<()> {
        let records =
            aura_persistence_v2::terminal::list(self.journal.lock()?.database.connection(), None)?;
        if let Some(record) = records.into_iter().find(|record| record.operation_id == id) {
            self.agent_terminals
                .close(
                    record.view.session_id,
                    record.view.terminal_id,
                    aura_windows_user_contract::TerminalEndReason::UserClosed,
                )
                .await?;
        } else if let Err(compat_err) = self.compat.stop_operation(id).await {
            let orphan = {
                let guard = self.journal.lock()?;
                aura_persistence_v2::execution::shell::recorded_orphan_process(
                    guard.database.connection(),
                    id,
                )?
            };
            let Some((pid, started)) = orphan else {
                return Err(compat_err);
            };
            const FILETIME_EPOCH_TICKS: i128 = 116_444_736_000_000_000;
            let max_creation_time_100ns = u64::try_from(
                started.value().unix_timestamp_nanos() / 100 + FILETIME_EPOCH_TICKS + 10_000_000,
            )
            .map_err(|_| compat_err)?;
            let stopped = tokio::task::spawn_blocking(move || {
                aura_windows_platform::terminate_process_if_matches(pid, max_creation_time_100ns)
            })
            .await??;
            if stopped {
                self.journal.lock()?.database.unit_of_work(|tx| {
                    aura_persistence_v2::execution::shell::record_orphan_stopped(
                        tx,
                        id,
                        aura_domain_common::UtcTimestamp::now(),
                    )
                })?;
                return Ok(());
            }
            return Err(anyhow::anyhow!("orphan process did not exit after termination signal"));
        }
        Ok(())
    }
    pub fn shutdown(&self) {
        if let Err(error) = self.compat.shutdown() {
            eprintln!("compat execution cleanup requires recovery: {error}");
        }
        if let Err(error) = self.agent_terminals.flush_shutdown() {
            eprintln!("terminal final output requires recovery: {error}");
        }
    }
}
