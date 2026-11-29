//! The loaded ANISE data and the operations that need it.

use std::path::Path;

use anise::constants::frames::{EARTH_ITRF93, EARTH_J2000, GCRF};
use anise::constants::orientations::ITRF93;
use anise::prelude::{Almanac, Frame, Orbit};
use argus_core::Epoch;
use argus_core::frame::Gcrf;
use argus_core::state::State;
use argus_core::units::{Deg, Km, KmPerS};
use nalgebra::Matrix3;

use crate::error::Coverage;
use crate::{AniseFrame, AstroError, Look, Site};

/// The planetary ephemeris, planetary constants and Earth orientation, loaded.
pub struct Environment {
    almanac: Almanac,
    /// `EARTH_ITRF93` with its shape and gravitational parameter.
    itrf93: Frame,
    /// `EARTH_J2000` with its shape and gravitational parameter.
    earth_j2000: Frame,
    /// The span of the ITRF93 orientation in the Earth-orientation kernel.
    coverage: Coverage,
}

impl std::fmt::Debug for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Environment")
            .field("itrf93", &self.itrf93)
            .field("earth_j2000", &self.earth_j2000)
            .field("coverage", &self.coverage)
            .finish_non_exhaustive()
    }
}

impl Environment {
    /// Loads the `de440s.bsp` ephemeris, the `pck11.pca` constants and an
    /// Earth-orientation `.bpc` kernel.
    ///
    /// # Errors
    ///
    /// [`AstroError::Data`] naming the file that failed to load, or if the
    /// constants lack the Earth frames or the orientation kernel lacks ITRF93.
    pub fn load(de440s: &Path, pck: &Path, earth_orientation: &Path) -> Result<Self, AstroError> {
        let mut almanac = Almanac::default();
        for path in [de440s, pck, earth_orientation] {
            let data_err = |message: String| AstroError::Data {
                path: path.to_path_buf(),
                message,
            };
            let name = path
                .to_str()
                .ok_or_else(|| data_err("path is not valid UTF-8".to_owned()))?;
            almanac = almanac.load(name).map_err(|e| data_err(e.to_string()))?;
        }
        let frame_info = |frame: Frame| {
            almanac.frame_info(frame).map_err(|e| AstroError::Data {
                path: pck.to_path_buf(),
                message: e.to_string(),
            })
        };
        let itrf93 = frame_info(EARTH_ITRF93)?;
        let earth_j2000 = frame_info(EARTH_J2000)?;
        let (start, end) = almanac.bpc_domain(ITRF93).map_err(|e| AstroError::Data {
            path: earth_orientation.to_path_buf(),
            message: e.to_string(),
        })?;
        Ok(Self {
            almanac,
            itrf93,
            earth_j2000,
            coverage: Coverage { start, end },
        })
    }

    /// `EARTH_J2000` with the Earth's shape and gravitational parameter from
    /// the loaded constants.
    #[must_use]
    pub fn earth_j2000(&self) -> Frame {
        self.earth_j2000
    }

    /// Transforms a state from frame `A` to frame `B` at its own epoch.
    ///
    /// # Errors
    ///
    /// [`AstroError::OutsideCoverage`] if the Earth-orientation data does not
    /// cover the epoch, or [`AstroError::Anise`] for other ANISE failures.
    pub fn transform<A: AniseFrame, B: AniseFrame>(
        &self,
        s: &State<A>,
    ) -> Result<State<B>, AstroError> {
        let orbit = Orbit::from_cartesian_pos_vel(s.to_vector6(), s.epoch, A::frame());
        let out = self
            .almanac
            .transform_to(orbit, B::frame(), None)
            .map_err(|e| AstroError::from_almanac(&e, s.epoch, self.coverage))?;
        Ok(State::from_vector6(s.epoch, out.to_cartesian_pos_vel()))
    }

    /// The rotation matrix taking GCRF vectors to ITRF93 at `epoch`.
    ///
    /// # Errors
    ///
    /// [`AstroError::OutsideCoverage`] if the Earth-orientation data does not
    /// cover the epoch, or [`AstroError::Anise`] for other ANISE failures.
    pub fn gcrf_to_itrf_dcm(&self, epoch: Epoch) -> Result<Matrix3<f64>, AstroError> {
        self.almanac
            .rotate(GCRF, EARTH_ITRF93, epoch)
            .map(|dcm| dcm.rot_mat)
            .map_err(|e| AstroError::from_orientation(&e, epoch, self.coverage))
    }

    /// Azimuth, elevation, range and range rate of `target` seen from `site`
    /// at the target's epoch.
    ///
    /// # Errors
    ///
    /// [`AstroError::OutsideCoverage`] if the Earth-orientation data does not
    /// cover the epoch, or [`AstroError::Anise`] for other ANISE failures.
    pub fn look(&self, site: &Site, target: &State<Gcrf>) -> Result<Look, AstroError> {
        let station = Orbit::try_latlongalt(
            site.latitude.0,
            site.longitude.0,
            site.altitude.0,
            target.epoch,
            self.itrf93,
        )
        .map_err(|e| AstroError::from_physics(&e))?;
        let rx = Orbit::from_cartesian_pos_vel(target.to_vector6(), target.epoch, GCRF);
        let az_el = self
            .almanac
            .azimuth_elevation_range_sez(rx, station, None, None)
            .map_err(|e| AstroError::from_almanac(&e, target.epoch, self.coverage))?;
        Ok(Look {
            azimuth: Deg(az_el.azimuth_deg),
            elevation: Deg(az_el.elevation_deg),
            range: Km(az_el.range_km),
            range_rate: KmPerS(az_el.range_rate_km_s),
        })
    }
}
