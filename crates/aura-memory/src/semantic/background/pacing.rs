//! Pacing for the existing shared graph and embedding worker. A foreground
//! lookup never waits for a system sample or the background cooldown.
pub(super) use crate::host_load::{Host, Pressure};
use std::time::{Duration, Instant};

const SAMPLE: Duration = Duration::from_millis(500);
const COOLDOWN: Duration = Duration::from_millis(250);
#[derive(Clone, Copy, Debug)]
pub(in crate::semantic) struct Budget {
    pub(in crate::semantic) notes: usize,
    pub(in crate::semantic) segments: usize,
    until: Option<Instant>,
}
impl Budget {
    // Explicit synchronous reconciliation remains separate from automatic work.
    pub(super) const MANUAL: Self = Self { notes: 64, segments: 256, until: None };

    pub(in crate::semantic) fn spent(self) -> bool {
        self.until.is_some_and(|deadline| Instant::now() >= deadline)
    }
    pub(in crate::semantic) fn remote_limit(self, batch: usize) -> usize {
        if self.until.is_some() { self.segments.min(batch) } else { self.segments }
    }
}

pub(super) struct Pacer {
    pressure: Pressure,
    recovering: Option<Pressure>,
    measure_at: Instant,
    resume_at: Instant,
}

impl Pacer {
    /// Never raise pressure above host-driven pauses. A small positive budget lets
    /// a long gesture make bounded progress, followed by the usual two-sample recovery.
    pub(super) fn interacting(&mut self) {
        if self.pressure < Pressure::High {
            self.pressure = Pressure::Elevated;
            self.recovering = None;
        }
    }

    pub(super) fn new(now: Instant) -> Self {
        Self { pressure: Pressure::Low, recovering: None, measure_at: now, resume_at: now }
    }

    /// A watcher can unpark a sleeping worker at any moment. Recheck the
    /// deadline here so a burst of wakeups cannot spend the same budget twice.
    pub(super) fn next(
        &mut self,
        now: Instant,
        measure: impl FnOnce() -> Pressure,
    ) -> Result<Budget, Duration> {
        if now >= self.measure_at {
            self.measure_at = now + SAMPLE;
            let observed = measure();
            if observed >= self.pressure {
                self.pressure = observed;
                self.recovering = None;
            } else if let Some(previous) = self.recovering.take() {
                // Ease off immediately. Require two fresh observations of
                // headroom before stepping up, using the busier of the two.
                self.pressure = previous.max(observed);
            } else {
                self.recovering = Some(observed);
            }
        }
        if self.pressure == Pressure::High {
            return Err(self.measure_at.saturating_duration_since(now));
        }
        if now < self.resume_at {
            return Err(self.resume_at.duration_since(now));
        }
        let (notes, segments, millis) = match self.pressure {
            Pressure::Low => (64, 64, 100),
            Pressure::Elevated => (4, 8, 25),
            Pressure::High => unreachable!(),
        };
        Ok(Budget { notes, segments, until: Some(now + Duration::from_millis(millis)) })
    }

    pub(super) fn after_work(&mut self, now: Instant, more: bool) -> Duration {
        if self.pressure == Pressure::Elevated {
            self.resume_at = now + COOLDOWN;
            COOLDOWN
        } else if more {
            Duration::ZERO
        } else {
            super::POLL_INTERVAL
        }
    }
}
