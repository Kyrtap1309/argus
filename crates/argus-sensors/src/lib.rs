//! Radar and optical sensor models: detection, noise and biases.
//!
//! The sensors here are geometric: they decide visibility from the
//! station–target geometry, the field of regard and, for optical sensors,
//! the lighting. All implement [`argus_core::sensor::Sensor`].

// Libraries report through return values; only the binaries print.
#![warn(clippy::print_stdout, clippy::print_stderr)]

mod any;
mod fov;
mod optical;
mod radar;

use argus_astro::AstroError;
use argus_core::sensor::SensorId;
use argus_core::units::Km;

pub use any::AnySensor;
pub use fov::FieldOfRegard;
pub use optical::Optical;
pub use radar::Radar;

/// The maximum range of a sensor with no range limit.
pub const NO_RANGE_LIMIT: Km = Km(f64::INFINITY);

/// An error building a sensor.
#[derive(Debug, thiserror::Error)]
pub enum SensorError {
    /// A parameter is out of range or the limits leave nothing visible
    /// ([`argus_core::scenario::SensorLimits::validate`]). The message does
    /// not repeat the sensor id; a caller that reports the error names it.
    #[error("{message}")]
    InvalidParameter {
        /// The sensor.
        sensor: SensorId,
        /// What is wrong.
        message: String,
    },
    /// The station position could not be computed.
    #[error(transparent)]
    Astro(#[from] AstroError),
}
