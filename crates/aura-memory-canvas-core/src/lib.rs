#![forbid(unsafe_code)]

mod candidate;
mod evidence;
pub mod geometry;
pub mod layout;
mod projection;
mod relation;
pub use relation::recommend_revision;
mod segments;
mod types;

pub use candidate::{CandidateWork, MAX_CANDIDATES, MAX_DISTANCES, MAX_LOOKUPS, MAX_POSTINGS};
pub use projection::{Batch, OWNER_BATCH, Projection};
pub use types::*;

#[cfg(test)]
mod probes;
#[cfg(test)]
mod tests;
