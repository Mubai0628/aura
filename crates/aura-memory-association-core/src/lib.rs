//! Deterministic computation for memory association.

pub mod association;
pub mod clustering;
pub mod degree;
pub mod index;
pub mod placement;
pub mod retrieval;
pub mod text;
pub mod weights;

mod config;
mod tiers;

pub use config::{Calibration, FrozenConfig};
pub use tiers::{VisibilityTiers, visibility_tiers};

#[cfg(test)]
mod adoption;
