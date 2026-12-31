//! Summaries contain only ciphertext sizes and scoped identifiers. Rendering or
//! cleaning a project must not expand its version history into plaintext.
mod apply;
mod classify;
mod inventory;
mod report;
#[cfg(test)]
mod tests;
use super::*;
use crate::{
    legacy, policy,
    vault::{self, Vault},
};
use aura_agent_domain::{
    CheckpointAction, CheckpointActivity, CheckpointCommand, CheckpointItem, CheckpointPolicy,
    CheckpointQuery, CheckpointReport, CheckpointResult, CheckpointScope, CheckpointStatus,
    CheckpointUsage,
};
use aura_workspace_domain::WorkspaceSessionProjection;
use std::collections::{BTreeMap, BTreeSet};

type Attempt = (SessionId, TurnTaskId);
type Task = (SessionId, EventId);

#[derive(Default)]
struct AttemptUsage {
    workspace: Option<WorkspaceId>,
    latest: (u64, i64),
    receipts: Vec<String>,
    legacy: Vec<usize>,
    bytes: u64,
    unsettled: bool,
}

pub struct Inventory {
    root: PathBuf,
    generation: Option<i64>,
    legacy: Vec<legacy::Entry>,
    policy: CheckpointPolicy,
    bytes: u64,
    charge: u64,
    receipt_data: BTreeMap<Attempt, AttemptUsage>,
    shared: Vec<(u64, Vec<Attempt>)>,
    pins: BTreeSet<Task>,
}

struct Point {
    turn: TurnTaskId,
    workspace: WorkspaceId,
    latest: (u64, i64),
    receipts: Vec<String>,
    legacy: Vec<usize>,
    bytes: u64,
    status: CheckpointStatus,
    pinned: bool,
}

impl Point {
    fn eligible(&self) -> bool {
        matches!(self.status, CheckpointStatus::Expired | CheckpointStatus::Pressure)
    }
}

pub struct Plan {
    inventory: Inventory,
    points: BTreeMap<Task, Point>,
    labels: WorkspaceSessionProjection,
    policy: CheckpointPolicy,
    revision: String,
}

impl Inventory {
    pub fn attempts(&self) -> Vec<Attempt> {
        self.receipt_data.keys().copied().collect()
    }
    pub fn plan(
        self,
        labels: WorkspaceSessionProjection,
        activity: &[CheckpointActivity],
        simulate: Option<CheckpointPolicy>,
    ) -> Result<Plan> {
        self.at(labels, activity, simulate, policy::now())
    }
}

impl Plan {
    pub fn overview(&self, query: &CheckpointQuery) -> Result<CheckpointReport> {
        self.page(query)
    }

    pub fn execute(self, command: CheckpointCommand) -> Result<CheckpointResult> {
        ensure!(command.expected_revision == self.revision, "checkpoint.stale");
        self.apply(command.change, usize::MAX)
    }

    pub fn sweep(self, batch: usize) -> Result<CheckpointResult> {
        ensure!(self.policy == self.inventory.policy && batch > 0, "checkpoint.invalid_sweep");
        self.apply(CheckpointAction::Clean, batch)
    }
}
