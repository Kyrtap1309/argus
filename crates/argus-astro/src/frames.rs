//! The mapping from the typed frame markers of `argus-core` to ANISE frames.

use anise::constants::frames::{EARTH_ITRF93, EARTH_TEME_LEGACY_FRAME, GCRF};
use argus_core::frame::{Frame, Gcrf, Itrf, Teme};

/// A frame marker that ANISE can transform states in and out of.
pub trait AniseFrame: Frame {
    /// The ANISE frame this marker stands for.
    fn frame() -> anise::prelude::Frame;
}

impl AniseFrame for Teme {
    /// The legacy (IAU 1976/1980) TEME that SGP4 outputs in.
    fn frame() -> anise::prelude::Frame {
        EARTH_TEME_LEGACY_FRAME
    }
}

impl AniseFrame for Gcrf {
    fn frame() -> anise::prelude::Frame {
        GCRF
    }
}

impl AniseFrame for Itrf {
    fn frame() -> anise::prelude::Frame {
        EARTH_ITRF93
    }
}
