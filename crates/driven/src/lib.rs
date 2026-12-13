//! The arithmetic of the driven coupling of the cells to the transport, shared by the finite
//! elements (`simulation`) and the voxel engine (`voxel`), and repeated operation for operation by
//! the voxel engine's CUDA kernels. Pure functions, apart from the limits a test or a benchmark
//! sets ([`set_limits`]); no dependencies.
//!
//! Per split step of length `h`, per cell (or tissue voxel) and linked species (see
//! `docs/methods/cells.md`, "Driven coupling"):
//!
//! - the transport steps the field with the exchange of the cells as an implicit sink
//!   `-kappa S u` and an explicit source `f` ([`Coefficients`]), `S` the storage of the blood
//!   (the blood volume of the element or voxel);
//! - the cells advance along the linear path of the blood ([`drive`]) with the time mean the
//!   transport had and its value at the end, and find their exchange `E`;
//! - the exchange gives the coefficients of the next pass ([`coefficients`]): from the secant of
//!   the exchange in the blood through two passes (a relaxation), or the chord of the pass alone.
//!   A link whose exchange does not read its own field takes its release alone
//!   ([`release_only`]);
//! - the pass is at its fixed point where [`distance`] is at most 1 for every cell and link, and
//!   its remainder is safe where [`safety_ratio`] is at most 1; [`verdict`] decides whether the
//!   step is accepted, passes again or is clamped.
//!
//! **The guard.** A secant is taken only where the blood holds more than the cells resolve
//! (`max(|cbar|, |cbar0|) S > a`, `a` the floor) and where its slope is finite; a relaxation is
//! taken only where both its coefficients are finite. Otherwise the chord replaces it. Without
//! the guard, in the voxel engine's spike of this coupling, cells which release into a field near
//! zero by an export which does not read it (their release changing between passes through their
//! other links) gave a secant from means 2e-13 mM apart, whose slope overflowed and took the
//! field to NaN.
//!
//! **Reductions.** The largest [`distance`] and [`safety_ratio`] over the cells, links and
//! processes are taken of their [`reduction_key`]s, never of the values: a NaN must read as
//! neither at the fixed point nor safe, which `max` (and CUDA's `fmax`) would lose.
//!
//! [`ACCEPT_TOL`], [`MAX_PASSES`] and [`SAFE_PASSES`] are internal constants, not settings of a
//! study; tests and benchmarks set others with [`set_limits`].

use std::sync::{Mutex, PoisonError};

/// The relative change of the exchange of a cell between the coefficients of a pass and the
/// ones it finds, relative to the larger of the exchange and the amount the element holds,
/// within which the coefficients are at their fixed point ([`distance`]).
pub const ACCEPT_TOL: f64 = 1e-3;

/// The most passes of a split step: one without its fixed point by then is accepted with its
/// remainder, where that remainder is safe ([`verdict`]).
pub const MAX_PASSES: usize = 3;

/// The most passes of a split step whose remainder is not safe after [`MAX_PASSES`] passes: the
/// passes go on until it is safe, and after these the remainder is clamped ([`verdict`]).
pub const SAFE_PASSES: usize = 20;

/// The relative difference of the means of two passes above which their secant is taken
/// ([`coefficients`]).
pub const SECANT_SPREAD: f64 = 1e-3;

/// A value of the blood below zero by more than this, relative to the values it was computed
/// from, is counted as clamped; within it, it is rounding ([`beyond_rounding`]).
pub const CLAMP_ROUNDING: f64 = 1e-12;

/// The limits of the passes of the driven coupling: [`MAX_PASSES`], [`SAFE_PASSES`] and
/// [`ACCEPT_TOL`] by default, others only through [`set_limits`] (tests and benchmarks).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// The most passes before a step is accepted without its fixed point ([`MAX_PASSES`]).
    pub max_passes: usize,
    /// The most passes for a safe remainder ([`SAFE_PASSES`]); taken as at least `max_passes`.
    pub safe_passes: usize,
    /// The tolerance of the fixed point ([`ACCEPT_TOL`]).
    pub accept_tol: f64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_passes: MAX_PASSES,
            safe_passes: SAFE_PASSES,
            accept_tol: ACCEPT_TOL,
        }
    }
}

/// The limits set by [`set_limits`], `None` for the constants.
static LIMITS: Mutex<Option<Limits>> = Mutex::new(None);

/// Sets the limits of the driven coupling of the simulations made from now on in this process
/// (`None`: [`MAX_PASSES`], [`SAFE_PASSES`] and [`ACCEPT_TOL`]): for tests and benchmarks, which
/// set the same on every process. Not a setting of a study.
///
/// Panics for a limit which is not positive.
#[doc(hidden)]
pub fn set_limits(limits: Option<Limits>) {
    if let Some(l) = limits {
        assert!(
            l.max_passes > 0 && l.safe_passes > 0 && l.accept_tol > 0.0,
            "positive limits: {l:?}"
        );
    }
    *LIMITS.lock().unwrap_or_else(PoisonError::into_inner) = limits;
}

/// The limits of the simulations made now: those of [`set_limits`], else the constants.
pub fn limits() -> Limits {
    LIMITS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .unwrap_or_default()
}

/// The drive of a cell over a step: the linear path of the blood it sees, `start + slope t` for
/// `t` in `[0, h]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drive {
    /// The value of the path at the start of the step (mM).
    pub start: f64,
    /// The slope of the path (mM/s).
    pub slope: f64,
    /// The mean of the path over the step, `start + slope h / 2` (mM): the time mean of the
    /// blood, at least zero.
    pub mean: f64,
    /// Whether a time mean below zero beyond the rounding of the values was clamped at zero.
    pub clamped: bool,
}

/// Whether a value of the blood below zero is beyond the rounding of `scale`, the magnitude of
/// the values it was computed from: `value < -CLAMP_ROUNDING scale`. A clamp of such a value at
/// zero is counted; a clamp within it is rounding and is not. With `scale` 0, every value below
/// zero is beyond it.
///
/// The scale is that of the values before any clamp at zero, never a clamped value. The two
/// engines differ in it (ruling F-e):
///
/// - **the finite elements**: a remainder which empties an element changes its nodes, which it
///   shares with its neighbours, and leaves its values below zero by the rounding of what it
///   held. Its scale is what it held before the remainder, kept per cell from step to step while
///   it stays empty (`simulation`'s `Driven::scale`);
/// - **the voxel engine**: its commit writes an exact 0 wherever its clamp empties a voxel, which
///   shares nothing, so no rounding below zero is left. Its scale is the values of the step
///   itself, `max(m0, m1)`, with no array kept from step to step.
pub fn beyond_rounding(value: f64, scale: f64) -> bool {
    value < -CLAMP_ROUNDING * scale
}

/// The drive of a cell over a step of length `h` whose blood has the value `m1` at its end and
/// the time mean `mbar` (as the transport integrated it): the linear path of the mean `mbar`
/// which ends at `m1`, from `2 mbar - m1`, or from 0 to `2 mbar` where that start would be below
/// zero; never negative.
///
/// Preconditions: `m1 >= 0` (the caller clamps the end value at zero first, as it clamps every
/// mean it drives with; checked in debug builds) and `h > 0`.
///
/// A time mean below zero is set to zero, and counted ([`Drive::clamped`]) where it is
/// [`beyond_rounding`] of `scale`: the magnitude of the values the time mean was computed from.
/// On the finite elements that is the larger of the ends and of the element's rounding scale
/// kept from step to step (what it held before a remainder emptied it); on the voxel engine,
/// whose commit leaves an emptied voxel at an exact 0, `max(m0, m1)` of the step (ruling F-e,
/// see [`beyond_rounding`]). A guard which never fires while the transport keeps the field
/// non-negative.
pub fn drive(m1: f64, mbar: f64, h: f64, scale: f64) -> Drive {
    // A NaN passes: it is refused by the pass's safety ratio, with the element named.
    debug_assert!(
        m1 >= 0.0 || m1.is_nan(),
        "the drive's end value is clamped at zero first: {m1}"
    );
    let mut clamped = false;
    let mut mbar = mbar;
    if mbar < 0.0 {
        clamped = beyond_rounding(mbar, scale);
        mbar = 0.0;
    }
    let start = 2.0 * mbar - m1;
    let (start, slope) = if start >= 0.0 {
        (start, (m1 - start) / h)
    } else {
        (0.0, 2.0 * mbar / h)
    };
    Drive {
        start,
        slope,
        mean: start + 0.5 * slope * h,
        clamped,
    }
}

/// The mean of the path and the exchange of the cells in the pass before, for the secant of
/// [`coefficients`]. The exchange follows from the coefficients of that pass ([`history`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Before {
    /// The mean of the path of the pass before (mM).
    pub mean: f64,
    /// The exchange the cells found in the pass before (an amount, mM times the storage's unit).
    pub exchanged: f64,
}

/// The exchange of the cells as terms of the transport: the implicit sink `-kappa S u` and the
/// explicit source `f`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coefficients {
    /// The clearance coefficient `kappa` (1/s), never negative.
    pub kappa: f64,
    /// The release `f` (an amount rate), never negative.
    pub source: f64,
}

impl Coefficients {
    /// No exchange.
    const NONE: Coefficients = Coefficients {
        kappa: 0.0,
        source: 0.0,
    };
}

/// The coefficients of the next pass of a cell whose pass drove it at the mean `mean` of the blood
/// and found the exchange `exchanged` over a step of length `h`, with `storage` the storage `S`
/// of the blood and `floor` the amount the cells resolve (their absolute tolerance as an amount);
/// `before` the mean and the exchange of the pass before in the same step, if any, and `slope` the
/// slope `b / h` of the exchange in the blood (per s), kept by the caller from pass to pass and
/// from step to step (0 while none is known).
///
/// The exchange is taken as linear in the blood, `E = a - b cbar`:
///
/// - **the secant** through this pass and the one before sets `slope` where their means differ by
///   more than 1e-3 of the larger, the blood holds more than the cells resolve
///   (`max(|cbar|, |cbar0|) S > floor`, the guard), `b > 0` (the cells take up more, or give
///   less, from more blood) and `b / h` is finite; else `slope` stays;
/// - **the relaxation**, with a slope and `a = E + b cbar >= 0`: `kappa = b / (h S)` and
///   `f = a / h`, a relaxation of the blood towards `a / b` at the rate of the cells, which the
///   transport makes implicit; taken where both are finite;
/// - **the chord**, otherwise: a net uptake beyond the floor as the sink
///   `kappa = -E / (h S cbar)` (where finite), a net release beyond the floor as the source
///   `f = E / h`, nothing within the floor.
///
/// Preconditions: `h > 0`, `storage >= 0` and `floor >= 0` (a storage of 0 takes no secant, no
/// relaxation and no uptake chord). Every coefficient returned is finite and non-negative for
/// finite arguments.
pub fn coefficients(
    before: Option<Before>,
    slope: &mut f64,
    mean: f64,
    exchanged: f64,
    h: f64,
    storage: f64,
    floor: f64,
) -> Coefficients {
    if let Some(b0) = before {
        let dm = mean - b0.mean;
        let larger = mean.abs().max(b0.mean.abs());
        if dm.abs() > SECANT_SPREAD * larger && larger * storage > floor {
            let b = -(exchanged - b0.exchanged) / dm;
            let s = b / h;
            if b > 0.0 && s.is_finite() {
                *slope = s;
            }
        }
    }
    if *slope > 0.0 && storage > 0.0 {
        let b = *slope * h;
        let a = exchanged + b * mean;
        if a >= 0.0 {
            let c = Coefficients {
                kappa: b / (h * storage),
                source: a / h,
            };
            if c.kappa.is_finite() && c.source.is_finite() {
                return c;
            }
        }
    }
    if exchanged < -floor && mean > 0.0 && storage > 0.0 {
        let kappa = -exchanged / (h * storage * mean);
        if kappa.is_finite() {
            Coefficients { kappa, source: 0.0 }
        } else {
            Coefficients::NONE
        }
    } else if exchanged > floor {
        let source = exchanged / h;
        if source.is_finite() {
            Coefficients { kappa: 0.0, source }
        } else {
            Coefficients::NONE
        }
    } else {
        Coefficients::NONE
    }
}

/// The coefficients of a link whose exchange does not read its own field: its release alone,
/// `kappa = 0` and `f = max(E, 0) / h`, never a slope. An uptake by such a link goes to the
/// remainder, so that the source is never negative.
pub fn release_only(exchanged: f64, h: f64) -> Coefficients {
    Coefficients {
        kappa: 0.0,
        source: exchanged.max(0.0) / h,
    }
}

/// The exchange the coefficients `c` give along a path of the mean `mean0` over a step of length
/// `h`, with the storage `storage`: `E = (f - kappa S cbar) h`.
///
/// The coefficients of a pass pass through the exchange that pass found at its mean (the
/// relaxation's line, the chord of an uptake and the chord of a release), so that the exchange of
/// the pass before ([`Before::exchanged`]) follows from its coefficients and its mean alone. Where
/// that pass gave no coefficients it gives 0: for an exchange within the floor, and also where
/// `|E|` exceeds the floor but [`coefficients`] took none, so that the history is not that
/// exchange: an uptake at a mean of 0 (no chord divides by it), a storage of 0, and a chord
/// which would not be finite. The same expression is the exchange `given` by a pass's
/// coefficients along its own path ([`distance`]).
pub fn history(c: Coefficients, storage: f64, mean0: f64, h: f64) -> f64 {
    (c.source - c.kappa * storage * mean0) * h
}

/// How far `value` is beyond `bound`, relative to it: `value / bound` for a positive bound. For a
/// bound at most 0 (zero, or negative): 0 where `value <= bound`, else infinite. A division would
/// give NaN (0 over 0) or minus infinity there; the finite elements' safety ratio divided, so
/// that this differs from it only where it gave NaN or minus infinity, which are now 0.
fn beyond(value: f64, bound: f64) -> f64 {
    if bound > 0.0 {
        value / bound
    } else if value <= bound {
        0.0
    } else {
        f64::INFINITY
    }
}

/// The distance of a pass from its fixed point, for one cell and link: the change between the
/// exchange the cells found, `exchanged`, and the one the pass's coefficients gave along its path,
/// `given` ([`history`]), relative to `accept_tol max(|E|, G) + floor`, with `end_amount` the
/// amount `G` the element holds at the end of the step. At most 1 at the fixed point. NaN where
/// an argument is NaN; reduce it by its [`reduction_key`].
pub fn distance(exchanged: f64, given: f64, end_amount: f64, floor: f64, accept_tol: f64) -> f64 {
    beyond(
        (exchanged - given).abs(),
        accept_tol * exchanged.abs().max(end_amount) + floor,
    )
}

/// The safety ratio of the remainder of one cell and link, `(carried - E) / (G + floor)`: what
/// giving the remainder back takes from the element, `carried` the amount the transport carried,
/// `exchanged` the exchange of the cells and `end_amount` the amount `G` the element holds at the
/// end of the step. Safe where at most 1 (it takes no more than the element holds).
///
/// For a bound `G + floor` at most 0: 0 where `carried - E` is at most the bound, else infinite
/// (never NaN nor minus infinity, see `beyond`).
///
/// The ratio is negative where the remainder gives to the element (`E > carried`). It is NaN
/// where an argument is NaN (a positive bound over a NaN difference), never for finite
/// arguments. A reduction of the ratios over cells and links takes their [`reduction_key`],
/// never `max(ratio, 0)`, which would read a NaN as a safe 0.
pub fn safety_ratio(carried: f64, exchanged: f64, end_amount: f64, floor: f64) -> f64 {
    beyond(carried - exchanged, end_amount + floor)
}

/// The key under which a [`distance`] or a [`safety_ratio`] is reduced (the largest over the
/// cells, links and processes): infinite for NaN, so that a NaN reads as neither at the fixed
/// point nor safe; `+0.0` for a value at most 0 (a negative ratio is as safe as 0, and `-0.0`
/// too); else the value. Every key is a non-negative double (never `-0.0`), whose bit pattern
/// orders as an unsigned integer as the value does: the device reduces the keys by integer
/// `atomicMax` on their bits, the CPU by `f64::max`, alike. `x.max(0.0)` or CUDA's `fmax` alone
/// would turn a NaN into 0.
pub fn reduction_key(x: f64) -> f64 {
    if x.is_nan() {
        f64::INFINITY
    } else if x > 0.0 {
        x
    } else {
        0.0
    }
}

/// What a pass of a split step leads to ([`verdict`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Another pass, from the checkpoint, with the coefficients this pass found.
    Again,
    /// The step is accepted with its remainder.
    Accept {
        /// Whether the pass is at its fixed point (else the step counts as unconverged).
        converged: bool,
        /// Whether the step took more than the most passes, for a safe remainder.
        guarded: bool,
    },
    /// The safe passes are spent and the remainder is still unsafe: the conservative clamp.
    Clamp,
}

/// The verdict on pass `pass` (from 1) of a split step, whose largest [`distance`] is `distance`
/// and largest [`safety_ratio`] is `ratio`:
///
/// 1. a pass at its fixed point (`distance <= 1`) is accepted, whatever its remainder: more
///    passes would repeat it;
/// 2. from `max_passes` on, a pass with a safe remainder (`ratio <= 1`) is accepted without its
///    fixed point;
/// 3. at `safe_passes` (at least `max_passes`) the remainder is clamped;
/// 4. otherwise the step passes again.
///
/// A step accepted after more than `max_passes` passes is `guarded`. A distance or ratio which is
/// NaN is neither at the fixed point nor safe.
///
/// `Accept { converged: true, .. }` may thus carry an unsafe remainder (`ratio > 1`), which the
/// finite elements never accept (they repeat their safe pass nearest to the fixed point, or halve
/// the step). So the commit must clamp wherever `R < -G` (the remainder `R = E - carried` takes
/// more than the element holds), per cell and link, whatever the verdict, not only on
/// [`Verdict::Clamp`].
pub fn verdict(pass: usize, distance: f64, ratio: f64, limits: &Limits) -> Verdict {
    let guarded = pass > limits.max_passes;
    if distance <= 1.0 {
        Verdict::Accept {
            converged: true,
            guarded,
        }
    } else if pass >= limits.max_passes && ratio <= 1.0 {
        Verdict::Accept {
            converged: false,
            guarded,
        }
    } else if pass >= limits.safe_passes.max(limits.max_passes) {
        Verdict::Clamp
    } else {
        Verdict::Again
    }
}

/// bfloat16, the upper half of a binary32: the device keeps the slope in it. Its range is the
/// binary32's (about 3.4e38), which the slopes need (about 1e8 at 500 um, beyond IEEE binary16's
/// 65 504); its precision is 2^-8 relative, which moves only the passes, not the accuracy (the
/// remainder is exact).
pub mod bf16 {
    /// The bfloat16 nearest to the binary32 nearest to `x`, ties to even (a binary32 beyond the
    /// largest bfloat16 by half an ulp or more goes to infinity).
    ///
    /// NaN encodes as its sign | `0x7fc0`, a quiet NaN (rounding its payload could carry it into
    /// infinity): the device must do the same, or never encode a NaN. A stored slope is never NaN
    /// ([`coefficients`](super::coefficients) takes only a positive, finite one).
    pub fn encode(x: f64) -> u16 {
        let bits = (x as f32).to_bits();
        if (x as f32).is_nan() {
            // The sign and a quiet NaN: rounding the payload could carry it into infinity.
            return ((bits >> 16) as u16 & 0x8000) | 0x7fc0;
        }
        let even = (bits >> 16) & 1;
        ((bits + 0x7fff + even) >> 16) as u16
    }

    /// The value of the bfloat16 `b`, exactly.
    pub fn decode(b: u16) -> f64 {
        f64::from(f32::from_bits(u32::from(b) << 16))
    }
}
