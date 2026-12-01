//! The loaded ANISE data and the operations that need it.

use std::path::Path;

use anise::constants::celestial_objects::{EARTH, EARTH_MOON_BARYCENTER, MOON, SUN};
use anise::constants::frames::{EARTH_ITRF93, GCRF, MOON_J2000, SUN_J2000};
use anise::constants::orientations::ITRF93;
use anise::prelude::{Almanac, Frame, Orbit};
use argus_core::Epoch;
use argus_core::frame::{Gcrf, Itrf, Teme};
use argus_core::position::{Position, Rotation};
use argus_core::state::State;
use argus_core::units::{Deg, Km, KmPerS};
use nalgebra::Vector3;

use crate::error::Coverage;
use crate::{AniseFrame, AstroError, Look, Site};

/// The ephemeris bodies a run needs, by NAIF id.
const EPHEMERIS_BODIES: [i32; 4] = [SUN, EARTH_MOON_BARYCENTER, EARTH, MOON];

/// The planetary ephemeris, planetary constants and Earth orientation, loaded.
pub struct Environment {
    almanac: Almanac,
    /// `EARTH_ITRF93` with its shape and gravitational parameter.
    itrf93: Frame,
    /// The span of the ITRF93 orientation in the Earth-orientation kernel.
    coverage: Coverage,
    /// The span the ephemeris covers every body in [`EPHEMERIS_BODIES`].
    ephemeris: Coverage,
}

impl std::fmt::Debug for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Environment")
            .field("itrf93", &self.itrf93)
            .field("coverage", &self.coverage)
            .field("ephemeris", &self.ephemeris)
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
        let (start, end) = almanac.bpc_domain(ITRF93).map_err(|e| AstroError::Data {
            path: earth_orientation.to_path_buf(),
            message: e.to_string(),
        })?;
        // The bodies' spans overlap; a run needs the part they share.
        let ephemeris_err = |message: String| AstroError::Data {
            path: de440s.to_path_buf(),
            message,
        };
        let mut eph_start = Epoch::from_tai_seconds(0.0);
        let mut eph_end = eph_start;
        for (i, body) in EPHEMERIS_BODIES.into_iter().enumerate() {
            let (start, end) = almanac
                .spk_domain(body)
                .map_err(|e| ephemeris_err(e.to_string()))?;
            if i == 0 || start > eph_start {
                eph_start = start;
            }
            if i == 0 || end < eph_end {
                eph_end = end;
            }
        }
        Ok(Self {
            almanac,
            itrf93,
            coverage: Coverage { start, end },
            ephemeris: Coverage {
                start: eph_start,
                end: eph_end,
            },
        })
    }

    /// The first and last epoch the Earth-orientation kernel covers. Frame
    /// transformations outside it fail with
    /// [`AstroError::OutsideCoverage`].
    #[must_use]
    pub fn earth_orientation_span(&self) -> (Epoch, Epoch) {
        (self.coverage.start, self.coverage.end)
    }

    /// The first and last epoch at which the ephemeris has the Sun, the
    /// Earth and the Moon.
    #[must_use]
    pub fn ephemeris_span(&self) -> (Epoch, Epoch) {
        (self.ephemeris.start, self.ephemeris.end)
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

    /// The rotation taking GCRF vectors to ITRF93 at `epoch`.
    ///
    /// # Errors
    ///
    /// [`AstroError::OutsideCoverage`] if the Earth-orientation data does not
    /// cover the epoch, or [`AstroError::Anise`] for other ANISE failures.
    pub fn gcrf_to_itrf(&self, epoch: Epoch) -> Result<Rotation<Gcrf, Itrf>, AstroError> {
        self.almanac
            .rotate(GCRF, EARTH_ITRF93, epoch)
            .map(|dcm| Rotation::from_matrix(dcm.rot_mat))
            .map_err(|e| AstroError::from_orientation(&e, epoch, self.coverage))
    }

    /// The rotation taking TEME vectors (the frame SGP4 outputs in) to GCRF
    /// at `epoch`.
    ///
    /// # Errors
    ///
    /// [`AstroError::OutsideCoverage`] if the Earth-orientation data does not
    /// cover the epoch, or [`AstroError::Anise`] for other ANISE failures.
    pub fn teme_to_gcrf(&self, epoch: Epoch) -> Result<Rotation<Teme, Gcrf>, AstroError> {
        self.almanac
            .rotate(Teme::frame(), GCRF, epoch)
            .map(|dcm| Rotation::from_matrix(dcm.rot_mat))
            .map_err(|e| AstroError::from_orientation(&e, epoch, self.coverage))
    }

    /// The geometric position of the Sun relative to the Earth, in GCRF (km).
    ///
    /// # Errors
    ///
    /// [`AstroError::Anise`] if the ephemeris does not cover `epoch`.
    pub fn sun_gcrf_km(&self, epoch: Epoch) -> Result<Vector3<f64>, AstroError> {
        self.body_gcrf_km(SUN_J2000, epoch)
    }

    /// The geometric position of the Moon relative to the Earth, in GCRF (km).
    ///
    /// # Errors
    ///
    /// [`AstroError::Anise`] if the ephemeris does not cover `epoch`.
    pub fn moon_gcrf_km(&self, epoch: Epoch) -> Result<Vector3<f64>, AstroError> {
        self.body_gcrf_km(MOON_J2000, epoch)
    }

    /// The Earth's rotation pole (the ITRF93 z-axis) as a GCRF unit vector.
    ///
    /// # Errors
    ///
    /// [`AstroError::OutsideCoverage`] if the Earth-orientation data does not
    /// cover the epoch, or [`AstroError::Anise`] for other ANISE failures.
    pub fn earth_pole_gcrf(&self, epoch: Epoch) -> Result<Vector3<f64>, AstroError> {
        // The DCM's rows are the ITRF axes expressed in GCRF.
        let to_itrf = self.gcrf_to_itrf(epoch)?;
        Ok(to_itrf.matrix().row(2).transpose().normalize())
    }

    /// The geometric position of `body`'s centre relative to the Earth, in GCRF.
    fn body_gcrf_km(&self, body: Frame, epoch: Epoch) -> Result<Vector3<f64>, AstroError> {
        self.almanac
            .transform(body, GCRF, epoch, None)
            .map(|state| state.radius_km)
            .map_err(|e| AstroError::from_almanac(&e, epoch, self.coverage))
    }

    /// The ITRF93 position of `site` and its local "up" unit vector.
    ///
    /// Both come from the same ellipsoid and the same construction as
    /// [`Environment::look`]: the position from ANISE's geodetic conversion,
    /// and "up" as the z-axis of ANISE's SEZ frame, the normal at the
    /// geodetic latitude recomputed from that position.
    ///
    /// # Errors
    ///
    /// [`AstroError::Anise`] if ANISE cannot convert the coordinates.
    pub fn site_itrf(&self, site: &Site) -> Result<(Position<Itrf>, Vector3<f64>), AstroError> {
        // The site is fixed in ITRF93, so the epoch does not matter.
        let epoch = Epoch::from_tdb_seconds(0.0);
        let station = Orbit::try_latlongalt(
            site.latitude().0,
            site.longitude().0,
            site.altitude().0,
            epoch,
            self.itrf93,
        )
        .map_err(|e| AstroError::from_physics(&e))?;
        let phi = station
            .latitude_deg()
            .map_err(|e| AstroError::from_physics(&e))?
            .to_radians();
        let lambda = station.longitude_deg().to_radians();
        let up = Vector3::new(
            phi.cos() * lambda.cos(),
            phi.cos() * lambda.sin(),
            phi.sin(),
        );
        Ok((Position::new(station.radius_km), up))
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
            site.latitude().0,
            site.longitude().0,
            site.altitude().0,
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
