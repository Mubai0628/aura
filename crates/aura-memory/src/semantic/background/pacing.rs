//! Pacing for the existing shared graph and embedding worker. A foreground
//! lookup never waits for a system sample or the background cooldown.
use aura_windows_platform::{CpuLoad, PhysicalMemory, physical_memory};
use std::time::{Duration, Instant};

const SAMPLE: Duration = Duration::from_millis(500);
const COOLDOWN: Duration = Duration::from_millis(250);
const MIB: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Pressure {
    Low,
    Elevated,
    High,
}

impl Pressure {
    pub(super) fn from_sample(busy: Option<u8>, memory: Option<PhysicalMemory>) -> Self {
        let cpu = match busy {
            Some(92..) => Self::High,
            Some(0..=74) => Self::Low,
            _ => Self::Elevated,
        };
        let ram = match memory.filter(|m| m.total > 0 && m.available <= m.total) {
            Some(m) => {
                // Avoid treating a large machine with many free GiB as starved
                // solely because of its percentage. Keep a floor for small hosts.
                let critical = (m.total / 12).clamp(512 * MIB, 1536 * MIB).min(m.total / 4);
                let low = (m.total / 5).clamp(1024 * MIB, 3072 * MIB).min(m.total / 2);
                if m.available < critical {
                    Self::High
                } else if m.available < low {
                    Self::Elevated
                } else {
                    Self::Low
                }
            }
            None => Self::Elevated,
        };
        cpu.max(ram)
    }
}

pub(super) struct Host {
    cpu: Option<CpuLoad>,
}
impl Host {
    pub(super) fn new() -> Self {
        Self { cpu: None }
    }
    pub(super) fn sample(&mut self) -> Pressure {
        // The first read establishes a baseline, so start with a small batch.
        let busy = self.cpu.as_mut().and_then(|sampler| sampler.busy_percent().ok());
        if busy.is_none() {
            self.cpu = CpuLoad::start().ok();
        }
        Pressure::from_sample(busy, physical_memory().ok())
    }
}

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
