//! The cut functions of the passes and their cut points: where the surface of a pass crosses an
//! edge whose ends have opposite signs.
//!
//! The paper's guarantees on the topology and the angles assume the cut point is the zero of the
//! cut function on the edge, not the zero of its linear interpolation (Labelle and Shewchuk
//! 2007, section 3). The planes get it in closed form from the signed distances of the two ends.
//! A level set is a black box. Its cut point is the one of bisection to `1e-13` of the edge (44
//! halvings, the middle of the last cell), found with fewer evaluations:
//!
//! 1. the Illinois method (regula falsi which halves the value kept at an end that stays twice in
//!    a row, so that both ends of the bracket move) estimates the zero; once its estimate moves
//!    less than [`BRACKET`] of the edge, the points that far either side of it are evaluated,
//!    which bracket the zero to `2 BRACKET` (the far end of the bracket itself moves only
//!    slowly), usually in 6 to 10 evaluations;
//! 2. bisection then runs as it would, but takes the sign at a midpoint farther than [`BRACKET`]
//!    from that bracket from the bracket's side instead of evaluating it, so that it evaluates
//!    only the ten or so midpoints near the zero.
//!
//! The result is bisection's, bit for bit, wherever the level set changes sign once along the
//! edge but for rounding noise within [`BRACKET`] of the zero: the level sets of the domains
//! round to about `1e-13` of an edge near their zeros, where bisection's last cells pick among
//! the noisy signs, and the second step takes exactly the decisions bisection takes there.
//!
//! No cut point takes more than [`MAX_EVALUATIONS`]: the Illinois method stops before an
//! evaluation after which the bisection of its bracket could no longer fit, by the bound of
//! [`guided_evaluations`] (12 midpoints for a bracket of `2 BRACKET`, all 44 for the whole edge).
//! Such a cut point, whose zero the Illinois method had not bracketed yet, is counted; its
//! bisection is still exactly bisection's.
//!
//! Every point is computed from its edge's two end points and a parameter `t`, so a cut point
//! does not depend on the order in which the edges are visited. A cut point within
//! [`PLANE_SNAP`] of the spacing from a plane of the box is put on the plane.

use super::{P3, lerp};

/// The steps of bisection: its cell after 44 halvings of the edge, `2^-44` (5.7e-14), is the
/// first below `1e-13` of the edge.
const BISECTION_STEPS: usize = 44;

/// The width (relative to the edge) to which the Illinois method brackets the zero, `2^-36`
/// (1.5e-11): about a hundred times the rounding noise of the level sets near their zeros, and
/// bisection's last 8 halvings below it.
const BRACKET: f64 = 1.0 / (1u64 << 36) as f64;

/// The most evaluations of a level set for one cut point.
const MAX_EVALUATIONS: usize = 60;

/// The most midpoints bisection evaluates when it knows the side of every midpoint outside a
/// window of the width `w` (relative to the edge). Let `m` be the first midpoint it evaluates in
/// the window. Every later cell lies in a half of `m`'s cell, with `m` as an end, so a later
/// midpoint of a cell of width `2^-k` lies at least `2^-(k + 1)` from `m`: in the window only if
/// `2^-(k + 1) <= w`. Those are the halvings `k_min` to the last, at most `44 - k_min` of them,
/// and `m` itself.
pub(super) fn guided_evaluations(w: f64) -> usize {
    let (mut k_min, mut half) = (0, 0.5f64);
    while k_min < BISECTION_STEPS && half > w {
        k_min += 1;
        half *= 0.5;
    }
    (1 + BISECTION_STEPS - k_min).min(BISECTION_STEPS)
}

/// A cut point closer to a plane of the box than this fraction of the spacing is put on it.
const PLANE_SNAP: f64 = 1e-9;

/// The function a pass cuts: positive on the side the domain keeps.
pub(super) enum CutFunction<'a> {
    /// The planes `z = lo` and `z = hi` of the box: `min(z - lo, hi - z)`.
    Planes { lo: f64, hi: f64 },
    /// A level set of the domain.
    LevelSet(&'a (dyn Fn(P3) -> f64 + 'a)),
}

/// How the cut points of a level set are found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CutMethod {
    /// The bracket of the Illinois method, finished by bisection (see the module).
    Illinois,
    /// Bisection alone, for the test which compares the two.
    #[cfg(test)]
    Bisection,
}

/// A cut point: on the edge `key` (its vertices ascending) at the fraction `t` of it from
/// `key.0`; `alive` until warping moves one of its ends.
pub(super) struct Cut {
    pub(super) key: (u32, u32),
    pub(super) x: P3,
    pub(super) t: f64,
    pub(super) alive: bool,
}

/// The work of the cut points of a level set: its evaluations and the cut points which fell back
/// to bisection.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CutCounts {
    pub(super) evaluations: usize,
    pub(super) fallbacks: usize,
}

impl CutFunction<'_> {
    /// The value at `x`.
    pub(super) fn value(&self, x: P3) -> f64 {
        match self {
            CutFunction::Planes { lo, hi } => (x[2] - lo).min(hi - x[2]),
            CutFunction::LevelSet(f) => f(x),
        }
    }

    /// The cut point on the edge from `a` (value `va`) to `b` (value `vb`), the two of opposite
    /// signs, neither zero: the fraction `t` of the edge from `a` and the point, put on the
    /// planes `planes` within `PLANE_SNAP h`.
    pub(super) fn cut(
        &self,
        [a, b]: [P3; 2],
        [va, vb]: [f64; 2],
        method: CutMethod,
        planes: [f64; 2],
        h: f64,
        counts: &mut CutCounts,
    ) -> (f64, P3) {
        let (t, mut x) = match *self {
            CutFunction::Planes { lo, hi } => {
                // The end outside the slab says which plane the edge crosses.
                let outside = if va < 0.0 { a[2] } else { b[2] };
                let z = if outside < lo { lo } else { hi };
                let (da, db) = (a[2] - z, b[2] - z);
                let t = da / (da - db);
                let mut x = lerp(a, b, t);
                x[2] = z;
                (t, x)
            }
            CutFunction::LevelSet(f) => {
                let along = |t: f64| f(lerp(a, b, t));
                let before = counts.evaluations;
                let t = match method {
                    CutMethod::Illinois => illinois(&along, va, vb, counts),
                    #[cfg(test)]
                    CutMethod::Bisection => bisection(&along, va > 0.0, |_| None, counts),
                };
                debug_assert!(counts.evaluations - before <= MAX_EVALUATIONS);
                (t, lerp(a, b, t))
            }
        };
        for z in planes {
            if (x[2] - z).abs() < PLANE_SNAP * h {
                x[2] = z;
            }
        }
        (t, x)
    }
}

/// The zero of `f` on `[0, 1]` by bisection to `2^-44`, `f(0)` positive if `positive_at_0` and
/// `f(1)` of the other sign: the middle of the last cell. A zero value counts as negative. The
/// side of a midpoint is `known(t)` (true: the side of 0) where that knows it, else evaluated.
pub(super) fn bisection(
    f: &dyn Fn(f64) -> f64,
    positive_at_0: bool,
    known: impl Fn(f64) -> Option<bool>,
    counts: &mut CutCounts,
) -> f64 {
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for _ in 0..BISECTION_STEPS {
        let t = 0.5 * (t0 + t1);
        let first = known(t).unwrap_or_else(|| {
            counts.evaluations += 1;
            (f(t) > 0.0) == positive_at_0
        });
        if first {
            t0 = t;
        } else {
            t1 = t;
        }
    }
    0.5 * (t0 + t1)
}

/// The zero of `f` on `[0, 1]`, `f(0) = v0` and `f(1) = v1` of opposite signs, neither zero:
/// bisection's, with the bracket of the Illinois method (see the module).
fn illinois(f: &dyn Fn(f64) -> f64, v0: f64, v1: f64, counts: &mut CutCounts) -> f64 {
    let positive_at_0 = v0 > 0.0;
    // The side of `t = 0`, as bisection decides it (a zero value counts as negative).
    let first = |v: f64| (v > 0.0) == positive_at_0;
    // The bracket: f(t0) on the side of 0 (value f0), f(t1) on the other (value f1).
    let (mut t0, mut f0, mut t1, mut f1) = (0.0f64, v0, 1.0f64, v1);
    // Which end the last step kept: -1 the upper, 1 the lower, 0 none yet.
    let mut kept = 0i8;
    let mut evaluations = 0;
    // The last point of the secant steps; once a step moves less than `BRACKET`, the two points
    // `BRACKET` either side of it are evaluated, which bracket the zero there if the estimate
    // has settled (the far end of a bracket moves only slowly under the Illinois method).
    let mut last = f64::NAN;
    // The window of the bisection after: the bracket and BRACKET either side.
    let window = |t0: f64, t1: f64| (t1 - t0) + 2.0 * BRACKET;
    while t1 - t0 > 2.0 * BRACKET {
        // Another evaluation only while the bisection of the window it leaves at worst still
        // fits the most evaluations; else that bisection takes over (counted).
        if evaluations + 1 + guided_evaluations(window(t0, t1)) > MAX_EVALUATIONS {
            counts.fallbacks += 1;
            break;
        }
        let mut t = t1 - f1 * (t1 - t0) / (f1 - f0);
        if !(t > t0 && t < t1) {
            t = 0.5 * (t0 + t1);
        }
        let settled = (t - last).abs() < BRACKET;
        last = t;
        let points = if settled {
            [Some(t - BRACKET), Some(t + BRACKET)]
        } else {
            [Some(t), None]
        };
        for t in points.into_iter().flatten() {
            if !(t > t0 && t < t1)
                || evaluations + 1 + guided_evaluations(window(t0, t1)) > MAX_EVALUATIONS
            {
                continue;
            }
            let v = f(t);
            evaluations += 1;
            if first(v) {
                (t0, f0) = (t, v);
                if kept == -1 {
                    f1 *= 0.5;
                }
                kept = -1;
            } else {
                (t1, f1) = (t, v);
                if kept == 1 {
                    f0 *= 0.5;
                }
                kept = 1;
            }
        }
    }
    counts.evaluations += evaluations;
    let (below, above) = (t0 - BRACKET, t1 + BRACKET);
    bisection(
        f,
        positive_at_0,
        |t| {
            if t < below {
                Some(true)
            } else if t > above {
                Some(false)
            } else {
                None
            }
        },
        counts,
    )
}
