//! Adapters over ANISE, hifitime and sgp4; force models; propagator.

// Libraries report through return values; only the binaries print.
#![warn(clippy::print_stdout, clippy::print_stderr)]

mod env;
mod error;
mod frames;
pub mod numerical;
pub mod passes;
mod population;
mod sgp4;
mod site;
mod visibility;

pub use self::sgp4::Sgp4;
pub use env::Environment;
pub use error::AstroError;
pub use frames::AniseFrame;
pub use numerical::{in_earth_shadow, in_earth_shadow_unit};
pub use population::{
    EngineConfig, LEO_MIN_REV_PER_DAY, PopObject, Population, SampleSteps, WindowOutput,
    WindowStats,
};
pub use site::{Look, Site};
pub use visibility::SiteGeometry;
