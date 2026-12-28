//! Radau IIA method with 3 stages (order 5, L-stable) for the equations of a [`Tree`].
//!
//! In flow order the inputs of an edge are known when it is reached, so its three stage values
//! follow from a 3x3 system, `(I + h d A) U = u0 + h A g` (`d`: decay, `g`: inflow at the stages).
//! One sweep over the tree solves all stages exactly, without Newton iterations or a sparse
//! factorization. The equations are linear with constant coefficients, so for a step `h` the
//! solution of that system is a fixed operator of every edge, `U = m u0 + N g` with
//! `m = (I + h d A)^-1 1` and `N = h (I + h d A)^-1 A` ([`Radau::operator`]): the operators are
//! computed when the step changes and a sweep applies them, 12 products and no division per edge
//! and substance. The substances share the operators: no equation couples two of them.
//!
//! The error estimate is the one of the embedded method of order 3 (Hairer and Wanner, Solving
//! Ordinary Differential Equations II, IV.8), which the stage values give without another
//! solve: with `Z = U - u0`, `(gamma / h - J) e = f(t0, u0) + (e1 Z1 + e2 Z2 + e3 Z3) / h`,
//! solved in the same sweep; and the one of the state moved by it,
//! `(gamma / h - J) e' = f(t0, u0 + e) + (e1 Z1 + e2 Z2 + e3 Z3) / h`, which is the smaller one
//! where a jump of the inputs makes `e` far too large (as RADAU5 takes it).
//!
//! The values lie by position: the stage values `(position, stage, substance)`, the values at
//! the start of the step `(position, substance)` and the two errors `(position, estimate,
//! substance)`.

use std::ops::Range;

use crate::tree::Tree;

pub(crate) type Stages = [f64; 3];
type Matrix = [[f64; 3]; 3];

/// The operator of one edge for one step size: `m` (3 values), then the rows of `N`.
pub(crate) type Operator = [f64; 12];

/// How the stage values of an edge follow from its value and its inflow at the stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scheme {
    /// The Radau IIA collocation: order 5.
    #[default]
    Radau,
    /// The exact solution of the edge for the inflow as the parabola through its three stage
    /// values: order 3, and exact for a constant inflow at any stiffness. No error estimate.
    Exponential,
}

/// Coefficients of the method and of `(I + z A)^-1 = (I + z B + z² C) / det(z)` (Cayley-Hamilton:
/// `B = tr(A) I - A`, `C = adj(A)`).
pub(crate) struct Radau {
    pub(crate) c: Stages,
    pub(crate) a: Matrix,
    b: Matrix,
    adj: Matrix,
    trace: f64,
    minors: f64,
    det: f64,
    /// The real eigenvalue of `A^-1` and the weights of the error estimate.
    pub(crate) gamma: f64,
    pub(crate) e: Stages,
    /// The parabolas which are 1 at one stage and 0 at the others: `lagrange[r][k]` the
    /// coefficient of `x^k` of the one of stage `r`.
    lagrange: Matrix,
}

impl Radau {
    pub(crate) fn new() -> Self {
        let s = 6f64.sqrt();
        let a = [
            [
                (88.0 - 7.0 * s) / 360.0,
                (296.0 - 169.0 * s) / 1800.0,
                (-2.0 + 3.0 * s) / 225.0,
            ],
            [
                (296.0 + 169.0 * s) / 1800.0,
                (88.0 + 7.0 * s) / 360.0,
                (-2.0 - 3.0 * s) / 225.0,
            ],
            [(16.0 - s) / 36.0, (16.0 + s) / 36.0, 1.0 / 9.0],
        ];
        let c = [(4.0 - s) / 10.0, (4.0 + s) / 10.0, 1.0];
        let trace = a[0][0] + a[1][1] + a[2][2];
        let mut b = [[0.0; 3]; 3];
        let mut adj = [[0.0; 3]; 3];
        let mut lagrange = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                b[i][j] = if i == j { trace } else { 0.0 } - a[i][j];
                // cofactor (j, i), cyclic indices give the sign
                let (r, q) = ((j + 1) % 3, (i + 1) % 3);
                let (r2, q2) = ((j + 2) % 3, (i + 2) % 3);
                adj[i][j] = a[r][q] * a[r2][q2] - a[r][q2] * a[r2][q];
            }
            // (x - p)(x - q) / ((c_i - p)(c_i - q)) with the other two stages p, q
            let (p, q) = (c[(i + 1) % 3], c[(i + 2) % 3]);
            let scale = 1.0 / ((c[i] - p) * (c[i] - q));
            lagrange[i] = [p * q * scale, -(p + q) * scale, scale];
        }
        let minors = adj[0][0] + adj[1][1] + adj[2][2];
        let det = a[0][0] * adj[0][0] + a[0][1] * adj[1][0] + a[0][2] * adj[2][0];
        Self {
            c,
            a,
            b,
            adj,
            trace,
            minors,
            det,
            gamma: 30.0 / (6.0 + 81f64.cbrt() - 9f64.cbrt()),
            e: [-(13.0 + 7.0 * s) / 3.0, (-13.0 + 7.0 * s) / 3.0, -1.0 / 3.0],
            lagrange,
        }
    }

    /// The operator of `u' = g - d u` for the step `h`.
    pub(crate) fn operator(&self, scheme: Scheme, d: f64, h: f64) -> Operator {
        match scheme {
            Scheme::Radau => self.collocation(d, h),
            Scheme::Exponential => self.exponential(d, h),
        }
    }

    fn collocation(&self, d: f64, h: f64) -> Operator {
        let z = h * d;
        let scale = 1.0 / (1.0 + z * (self.trace + z * (self.minors + z * self.det)));
        let mut inverse = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                let identity = if i == j { 1.0 } else { 0.0 };
                inverse[i][j] = scale * (identity + z * (self.b[i][j] + z * self.adj[i][j]));
            }
        }
        let mut operator = [0.0; 12];
        for i in 0..3 {
            operator[i] = inverse[i][0] + inverse[i][1] + inverse[i][2];
            for j in 0..3 {
                operator[3 + 3 * i + j] = h
                    * (inverse[i][0] * self.a[0][j]
                        + inverse[i][1] * self.a[1][j]
                        + inverse[i][2] * self.a[2][j]);
            }
        }
        operator
    }

    /// `U_s = exp(-z c_s) u0 + h Σ_r g_r ∫_0^{c_s} exp(-z (c_s - x)) L_r(x) dx` with the
    /// parabolas `L_r` through the stages.
    fn exponential(&self, d: f64, h: f64) -> Operator {
        let z = h * d;
        let mut operator = [0.0; 12];
        for s in 0..3 {
            let c = self.c[s];
            operator[s] = (-z * c).exp();
            // I_k = ∫_0^c exp(-z (c - x)) x^k dx
            let mut moments = [0.0; 3];
            if z * c < 0.5 {
                // c^(k + 1) k! Σ_n (-z c)^n / (k + 1 + n)!
                let mut factorial = 1.0;
                for (k, moment) in moments.iter_mut().enumerate() {
                    factorial *= (k + 1) as f64;
                    let mut term = 1.0 / factorial;
                    let mut sum = 0.0;
                    for n in 0..24 {
                        sum += term;
                        term *= -z * c / (k + 2 + n) as f64;
                    }
                    *moment = c.powi(k as i32 + 1) * sum * factorial / (k + 1) as f64;
                }
            } else {
                moments[0] = -(-z * c).exp_m1() / z;
                moments[1] = (c - moments[0]) / z;
                moments[2] = (c * c - 2.0 * moments[1]) / z;
            }
            for r in 0..3 {
                let l = &self.lagrange[r];
                operator[3 + 3 * s + r] =
                    h * (l[0] * moments[0] + l[1] * moments[1] + l[2] * moments[2]);
            }
        }
        operator
    }
}

/// The values a sweep reads and writes, by position.
pub(crate) struct Values<'a> {
    pub(crate) stages: &'a mut [f64],
    pub(crate) u: &'a mut [f64],
    pub(crate) error: &'a mut [f64],
}

/// The error estimate of a sweep: `gamma / h`, the weights `e / h` and the tolerances.
#[derive(Clone, Copy)]
pub(crate) struct Estimate {
    pub(crate) gamma: f64,
    pub(crate) weights: Stages,
    pub(crate) abstol: f64,
    pub(crate) reltol: f64,
}

/// What a sweep returns: the largest errors relative to the tolerance (the estimate and the
/// estimate of the state moved by it; 0 without estimate) and the sum of the new values, which
/// is not finite if one of them is not.
#[derive(Clone, Copy, Default)]
pub(crate) struct Swept {
    pub(crate) error: f64,
    pub(crate) error_moved: f64,
    pub(crate) sum: f64,
}

impl Swept {
    pub(crate) fn merge(self, other: Swept) -> Swept {
        Swept {
            error: self.error.max(other.error),
            error_moved: self.error_moved.max(other.error_moved),
            sum: self.sum + other.sum,
        }
    }
}

/// What a sweep reads of the tree and of the step.
pub(crate) struct Step<'a> {
    pub(crate) tree: &'a Tree,
    pub(crate) operators: &'a [Operator],
    pub(crate) substances: usize,
    pub(crate) estimate: Option<Estimate>,
}

impl Step<'_> {
    /// Sweeps the positions `range`, which the values `own` start at; the positions before the
    /// end of `shared` are read from `shared`. Without an error estimate the new values are
    /// written to `u`; with one, `u` keeps the values at the start of the step.
    ///
    /// The usual numbers of substances have a sweep of their own, in which the loops over the
    /// substances have a fixed length (and are vectorized); every sweep does the same arithmetic
    /// in the same order, so the values do not depend on which one is taken.
    pub(crate) fn sweep(&self, range: Range<usize>, shared: &Values, own: &mut Values) -> Swept {
        match self.substances {
            1 => self.sweep_of::<1>(range, shared, own),
            2 => self.sweep_of::<2>(range, shared, own),
            3 => self.sweep_of::<3>(range, shared, own),
            4 => self.sweep_of::<4>(range, shared, own),
            6 => self.sweep_of::<6>(range, shared, own),
            8 => self.sweep_of::<8>(range, shared, own),
            12 => self.sweep_of::<12>(range, shared, own),
            16 => self.sweep_of::<16>(range, shared, own),
            _ => self.sweep_of_any(range, shared, own),
        }
    }

    /// The sweep of `K` substances; not inlined, so that each is compiled on its own.
    #[inline(never)]
    fn sweep_of<const K: usize>(
        &self,
        range: Range<usize>,
        shared: &Values,
        own: &mut Values,
    ) -> Swept {
        let tree = self.tree;
        let shared_stages = shared.stages.as_chunks::<K>().0.as_chunks::<3>().0;
        let shared_u = shared.u.as_chunks::<K>().0;
        let shared_error = shared.error.as_chunks::<K>().0.as_chunks::<2>().0;
        let stages = own.stages.as_chunks_mut::<K>().0.as_chunks_mut::<3>().0;
        let u = own.u.as_chunks_mut::<K>().0;
        let error = own.error.as_chunks_mut::<K>().0.as_chunks_mut::<2>().0;
        let split = shared_u.len();
        let start = range.start;
        let mut swept = Swept::default();
        for i in range {
            let at = i - start;
            let (done, rest) = stages.split_at_mut(at);
            // the inflow at the stages
            let mut g = [[0.0; K]; 3];
            for e in tree.inputs_of(i) {
                let (j, c) = (tree.input[e] as usize, tree.coefficient[e]);
                let input = if j < split {
                    &shared_stages[j]
                } else {
                    &done[j - start]
                };
                for s in 0..3 {
                    for q in 0..K {
                        g[s][q] += c * input[s][q];
                    }
                }
            }
            let o = &self.operators[i];
            // by stage, and stored as a whole: the next edge of a path loads these values at
            // once, and in this form the compiler stores them as it loads them (measured against
            // the loop by substance, which is about 1.5 times slower for one substance)
            let out = &mut rest[0];
            let mut z = [[0.0; K]; 3];
            for s in 0..3 {
                let n = &o[3 + 3 * s..6 + 3 * s];
                for q in 0..K {
                    z[s][q] = o[s] * u[at][q] + (n[0] * g[0][q] + n[1] * g[1][q] + n[2] * g[2][q]);
                }
            }
            *out = z;
            let Some(estimate) = self.estimate else {
                u[at] = z[2];
                swept.sum += z[2].iter().sum::<f64>();
                continue;
            };
            // of the inputs: Σ c (u + e) and Σ c e'
            let (errors_done, errors_rest) = error.split_at_mut(at);
            let mut sums = [[0.0; K]; 2];
            for e in tree.inputs_of(i) {
                let (j, c) = (tree.input[e] as usize, tree.coefficient[e]);
                let (value, errors) = if j < split {
                    (&shared_u[j], &shared_error[j])
                } else {
                    (&u[j - start], &errors_done[j - start])
                };
                for q in 0..K {
                    sums[0][q] += c * (value[q] + errors[0][q]);
                    sums[1][q] += c * errors[1][q];
                }
            }
            let d = tree.decay[i];
            let scale = 1.0 / (estimate.gamma + d);
            let w = estimate.weights;
            let u = &u[at];
            for q in 0..K {
                let (z0, z1, u1, u0) = (z[0][q], z[1][q], z[2][q], u[q]);
                let difference = w[0] * (z0 - u0) + w[1] * (z1 - u0) + w[2] * (u1 - u0);
                let rate = sums[0][q] - d * u0 + difference;
                let e = rate * scale;
                let moved = (rate - d * e + sums[1][q]) * scale;
                (sums[0][q], sums[1][q]) = (e, moved);
                let weight = 1.0 / (estimate.abstol + estimate.reltol * u0.abs().max(u1.abs()));
                swept.error = swept.error.max(e.abs() * weight);
                swept.error_moved = swept.error_moved.max(moved.abs() * weight);
                swept.sum += u1 + e;
            }
            errors_rest[0] = sums;
        }
        swept
    }

    /// The sweep of any number of substances.
    fn sweep_of_any(&self, range: Range<usize>, shared: &Values, own: &mut Values) -> Swept {
        let tree = self.tree;
        let k = self.substances;
        let split = shared.u.len() / k;
        let start = range.start;
        let mut swept = Swept::default();
        for i in range {
            let at = i - start;
            let (done, rest) = own.stages.split_at_mut(3 * k * at);
            let out = &mut rest[..3 * k];
            // the inflow at the stages
            out.fill(0.0);
            for e in tree.inputs_of(i) {
                let (j, c) = (tree.input[e] as usize, tree.coefficient[e]);
                let input = if j < split {
                    &shared.stages[3 * k * j..3 * k * (j + 1)]
                } else {
                    &done[3 * k * (j - start)..3 * k * (j - start + 1)]
                };
                for (out, input) in out.iter_mut().zip(input) {
                    *out += c * input;
                }
            }
            let o = &self.operators[i];
            let (s0, others) = out.split_at_mut(k);
            let (s1, s2) = others.split_at_mut(k);
            let Some(estimate) = self.estimate else {
                let u = &mut own.u[k * at..k * (at + 1)];
                let mut sum = 0.0;
                for (((s0, s1), s2), u) in s0.iter_mut().zip(s1).zip(s2).zip(u) {
                    let (g0, g1, g2, u0) = (*s0, *s1, *s2, *u);
                    *s0 = o[0] * u0 + (o[3] * g0 + o[4] * g1 + o[5] * g2);
                    *s1 = o[1] * u0 + (o[6] * g0 + o[7] * g1 + o[8] * g2);
                    let u1 = o[2] * u0 + (o[9] * g0 + o[10] * g1 + o[11] * g2);
                    *s2 = u1;
                    *u = u1;
                    sum += u1;
                }
                swept.sum += sum;
                continue;
            };
            // of the inputs: Σ c (u + e) and Σ c e'
            let values: &[f64] = own.u;
            let (errors_done, errors_rest) = own.error.split_at_mut(2 * k * at);
            let (error, error_moved) = errors_rest[..2 * k].split_at_mut(k);
            error.fill(0.0);
            error_moved.fill(0.0);
            for e in tree.inputs_of(i) {
                let (j, c) = (tree.input[e] as usize, tree.coefficient[e]);
                let (value, errors) = if j < split {
                    (&shared.u[k * j..], &shared.error[2 * k * j..])
                } else {
                    let j = j - start;
                    (&values[k * j..], &errors_done[2 * k * j..])
                };
                for q in 0..k {
                    error[q] += c * (value[q] + errors[q]);
                    error_moved[q] += c * errors[k + q];
                }
            }
            let d = tree.decay[i];
            let scale = 1.0 / (estimate.gamma + d);
            let w = estimate.weights;
            let u = &values[k * at..k * (at + 1)];
            for q in 0..k {
                let (g0, g1, g2, u0) = (s0[q], s1[q], s2[q], u[q]);
                let z0 = o[0] * u0 + (o[3] * g0 + o[4] * g1 + o[5] * g2);
                let z1 = o[1] * u0 + (o[6] * g0 + o[7] * g1 + o[8] * g2);
                let u1 = o[2] * u0 + (o[9] * g0 + o[10] * g1 + o[11] * g2);
                (s0[q], s1[q], s2[q]) = (z0, z1, u1);
                let difference = w[0] * (z0 - u0) + w[1] * (z1 - u0) + w[2] * (u1 - u0);
                let rate = error[q] - d * u0 + difference;
                let e = rate * scale;
                let moved = (rate - d * e + error_moved[q]) * scale;
                (error[q], error_moved[q]) = (e, moved);
                let weight = 1.0 / (estimate.abstol + estimate.reltol * u0.abs().max(u1.abs()));
                swept.error = swept.error.max(e.abs() * weight);
                swept.error_moved = swept.error_moved.max(moved.abs() * weight);
                swept.sum += u1 + e;
            }
        }
        swept
    }
}
