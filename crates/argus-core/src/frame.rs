//! Reference-frame markers used to tag states at the type level.

mod sealed {
    /// Prevents implementations of [`super::Frame`] outside this crate.
    pub trait Sealed {}
}

/// A reference frame. Sealed: only the markers in this module implement it.
pub trait Frame: sealed::Sealed + 'static + Send + Sync {
    /// The frame's conventional name.
    const NAME: &'static str;
}

/// True Equator, Mean Equinox: the frame SGP4 outputs states in.
#[derive(Debug)]
pub enum Teme {}

/// Geocentric Celestial Reference Frame.
#[derive(Debug)]
pub enum Gcrf {}

/// International Terrestrial Reference Frame (ITRF93 realisation), Earth-fixed.
#[derive(Debug)]
pub enum Itrf {}

impl sealed::Sealed for Teme {}
impl sealed::Sealed for Gcrf {}
impl sealed::Sealed for Itrf {}

impl Frame for Teme {
    const NAME: &'static str = "TEME";
}

impl Frame for Gcrf {
    const NAME: &'static str = "GCRF";
}

impl Frame for Itrf {
    const NAME: &'static str = "ITRF93";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_names() {
        assert_eq!(Teme::NAME, "TEME");
        assert_eq!(Gcrf::NAME, "GCRF");
        assert_eq!(Itrf::NAME, "ITRF93");
    }
}
