use crate::{
    EmbeddingBatch, EmbeddingError, EmbeddingGuard, EmbeddingInput, EmbeddingSource, validate_batch,
};
use std::sync::{Condvar, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Query,
    Background,
}

#[derive(Default)]
pub struct EmbeddingScheduler {
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    busy: bool,
    waiting_queries: usize,
}

impl EmbeddingScheduler {
    pub fn encode(
        &self,
        source: &dyn EmbeddingSource,
        inputs: &[EmbeddingInput<'_>],
        priority: Priority,
    ) -> Result<EmbeddingBatch, EmbeddingError> {
        self.encode_checked(source, inputs, priority, || true)
    }

    pub fn encode_checked(
        &self,
        source: &dyn EmbeddingSource,
        inputs: &[EmbeddingInput<'_>],
        priority: Priority,
        is_current: impl FnOnce() -> bool,
    ) -> Result<EmbeddingBatch, EmbeddingError> {
        let _permit = self.acquire(priority);
        if !is_current() {
            return Err(EmbeddingError::SelectionChanged);
        }
        let batch = source.encode(inputs)?;
        validate_batch(source.space(), inputs, &batch)?;
        Ok(batch)
    }

    pub fn encode_guarded(
        &self,
        source: &dyn EmbeddingSource,
        inputs: &[EmbeddingInput<'_>],
        priority: Priority,
        guard: EmbeddingGuard,
    ) -> Result<EmbeddingBatch, EmbeddingError> {
        let _permit = self.acquire(priority);
        let batch = source.encode_guarded(inputs, guard)?;
        validate_batch(source.space(), inputs, &batch)?;
        Ok(batch)
    }

    fn acquire(&self, priority: Priority) -> Permit<'_> {
        let query = priority == Priority::Query;
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.waiting_queries += usize::from(query);
        let mut state = self
            .wake
            .wait_while(state, |state| state.busy || (!query && state.waiting_queries != 0))
            .unwrap_or_else(|e| e.into_inner());
        state.waiting_queries -= usize::from(query);
        state.busy = true;
        drop(state);
        Permit(self)
    }
}

struct Permit<'a>(&'a EmbeddingScheduler);

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner()).busy = false;
        self.0.wake.notify_all();
    }
}
