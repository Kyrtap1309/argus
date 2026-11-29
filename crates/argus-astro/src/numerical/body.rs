//! The spacecraft's ballistic and radiation-pressure coefficients.

/// The reference density of the B* definition, ρ₀ = 0.15696615 kg·m⁻²·R⊕⁻¹
/// (2.461e-5 kg/m³ with the Earth radius in km: 2.461e-5 × 6378.135).
const RHO0: f64 = 0.156_966_15;
/// Cd·A/m used when B* is unusable (m²/kg).
const DEFAULT_CD_AREA_MASS: f64 = 0.022;
/// Cr·A/m used when nothing better is known (m²/kg).
const DEFAULT_CR_AREA_MASS: f64 = 0.013;

/// The spacecraft parameters the force models need.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Body {
    /// Drag coefficient times area over mass, Cd·A/m (m²/kg).
    pub cd_area_mass_m2_kg: f64,
    /// Radiation-pressure coefficient times area over mass, Cr·A/m (m²/kg).
    pub cr_area_mass_m2_kg: f64,
}

impl Body {
    /// Estimates the body from an SGP4 drag term B* (per Earth radius):
    /// Cd·A/m = 2·B*/ρ₀ with ρ₀ = 0.15696615 kg·m⁻²·R⊕⁻¹.
    ///
    /// B* ≤ 0, or a result outside 0.001–1.0 m²/kg, gives Cd·A/m = 0.022.
    /// Cr·A/m is always 0.013.
    #[must_use]
    pub fn from_bstar(bstar: f64) -> Self {
        let estimate = 2.0 * bstar / RHO0;
        let cd_area_mass_m2_kg = if bstar > 0.0 && (0.001..=1.0).contains(&estimate) {
            estimate
        } else {
            DEFAULT_CD_AREA_MASS
        };
        Self {
            cd_area_mass_m2_kg,
            cr_area_mass_m2_kg: DEFAULT_CR_AREA_MASS,
        }
    }
}
