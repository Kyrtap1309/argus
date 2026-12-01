//! Radar and optical sensor models: detection, noise and biases.
//!
//! The sensors here are geometric: they decide visibility from the
//! station–target geometry, the limits of
//! [`argus_core::scenario::SensorLimits`] and, for optical sensors, the
//! lighting. All implement [`argus_core::sensor::Sensor`].

// Libraries report through return values; only the binaries print.
#![warn(clippy::print_stdout, clippy::print_stderr)]

mod any;
mod fov;
mod optical;
mod radar;

use argus_astro::AstroError;
use argus_core::scenario::SensorSpecProblem;
use argus_core::sensor::SensorId;

pub use any::AnySensor;
pub use optical::Optical;
pub use radar::Radar;

/// An error building a sensor.
#[derive(Debug, thiserror::Error)]
pub enum SensorError {
    /// A parameter is out of range or the limits leave nothing visible
    /// ([`argus_core::scenario::SensorLimits::validate`]). The message does
    /// not repeat the sensor id; a caller that reports the error names it.
    #[error("{}", joined(.problems))]
    InvalidParameter {
        /// The sensor.
        sensor: SensorId,
        /// What is wrong, at least one thing.
        problems: Vec<SensorSpecProblem>,
    },
    /// The station position could not be computed.
    #[error(transparent)]
    Astro(#[from] AstroError),
}

/// `problems`, separated by semicolons.
fn joined(problems: &[SensorSpecProblem]) -> String {
    problems
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}
