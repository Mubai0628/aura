//! A temporary admission barrier for an authenticated installer. It never writes an inbox pause,
//! cancels a run, approves an operation, or claims a user message.
use super::AgentApplication;
use anyhow::{Result, ensure};
use aura_agent_domain::AgentRunState;
use aura_domain_common::SessionId;
use aura_persistence_v2::agent::{inbox, recovery, turns};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

#[derive(Default)]
struct State {
    owner: Option<String>,
    sealed: bool,
    committed: bool,
    writers: usize,
    deferred: BTreeSet<SessionId>,
    cancelled: VecDeque<String>,
}

#[derive(Clone, Default)]
pub struct ExitGate(Arc<Mutex<State>>);

/// Count a real handler for its whole lifetime, including synchronous replies.
pub struct Permit(ExitGate);

impl Drop for Permit {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.lock() {
            state.writers -= 1;
        }
    }
}

impl ExitGate {
    fn lock(&self) -> Result<MutexGuard<'_, State>> {
        self.0.lock().map_err(|_| anyhow::anyhow!("installer.gate_lock"))
    }

    #[must_use]
    pub fn committed(&self) -> bool {
        self.lock().is_ok_and(|state| state.committed)
    }

    fn take(&self, state: &mut State) -> Permit {
        state.writers += 1;
        Permit(self.clone())
    }

    /// Keep viewing, saving settings and stopping work available until the last window votes.
    pub fn write(&self, method: &str) -> Result<Option<Permit>> {
        let mut state = self.lock()?;
        let starts_work = matches!(
            method,
            "agent.start"
                | "agent.submit"
                | "agent.continue"
                | "agent.changes.restore"
                | "agent.init.start"
                | "agent.compaction.start"
                | "agent.compaction.request"
                | "agent.task_brief.boundary"
                | "agent.task_brief.reopen"
                | "agent.team.profile.preview"
                | "agent.session.branch"
                | "agent.related.start"
                | "agent.plugin_session.run"
                | "agent.plugin_session.send"
                | "terminal.user.open"
                | "storage.move.request"
                | "storage.move.withdraw"
        );
        if state.sealed || (state.owner.is_some() && starts_work) {
            return Ok(None);
        }
        Ok(Some(self.take(&mut state)))
    }

    pub(super) fn scheduling(&self, session: Option<SessionId>) -> Result<Option<Permit>> {
        let mut state = self.lock()?;
        if state.owner.is_some() {
            if let Some(session) = session {
                state.deferred.insert(session);
            }
            return Ok(None);
        }
        Ok(Some(self.take(&mut state)))
    }

    fn begin(&self, id: &str) -> Result<bool> {
        let mut state = self.lock()?;
        if state.owner.as_deref() == Some(id) {
            return Ok(false);
        }
        ensure!(
            state.owner.is_none() && !state.cancelled.iter().any(|old| old == id),
            "installer.stale"
        );
        state.owner = Some(id.to_owned());
        Ok(true)
    }

    fn cancel(&self, id: &str) -> Result<BTreeSet<SessionId>> {
        let mut state = self.lock()?;
        if state.committed || state.cancelled.iter().any(|previous| previous == id) {
            return Ok(BTreeSet::new());
        }
        if state.cancelled.len() == 64 {
            state.cancelled.pop_front();
        }
        state.cancelled.push_back(id.to_owned());
        if state.owner.as_deref() != Some(id) {
            return Ok(BTreeSet::new());
        }
        state.owner = None;
        state.sealed = false;
        Ok(std::mem::take(&mut state.deferred))
    }
}

fn report(result: &str, work: usize, waiting: usize) -> Value {
    json!({"result":result, "work":work.to_string(), "waiting":waiting.to_string()})
}

impl AgentApplication {
    fn resume_installer(self: &Arc<Self>, id: &str) -> Result<()> {
        for session in self.installer.cancel(id)? {
            let agent = self.clone();
            tokio::spawn(async move {
                if agent.schedule_inbox(session).await.is_err() {
                    aura_core_base::append_core_log(
                        "installer.inbox_unavailable",
                        json!({"session":session}),
                    );
                }
            });
        }
        Ok(())
    }

    /// Only the authenticated Main channel can send these steps. The profile and the database
    /// never receive the temporary lease. The deadline also covers a lost connection to Main.
    pub fn installer_step(self: &Arc<Self>, params: &Value, unsettled: bool) -> Result<Value> {
        let step = params["step"].as_str().unwrap_or_default();
        let id = params["id"].as_str().unwrap_or_default();
        ensure!(
            params.as_object().is_some_and(|map| map.len() == 2)
                && id.len() == 32
                && id.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "installer.invalid_request"
        );
        match step {
            "begin" => {
                if self.installer.begin(id)? {
                    let agent = Arc::downgrade(self);
                    let id = id.to_owned();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(130)).await;
                        if let Some(app) = agent.upgrade() {
                            let _ = app.resume_installer(&id);
                        }
                    });
                }
                return Ok(report("ok", 0, 0));
            }
            "abort" => {
                self.resume_installer(id)?;
                return Ok(report("ok", 0, 0));
            }
            "inspect" => {}
            "seal" | "commit" => {
                let mut state = self.installer.lock()?;
                ensure!(state.owner.as_deref() == Some(id), "installer.stale");
                ensure!(step != "commit" || state.sealed, "installer.not_prepared");
                if state.committed {
                    return Ok(report("ok", 0, 0));
                }
                if unsettled || state.writers != 0 {
                    return Ok(report("busy", 1, 0));
                }
                state.sealed = true;
            }
            _ => anyhow::bail!("installer.unknown_step"),
        }

        let mut work = 0;
        let mut waiting = 0;
        {
            let journal = self.execution.journal.lock()?;
            let db = journal.database.connection();
            for id in recovery::active_runs(db)? {
                match turns::load_run(db, id)?.state {
                    AgentRunState::AwaitingApproval { .. }
                    | AgentRunState::AwaitingQuery { .. }
                    | AgentRunState::AwaitingContextRemediation { .. } => waiting += 1,
                    _ => work += 1,
                }
            }
            waiting += inbox::pending_sessions(db)?.len();
        }
        work = work.max(self.supervisor.active_runs().len());
        let processes = self.commands.compat.has_live_processes()?;
        if step == "inspect" {
            return Ok(report("ok", work + usize::from(processes), waiting));
        }
        if processes {
            return Ok(report("process", work, waiting));
        }
        if work > 0 {
            return Ok(report("busy", work, waiting));
        }
        let mut state = self.installer.lock()?;
        ensure!(state.sealed && state.owner.as_deref() == Some(id), "installer.stale");
        if step == "commit" && !state.committed {
            if !self.execution.persistence.prepare_exit()?.log_emptied
                || !self.execution.journal.prepare_exit()?
            {
                return Ok(report("busy", 0, waiting));
            }
            state.committed = true;
        }
        Ok(report("ok", 0, waiting))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_exit_keeps_claims_and_rejects_foreign_release_or_replay() -> Result<()> {
        let gate = ExitGate::default();
        let write = gate.write("session.create")?.expect("admitted");
        let id = "a".repeat(32);
        assert!(gate.begin(&id)?);
        assert!(!gate.begin(&id)?);
        assert!(gate.write("agent.submit")?.is_none());
        assert!(gate.write("agent.stop")?.is_some());
        let deferred = SessionId::new();
        assert!(gate.scheduling(Some(deferred))?.is_none());
        assert!(gate.cancel("other")?.is_empty());
        assert!(gate.begin("other").is_err());
        assert_eq!(gate.lock()?.writers, 1);
        drop(write);
        assert_eq!(gate.cancel(&id)?, BTreeSet::from([deferred]));
        assert!(gate.begin(&id).is_err());
        assert!(gate.write("agent.submit")?.is_some());
        Ok(())
    }
}
