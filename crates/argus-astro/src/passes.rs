//! Pass finding between visibility samples (spec §3.6, ADR 0013).
//!
//! Between two samples `a` and `b` of one object the state is a cubic
//! Hermite interpolant in GCRF, and the GCRF→ITRF rotation is the one at
//! `a` turned about the ITRF pole at the Earth's rotation rate. On that
//! interpolant:
//!
//! - a visibility change between `a` and `b` is bisected to the boundary
//!   tolerance, keeping the end of the bracket at which the sensor sees the
//!   object;
//! - where neither end is visible, a pass hidden between the samples is
//!   looked for when the elevation rises at `a` and falls at `b` (golden
//!   section for the maximum elevation, then bisection on both sides);
//! - inside a pass, the maximum elevation and minimum range are refined by
//!   golden section where their rates change sign between two points of the
//!   pass, i.e. where the extremum is interior.
//!
//! Everything here is a pure function of the samples, so the search is
//! testable without data and deterministic.
//!
//! # Limits
//!
//! The search only looks at what the two ends of a sample interval show:
//!
//! - a visibility change is found only where the two ends differ, so an
//!   interval visible (or not) at both ends with a short gap (or pass)
//!   inside it is taken as wholly visible (or not), unless the peak search
//!   below catches it;
//! - the peak search triggers only on the elevation rate (rising at `a`,
//!   falling at `b`). A pass hidden between samples by the range limit, an
//!   azimuth-sector edge, an elevation ceiling or the lighting of an
//!   optical sensor is not looked for (ADR 0013 measures how many are
//!   missed);
//! - boundaries are accurate to the tolerance (1 s by default, never below
//!   1 ms) of the interpolant, not of a new propagation.

use argus_core::frame::{Gcrf, Itrf};
use argus_core::id::NoradId;
use argus_core::pass::{Pass, SensorIndex};
use argus_core::position::{Position, Rotation};
use argus_core::sensor::{Sensor, Sky};
use argus_core::state::State;
use argus_core::units::{Deg, Km, Seconds};
use argus_core::{Duration, Epoch};
use nalgebra::{Rotation3, Unit, Vector3};

use crate::numerical::MU_EARTH;

/// The Earth's rotation rate used to interpolate the GCRF→ITRF rotation
/// between samples (rad/s): the rate of the Earth rotation angle.
pub const OMEGA_EARTH_RAD_S: f64 = 7.292_115_146_706_979e-5;

/// The ratio of the largest ITRF speed allowed for between two samples to
/// the larger of the speeds at the samples, in the bound that skips the
/// peak search far below the horizon.
const SPEED_MARGIN: f64 = 1.1;

/// The factor on the gravitational acceleration at the lower end of an
/// interval in the bound on a target's ITRF acceleration: room for J2,
/// drag and a radius dipping slightly between the samples.
const ACCELERATION_MARGIN: f64 = 1.05;

/// How far below zero [`Station::margin`] must be (km) before a target is
/// taken as unseen without asking the sensor: well above the rounding
/// error of the margin, well below any real distance.
const MARGIN_SLACK_KM: f64 = 1e-6;

/// `to_itrf_a`, the GCRF→ITRF rotation at some epoch `a`, carried forward
/// by `dt`: `R(a)` followed by a rotation of −ω·dt about `pole`, with ω
/// [`OMEGA_EARTH_RAD_S`].
///
/// `pole` is the Earth's rotation axis in ITRF, a unit vector within an
/// arcsecond of the ITRF z-axis ([`rotation_pole`]); with the z-axis itself
/// the error would grow by about 1.2e-10 rad/s from polar motion alone.
/// Precession and nutation are held at their values at `a`.
#[must_use]
pub fn earth_rotation(
    to_itrf_a: &Rotation<Gcrf, Itrf>,
    pole: &Vector3<f64>,
    dt: Seconds,
) -> Rotation<Gcrf, Itrf> {
    let turn = Rotation3::from_axis_angle(&Unit::new_normalize(*pole), -OMEGA_EARTH_RAD_S * dt.0);
    Rotation::from_matrix(turn.matrix() * to_itrf_a.matrix())
}

/// The Earth's rotation axis in ITRF between two epochs `a` and `b`, from
/// the GCRF→ITRF rotations there: the axis of `R(b)·R(a)ᵀ`, oriented
/// along +z. The ITRF z-axis if the rotations are too close to tell
/// (`b − a` under about 15 ms).
#[must_use]
pub fn rotation_pole(
    to_itrf_a: &Rotation<Gcrf, Itrf>,
    to_itrf_b: &Rotation<Gcrf, Itrf>,
) -> Vector3<f64> {
    let m = to_itrf_b.matrix() * to_itrf_a.matrix().transpose();
    // A rotation by −θ about k has skew part −sin θ [k]×.
    let axis = Vector3::new(
        m[(1, 2)] - m[(2, 1)],
        m[(2, 0)] - m[(0, 2)],
        m[(0, 1)] - m[(1, 0)],
    );
    if axis.norm() < 1e-6 || axis.z <= 0.0 {
        Vector3::z()
    } else {
        axis.normalize()
    }
}

/// The cubic Hermite interpolant through the positions and velocities of
/// `a` and `b`, evaluated at `t` (normally between their epochs).
#[must_use]
pub fn hermite(a: &State<Gcrf>, b: &State<Gcrf>, t: Epoch) -> State<Gcrf> {
    let span = (b.epoch - a.epoch).to_seconds();
    let (position, velocity) = hermite_at(
        &a.position_km,
        &a.velocity_km_s,
        &b.position_km,
        &b.velocity_km_s,
        span,
        (t - a.epoch).to_seconds() / span,
    );
    State::new(t, position, velocity)
}

/// The Hermite position and velocity at the fraction `s` of an interval of
/// `h` seconds.
#[inline]
fn hermite_at(
    pa: &Vector3<f64>,
    va: &Vector3<f64>,
    pb: &Vector3<f64>,
    vb: &Vector3<f64>,
    h: f64,
    s: f64,
) -> (Vector3<f64>, Vector3<f64>) {
    let s2 = s * s;
    let s3 = s2 * s;
    let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
    let h10 = s3 - 2.0 * s2 + s;
    let h01 = -2.0 * s3 + 3.0 * s2;
    let h11 = s3 - s2;
    let p = h00 * pa + (h10 * h) * va + h01 * pb + (h11 * h) * vb;
    let d00 = 6.0 * s2 - 6.0 * s;
    let d10 = 3.0 * s2 - 4.0 * s + 1.0;
    let d11 = 3.0 * s2 - 2.0 * s;
    let v = (d00 / h) * (pa - pb) + d10 * va + d11 * vb;
    (p, v)
}

/// The ITRF velocity of a point at `r` (ITRF) with its GCRF velocity
/// already rotated to ITRF axes (`v_rot`): `R·v − ω × r`, with ω along
/// `pole`.
#[inline]
fn itrf_velocity(r: &Vector3<f64>, v_rot: &Vector3<f64>, pole: &Vector3<f64>) -> Vector3<f64> {
    v_rot - OMEGA_EARTH_RAD_S * pole.cross(r)
}

/// What every object shares at one sample time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SampleFrame {
    /// The GCRF→ITRF rotation.
    pub(crate) to_itrf: Rotation<Gcrf, Itrf>,
    /// The Earth's rotation axis in ITRF ([`rotation_pole`]) until the next
    /// sample.
    pub(crate) pole: Vector3<f64>,
    /// The Sun relative to the Earth, in GCRF (km).
    pub(crate) sun_gcrf_km: Vector3<f64>,
    /// The Sun in ITRF, for the sensors.
    pub(crate) sky: Sky,
}

impl SampleFrame {
    /// The frame with rotation `to_itrf`, rotation axis `pole` and the Sun
    /// at `sun_gcrf_km`.
    pub(crate) fn new(
        to_itrf: Rotation<Gcrf, Itrf>,
        pole: Vector3<f64>,
        sun_gcrf_km: Vector3<f64>,
    ) -> Self {
        Self {
            to_itrf,
            pole,
            sun_gcrf_km,
            sky: Sky::new(to_itrf.matrix() * sun_gcrf_km),
        }
    }
}

/// One object at one sample time.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Node<'a> {
    /// Seconds since the window start.
    pub(crate) t: f64,
    pub(crate) epoch: Epoch,
    pub(crate) state: State<Gcrf>,
    pub(crate) frame: &'a SampleFrame,
    /// The ITRF position (km) and velocity (km/s).
    pub(crate) r: Vector3<f64>,
    pub(crate) v: Vector3<f64>,
    /// `|v|`.
    pub(crate) speed: f64,
    /// `|r|`.
    pub(crate) radius: f64,
}

impl<'a> Node<'a> {
    /// The node of `state`, `t` seconds after the window start.
    pub(crate) fn new(t: f64, state: State<Gcrf>, frame: &'a SampleFrame) -> Self {
        let m = frame.to_itrf.matrix();
        let r = m * state.position_km;
        let v = itrf_velocity(&r, &(m * state.velocity_km_s), &frame.pole);
        Self {
            t,
            epoch: state.epoch,
            state,
            frame,
            r,
            v,
            speed: v.norm(),
            radius: r.norm(),
        }
    }
}

/// The interpolated motion between two consecutive nodes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Interval<'n, 'a> {
    pub(crate) a: &'n Node<'a>,
    pub(crate) b: &'n Node<'a>,
}

impl Interval<'_, '_> {
    /// The ITRF position and velocity at `t` (seconds since the window
    /// start).
    #[inline]
    pub(crate) fn point(&self, t: f64) -> (Vector3<f64>, Vector3<f64>) {
        let (start, end) = (self.a, self.b);
        let dt = t - start.t;
        let span = end.t - start.t;
        let (position, velocity) = hermite_at(
            &start.state.position_km,
            &start.state.velocity_km_s,
            &end.state.position_km,
            &end.state.velocity_km_s,
            span,
            dt / span,
        );
        let to_itrf = start.frame.to_itrf.matrix();
        let pole = &start.frame.pole;
        // Rodrigues' formula for a turn of −ω·dt about the pole.
        let (sin, cos) = (-OMEGA_EARTH_RAD_S * dt).sin_cos();
        let turn =
            |x: Vector3<f64>| cos * x + sin * pole.cross(&x) + ((1.0 - cos) * pole.dot(&x)) * pole;
        let r_itrf = turn(to_itrf * position);
        let v_itrf = itrf_velocity(&r_itrf, &turn(to_itrf * velocity), pole);
        (r_itrf, v_itrf)
    }

    /// The sky at `t`: the Sun linear in GCRF between the nodes, rotated
    /// with the interpolated Earth rotation.
    pub(crate) fn sky(&self, t: f64) -> Sky {
        let (a, b) = (self.a, self.b);
        let f = (t - a.t) / (b.t - a.t);
        let sun = a.frame.sun_gcrf_km.lerp(&b.frame.sun_gcrf_km, f);
        let rotation = earth_rotation(&a.frame.to_itrf, &a.frame.pole, Seconds(t - a.t));
        Sky::new(rotation.matrix() * sun)
    }

    /// Whether `sensor` sees the object at `t`.
    pub(crate) fn sees<S: Sensor>(&self, sensor: &S, t: f64) -> bool {
        let (r, _) = self.point(t);
        sensor.sees(&Position::new(r), &self.sky(t))
    }

    /// The look from `station` at `t`.
    pub(crate) fn look(&self, station: &Station, t: f64) -> Look {
        let (r, v) = self.point(t);
        station.look(&r, &v)
    }
}

/// Elevation and range of a target from a station, with their rates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Look {
    pub(crate) sin_elevation: f64,
    pub(crate) range_km: f64,
    /// The rate of `sin_elevation` (1/s); its sign is the elevation rate's.
    pub(crate) sin_elevation_rate: f64,
    /// The range rate (km/s).
    pub(crate) range_rate: f64,
}

/// A sensor's station reduced to what the pass search needs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Station {
    position: Vector3<f64>,
    up: Vector3<f64>,
    /// `position · up`.
    height_offset: f64,
    /// The sine of the sensor's lowest elevation.
    pub(crate) sin_min_elevation: f64,
    /// The bound on the rate of [`Station::margin`] per unit ITRF speed.
    margin_slope: f64,
}

impl Station {
    /// The station of `sensor`.
    pub(crate) fn of<S: Sensor>(sensor: &S) -> Self {
        let station = sensor.station();
        let sin_min_elevation = sensor.min_elevation().0.to_radians().sin();
        Self {
            position: station.position.km,
            up: station.up,
            height_offset: station.position.km.dot(&station.up),
            sin_min_elevation,
            margin_slope: 1.0 + (-sin_min_elevation).max(0.0),
        }
    }

    /// The look at a target at `r` moving at `v` (ITRF).
    #[inline]
    pub(crate) fn look(&self, r: &Vector3<f64>, v: &Vector3<f64>) -> Look {
        let rho = r - self.position;
        let range_km = rho.norm();
        let sin_elevation = rho.dot(&self.up) / range_km;
        let range_rate = rho.dot(v) / range_km;
        Look {
            sin_elevation,
            range_km,
            sin_elevation_rate: (v.dot(&self.up) - sin_elevation * range_rate) / range_km,
            range_rate,
        }
    }

    /// Whether the target might reach the lowest elevation between nodes
    /// `a` and `b`, given the margins there and a bound on its ITRF speed.
    /// False only if it cannot.
    ///
    /// The margin changes no faster than `margin_slope` times the speed.
    /// With a lowest elevation of at least 0°, the margin is the height
    /// above the horizontal plane, whose second derivative is bounded by
    /// the acceleration: from each end, `h(t) ≤ h + max(±ḣ, 0)·Δt +
    /// ½·K·Δt²`, which is tight except where the target culminates.
    #[inline]
    fn may_rise(
        &self,
        a: &Node<'_>,
        b: &Node<'_>,
        margin_a: f64,
        margin_b: f64,
        top_speed: f64,
    ) -> bool {
        let span = b.t - a.t;
        if f64::midpoint(margin_a, margin_b) + self.margin_slope * 0.5 * top_speed * span < 0.0 {
            return false;
        }
        if self.sin_min_elevation < 0.0 {
            return true;
        }
        let reach = Reach::new(a, b);
        let rise_a = a.v.dot(&self.up).max(0.0);
        let fall_b = (-b.v.dot(&self.up)).max(0.0);
        (margin_a + rise_a * reach.span).min(margin_b + fall_b * reach.span) + reach.curvature
            >= 0.0
    }

    /// A quantity that is non-negative wherever the target is at or above
    /// the lowest elevation: the height above the station's horizontal
    /// plane, minus `sin(min elevation)·range` when that elevation is
    /// negative. It changes at most `margin_slope` times the target's ITRF
    /// speed per second.
    #[inline]
    fn margin(&self, r: &Vector3<f64>) -> f64 {
        let height = r.dot(&self.up) - self.height_offset;
        if self.sin_min_elevation >= 0.0 {
            height
        } else {
            height - self.sin_min_elevation * (r - self.position).norm()
        }
    }
}

/// A pass still in progress, with its statistics so far.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct OpenPass {
    pub(crate) sensor: SensorIndex,
    start: Epoch,
    start_truncated: bool,
    best_sin_elevation: f64,
    t_best_elevation: Epoch,
    min_range_km: f64,
}

impl OpenPass {
    /// A pass starting at `start`, where the look is `look`.
    fn new(sensor: SensorIndex, start: Epoch, start_truncated: bool, look: &Look) -> Self {
        Self {
            sensor,
            start,
            start_truncated,
            best_sin_elevation: look.sin_elevation,
            t_best_elevation: start,
            min_range_km: look.range_km,
        }
    }

    /// Takes a point of the pass into the statistics.
    fn add(&mut self, t: Epoch, look: &Look) {
        if look.sin_elevation > self.best_sin_elevation {
            self.best_sin_elevation = look.sin_elevation;
            self.t_best_elevation = t;
        }
        self.min_range_km = self.min_range_km.min(look.range_km);
    }

    /// The finished pass of `norad`, ending at `end`.
    pub(crate) fn close(&self, norad: NoradId, end: Epoch, end_truncated: bool) -> Pass {
        Pass {
            norad,
            sensor: self.sensor,
            start: self.start,
            end,
            max_elevation: Deg(self.best_sin_elevation.clamp(-1.0, 1.0).asin().to_degrees()),
            t_max_elevation: self.t_best_elevation,
            min_range: Km(self.min_range_km),
            start_truncated: self.start_truncated,
            end_truncated,
        }
    }
}

/// The passes of one object in one window.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ObjectPasses {
    /// The passes that started, with their start, in time order.
    pub(crate) started: Vec<(SensorIndex, Epoch)>,
    /// The passes that ended.
    pub(crate) closed: Vec<Pass>,
    /// The passes still open at the window end, by sensor.
    pub(crate) open: Vec<OpenPass>,
}

/// The pass finder of one window: how to search, and against which
/// sensors.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Finder<'a, S: Sensor> {
    pub(crate) sensors: &'a [S],
    /// The stations of `sensors`, in the same order.
    pub(crate) stations: &'a [Station],
    /// The boundary tolerance (s).
    pub(crate) tolerance: f64,
    pub(crate) peak_search: bool,
    /// The window start.
    pub(crate) t0: Epoch,
}

/// One point of a pass: seconds since the window start and the look there.
type Point = (f64, Look);

/// Bounds on how far a target can move between two nodes.
#[derive(Debug, Clone, Copy)]
struct Reach {
    /// The interval length (s).
    span: f64,
    /// Half the largest ITRF acceleration times the squared span (km).
    curvature: f64,
}

impl Reach {
    /// The bounds between nodes `a` and `b`. The speed and acceleration
    /// are bounded from the ends: gravity at the lower radius, Coriolis
    /// and centrifugal terms at the higher speed and radius, with margins.
    fn new(a: &Node<'_>, b: &Node<'_>) -> Self {
        let span = b.t - a.t;
        let speed = SPEED_MARGIN * a.speed.max(b.speed);
        let r_low = a.radius.min(b.radius);
        let w = OMEGA_EARTH_RAD_S;
        let acceleration = ACCELERATION_MARGIN * MU_EARTH / (r_low * r_low)
            + 2.0 * w * speed
            + w * w * a.radius.max(b.radius);
        Self {
            span,
            curvature: 0.5 * acceleration * span * span,
        }
    }
}

impl<S: Sensor> Finder<'_, S> {
    /// `t` seconds after the window start.
    fn epoch(&self, t: f64) -> Epoch {
        self.t0 + Duration::from_seconds(t)
    }

    /// Finds the passes of `norad` over the sampled `nodes`.
    ///
    /// `carried` are the passes open at the window start (sorted by
    /// sensor). At the run start (`at_run_start`) visibility at the first
    /// node is evaluated instead, and passes found there start truncated.
    /// If `rejected`, the object stops after the last node, and its open
    /// passes close there (or at the window start if there are no nodes)
    /// with `end_truncated`.
    ///
    /// Sensors are independent, so the scan runs sensor by sensor. For most
    /// (object, sensor) pairs the object stays below the horizon all
    /// window: the loop then costs one dot product per sample, and skips
    /// the samples before the object could possibly climb to the horizon
    /// at its top speed.
    pub(crate) fn scan(
        &self,
        norad: NoradId,
        nodes: &[Node<'_>],
        carried: &[OpenPass],
        at_run_start: bool,
        rejected: bool,
    ) -> ObjectPasses {
        let mut out = ObjectPasses::default();
        let Some(first) = nodes.first() else {
            for pass in carried {
                if rejected {
                    out.closed.push(pass.close(norad, self.t0, true));
                } else {
                    out.open.push(*pass);
                }
            }
            return out;
        };
        // The positions and times packed, for the tight loop below.
        let positions: Vec<Vector3<f64>> = nodes.iter().map(|n| n.r).collect();
        let times: Vec<f64> = nodes.iter().map(|n| n.t).collect();
        let top_speed = SPEED_MARGIN * nodes.iter().map(|n| n.speed).fold(0.0, f64::max);
        for (j, (sensor, station)) in self.sensors.iter().zip(self.stations).enumerate() {
            let index = sensor_index(j);
            let mut open = carried.iter().find(|p| p.sensor == index).copied();
            let mut look = None;
            if at_run_start
                && open.is_none()
                && sensor.sees(&Position::new(first.r), &first.frame.sky)
            {
                let at_first = station.look(&first.r, &first.v);
                open = Some(OpenPass::new(index, first.epoch, true, &at_first));
                look = Some(at_first);
                out.started.push((index, first.epoch));
            }
            // The margin changes by at most `lipschitz` km/s anywhere in
            // the window.
            let lipschitz = station.margin_slope * top_speed;
            let n = nodes.len();
            let mut margin_a = station.margin(&positions[0]);
            let mut k = 1;
            while k < n {
                let mut margin_b = station.margin(&positions[k]);
                if open.is_none() {
                    // The common case, decided by the margins: no pass is
                    // open, the object is below the lowest elevation at
                    // `b`, and it cannot rise above it between the samples.
                    // Skip ahead while that holds.
                    let mut skipped = false;
                    while margin_b < -MARGIN_SLACK_KM
                        && (!self.peak_search
                            || !station.may_rise(
                                &nodes[k - 1],
                                &nodes[k],
                                margin_a,
                                margin_b,
                                top_speed,
                            ))
                    {
                        skipped = true;
                        // Every sample, and every interval, before the
                        // margin could climb to zero is quiet too.
                        let quiet_until = times[k] + (-MARGIN_SLACK_KM - margin_b) / lipschitz;
                        let last_quiet = times
                            .partition_point(|&t| t < quiet_until)
                            .saturating_sub(1);
                        if last_quiet > k {
                            k = last_quiet;
                            margin_b = station.margin(&positions[k]);
                        }
                        margin_a = margin_b;
                        k += 1;
                        if k == n {
                            break;
                        }
                        margin_b = station.margin(&positions[k]);
                    }
                    if k == n {
                        break;
                    }
                    if skipped {
                        look = None;
                    }
                }
                let interval = Interval {
                    a: &nodes[k - 1],
                    b: &nodes[k],
                };
                let margins = (margin_a, margin_b, top_speed);
                let track = (index, &mut open);
                look = self.step(norad, track, &interval, look, margins, &mut out);
                margin_a = margin_b;
                k += 1;
            }
            if let Some(pass) = open {
                if rejected {
                    let end = nodes.last().map_or(self.t0, |n| n.epoch);
                    out.closed.push(pass.close(norad, end, true));
                } else {
                    out.open.push(pass);
                }
            }
        }
        out.started.sort_by_key(|&(sensor, t)| (t, sensor));
        out
    }

    /// Advances the track of one sensor over one interval: its index and
    /// open pass, if any, and the look at the interval start, if computed.
    /// `margins` are [`Station::margin`] at both ends and the bound on the
    /// object's speed. Returns the look at the interval end, if computed.
    fn step(
        &self,
        norad: NoradId,
        (index, open): (SensorIndex, &mut Option<OpenPass>),
        interval: &Interval<'_, '_>,
        look_a: Option<Look>,
        (margin_a, margin_b, top_speed): (f64, f64, f64),
        out: &mut ObjectPasses,
    ) -> Option<Look> {
        let (a, b) = (interval.a, interval.b);
        let j = usize::from(index.0);
        let (sensor, station) = (&self.sensors[j], &self.stations[j]);
        let look_at = |node: &Node<'_>| station.look(&node.r, &node.v);
        let sees = |t: f64| interval.sees(sensor, t);
        let tol = self.tolerance;
        let visible_b =
            margin_b >= -MARGIN_SLACK_KM && sensor.sees(&Position::new(b.r), &b.frame.sky);
        match (open.as_mut(), visible_b) {
            (Some(pass), true) => {
                let la = look_a.unwrap_or_else(|| look_at(a));
                let lb = look_at(b);
                self.refine(pass, interval, station, (a.t, la), (b.t, lb));
                pass.add(b.epoch, &lb);
                Some(lb)
            }
            (None, true) => {
                let ts = bisect(a.t, b.t, false, tol, sees);
                let ls = interval.look(station, ts);
                let start = self.epoch(ts);
                let mut pass = OpenPass::new(index, start, false, &ls);
                let lb = look_at(b);
                self.refine(&mut pass, interval, station, (ts, ls), (b.t, lb));
                pass.add(b.epoch, &lb);
                out.started.push((index, start));
                *open = Some(pass);
                Some(lb)
            }
            (Some(pass), false) => {
                let la = look_a.unwrap_or_else(|| look_at(a));
                let te = bisect(a.t, b.t, true, tol, sees);
                let le = interval.look(station, te);
                self.refine(pass, interval, station, (a.t, la), (te, le));
                let end = self.epoch(te);
                pass.add(end, &le);
                out.closed.push(pass.close(norad, end, false));
                *open = None;
                None
            }
            (None, false) => {
                // Skip the rates where the object stays too far below the
                // lowest elevation to reach it between the samples.
                if !self.peak_search || !station.may_rise(a, b, margin_a, margin_b, top_speed) {
                    return None;
                }
                let la = look_a.unwrap_or_else(|| look_at(a));
                let lb = look_at(b);
                if la.sin_elevation_rate > 0.0 && lb.sin_elevation_rate < 0.0 {
                    self.peak(norad, index, interval, sensor, station, out);
                }
                Some(lb)
            }
        }
    }

    /// Looks for a pass hidden between the nodes of `interval`: the maximum
    /// elevation by golden section and, if the sensor sees it there, the
    /// start and end by bisection.
    fn peak(
        &self,
        norad: NoradId,
        index: SensorIndex,
        interval: &Interval<'_, '_>,
        sensor: &S,
        station: &Station,
        out: &mut ObjectPasses,
    ) {
        let (a, b) = (interval.a, interval.b);
        let tol = self.tolerance;
        let (tm, lm) = golden(
            a.t,
            b.t,
            tol,
            |t| interval.look(station, t),
            |l| l.sin_elevation,
        );
        if lm.sin_elevation < station.sin_min_elevation || !interval.sees(sensor, tm) {
            return;
        }
        let sees = |t: f64| interval.sees(sensor, t);
        let ts = bisect(a.t, tm, false, tol, sees);
        let te = bisect(tm, b.t, true, tol, sees);
        let (ls, le) = (interval.look(station, ts), interval.look(station, te));
        let (start, end) = (self.epoch(ts), self.epoch(te));
        let mut pass = OpenPass::new(index, start, false, &ls);
        pass.add(self.epoch(tm), &lm);
        pass.add(end, &le);
        self.refine(&mut pass, interval, station, (ts, ls), (tm, lm));
        self.refine(&mut pass, interval, station, (tm, lm), (te, le));
        out.started.push((index, start));
        out.closed.push(pass.close(norad, end, false));
    }

    /// Refines the statistics of `pass` between two of its points `p` and
    /// `q` in `interval`: the maximum elevation if the elevation rises at
    /// `p` and falls at `q`, the minimum range if the range falls at `p`
    /// and rises at `q`.
    fn refine(
        &self,
        pass: &mut OpenPass,
        interval: &Interval<'_, '_>,
        station: &Station,
        p: Point,
        q: Point,
    ) {
        let ((tp, lp), (tq, lq)) = (p, q);
        let look = |t: f64| interval.look(station, t);
        if lp.sin_elevation_rate > 0.0 && lq.sin_elevation_rate < 0.0 {
            let (t, l) = golden(tp, tq, self.tolerance, look, |l| l.sin_elevation);
            pass.add(self.epoch(t), &l);
        }
        if lp.range_rate < 0.0 && lq.range_rate > 0.0 {
            let (t, l) = golden(tp, tq, self.tolerance, look, |l| -l.range_km);
            pass.add(self.epoch(t), &l);
        }
    }
}

/// The index of the `j`-th sensor. The caller checks that the sensor count
/// fits in a `u16`.
fn sensor_index(j: usize) -> SensorIndex {
    SensorIndex(u16::try_from(j).unwrap_or(u16::MAX))
}

/// The smallest boundary tolerance (s). Times here are seconds from the
/// window start, at most a day or so; below about 1e-11 s a bracket could
/// stop shrinking at the spacing of `f64` values and the loops would never
/// end. [`crate::EngineConfig::validate`] rejects anything below this, and
/// [`bisect`] and [`golden`] clamp to it as well.
pub(crate) const MIN_TOLERANCE_S: f64 = 1e-3;

/// Bisects `[lo, hi]`, where `sees` is `visible_lo` at `lo` and the
/// opposite at `hi`, until the bracket is at most `tol` (at least
/// [`MIN_TOLERANCE_S`]) wide, and returns the end of the bracket where
/// `sees` is true.
fn bisect(mut lo: f64, mut hi: f64, visible_lo: bool, tol: f64, sees: impl Fn(f64) -> bool) -> f64 {
    let tol = tol.max(MIN_TOLERANCE_S);
    while hi - lo > tol {
        let mid = f64::midpoint(lo, hi);
        if sees(mid) == visible_lo {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if visible_lo { lo } else { hi }
}

/// The inverse golden ratio.
const INV_PHI: f64 = 0.618_033_988_749_894_9;

/// Golden-section search for the maximum of `key(eval(t))` on `[lo, hi]`,
/// until the bracket is at most `tol` (at least [`MIN_TOLERANCE_S`]) wide.
/// Returns the best point evaluated.
fn golden<T>(
    mut lo: f64,
    mut hi: f64,
    tol: f64,
    eval: impl Fn(f64) -> T,
    key: impl Fn(&T) -> f64,
) -> (f64, T) {
    let tol = tol.max(MIN_TOLERANCE_S);
    let mut c = hi - INV_PHI * (hi - lo);
    let mut d = lo + INV_PHI * (hi - lo);
    let (mut fc, mut fd) = (eval(c), eval(d));
    while hi - lo > tol {
        if key(&fc) >= key(&fd) {
            hi = d;
            d = c;
            fd = fc;
            c = hi - INV_PHI * (hi - lo);
            fc = eval(c);
        } else {
            lo = c;
            c = d;
            fc = fd;
            d = lo + INV_PHI * (hi - lo);
            fd = eval(d);
        }
    }
    if key(&fc) >= key(&fd) {
        (c, fc)
    } else {
        (d, fd)
    }
}

#[cfg(test)]
mod tests {
    use approx::assert_abs_diff_eq;
    use argus_core::sensor::{SensorId, Station as CoreStation};
    use nalgebra::Matrix3;

    use super::*;

    const MU: f64 = 398_600.441_8;

    /// A circular equatorial orbit of radius `r` in GCRF, at `t` seconds.
    fn circular(t0: Epoch, radius: f64, t: f64) -> State<Gcrf> {
        let rate = (MU / (radius * radius * radius)).sqrt();
        let (sin, cos) = (rate * t).sin_cos();
        State::new(
            t0 + t,
            radius * Vector3::new(cos, sin, 0.0),
            radius * rate * Vector3::new(-sin, cos, 0.0),
        )
    }

    /// A ground sensor on the equator at longitude 0 of a spherical Earth,
    /// seeing everything above `mask` degrees.
    struct Equator {
        id: SensorId,
        station: CoreStation,
        mask: f64,
    }

    impl Equator {
        fn new(mask: f64) -> Self {
            Self {
                id: SensorId("equator".to_owned()),
                station: CoreStation {
                    position: Position::new(Vector3::new(6378.137, 0.0, 0.0)),
                    up: Vector3::x(),
                },
                mask,
            }
        }
    }

    impl Sensor for Equator {
        fn id(&self) -> &SensorId {
            &self.id
        }
        fn station(&self) -> &CoreStation {
            &self.station
        }
        fn min_elevation(&self) -> Deg {
            Deg(self.mask)
        }
        fn sees(&self, target: &Position<Itrf>, _sky: &Sky) -> bool {
            argus_core::sensor::elevation(&self.station, target)
                .to_deg()
                .0
                >= self.mask
        }
    }

    /// Scans a circular equatorial orbit of radius 7000 km, passing over
    /// the equator sensor at `t_over` seconds, on nodes every `step`
    /// seconds over `[0, span]`, with identity Earth orientation at t = 0.
    fn scan(mask: f64, step: f64, span: f64, t_over: f64, peak_search: bool) -> ObjectPasses {
        let t0 = Epoch::from_gregorian_utc_at_midnight(2026, 12, 1);
        let r = 7000.0;
        let n = (MU / (r * r * r)).sqrt();
        // The orbit's phase is chosen so it is over longitude 0 at t_over
        // in the rotating frame.
        let phase = -(n - OMEGA_EARTH_RAD_S) * t_over;
        let count: u32 = (0..=100_000)
            .take_while(|&k| f64::from(k) * step <= span)
            .count()
            .try_into()
            .unwrap_or(0);
        let frames: Vec<SampleFrame> = (0..count)
            .map(|k| f64::from(k) * step)
            .map(|t| {
                let identity = Rotation::from_matrix(Matrix3::identity());
                SampleFrame::new(
                    earth_rotation(&identity, &Vector3::z(), Seconds(t)),
                    Vector3::z(),
                    Vector3::new(1.5e8, 0.0, 0.0),
                )
            })
            .collect();
        let nodes: Vec<Node<'_>> = frames
            .iter()
            .enumerate()
            .map(|(k, frame)| {
                #[expect(clippy::cast_precision_loss, reason = "small counts")]
                let t = k as f64 * step;
                let s = circular(t0, r, t);
                let (sn, cs) = phase.sin_cos();
                let rot =
                    |x: Vector3<f64>| Vector3::new(cs * x.x - sn * x.y, sn * x.x + cs * x.y, 0.0);
                let state = State::new(s.epoch, rot(s.position_km), rot(s.velocity_km_s));
                Node::new(t, state, frame)
            })
            .collect();
        let sensors = [Equator::new(mask)];
        let stations = [Station::of(&sensors[0])];
        let search = Finder {
            sensors: &sensors,
            stations: &stations,
            tolerance: 1.0,
            peak_search,
            t0,
        };
        search.scan(NoradId(1), &nodes, &[], true, false)
    }

    #[test]
    fn bisection_keeps_the_visible_end() {
        let sees = |t: f64| t >= 7.3;
        let start = bisect(0.0, 20.0, false, 1.0, sees);
        assert!(sees(start) && start - 7.3 <= 1.0, "{start}");
        let end = bisect(0.0, 20.0, true, 1.0, |t| t <= 7.3);
        assert!(end <= 7.3 && 7.3 - end <= 1.0, "{end}");
        assert_abs_diff_eq!(bisect(0.0, 1.0, false, 1.0, sees), 1.0);
    }

    #[test]
    fn golden_section_finds_the_maximum() {
        let (t, value) = golden(0.0, 20.0, 1e-3, |t| -(t - 13.7) * (t - 13.7), |v| *v);
        assert_abs_diff_eq!(t, 13.7, epsilon = 1e-3);
        assert!(value <= 0.0 && value > -1e-6);
    }

    #[test]
    fn earth_rotation_turns_eastward_points_westward() {
        // A GCRF-fixed point on the x-axis drifts to negative ITRF
        // longitudes as the Earth turns east.
        let identity = Rotation::<Gcrf, Itrf>::from_matrix(Matrix3::identity());
        let later = earth_rotation(&identity, &Vector3::z(), Seconds(3600.0));
        let r = later * Position::new(Vector3::x());
        assert!(r.km.y < 0.0);
        assert_abs_diff_eq!(
            r.km.y.atan2(r.km.x),
            -OMEGA_EARTH_RAD_S * 3600.0,
            epsilon = 1e-12
        );
        // The pole is recovered from the two rotations, also when tilted.
        assert_abs_diff_eq!(
            rotation_pole(&identity, &later),
            Vector3::z(),
            epsilon = 1e-12
        );
        let tilted = Vector3::new(1e-6, -2e-6, 1.0).normalize();
        let turned = earth_rotation(&identity, &tilted, Seconds(600.0));
        assert_abs_diff_eq!(rotation_pole(&identity, &turned), tilted, epsilon = 1e-12);
        assert_eq!(rotation_pole(&identity, &identity), Vector3::z());
    }

    #[test]
    fn hermite_reproduces_the_nodes_and_a_circular_orbit() {
        let t0 = Epoch::from_gregorian_utc_at_midnight(2026, 12, 1);
        let (a, b) = (circular(t0, 7000.0, 0.0), circular(t0, 7000.0, 20.0));
        assert_eq!(hermite(&a, &b, a.epoch).position_km, a.position_km);
        let mid = hermite(&a, &b, t0 + 10.0);
        let truth = circular(t0, 7000.0, 10.0);
        assert!((mid.position_km - truth.position_km).norm() < 1e-5);
        assert!((mid.velocity_km_s - truth.velocity_km_s).norm() < 1e-6);
    }

    #[test]
    fn interval_velocity_is_the_derivative_of_the_position() {
        let t0 = Epoch::from_gregorian_utc_at_midnight(2026, 12, 1);
        let identity = Rotation::from_matrix(Matrix3::identity());
        let pole = Vector3::new(1e-3, 0.0, 1.0).normalize();
        let frames = [
            SampleFrame::new(identity, pole, Vector3::x()),
            SampleFrame::new(
                earth_rotation(&identity, &pole, Seconds(20.0)),
                pole,
                Vector3::x(),
            ),
        ];
        let a = Node::new(0.0, circular(t0, 7000.0, 0.0), &frames[0]);
        let b = Node::new(20.0, circular(t0, 7000.0, 20.0), &frames[1]);
        let interval = Interval { a: &a, b: &b };
        let (r1, v) = interval.point(10.0);
        let (r2, _) = interval.point(10.001);
        let (r0, _) = interval.point(9.999);
        assert!(((r2 - r0) / 0.002 - v).norm() < 1e-6, "{v}");
        assert_eq!(r1, interval.point(10.0).0);
        // The end of the interval matches the node at b.
        let (rb, vb) = interval.point(20.0);
        assert!((rb - b.r).norm() < 1e-6 && (vb - b.v).norm() < 1e-9);
    }

    #[test]
    fn sampled_pass_has_refined_boundaries_and_statistics() {
        // Overhead at 300 s; a 7000 km orbit stays above 30° for ~200 s.
        let found = scan(30.0, 20.0, 600.0, 300.0, true);
        let reference = scan(30.0, 0.25, 600.0, 300.0, false);
        assert_eq!(found.closed.len(), 1, "{found:?}");
        assert_eq!(reference.closed.len(), 1);
        let (p, r) = (&found.closed[0], &reference.closed[0]);
        assert!((p.start - r.start).to_seconds().abs() <= 1.0, "{p:?} {r:?}");
        assert!((p.end - r.end).to_seconds().abs() <= 1.0, "{p:?} {r:?}");
        assert!(p.max_elevation.0 > 89.9, "{p:?}");
        assert!((p.min_range.0 - (7000.0 - 6378.137)).abs() < 1e-2, "{p:?}");
        let t_over = Epoch::from_gregorian_utc_at_midnight(2026, 12, 1) + 300.0;
        assert!(
            (p.t_max_elevation - t_over).to_seconds().abs() <= 1.0,
            "{p:?}"
        );
        assert_eq!(found.started, [(SensorIndex(0), p.start)]);
        assert_eq!(found.open.len(), 0);
    }

    #[test]
    fn hidden_pass_needs_the_peak_search() {
        // A high mask leaves a few seconds around 310 s, between samples
        // at 300 and 320 s.
        let found = scan(87.0, 20.0, 600.0, 310.0, true);
        assert_eq!(found.closed.len(), 1, "{found:?}");
        let p = &found.closed[0];
        let duration = (p.end - p.start).to_seconds();
        assert!(duration > 0.0 && duration < 20.0, "{p:?}");
        assert!(p.max_elevation.0 > 89.9, "{p:?}");
        assert_eq!(scan(87.0, 20.0, 600.0, 310.0, false).closed.len(), 0);
    }

    #[test]
    fn pass_at_the_first_node_starts_truncated_and_stays_open() {
        let found = scan(10.0, 20.0, 200.0, 100.0, true);
        assert!(found.closed.is_empty(), "{found:?}");
        assert_eq!(found.open.len(), 1);
        assert!(found.open[0].start_truncated);
        assert_eq!(found.started.len(), 1);
    }
}
