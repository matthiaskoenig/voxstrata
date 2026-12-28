//! Time loops: `integrate!` and `integrate_independent!` of VascularTrees.jl.

use rayon::prelude::*;

use crate::{error::SolverError, integrator::TreeIntegrator, terminal::TerminalPart};

/// Time points `t_min + k dt`, `k = 0..=steps`; `dt` is also the coupling step.
#[derive(Debug, Clone, Copy)]
pub struct TimeGrid {
    pub t_min: f64,
    pub dt: f64,
    pub steps: usize,
}

impl TimeGrid {
    fn at(&self, k: usize) -> f64 {
        self.t_min + k as f64 * self.dt
    }

    fn check(&self) -> Result<(), SolverError> {
        if self.dt > 0.0 && self.dt.is_finite() && self.t_min.is_finite() && self.steps > 0 {
            Ok(())
        } else {
            Err(SolverError::InvalidInput(
                "time span or number of steps".into(),
            ))
        }
    }
}

/// Adaptive saving, `SimulationOptions` in `options.jl`: a time point is stored if it is the first
/// or the last one, `max_gap` steps after the last stored one, or if any value changed by more than
/// `abstol + reltol * |u_saved|`. With `abstol = reltol = 0` every time point is stored.
#[derive(Debug, Clone, Copy)]
pub struct SaveOptions {
    pub abstol: f64,
    pub reltol: f64,
    pub max_gap: usize,
}

/// Where a subsystem stores its states: `(n_states, steps + 1)`, column-major; a state of
/// several substances is `(row, substance)`.
pub struct Solution<'a>(pub &'a mut [f64]);

impl Solution<'_> {
    fn column(&mut self, k: usize, n_states: usize) -> &mut [f64] {
        &mut self.0[k * n_states..(k + 1) * n_states]
    }
}

/// Called after every time step with the number of finished steps and of stored time points;
/// `false` stops the simulation.
pub type Progress<'a> = dyn FnMut(usize, usize) -> bool + 'a;

fn changed(u: &[f64], saved: &[f64], save: &SaveOptions) -> bool {
    u.iter()
        .zip(saved)
        .any(|(u, s)| (u - s).abs() > save.abstol + save.reltol * s.abs())
}

/// The time loop shared by both simulations. `states`: current values of all subsystems, in
/// any fixed order; `store`: write them to a column; `step`: advance to the next time point.
struct Recorder {
    save: SaveOptions,
    saved: Vec<Vec<f64>>,
    times: Vec<f64>,
    last: usize,
}

impl Recorder {
    fn new(save: SaveOptions) -> Self {
        Self {
            save,
            saved: Vec::new(),
            times: Vec::new(),
            last: 0,
        }
    }

    /// Whether time point `k` is stored; if so, its time is recorded.
    fn record(&mut self, k: usize, grid: &TimeGrid, states: &[&[f64]]) -> bool {
        let save = &self.save;
        let all = save.abstol == 0.0 && save.reltol == 0.0;
        let store = all
            || k == 0
            || k == grid.steps
            || k - self.last >= save.max_gap
            || states
                .iter()
                .zip(&self.saved)
                .any(|(u, saved)| changed(u, saved, save));
        if store {
            if !all {
                self.saved.resize_with(states.len(), Vec::new);
                for (saved, u) in self.saved.iter_mut().zip(states) {
                    saved.clear();
                    saved.extend_from_slice(u);
                }
            }
            self.times.push(grid.at(k));
            self.last = k;
        }
        store
    }
}

fn check_solution(
    solution: &Solution,
    n_states: usize,
    grid: &TimeGrid,
) -> Result<(), SolverError> {
    if solution.0.len() == n_states * (grid.steps + 1) {
        Ok(())
    } else {
        Err(SolverError::InvalidInput(
            "wrong size of a solution matrix".into(),
        ))
    }
}

/// Simulate one inflow tree on its own. Returns the stored times; column `k` of `solution` is the
/// state at `times[k]`. Without `solution` nothing is stored (benchmarking).
pub fn simulate_independent(
    tree: &mut TreeIntegrator,
    grid: &TimeGrid,
    save: SaveOptions,
    mut solution: Option<Solution>,
    progress: &mut Progress,
) -> Result<Vec<f64>, SolverError> {
    grid.check()?;
    let n = tree.tree().len() * tree.substances();
    if let Some(solution) = &solution {
        check_solution(solution, n, grid)?;
    }
    let mut recorder = Recorder::new(save);
    for k in 0..=grid.steps {
        if let Some(solution) = &mut solution {
            tree.set_dose(grid.at(k));
            if recorder.record(k, grid, &[tree.state()]) {
                tree.write_state(solution.column(recorder.times.len() - 1, n));
            }
        }
        if k == grid.steps {
            break;
        }
        tree.advance(grid.at(k), grid.at(k + 1))?;
        if !progress(k + 1, recorder.times.len()) {
            return Err(SolverError::Cancelled);
        }
    }
    Ok(recorder.times)
}

/// What the subsystems hand on at the end of a time step, to be constant over the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Exchange {
    /// The concentrations at the end of the time step, as VascularTrees.jl does.
    #[default]
    End,
    /// The mean concentrations of the outflow over the time step, which carry the amounts which
    /// left: every amount which leaves one subsystem enters the next one, a time step later, so
    /// the exchange loses and makes nothing even where the concentrations change fast.
    Mean,
}

/// Solutions of the coupled simulation: one per tree, in the order of the trees, and the terminal
/// part.
pub struct CoupledSolutions<'a> {
    pub trees: Vec<Solution<'a>>,
    pub terminals: Solution<'a>,
}

/// Simulate all trees and the terminal part. Every time step all subsystems are advanced
/// separately with constant coupling values, then the values are exchanged: the preterminal edges
/// of the inflow trees flow into the terminal part, and its outflow into the terminal edges of the
/// outflow trees.
///
/// `inflow_index[i]`: number of tree `i` among the inflow trees of `terminals` (ignored for outflow
/// trees, which are numbered in the order of `trees`). `parallel`: the subsystems of a time step
/// run on the threads of the rayon pool this is called in.
#[allow(clippy::too_many_arguments)]
pub fn simulate_coupled(
    trees: &mut [TreeIntegrator],
    inflow_index: &[usize],
    terminals: &mut dyn TerminalPart,
    grid: &TimeGrid,
    save: SaveOptions,
    exchange: Exchange,
    mut solutions: Option<CoupledSolutions>,
    parallel: bool,
    progress: &mut Progress,
) -> Result<Vec<f64>, SolverError> {
    grid.check()?;
    check_coupling(trees, inflow_index, terminals)?;
    if let Some(solutions) = &solutions {
        if solutions.trees.len() != trees.len() {
            return Err(SolverError::InvalidInput(
                "one solution per tree is needed".into(),
            ));
        }
        for (solution, tree) in solutions.trees.iter().zip(trees.iter()) {
            check_solution(solution, tree.tree().len() * tree.substances(), grid)?;
        }
        check_solution(&solutions.terminals, terminals.state().len(), grid)?;
    }

    let mut values = vec![0.0; terminals.n_terminals() * terminals.substances()];
    let mut recorder = Recorder::new(save);
    for k in 0..=grid.steps {
        if let Some(solutions) = &mut solutions {
            for tree in trees.iter_mut() {
                tree.set_dose(grid.at(k));
            }
            let mut states: Vec<&[f64]> = trees.iter().map(|tree| tree.state()).collect();
            states.push(terminals.state());
            if recorder.record(k, grid, &states) {
                let column = recorder.times.len() - 1;
                for (solution, tree) in solutions.trees.iter_mut().zip(trees.iter()) {
                    tree.write_state(
                        solution.column(column, tree.tree().len() * tree.substances()),
                    );
                }
                let state = terminals.state();
                solutions
                    .terminals
                    .column(column, state.len())
                    .copy_from_slice(state);
            }
        }
        if k == grid.steps {
            break;
        }

        advance_all(trees, terminals, grid.at(k), grid.at(k + 1), parallel)?;

        for (tree, &inflow) in trees.iter().zip(inflow_index) {
            if tree.tree().is_inflow() {
                match exchange {
                    Exchange::End => tree.read_coupling(&mut values),
                    Exchange::Mean => tree.read_coupling_mean(&mut values),
                }
                terminals.set_inflow(inflow, &values);
            }
        }
        for (outflow, tree) in trees
            .iter_mut()
            .filter(|t| !t.tree().is_inflow())
            .enumerate()
        {
            match exchange {
                Exchange::End => terminals.outflow(outflow, &mut values),
                Exchange::Mean => terminals.outflow_mean(outflow, &mut values),
            }
            tree.write_coupling(&values);
        }
        if !progress(k + 1, recorder.times.len()) {
            return Err(SolverError::Cancelled);
        }
    }
    Ok(recorder.times)
}

fn check_coupling(
    trees: &[TreeIntegrator],
    inflow_index: &[usize],
    terminals: &dyn TerminalPart,
) -> Result<(), SolverError> {
    let invalid = |message: &str| Err(SolverError::InvalidInput(message.into()));
    if inflow_index.len() != trees.len() {
        return invalid("one inflow index per tree is needed");
    }
    if trees
        .iter()
        .any(|tree| tree.substances() != terminals.substances())
    {
        return invalid("the trees and the terminal part have different numbers of substances");
    }
    if trees
        .iter()
        .any(|tree| tree.tree().n_terminals() != terminals.n_terminals())
    {
        return invalid("the trees and the terminal part have different numbers of terminals");
    }
    let mut inflows: Vec<usize> = trees
        .iter()
        .zip(inflow_index)
        .filter(|(tree, _)| tree.tree().is_inflow())
        .map(|(_, &index)| index)
        .collect();
    inflows.sort_unstable();
    if !inflows.into_iter().eq(0..terminals.n_inflow_trees()) {
        return invalid("the inflow trees do not match the rows of the terminal part");
    }
    Ok(())
}

/// Advance all subsystems; they are independent of each other within a time step. With
/// `parallel` the trees and the blocks of every tree run on the threads of the rayon pool this is
/// called in, with the values of one thread to the bit.
fn advance_all(
    trees: &mut [TreeIntegrator],
    terminals: &mut dyn TerminalPart,
    t: f64,
    t_end: f64,
    parallel: bool,
) -> Result<(), SolverError> {
    if !parallel {
        for tree in trees {
            tree.advance(t, t_end)?;
        }
        return terminals.advance(t, t_end);
    }
    let (advanced, terminals) = rayon::join(
        || {
            trees
                .par_iter_mut()
                .try_for_each(|tree| tree.advance_parallel(t, t_end))
        },
        || terminals.advance(t, t_end),
    );
    advanced.and(terminals)
}
