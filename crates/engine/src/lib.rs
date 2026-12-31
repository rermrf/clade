//! Deterministic, single-run simulation. No clock, storage or provider handles.
#![forbid(unsafe_code)]

mod contract;
pub mod delivery;
pub mod device;
pub mod fixed;
pub mod legacy;
pub mod project;
mod replay;
pub mod sections;
mod transition;
pub mod workflow;

pub use contract::*;
pub use replay::{Decision, Intent, Outcome, Report, replay};
pub use transition::{Command, Phase, Refusal, Stop};
