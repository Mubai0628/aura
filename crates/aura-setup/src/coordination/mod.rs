//! Only the interactive setup may negotiate closing the installed desktop.
mod bridge;
mod identity;
mod preflight;
mod request;
mod wire;

pub use bridge::run_bridge;
#[cfg(test)]
pub(crate) use bridge::run_for as run_test_bridge;
pub(crate) use preflight::{preflight, released};
pub(crate) use request::{Meeting, Summary};
