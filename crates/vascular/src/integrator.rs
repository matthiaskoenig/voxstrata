//! One tree with its values: the state of every substance, the operators of the current step
//! and the amounts which entered and left during the last time step.
//!
//! The blocks of a tree ([`Tree::partition`]) are swept on the threads of the rayon pool of the
//! caller ([`TreeIntegrator::advance_parallel`]). A block reads the trunk or the inputs and its
//! own edges and writes its own edges alone, so the values are those of one thread to the bit.
//!
//! The amounts follow from the stage values: over a step `h` the amount a flow `Q` carries out
//! of an edge is `h Q Σ_s b_s U_s` with the weights `b` of the method, the integral the method
//! itself takes of the equations. So the content of a tree changes by exactly what entered less
//! what left, to rounding ([`TreeIntegrator::amounts`]), and a coupling which hands on these
//! amounts loses nothing.

use std::ops::Range;

use rayon::prelude::*;

use crate::{
    control::{Controller, SolverOptions, Sweep},
    dose::Dose,
    error::SolverError,
    radau::{Estimate, Operator, Radau, Scheme, Step, Swept, Values},
    tree::Tree,
};

/// Two step sizes which differ by less are one: the times of a grid `t_min + k dt` give steps
/// which differ in their last bits, and the operators are not computed again for those.
const SAME_STEP: f64 = 1e-10;

/// Fewest integrated edges of a tree whose blocks are handed to the threads of the pool.
const MIN_EDGES_FOR_THREADS: usize = 4096;

/// The amounts of every substance which entered a tree from its inputs and left it during the
/// last time step.
#[derive(Debug, Clone, Copy)]
pub struct Amounts<'a> {
    pub entered: &'a [f64],
    pub left: &'a [f64],
}

/// The values of a tree and the sweeps over them.
pub(crate) struct TreeValues {
    pub(crate) tree: Tree,
    doses: Vec<Dose>,
    /// The number of substances.
    pub(crate) k: usize,
    method: Radau,
    scheme: Scheme,
    /// By position: the values `(position, substance)`, the stage values `(position, stage,
    /// substance)` and, with adaptive steps, the errors `(position, estimate, substance)`.
    pub(crate) u: Vec<f64>,
    pub(crate) stages: Vec<f64>,
    pub(crate) error: Vec<f64>,
    /// The operators of every position for the step `operators_h`.
    operators: Vec<Operator>,
    operators_h: f64,
    /// Of the last time step: the amounts which entered and left `(substance)`, the amounts
    /// which left at the edges the coupling reads `(terminal, substance)`, and its length.
    entered: Vec<f64>,
    left: Vec<f64>,
    delivered: Vec<f64>,
    elapsed: f64,
}

/// Copies the values of one position, a few numbers: one substance, the usual case, without the
/// call a copy of a slice of unknown length is.
#[inline(always)]
pub(crate) fn copy_values(to: &mut [f64], from: &[f64]) {
    if let ([to], [from]) = (&mut *to, from) {
        *to = *from;
    } else {
        to.copy_from_slice(from);
    }
}

/// `b_1 U_1 + b_2 U_2 + b_3 U_3` of the three stage values of one substance.
#[inline(always)]
fn weighted(stages: &[f64], b: [f64; 3]) -> f64 {
    b[0] * stages[0] + b[1] * stages[1] + b[2] * stages[2]
}

/// Adds the amounts the flows `(position, flow)` carry in a step to `out`, by substance.
fn add_amounts(flows: &[(u32, f64)], stages: &[f64], k: usize, b: [f64; 3], out: &mut [f64]) {
    if k == 1 {
        // four sums: one sum is a chain of additions as long as the list
        let mut sums = [0.0; 4];
        for (n, &(i, flow)) in flows.iter().enumerate() {
            let i = i as usize;
            sums[n % 4] += flow * weighted(&stages[3 * i..3 * i + 3], b);
        }
        out[0] += (sums[0] + sums[1]) + (sums[2] + sums[3]);
        return;
    }
    for &(i, flow) in flows {
        let i = i as usize;
        let (first, others) = stages[3 * k * i..3 * k * (i + 1)].split_at(k);
        let (second, third) = others.split_at(k);
        let stages = first.iter().zip(second).zip(third);
        for (out, ((first, second), third)) in out.iter_mut().zip(stages) {
            *out += flow * (b[0] * first + b[1] * second + b[2] * third);
        }
    }
}

/// Cuts `values` into the parts of `ranges`, which follow each other, `stride` values each.
fn cut<'a>(
    mut values: &'a mut [f64],
    ranges: &[Range<usize>],
    stride: usize,
) -> Vec<&'a mut [f64]> {
    let mut parts = Vec::with_capacity(ranges.len());
    for range in ranges {
        let (part, rest) = values.split_at_mut((stride * range.len()).min(values.len()));
        parts.push(part);
        values = rest;
    }
    parts
}

impl TreeValues {
    pub(crate) fn new(
        tree: Tree,
        doses: &[Dose],
        options: &SolverOptions,
    ) -> Result<Self, SolverError> {
        let k = doses.len();
        if k == 0 {
            return Err(SolverError::InvalidInput("no substance".into()));
        }
        let n = tree.len();
        let errors = if options.is_adaptive() { 2 * k * n } else { 0 };
        Ok(Self {
            doses: doses.to_vec(),
            k,
            method: Radau::new(),
            scheme: options.scheme(),
            u: vec![0.0; k * n],
            stages: vec![0.0; 3 * k * n],
            error: vec![0.0; errors],
            operators: vec![[0.0; 12]; n],
            operators_h: f64::NAN,
            entered: vec![0.0; k],
            left: vec![0.0; k],
            delivered: vec![0.0; k * tree.coupling_out.len()],
            elapsed: 0.0,
            tree,
        })
    }

    /// Concentration of substance `q` in the marginal edge of an inflow tree,
    /// `dose_concentration` in `ode_trees.jl`.
    fn dose_concentration(&self, q: usize, t: f64) -> f64 {
        self.doses[q].rate(t) / self.tree.root_flow
    }

    /// Sets the values of a position; an input keeps them over a step.
    fn set(&mut self, i: usize, values: &[f64]) {
        let k = self.k;
        let is_input = i < self.tree.n_inputs;
        // loops, not copies of slices: a call per position costs more than a few values
        for (q, &value) in values[..k].iter().enumerate() {
            self.u[k * i + q] = value;
            if is_input {
                for s in 0..3 {
                    self.stages[3 * k * i + k * s + q] = value;
                }
            }
        }
    }

    fn set_dose(&mut self, t: f64) {
        if let Some(i) = self.tree.dose_position {
            for q in 0..self.k {
                self.u[self.k * i + q] = self.dose_concentration(q, t);
            }
        }
    }

    /// Computes the operators of the step `h`, unless they are those of the last step.
    fn operators(&mut self, h: f64, parallel: bool) {
        if (h - self.operators_h).abs() <= SAME_STEP * h {
            return;
        }
        let (tree, method, scheme) = (&self.tree, &self.method, self.scheme);
        let first = tree.n_inputs;
        let operator =
            |(operator, d): (&mut Operator, &f64)| *operator = method.operator(scheme, *d, h);
        if parallel {
            self.operators[first..]
                .par_iter_mut()
                .zip(&tree.decay[first..])
                .for_each(operator);
        } else {
            self.operators[first..]
                .iter_mut()
                .zip(&tree.decay[first..])
                .for_each(operator);
        }
        self.operators_h = h;
    }

    /// The amount of every substance in the integrated edges.
    pub(crate) fn content(&self, out: &mut [f64]) {
        let k = self.k;
        out.fill(0.0);
        for i in self.tree.n_inputs..self.tree.len() {
            let volume = self.tree.volume[i];
            for (out, u) in out.iter_mut().zip(&self.u[k * i..k * (i + 1)]) {
                *out += volume * u;
            }
        }
    }
}

impl Sweep for TreeValues {
    fn begin(&mut self) {
        self.entered.fill(0.0);
        self.left.fill(0.0);
        self.delivered.fill(0.0);
        self.elapsed = 0.0;
    }

    fn sweep(&mut self, t: f64, h: f64, tolerances: Option<(f64, f64)>, parallel: bool) -> Swept {
        let parallel = parallel
            && self.tree.len() - self.tree.n_inputs >= MIN_EDGES_FOR_THREADS
            && self.tree.blocks.len() > 1;
        self.operators(h, parallel);
        let k = self.k;
        if let Some(i) = self.tree.dose_position {
            for q in 0..k {
                self.u[k * i + q] = self.dose_concentration(q, t);
                for s in 0..3 {
                    self.stages[3 * k * i + k * s + q] =
                        self.dose_concentration(q, t + self.method.c[s] * h);
                }
            }
        }
        // the step of the operators, which the step differs from by less than `SAME_STEP`
        let h = self.operators_h;
        let method = &self.method;
        let tree = &self.tree;
        let step = Step {
            tree,
            operators: &self.operators,
            substances: k,
            estimate: tolerances.map(|(abstol, reltol)| Estimate {
                gamma: method.gamma / h,
                weights: method.e.map(|e| e / h),
                abstol,
                reltol,
            }),
        };
        let n = tree.len();
        // the errors are as long as the values with the estimate, else empty
        let errors = if tolerances.is_some() { 2 * k } else { 0 };
        let (stages, u, error) = (&mut self.stages[..], &mut self.u[..], &mut self.error[..]);
        // the values before position `at`, and those from it on
        fn split<'a>(
            (stages, u, error): (&'a mut [f64], &'a mut [f64], &'a mut [f64]),
            at: usize,
            (k, errors): (usize, usize),
        ) -> (Values<'a>, Values<'a>) {
            let (stages, own_stages) = stages.split_at_mut(3 * k * at);
            let (u, own_u) = u.split_at_mut(k * at);
            let (error, own_error) = error.split_at_mut(errors * at);
            (
                Values { stages, u, error },
                Values {
                    stages: own_stages,
                    u: own_u,
                    error: own_error,
                },
            )
        }
        let strides = (k, errors);
        if !parallel {
            let (shared, mut own) = split((stages, u, error), tree.n_inputs, strides);
            return step.sweep(tree.n_inputs..n, &shared, &mut own);
        }
        let blocks = &tree.blocks;
        let sweep_blocks = |shared: &Values, own: Values| -> Swept {
            let parts = (
                cut(own.stages, blocks, 3 * k),
                cut(own.u, blocks, k),
                cut(own.error, blocks, errors),
                blocks.as_slice(),
            );
            let swept: Vec<Swept> = parts
                .into_par_iter()
                .map(|(stages, u, error, block)| {
                    step.sweep(block.clone(), shared, &mut Values { stages, u, error })
                })
                .collect();
            // in the order of the blocks: the sum is that of every number of threads
            swept.into_iter().fold(Swept::default(), Swept::merge)
        };
        if tree.blocks_follow_trunk() {
            // the inputs, the trunk, the blocks
            let (before, blocks) = split((stages, u, error), tree.trunk.end, strides);
            let trunk = {
                let all = (&mut *before.stages, &mut *before.u, &mut *before.error);
                let (shared, mut own) = split(all, tree.n_inputs, strides);
                step.sweep(tree.trunk.clone(), &shared, &mut own)
            };
            trunk.merge(sweep_blocks(&before, blocks))
        } else {
            // the inputs, the blocks, the trunk
            let (before, mut trunk) = split((stages, u, error), tree.trunk.start, strides);
            let blocks = {
                let all = (&mut *before.stages, &mut *before.u, &mut *before.error);
                let (shared, own) = split(all, tree.n_inputs, strides);
                sweep_blocks(&shared, own)
            };
            blocks.merge(step.sweep(tree.trunk.clone(), &before, &mut trunk))
        }
    }

    fn accept(&mut self, h: f64, adaptive: bool) {
        let k = self.k;
        let tree = &self.tree;
        // the values an input took at the end of the step, and with adaptive steps the new values
        let ends = if adaptive {
            tree.coupling_in.start..tree.len()
        } else {
            tree.coupling_in.clone()
        };
        let stages = self.stages[3 * k * ends.start..3 * k * ends.end].chunks_exact(3 * k);
        let values = self.u[k * ends.start..k * ends.end].chunks_exact_mut(k);
        for (u, stages) in values.zip(stages) {
            copy_values(u, &stages[2 * k..]);
        }
        // the amounts of the step: h Q Σ_s b_s U_s
        let b = self.method.a[2].map(|b| b * h);
        let stages = &self.stages[..];
        add_amounts(&tree.intakes, stages, k, b, &mut self.entered);
        add_amounts(&tree.exits, stages, k, b, &mut self.left);
        // what leaves at the edges the coupling reads leaves the tree
        let out = tree.coupling_out.iter().zip(&tree.coupling_flow);
        if k == 1 {
            let mut sums = [0.0; 4];
            for (n, ((&i, &flow), delivered)) in out.zip(&mut self.delivered).enumerate() {
                let amount = flow * weighted(&stages[3 * i..3 * i + 3], b);
                *delivered += amount;
                sums[n % 4] += amount;
            }
            self.left[0] += (sums[0] + sums[1]) + (sums[2] + sums[3]);
        } else {
            for ((&i, &flow), delivered) in out.zip(self.delivered.chunks_exact_mut(k)) {
                let (first, others) = stages[3 * k * i..3 * k * (i + 1)].split_at(k);
                let (second, third) = others.split_at(k);
                let stages = first.iter().zip(second).zip(third);
                let sums = delivered.iter_mut().zip(&mut self.left);
                for ((delivered, left), ((first, second), third)) in sums.zip(stages) {
                    let amount = flow * (b[0] * first + b[1] * second + b[2] * third);
                    *delivered += amount;
                    *left += amount;
                }
            }
        }
        self.elapsed += h;
    }

    fn kinks(&self, kinks: &mut Vec<f64>) {
        if self.tree.dose_position.is_some() {
            kinks.extend(self.doses.iter().map(|dose| dose.stop_time));
        }
    }

    fn jumps(&self) -> bool {
        self.tree.coupling_in_used
    }

    fn finish(&mut self, t_end: f64) {
        self.set_dose(t_end);
    }
}

/// A tree with its state. The state is kept by position ([`Tree`]),
/// [`TreeIntegrator::write_state`] writes it in the row order of the table.
pub struct TreeIntegrator {
    pub(crate) values: TreeValues,
    controller: Controller,
}

impl TreeIntegrator {
    /// `doses`: the dose of every substance. An outflow tree takes them for their number alone.
    pub fn new(tree: Tree, doses: &[Dose], options: SolverOptions) -> Result<Self, SolverError> {
        Ok(Self {
            values: TreeValues::new(tree, doses, &options)?,
            controller: Controller::new(options)?,
        })
    }

    /// A tree without a dose ([`Tree::network`], an outflow tree, the terminal part) with
    /// `substances` substances.
    pub fn with_substances(
        tree: Tree,
        substances: usize,
        options: SolverOptions,
    ) -> Result<Self, SolverError> {
        let none = Dose {
            dose: 0.0,
            hill: 1.0,
            stop_time: f64::INFINITY,
        };
        Self::new(tree, &vec![none; substances], options)
    }

    pub fn tree(&self) -> &Tree {
        &self.values.tree
    }

    /// The number of substances.
    pub fn substances(&self) -> usize {
        self.values.k
    }

    /// Accepted and rejected steps so far.
    pub fn n_steps(&self) -> (usize, usize) {
        (self.controller.n_steps, self.controller.n_rejected)
    }

    /// State by position, `(position, substance)`.
    pub(crate) fn state(&self) -> &[f64] {
        &self.values.u
    }

    /// Set the state from values in the row order of the table, `(row, substance)`.
    pub fn set_state(&mut self, values: &[f64]) {
        let k = self.values.k;
        for i in 0..self.values.tree.len() {
            let row = self.values.tree.row[i];
            self.values.set(i, &values[k * row..k * (row + 1)]);
        }
    }

    /// Write the state in the row order of the table, `(row, substance)`.
    pub fn write_state(&self, out: &mut [f64]) {
        let k = self.values.k;
        for (u, &row) in self.values.u.chunks_exact(k).zip(&self.values.tree.row) {
            out[k * row..k * (row + 1)].copy_from_slice(u);
        }
    }

    /// The marginal edge of an inflow tree is an input, not a state: set it to the dose at `t`.
    pub fn set_dose(&mut self, t: f64) {
        self.values.set_dose(t);
    }

    /// Concentrations of the edges connected to the terminals at the end of the last time step,
    /// `(terminal, substance)`.
    pub fn read_coupling(&self, out: &mut [f64]) {
        let k = self.values.k;
        for (out, &i) in out.chunks_exact_mut(k).zip(&self.values.tree.coupling_out) {
            copy_values(out, &self.values.u[k * i..k * (i + 1)]);
        }
    }

    /// The amounts which left the edges connected to the terminals during the last time step,
    /// `(terminal, substance)`.
    pub fn read_coupling_amounts(&self, out: &mut [f64]) {
        let n = out.len().min(self.values.delivered.len());
        out[..n].copy_from_slice(&self.values.delivered[..n]);
    }

    /// The concentrations which, constant over the last time step, carry the amounts which left
    /// the edges connected to the terminals: their means over it, `(terminal, substance)`.
    pub fn read_coupling_mean(&self, out: &mut [f64]) {
        let k = self.values.k;
        let flows = &self.values.tree.coupling_flow;
        let amounts = self.values.delivered.chunks_exact(k);
        for ((out, amounts), flow) in out.chunks_exact_mut(k).zip(amounts).zip(flows) {
            for (out, amount) in out.iter_mut().zip(amounts) {
                *out = amount / (flow * self.values.elapsed);
            }
        }
    }

    /// Sets the concentrations of the edges the coupling sets, `(terminal, substance)`: they
    /// are constant during the next time step.
    pub fn write_coupling(&mut self, values: &[f64]) {
        let k = self.values.k;
        let positions = self.values.tree.coupling_in.clone();
        // the values of an input, and its stage values, which it keeps over a step
        let u = self.values.u[k * positions.start..k * positions.end].chunks_exact_mut(k);
        let stages = &mut self.values.stages[3 * k * positions.start..3 * k * positions.end];
        for ((u, stages), values) in u
            .zip(stages.chunks_exact_mut(3 * k))
            .zip(values.chunks_exact(k))
        {
            for (q, (u, &value)) in u.iter_mut().zip(values).enumerate() {
                *u = value;
                (stages[q], stages[k + q], stages[2 * k + q]) = (value, value, value);
            }
        }
    }

    /// The amount of every substance in the integrated edges.
    pub fn content(&self, out: &mut [f64]) {
        self.values.content(out);
    }

    /// The amounts which entered and left during the last time step.
    pub fn amounts(&self) -> Amounts<'_> {
        Amounts {
            entered: &self.values.entered,
            left: &self.values.left,
        }
    }

    /// Integrate from `t` to `t_end` on this thread.
    pub fn advance(&mut self, t: f64, t_end: f64) -> Result<(), SolverError> {
        self.controller.advance(&mut self.values, t, t_end, false)
    }

    /// Integrate from `t` to `t_end`, the blocks of the tree on the threads of the rayon pool
    /// this is called in. The values are those of [`TreeIntegrator::advance`] to the bit.
    pub fn advance_parallel(&mut self, t: f64, t_end: f64) -> Result<(), SolverError> {
        self.controller.advance(&mut self.values, t, t_end, true)
    }
}
