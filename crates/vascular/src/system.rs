//! The trees and the terminal part as one system of equations.
//!
//! The inflow trees flow into the terminals and the terminals into the outflow trees, and
//! nothing flows back: in the order inflow trees, terminals, outflow trees the whole system is
//! triangular as one tree is. A step sweeps the three in that order and hands on the stage
//! values (not values which are constant over a time step), so it is the step of the method on
//! the whole system: there is no exchange and no error of one, and the steps need not be those
//! of a coupling.

use rayon::prelude::*;

use crate::{
    control::{Controller, SolverOptions, Sweep},
    dose::Dose,
    error::SolverError,
    integrator::TreeIntegrator,
    radau::Swept,
    tree::Tree,
};

/// The trees in the order they were given, and the terminal part.
struct Parts {
    trees: Vec<TreeIntegrator>,
    /// Of every tree, its number among the inflow trees of the terminal part (inflow trees).
    inflow_index: Vec<usize>,
    terminals: TreeIntegrator,
}

/// Copies the values of the positions `from` of `source` to the positions from `to` of `target`:
/// the stage values and, with the estimate, the values and the errors.
fn hand_on(
    source: &TreeIntegrator,
    from: &[usize],
    target: &mut TreeIntegrator,
    to: usize,
    estimate: bool,
) {
    let k = source.values.k;
    let (source, target) = (&source.values, &mut target.values);
    for (n, &i) in from.iter().enumerate() {
        let j = to + n;
        target.stages[3 * k * j..3 * k * (j + 1)]
            .copy_from_slice(&source.stages[3 * k * i..3 * k * (i + 1)]);
        if estimate {
            target.u[k * j..k * (j + 1)].copy_from_slice(&source.u[k * i..k * (i + 1)]);
            target.error[2 * k * j..2 * k * (j + 1)]
                .copy_from_slice(&source.error[2 * k * i..2 * k * (i + 1)]);
        }
    }
}

impl Parts {
    /// Sweeps the inflow or the outflow trees.
    fn sweep_trees(
        &mut self,
        inflow: bool,
        t: f64,
        h: f64,
        tolerances: Option<(f64, f64)>,
        parallel: bool,
    ) -> Swept {
        let sweep = |tree: &mut TreeIntegrator| tree.values.sweep(t, h, tolerances, parallel);
        let swept: Vec<Swept> = if parallel {
            let trees = self.trees.par_iter_mut();
            trees
                .filter(|tree| tree.tree().is_inflow() == inflow)
                .map(sweep)
                .collect()
        } else {
            let trees = self.trees.iter_mut();
            trees
                .filter(|tree| tree.tree().is_inflow() == inflow)
                .map(sweep)
                .collect()
        };
        swept.into_iter().fold(Swept::default(), Swept::merge)
    }
}

impl Sweep for Parts {
    fn begin(&mut self) {
        self.trees.iter_mut().for_each(|tree| tree.values.begin());
        self.terminals.values.begin();
    }

    fn sweep(&mut self, t: f64, h: f64, tolerances: Option<(f64, f64)>, parallel: bool) -> Swept {
        let estimate = tolerances.is_some();
        let n_terminals = self.terminals.tree().n_terminals();
        let inflow = self.sweep_trees(true, t, h, tolerances, parallel);
        let first = self.terminals.tree().coupling_in.start;
        for (tree, &index) in self.trees.iter().zip(&self.inflow_index) {
            if tree.tree().is_inflow() {
                let to = first + index * n_terminals;
                let from = &tree.values.tree.coupling_out;
                hand_on(tree, from, &mut self.terminals, to, estimate);
            }
        }
        let terminals = self.terminals.values.sweep(t, h, tolerances, parallel);
        for tree in self
            .trees
            .iter_mut()
            .filter(|tree| !tree.tree().is_inflow())
        {
            let to = tree.tree().coupling_in.start;
            let from = &self.terminals.values.tree.coupling_out;
            hand_on(&self.terminals, from, tree, to, estimate);
        }
        let outflow = self.sweep_trees(false, t, h, tolerances, parallel);
        inflow.merge(terminals).merge(outflow)
    }

    fn accept(&mut self, h: f64, adaptive: bool) {
        for tree in self.trees.iter_mut() {
            tree.values.accept(h, adaptive);
        }
        self.terminals.values.accept(h, adaptive);
    }

    fn kinks(&self, kinks: &mut Vec<f64>) {
        self.trees.iter().for_each(|tree| tree.values.kinks(kinks));
    }

    fn jumps(&self) -> bool {
        false
    }

    fn finish(&mut self, t_end: f64) {
        for tree in self.trees.iter_mut() {
            tree.values.finish(t_end);
        }
    }
}

/// The trees and the terminal part, integrated as one system.
pub struct System {
    parts: Parts,
    controller: Controller,
}

impl System {
    /// `inflow_index[i]`: number of tree `i` among the inflow trees of `terminals`
    /// ([`Tree::terminals`]; ignored for outflow trees). `doses`: the dose of every substance,
    /// which enters every inflow tree.
    pub fn new(
        trees: Vec<Tree>,
        inflow_index: &[usize],
        terminals: Tree,
        doses: &[Dose],
        options: SolverOptions,
    ) -> Result<Self, SolverError> {
        let invalid = |message: &str| Err(SolverError::InvalidInput(message.into()));
        if inflow_index.len() != trees.len() {
            return invalid("one inflow index per tree is needed");
        }
        let n_terminals = terminals.n_terminals();
        if trees.iter().any(|tree| tree.n_terminals() != n_terminals) {
            return invalid("the trees and the terminal part have different numbers of terminals");
        }
        let mut inflows: Vec<usize> = trees
            .iter()
            .zip(inflow_index)
            .filter(|(tree, _)| tree.is_inflow())
            .map(|(_, &index)| index)
            .collect();
        inflows.sort_unstable();
        if !inflows
            .into_iter()
            .eq(0..terminals.coupling_in.len() / n_terminals)
        {
            return invalid("the inflow trees do not match the rows of the terminal part");
        }
        let integrator = |tree: Tree| TreeIntegrator::new(tree, doses, options);
        Ok(Self {
            parts: Parts {
                trees: trees
                    .into_iter()
                    .map(integrator)
                    .collect::<Result<_, _>>()?,
                inflow_index: inflow_index.to_vec(),
                terminals: integrator(terminals)?,
            },
            controller: Controller::new(options)?,
        })
    }

    /// The trees, in the order they were given, with their states and amounts. The terminal
    /// edges of an outflow tree hold the concentrations of the terminals.
    pub fn trees(&self) -> &[TreeIntegrator] {
        &self.parts.trees
    }

    /// The terminal part; the rows of its state are those of [`Tree::terminals`].
    pub fn terminals(&self) -> &TreeIntegrator {
        &self.parts.terminals
    }

    /// Accepted and rejected steps so far.
    pub fn n_steps(&self) -> (usize, usize) {
        (self.controller.n_steps, self.controller.n_rejected)
    }

    /// The amount of every substance in the trees and the terminals.
    pub fn content(&self, out: &mut [f64]) {
        let mut part = vec![0.0; out.len()];
        out.fill(0.0);
        for tree in self.parts.trees.iter().chain([&self.parts.terminals]) {
            tree.content(&mut part);
            out.iter_mut()
                .zip(&part)
                .for_each(|(out, part)| *out += part);
        }
    }

    /// The amounts of every substance which entered the inflow trees with the doses and left
    /// the outflow trees during the last time step.
    pub fn amounts(&self, entered: &mut [f64], left: &mut [f64]) {
        entered.fill(0.0);
        left.fill(0.0);
        for tree in &self.parts.trees {
            let amounts = tree.amounts();
            let (out, part) = if tree.tree().is_inflow() {
                (&mut *entered, amounts.entered)
            } else {
                (&mut *left, amounts.left)
            };
            out.iter_mut()
                .zip(part)
                .for_each(|(out, part)| *out += part);
        }
    }

    /// Integrate from `t` to `t_end`; with `parallel` the trees and their blocks on the threads
    /// of the rayon pool this is called in, with the values of one thread to the bit.
    pub fn advance(&mut self, t: f64, t_end: f64, parallel: bool) -> Result<(), SolverError> {
        self.controller.advance(&mut self.parts, t, t_end, parallel)
    }
}
