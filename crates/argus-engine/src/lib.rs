//! Deterministic discrete-event simulation engine.
//!
//! [`build`] turns a scenario and catalog elements into a [`Prepared`]
//! run; [`run`] advances it window by window and hands every [`Event`] to
//! an [`EventSink`] in a total order, returning the [`RunData`].
//!
//! [`RunData`]: argus_core::run::RunData

// Libraries report through return values; only the binaries print.
#![warn(clippy::print_stdout, clippy::print_stderr)]

mod build;
mod event;
mod run;

pub use build::{EngineError, Prepared, build, engine_config, select};
pub use event::{Event, EventQueue, EventSink};
pub use run::{RunStats, run, run_with_stats};
