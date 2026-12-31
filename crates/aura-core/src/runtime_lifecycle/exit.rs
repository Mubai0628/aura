use crate::*;

pub(crate) fn committed(state: &RuntimeState) -> bool {
    matches!(&state.startup_mode, StartupMode::Ready(services)
        if services.agent.get().is_some_and(|app| app.installer.committed()))
}

pub(crate) fn admit(
    state: &RuntimeState,
    method: &str,
) -> Result<Option<agent_application::installer::Permit>> {
    if method != "runtime.installer_exit"
        && aura_ipc::routes::side_effecting(method)
        && let StartupMode::Ready(services) = &state.startup_mode
        && let Some(app) = services.agent.get()
    {
        return app.installer.write(method)?.map(Some).context("installer.paused");
    }
    Ok(None)
}

pub(crate) async fn installer_exit(state: &RuntimeState, params: Value) -> Result<Value> {
    let StartupMode::Ready(services) = &state.startup_mode else {
        bail!("installer.core_not_ready")
    };
    let app = services.agent()?;
    let unsettled = state.settlements.pending() != 0
        || state.post_execution.has_pending()
        || state.command_outcomes.lock().map_or(true, |ledger| ledger.has_unsettled())
        || services
            .packages
            .as_ref()
            .is_some_and(|packages| packages.has_active_run().unwrap_or(true));
    let report =
        tokio::task::spawn_blocking(move || app.installer_step(&params, unsettled)).await??;
    append_core_log("installer.exit", report.clone());
    Ok(report)
}

/// Main is quitting. The execution store records the normal exit first, since that decides how
/// the next start checks it; then `aura.db` writes its log back and marks a run owed before the
/// next start when one is. Whether the normal exit was recorded.
pub(crate) fn prepare_exit(services: &RuntimeServices) -> bool {
    let marked = services.broker.prepare_exit().unwrap_or(false);
    let exit = match services.persistence.prepare_exit() {
        Ok(exit) => json!(exit),
        Err(error) => json!({ "error": error.to_string() }),
    };
    append_core_log("aura_db_exit", exit);
    marked
}
