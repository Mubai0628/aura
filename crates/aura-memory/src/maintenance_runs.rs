//! Run metadata survives a disposable SQLite cache, but pending work is never replayed.
use crate::*;
use aura_domain_common::{
    ContentHash, ContentHashAlgorithm, RuntimeInstanceId, SessionId, TurnTaskId, UtcTimestamp,
    WorkspacePath,
};
use aura_fs_tools::vault::VaultChange;
use std::{collections::BTreeSet, path::Path};

/// Runs kept on disk per project Vault; the settings view lists the newest 100.
const KEPT_RUNS: usize = 200;
/// Pruning starts above this, so it runs once per fifty new runs, not every time.
const PRUNE_ABOVE: usize = 250;

impl crate::audit::AuditLog {
    fn run(&self, id: &str) -> MemoryResult<Option<MemoryMaintenanceRun>> {
        ContentHash::new(ContentHashAlgorithm::Blake3, id)
            .map_err(|_| MemoryError::Invalid("run identity"))?;
        let path = WorkspacePath::parse(format!("maintenance/{id}.json"))
            .map_err(|_| MemoryError::Invalid("run path"))?;
        let Some(read) = self.read_optional(&path)? else { return Ok(None) };
        let run: MemoryMaintenanceRun = serde_json::from_slice(&read.bytes)
            .map_err(|_| MemoryError::Invalid("run metadata"))?;
        if run.run_id != id {
            return Err(MemoryError::Invalid("run metadata identity"));
        }
        Ok(Some(run))
    }
    fn save_run(
        &self,
        run: &MemoryMaintenanceRun,
        sources: Option<&ArchiveRunSources>,
    ) -> MemoryResult<()> {
        if run.input_tokens > i64::MAX as u64 || run.output_tokens > i64::MAX as u64 {
            return Err(MemoryError::Invalid("maintenance usage overflow"));
        }
        ContentHash::new(ContentHashAlgorithm::Blake3, run.run_id.clone())
            .map_err(|_| MemoryError::Invalid("maintenance run identity"))?;
        if run.reason.as_ref().is_some_and(|r| r.len() > 2000) {
            return Err(MemoryError::Invalid("maintenance reason bound"));
        }
        let path = WorkspacePath::parse(format!("maintenance/{}.json", run.run_id))
            .map_err(|_| MemoryError::Invalid("run path"))?;
        let mut changes = vec![VaultChange {
            expected_hash: self.read_optional(&path)?.map(|read| read.hash),
            path,
            bytes: Some(serde_json::to_vec(run).map_err(|_| MemoryError::Invalid("run metadata"))?),
        }];
        if let Some(sources) = sources {
            let path = sources_path(&run.run_id)?;
            let bytes =
                serde_json::to_vec(sources).map_err(|_| MemoryError::Invalid("archive sources"))?;
            let old = self.read_optional(&path)?;
            if !old.as_ref().is_some_and(|read| read.bytes == bytes) {
                changes.insert(
                    0,
                    VaultChange {
                        path,
                        expected_hash: old.map(|read| read.hash),
                        bytes: Some(bytes),
                    },
                );
            }
        }
        self.fs.apply(&changes)?;
        Ok(())
    }
    fn delete_run(&self, id: &str) -> MemoryResult<()> {
        let path = WorkspacePath::parse(format!("maintenance/{id}.json"))
            .map_err(|_| MemoryError::Invalid("run path"))?;
        let read = self.fs.read(&path)?;
        let mut changes = vec![VaultChange { path, expected_hash: Some(read.hash), bytes: None }];
        let path = sources_path(id)?;
        if let Some(read) = self.read_optional(&path)? {
            changes.push(VaultChange { path, expected_hash: Some(read.hash), bytes: None });
        }
        self.fs.apply(&changes)?;
        Ok(())
    }
    /// Every run file; only a rebuild reads them all.
    pub fn runs(&self) -> MemoryResult<Vec<MemoryMaintenanceRun>> {
        let root = self.fs.root().join("maintenance");
        if !root.try_exists()? {
            return Ok(vec![]);
        }
        let mut runs = vec![];
        for item in std::fs::read_dir(root)? {
            let item = item?;
            if item.path().extension().is_none_or(|e| e != "json") {
                continue;
            }
            if runs.len() >= 10000 {
                return Err(MemoryError::Invalid("maintenance history bound"));
            }
            let path =
                WorkspacePath::parse(format!("maintenance/{}", item.file_name().to_string_lossy()))
                    .map_err(|_| MemoryError::Invalid("run path"))?;
            let run: MemoryMaintenanceRun = serde_json::from_slice(&self.fs.read(&path)?.bytes)
                .map_err(|_| MemoryError::Invalid("run metadata"))?;
            if Path::new(path.as_str())
                .file_stem()
                .is_none_or(|stem| stem.to_string_lossy() != run.run_id)
            {
                return Err(MemoryError::Invalid("run metadata identity"));
            }
            runs.push(run);
        }
        runs.sort_by_key(|run| std::cmp::Reverse(run.started_at));
        Ok(runs)
    }
}

fn sources_path(id: &str) -> MemoryResult<WorkspacePath> {
    WorkspacePath::parse(format!("maintenance/sources/{id}.json"))
        .map_err(|_| MemoryError::Invalid("archive sources path"))
}

impl Vault {
    pub fn maintenance_run(&self, id: &str) -> MemoryResult<Option<MemoryMaintenanceRun>> {
        self.lock().audit.run(id)
    }
    pub fn record_maintenance_run(&self, run: &MemoryMaintenanceRun) -> MemoryResult<()> {
        let mut state = self.lock();
        let old = state.audit.run(&run.run_id)?;
        if let Some(old) = &old {
            if serde_json::to_value(old).map_err(|_| MemoryError::Invalid("run metadata"))?
                == serde_json::to_value(run).map_err(|_| MemoryError::Invalid("run metadata"))?
            {
                return Ok(());
            }
            if old.runtime_instance_id != run.runtime_instance_id
                || old.session_id != run.session_id
                || old.turn_id != run.turn_id
                || !matches!(
                    old.state,
                    MemoryMaintenanceState::Queued | MemoryMaintenanceState::Running
                )
                || (old.state == MemoryMaintenanceState::Running
                    && run.state == MemoryMaintenanceState::Queued)
            {
                return Err(MemoryError::Invalid("maintenance run cannot regress or replay"));
            }
        }
        save_run(&mut state, run, None, old.is_none())
    }

    pub fn begin_maintenance_run(
        &self,
        run: &MemoryMaintenanceRun,
        sources: Option<&ArchiveRunSources>,
    ) -> MemoryResult<bool> {
        let mut state = self.lock();
        let mut old = state.audit.run(&run.run_id)?;
        if let Some(old) = old.as_mut() {
            interrupt(&mut state, run.runtime_instance_id, old)?;
            if sources.is_none()
                || old.session_id != run.session_id
                || old.turn_id.is_some()
                || matches!(
                    old.state,
                    MemoryMaintenanceState::Queued
                        | MemoryMaintenanceState::Running
                        | MemoryMaintenanceState::Completed
                )
                || (old.state == MemoryMaintenanceState::Skipped
                    && run.state == MemoryMaintenanceState::Skipped
                    && old.reason == run.reason)
            {
                return Ok(false);
            }
        }
        save_run(&mut state, run, sources, old.is_none())?;
        Ok(true)
    }
    /// The newest runs. Unfinished runs of an earlier process are settled as
    /// interrupted here and never resumed.
    pub fn maintenance_runs(
        &self,
        runtime: RuntimeInstanceId,
    ) -> MemoryResult<Vec<MemoryMaintenanceRun>> {
        let mut state = self.lock();
        let mut runs = settled_runs(&mut state, runtime)?;
        runs.truncate(100);
        Ok(runs)
    }

    pub fn known_organized_turns(
        &self,
        session: SessionId,
        runtime: RuntimeInstanceId,
    ) -> MemoryResult<BTreeSet<TurnTaskId>> {
        let mut ids: BTreeSet<_> = self.organized_turns(session)?.into_keys().collect();
        // Completed run receipts also cover successful work from before the turn table existed.
        ids.extend(
            settled_runs(&mut self.lock(), runtime)?
                .into_iter()
                .filter(|run| {
                    run.session_id == session && run.state == MemoryMaintenanceState::Completed
                })
                .filter_map(|run| run.turn_id?.parse::<TurnTaskId>().ok()),
        );
        Ok(ids)
    }
}

fn settled_runs(
    state: &mut crate::vault::VaultState,
    runtime: RuntimeInstanceId,
) -> MemoryResult<Vec<MemoryMaintenanceRun>> {
    let mut runs = state.index.maintenance_runs()?;
    for run in &mut runs {
        interrupt(state, runtime, run)?;
    }
    Ok(runs)
}

fn interrupt(
    state: &mut crate::vault::VaultState,
    runtime: RuntimeInstanceId,
    run: &mut MemoryMaintenanceRun,
) -> MemoryResult<()> {
    if run.runtime_instance_id != runtime && !crate::maintenance_log::finished(run.state) {
        run.state = MemoryMaintenanceState::Interrupted;
        run.reason = Some("已中断；重启后不自动重放".into());
        run.finished_at = Some(UtcTimestamp::now());
        save_run(state, run, None, false)?;
    }
    Ok(())
}

fn save_run(
    state: &mut crate::vault::VaultState,
    run: &MemoryMaintenanceRun,
    sources: Option<&ArchiveRunSources>,
    new: bool,
) -> MemoryResult<()> {
    state.audit.save_run(run, sources)?;
    state.index.upsert_maintenance_run(run)?;
    if crate::maintenance_log::finished(run.state) {
        let _ = crate::maintenance_log::append(state.audit.fs.root(), run);
    }
    if new {
        let _ = prune(state);
    }
    Ok(())
}

/// Above the bound, remove the oldest finished runs down to `KEPT_RUNS`. Queued
/// or running runs are never removed here.
fn prune(state: &mut crate::vault::VaultState) -> MemoryResult<()> {
    let runs = state.index.maintenance_runs()?;
    if runs.len() <= PRUNE_ABOVE {
        return Ok(());
    }
    let mut removed = vec![];
    for run in runs.iter().skip(KEPT_RUNS) {
        if matches!(run.state, MemoryMaintenanceState::Queued | MemoryMaintenanceState::Running) {
            continue;
        }
        state.audit.delete_run(&run.run_id)?;
        removed.push(run.run_id.clone());
    }
    state.index.delete_maintenance_runs(&removed)?;
    Ok(())
}
