//! Old execution records yield the writer between verified storage batches. A Store still being
//! checked waits: the check's reader would keep the log from being written back while the
//! conversion fills it, and a Store found damaged is not rewritten.
use aura_core_base::append_core_log;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult, open_reader};
use aura_persistence_v2::{V2Store, model::conversion::Batch};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, TryLockError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const YIELD: Duration = Duration::from_millis(8);
const CHECK_POLL: Duration = Duration::from_millis(500);

/// Whether the Store is sound; `None` while a check runs or is owed.
type Verdict = Arc<dyn Fn() -> Option<bool> + Send + Sync>;

pub(super) struct Conversion {
    database: PathBuf,
    verdict: Verdict,
    started: AtomicBool,
    stop: Arc<AtomicBool>,
}

impl Conversion {
    pub(super) fn new(database: PathBuf, verdict: Verdict) -> Self {
        Self {
            database,
            verdict,
            started: AtomicBool::new(false),
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(super) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub(super) fn start(&self, store: &Arc<Mutex<V2Store>>) {
        if stopping(&self.stop) || self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        let database = self.database.clone();
        let store = Arc::downgrade(store);
        let stop = Arc::clone(&self.stop);
        let verdict = Arc::clone(&self.verdict);
        if std::thread::Builder::new()
            .name("aura-model-storage".into())
            .spawn(move || {
                if !found_sound(&verdict, &stop, CHECK_POLL) {
                    return;
                }
                let background = aura_windows_platform::enter_background_mode();
                let began = Instant::now();
                let mut work = Progress::default();
                let result = convert(&database, &store, &stop, &mut work);
                if work.batches > 0 || result.is_err() {
                    append_core_log(
                        "model_storage_conversion",
                        json!({
                            "background":background,
                            "elapsed_ms":began.elapsed().as_millis() as u64,
                            "batches":work.batches,
                            "converted":work.converted,
                            "retained_inline":work.retained_inline,
                            "already_changed":work.already_changed,
                            "max_writer_ms":work.max_writer_ms,
                            "done":work.done,
                            "stopping":stopping(&stop),
                            "failed":result.is_err() && !stopping(&stop),
                        }),
                    );
                }
            })
            .is_err()
        {
            self.started.store(false, Ordering::Release);
            append_core_log(
                "model_storage_conversion_unavailable",
                json!({ "scope": "execution_store" }),
            );
        }
    }
}

impl Drop for Conversion {
    fn drop(&mut self) {
        self.stop();
    }
}

fn stopping(stop: &AtomicBool) -> bool {
    stop.load(Ordering::Acquire)
}

fn found_sound(verdict: &Verdict, stop: &AtomicBool, poll: Duration) -> bool {
    while !stopping(stop) {
        if let Some(sound) = verdict() {
            return sound;
        }
        std::thread::sleep(poll);
    }
    false
}

#[derive(Default)]
struct Progress {
    batches: usize,
    converted: usize,
    retained_inline: usize,
    already_changed: usize,
    max_writer_ms: u64,
    done: bool,
}

fn convert(
    database: &Path,
    owner: &Weak<Mutex<V2Store>>,
    stop: &Arc<AtomicBool>,
    work: &mut Progress,
) -> StoreResult<()> {
    if stopping(stop) {
        return Ok(());
    }
    let reader = open_reader(database)?;
    let exiting = Arc::clone(stop);
    reader.progress_handler(1000, Some(move || stopping(&exiting)))?;
    while !stopping(stop) {
        let Some(batch) = Batch::prepare(&reader)? else { break };
        let Some(owner) = owner.upgrade() else { break };
        // A request may be waiting for the lock this holds.
        aura_windows_platform::leave_background_mode();
        let some = loop {
            if stopping(stop) {
                break None;
            }
            match owner.try_lock() {
                Ok(store) => break Some(store),
                Err(TryLockError::WouldBlock) => std::thread::sleep(YIELD),
                Err(TryLockError::Poisoned(_)) => return Err(Error::Invalid("broker store lock")),
            }
        };
        if let Some(mut store) = some
            && !stopping(stop)
        {
            let started = Instant::now();
            let report = batch.apply(&mut store)?;
            drop(store);
            work.max_writer_ms = work.max_writer_ms.max(started.elapsed().as_millis() as u64);
            work.batches += 1;
            work.converted += report.converted;
            work.retained_inline += report.retained_inline;
            work.already_changed += report.already_changed;
            work.done = report.done;
            if report.retained_inline > 0 {
                append_core_log(
                    "model_storage_conversion_retained_inline",
                    json!({ "count": report.retained_inline }),
                );
            }
        }
        if work.done {
            break;
        }
        let _ = aura_windows_platform::enter_background_mode();
        std::thread::sleep(YIELD);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn a_store_is_converted_only_once_its_check_found_it_sound() {
        for sound in [true, false] {
            let asked = Arc::new(AtomicUsize::new(0));
            let count = Arc::clone(&asked);
            let verdict: Verdict =
                Arc::new(move || (count.fetch_add(1, Ordering::AcqRel) == 2).then_some(sound));
            assert_eq!(found_sound(&verdict, &AtomicBool::new(false), Duration::ZERO), sound);
            assert_eq!(asked.load(Ordering::Acquire), 3, "waited for the check");
        }
        let running: Verdict = Arc::new(|| None);
        assert!(!found_sound(&running, &AtomicBool::new(true), Duration::ZERO), "Core is exiting");
    }
}
