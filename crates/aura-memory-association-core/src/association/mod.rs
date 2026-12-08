//! Scores for shared words, segment similarity, association and update hints.

mod chunks;
mod scoring;
mod update;
mod words;

pub use chunks::*;
pub use scoring::*;
pub use update::*;
pub use words::*;

#[cfg(test)]
mod tests;

pub const ALGORITHM_VERSION: u32 = 2;
pub const MAX_CHUNKS_PER_SIDE: usize = 16;
pub const MAX_DIMENSIONS: usize = 8192;
pub const MAX_TERM_INPUTS: usize = 256;
pub const MAX_TARGET_INPUTS: usize = 32;

fn unit(x: f64) -> bool {
    x.is_finite() && (0.0..=1.0).contains(&x)
}
fn valid_thresholds(on: f64, off: f64) -> bool {
    unit(on) && unit(off) && off < on
}

struct Hash64(u64);
impl Hash64 {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }
    fn bytes(&mut self, bytes: &[u8]) {
        self.usize(bytes.len());
        for &b in bytes {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
    fn u64(&mut self, value: u64) {
        for b in value.to_le_bytes() {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
    fn usize(&mut self, value: usize) {
        self.u64(value as u64);
    }
    fn f64(&mut self, value: f64) {
        self.u64(value.to_bits());
    }
    fn finish(self) -> u64 {
        self.0
    }
}
