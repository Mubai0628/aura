//! In-memory live retry state for running turns waiting on transient network/provider recovery.
//!
//! Kept outside SQLite because retry countdowns are ephemeral UI progress; cleared when the first
//! model event arrives, the step finishes, or the turn exits.
use aura_domain_common::TurnTaskId;
use aura_projection_contract::AgentModelRetryingView;
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

type Turns = BTreeMap<TurnTaskId, AgentModelRetryingView>;
static LIVE: Mutex<Turns> = Mutex::new(BTreeMap::new());

fn live() -> MutexGuard<'static, Turns> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn set(turn_id: TurnTaskId, state: AgentModelRetryingView) {
    live().insert(turn_id, state);
}

pub(super) fn clear(turn_id: TurnTaskId) {
    live().remove(&turn_id);
}

pub(super) fn snapshot() -> BTreeMap<TurnTaskId, AgentModelRetryingView> {
    live().clone()
}

/// Clears a turn's live retry state when the owning scope exits.
pub(super) struct Forget(pub(super) TurnTaskId);

impl Drop for Forget {
    fn drop(&mut self) {
        clear(self.0);
    }
}
