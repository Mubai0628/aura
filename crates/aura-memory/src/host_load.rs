//! One definition of host resource pressure for memory operations.
use aura_windows_platform::{CpuLoad, PhysicalMemory, physical_memory};
const MIB: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Pressure {
    Low,
    Elevated,
    High,
}

impl Pressure {
    pub(crate) fn from_sample(busy: Option<u8>, memory: Option<PhysicalMemory>) -> Self {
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

pub(crate) struct Host {
    cpu: Option<CpuLoad>,
}
impl Host {
    pub(crate) fn new() -> Self {
        Self { cpu: None }
    }
    pub(crate) fn sample(&mut self) -> Pressure {
        // The first read establishes a baseline, so start with a small batch.
        let busy = self.cpu.as_mut().and_then(|sampler| sampler.busy_percent().ok());
        if busy.is_none() {
            self.cpu = CpuLoad::start().ok();
        }
        Pressure::from_sample(busy, physical_memory().ok())
    }
}
