//! Measures the two integrators of the vascular trees on a vessel set: the Radau sweep of
//! `crates/vascular` and CVODES (BDF, sparse direct solver) of sbmlsim-engine, with the same
//! terminal part and the same exchange of the coupling values every step `dt`.
//!
//! `vascular-ode-spike <vessel set directory>...` prints one row per run.

mod cvodes;
mod set;

use std::path::Path;
use std::time::Instant;

use rayon::prelude::*;
use sbmlsim_abi::{IntegratorSettings, JacobianChoice, LinearSolver, Tolerance};
use sbmlsim_engine::Stepper;
use vascular::{
    Dose, SinusoidTerminals, SolverOptions, TerminalPart, Tree, TreeData, TreeIntegrator,
};

use set::{Set, TreeTable};

const DOSE: Dose = Dose {
    dose: 10.0,
    hill: 1.0,
    stop_time: 7.0,
};
/// The time of a run [min] and the checkpoints the runs are compared at.
const T_END: f64 = 16.0;
const CHECKPOINTS: usize = 8;

/// A tree behind either integrator.
trait TreeSolver: Send {
    fn is_inflow(&self) -> bool;
    /// `parallel`: on the threads of the rayon pool this is called in.
    fn advance(&mut self, t0: f64, t1: f64, parallel: bool);
    fn read_coupling(&self, out: &mut [f64]);
    fn write_coupling(&mut self, values: &[f64]);
    /// Appends the integrated values in the row order of the table.
    fn states(&self, out: &mut Vec<f64>);
    /// Accepted and rejected steps.
    fn steps(&self) -> (u64, u64);
}

struct Radau {
    integrator: TreeIntegrator,
    mask: Vec<bool>,
}

impl TreeSolver for Radau {
    fn is_inflow(&self) -> bool {
        self.integrator.tree().is_inflow()
    }
    fn advance(&mut self, t0: f64, t1: f64, parallel: bool) {
        if parallel {
            self.integrator.advance_parallel(t0, t1).expect("radau");
        } else {
            self.integrator.advance(t0, t1).expect("radau");
        }
    }
    fn read_coupling(&self, out: &mut [f64]) {
        self.integrator.read_coupling(out);
    }
    fn write_coupling(&mut self, values: &[f64]) {
        self.integrator.write_coupling(values);
    }
    fn states(&self, out: &mut Vec<f64>) {
        let mut all = vec![0.0; self.mask.len()];
        self.integrator.write_state(&mut all);
        out.extend(
            all.iter()
                .zip(&self.mask)
                .filter(|(_, m)| **m)
                .map(|(u, _)| *u),
        );
    }
    fn steps(&self) -> (u64, u64) {
        let (accepted, rejected) = self.integrator.n_steps();
        (accepted as u64, rejected as u64)
    }
}

struct Cvodes {
    stepper: Stepper,
    coupling: Vec<usize>,
    is_inflow: bool,
    y: Vec<f64>,
    parameters: Vec<(u32, f64)>,
    steps: (u64, u64),
}

impl TreeSolver for Cvodes {
    fn is_inflow(&self) -> bool {
        self.is_inflow
    }
    fn advance(&mut self, t0: f64, t1: f64, _parallel: bool) {
        self.y.clear();
        self.y.extend_from_slice(self.stepper.state());
        let stats = self.stepper.advance(&self.y, t0, t1).expect("cvodes");
        self.steps.0 += stats.steps;
        self.steps.1 += stats.rejected;
    }
    fn read_coupling(&self, out: &mut [f64]) {
        let y = self.stepper.state();
        for (out, &i) in out.iter_mut().zip(&self.coupling) {
            *out = y[i];
        }
    }
    fn write_coupling(&mut self, values: &[f64]) {
        for (parameter, &value) in self.parameters.iter_mut().zip(values) {
            parameter.1 = value;
        }
        self.stepper
            .set_parameters(&self.parameters)
            .expect("parameters");
    }
    fn states(&self, out: &mut Vec<f64>) {
        out.extend_from_slice(self.stepper.state());
    }
    fn steps(&self) -> (u64, u64) {
        self.steps
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Method {
    /// The Radau sweep with a number of steps per time step.
    Fixed(usize),
    /// The Radau sweep with the error estimate, at a relative tolerance.
    Adaptive(f64),
    /// CVODES at a relative tolerance.
    Cvodes(f64),
}

impl Method {
    fn name(self) -> String {
        match self {
            Method::Fixed(steps) => format!("radau\tfixed {steps}"),
            Method::Adaptive(reltol) => format!("radau\t{reltol:e}"),
            Method::Cvodes(reltol) => format!("cvodes\t{reltol:e}"),
        }
    }
}

fn build(table: &TreeTable, method: Method) -> Box<dyn TreeSolver> {
    let radau = |options: SolverOptions| -> Box<dyn TreeSolver> {
        let data = TreeData {
            is_inflow: table.is_inflow,
            flows: &table.flows,
            volumes: &table.volumes,
            groups: &table.groups,
            predecessors: &table.predecessors,
            predecessors_offset: &table.predecessors_offset,
            successors: &table.successors,
            successors_offset: &table.successors_offset,
            index_base: 1,
        };
        let tree = Tree::new(&data, false).expect("tree");
        Box::new(Radau {
            integrator: TreeIntegrator::new(tree, &[DOSE], options).expect("integrator"),
            mask: (0..table.groups.len())
                .map(|k| cvodes::is_state(table, k))
                .collect(),
        })
    };
    match method {
        Method::Fixed(steps) => radau(SolverOptions::fixed(steps)),
        Method::Adaptive(reltol) => radau(SolverOptions::Adaptive {
            abstol: reltol * 1e-2,
            reltol,
            max_steps: 10_000_000,
        }),
        Method::Cvodes(reltol) => {
            let (model, description) = cvodes::TreeModel::new(table, DOSE);
            let settings = IntegratorSettings {
                relative_tolerance: reltol,
                absolute_tolerance: Tolerance::Scalar(reltol * 1e-2),
                maximum_num_steps: 10_000_000,
                linear_solver: LinearSolver::Sparse,
                jacobian: JacobianChoice::Analytic,
                ..IntegratorSettings::default()
            };
            let coupling = model.coupling.clone();
            let is_inflow = model.is_inflow;
            let parameters = if is_inflow {
                Vec::new()
            } else {
                (0..model.n_parameters as u32).map(|i| (i, 0.0)).collect()
            };
            let stepper =
                Stepper::new(Box::new(model), description, settings, &[], None).expect("stepper");
            Box::new(Cvodes {
                stepper,
                coupling,
                is_inflow,
                y: Vec::new(),
                parameters,
                steps: (0, 0),
            })
        }
    }
}

struct Run {
    /// The time in each tree's advances (one thread), the terminals, the exchange and the
    /// snapshots.
    phases: Vec<f64>,
    tree_steps: Vec<(u64, u64)>,
    seconds: f64,
    steps: (u64, u64),
    /// The integrated values of all trees and the terminals at every checkpoint.
    snapshots: Vec<Vec<f64>>,
}

/// The coupled simulation, as `vascular::simulate_coupled` exchanges the values, on `threads`
/// threads.
fn run(set: &Set, method: Method, steps: usize, threads: usize) -> Run {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .expect("pool");
    pool.install(|| run_in_pool(set, method, steps, threads > 1))
}

fn run_in_pool(set: &Set, method: Method, steps: usize, parallel: bool) -> Run {
    let mut trees: Vec<Box<dyn TreeSolver>> =
        set.trees.iter().map(|table| build(table, method)).collect();
    let inflow_index: Vec<usize> = set
        .trees
        .iter()
        .map(|table| {
            set.terminals
                .inflow_ids
                .iter()
                .position(|id| *id == table.id)
                .unwrap_or(0)
        })
        .collect();
    let mut terminals = SinusoidTerminals::new(
        &set.terminals.flows,
        set.terminals.n_rows,
        set.terminals.volume,
    )
    .expect("terminals");
    let mut exchange = vec![0.0; terminals.n_terminals()];
    let dt = T_END / steps as f64;
    let every = steps / CHECKPOINTS;
    let mut snapshots = Vec::new();
    let mut phases = vec![0.0; trees.len() + 3];
    let n_trees = trees.len();
    let start = Instant::now();
    for k in 0..steps {
        let (t0, t1) = (k as f64 * dt, (k + 1) as f64 * dt);
        if parallel {
            trees
                .par_iter_mut()
                .for_each(|tree| tree.advance(t0, t1, true));
        } else {
            for (i, tree) in trees.iter_mut().enumerate() {
                let start = Instant::now();
                tree.advance(t0, t1, false);
                phases[i] += start.elapsed().as_secs_f64();
            }
        }
        let phase = Instant::now();
        terminals.advance(t0, t1).expect("terminals");
        phases[n_trees] += phase.elapsed().as_secs_f64();
        let phase = Instant::now();
        for (tree, &inflow) in trees.iter().zip(&inflow_index) {
            if tree.is_inflow() {
                tree.read_coupling(&mut exchange);
                terminals.set_inflow(inflow, &exchange);
            }
        }
        for (outflow, tree) in trees
            .iter_mut()
            .filter(|tree| !tree.is_inflow())
            .enumerate()
        {
            terminals.outflow(outflow, &mut exchange);
            tree.write_coupling(&exchange);
        }
        phases[n_trees + 1] += phase.elapsed().as_secs_f64();
        let phase = Instant::now();
        if (k + 1) % every == 0 {
            let mut snapshot = Vec::new();
            for tree in &trees {
                tree.states(&mut snapshot);
            }
            snapshot.extend(terminals.state().iter().step_by(set.terminals.n_rows));
            snapshots.push(snapshot);
        }
        phases[n_trees + 2] += phase.elapsed().as_secs_f64();
    }
    let seconds = start.elapsed().as_secs_f64();
    let tree_steps: Vec<(u64, u64)> = trees.iter().map(|tree| tree.steps()).collect();
    let steps = tree_steps
        .iter()
        .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    Run {
        phases,
        tree_steps,
        seconds,
        steps,
        snapshots,
    }
}

/// The largest difference of two runs over all checkpoints, relative to the largest value.
fn error(run: &Run, reference: &Run) -> f64 {
    let (mut difference, mut scale) = (0.0f64, 0.0f64);
    for (a, b) in run.snapshots.iter().zip(&reference.snapshots) {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(b) {
            difference = difference.max((a - b).abs());
            scale = scale.max(b.abs());
        }
    }
    difference / scale
}

fn row(
    name: &str,
    steps: usize,
    method: Method,
    threads: usize,
    result: &Run,
    reference: &Run,
    n_trees: usize,
) {
    println!(
        "{name}\t{}\t{}\t{threads}\t{:.3}\t{}\t{}\t{:.2}\t{:.2e}",
        T_END * 60.0 / steps as f64,
        method.name(),
        result.seconds,
        result.steps.0,
        result.steps.1,
        result.steps.0 as f64 / (steps * n_trees) as f64,
        error(result, reference)
    );
}

/// The fastest of three runs, of one where a run takes 2 s or more.
fn best(set: &Set, method: Method, steps: usize, threads: usize) -> Run {
    let mut best = run(set, method, steps, threads);
    if best.seconds < 2.0 {
        for _ in 0..2 {
            let again = run(set, method, steps, threads);
            if again.seconds < best.seconds {
                best = again;
            }
        }
    }
    best
}

fn parse(method: &str, value: &str) -> Method {
    match method {
        "fixed" => Method::Fixed(value.parse().expect("steps")),
        "adaptive" => Method::Adaptive(value.parse().expect("reltol")),
        _ => Method::Cvodes(value.parse().expect("reltol")),
    }
}

/// `SPIKE_PROFILE=<fixed|adaptive|cvodes>:<steps or reltol>:<time steps>[:threads[:noref]]`: one
/// run with the time of its phases (on one thread), the steps and the partition of every tree
/// and the stiffness of its edges.
fn profile(set: &Set, name: &str, spec: &str) {
    let parts: Vec<&str> = spec.split(':').collect();
    let method = parse(parts[0], parts[1]);
    let steps: usize = parts[2].parse().expect("time steps");
    let threads: usize = parts
        .get(3)
        .map_or(1, |threads| threads.parse().expect("threads"));
    let result = run(set, method, steps, threads);
    println!(
        "{name} {spec}: {:.3} s, {} steps, {} rejected",
        result.seconds, result.steps.0, result.steps.1
    );
    if parts.get(4) != Some(&"noref") {
        let reference = run(set, Method::Adaptive(1e-11), steps, 8);
        println!("error {:.2e}", error(&result, &reference));
    }
    let dt = T_END / steps as f64;
    for (i, table) in set.trees.iter().enumerate() {
        let n = table.groups.len();
        let mut rates: Vec<f64> = (0..n)
            .filter(|&k| cvodes::is_state(table, k))
            .map(|k| table.flows[k] / table.volumes[k] * dt)
            .collect();
        rates.sort_by(f64::total_cmp);
        let at = |q: f64| rates[((rates.len() - 1) as f64 * q) as usize];
        let (accepted, rejected) = result.tree_steps[i];
        let data = TreeData {
            is_inflow: table.is_inflow,
            flows: &table.flows,
            volumes: &table.volumes,
            groups: &table.groups,
            predecessors: &table.predecessors,
            predecessors_offset: &table.predecessors_offset,
            successors: &table.successors,
            successors_offset: &table.successors_offset,
            index_base: 1,
        };
        let (trunk, blocks) = Tree::new(&data, false).expect("tree").partition();
        println!(
            "tree {}: {n} edges (trunk {trunk}, {} blocks of {} to {}), {:.3} s ({:.1} %), {accepted} steps ({:.2} per dt), {rejected} rejected, {:.1} ns per edge and step; Q dt / V: median {:.2e}, 90 % {:.2e}, max {:.2e}",
            table.id,
            blocks.len(),
            blocks.iter().min().copied().unwrap_or(0),
            blocks.iter().max().copied().unwrap_or(0),
            result.phases[i],
            100.0 * result.phases[i] / result.seconds,
            accepted as f64 / steps as f64,
            1e9 * result.phases[i] / ((accepted + rejected) as f64 * n as f64),
            at(0.5),
            at(0.9),
            at(1.0),
        );
    }
    let n = set.trees.len();
    for (label, i) in [("terminals", n), ("exchange", n + 1), ("snapshots", n + 2)] {
        println!(
            "{label}: {:.3} s ({:.1} %)",
            result.phases[i],
            100.0 * result.phases[i] / result.seconds
        );
    }
}

fn main() {
    for dir in std::env::args().skip(1) {
        let dir = Path::new(&dir);
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        let set = Set::load(dir);
        if let Ok(spec) = std::env::var("SPIKE_PROFILE") {
            profile(&set, &name, &spec);
            continue;
        }
        let n_edges: usize = set.trees.iter().map(|tree| tree.groups.len()).sum();
        let n_trees = set.trees.len();
        println!(
            "# {name}: {n_trees} trees, {n_edges} edges, {} terminals",
            set.terminals.flows.len() / set.terminals.n_rows
        );
        println!(
            "set\tdt_s\tmethod\tsteps or reltol\tthreads\tseconds\tsteps\trejected\tsteps_per_dt\terror"
        );
        // the coupling steps: the 1.2 s of the Julia runs and a voxel step of 0.25 s
        let mut references: Vec<Run> = Vec::new();
        for steps in [800usize, 3840] {
            let reference = run(&set, Method::Adaptive(1e-11), steps, 8);
            // CVODES on the smaller sets: the cross-check of the two implementations of the
            // equations at a tight tolerance, and the comparison at the tolerances of a run
            let small = n_edges < 20_000;
            for (method, threads) in [
                (Method::Fixed(1), 1),
                (Method::Fixed(1), 4),
                (Method::Fixed(1), 8),
                (Method::Fixed(2), 1),
                (Method::Adaptive(1e-4), 1),
                (Method::Adaptive(1e-6), 1),
                (Method::Adaptive(1e-6), 8),
                (Method::Adaptive(1e-8), 1),
            ] {
                row(
                    &name,
                    steps,
                    method,
                    threads,
                    &best(&set, method, steps, threads),
                    &reference,
                    n_trees,
                );
            }
            if small {
                for method in [
                    Method::Cvodes(1e-4),
                    Method::Cvodes(1e-6),
                    Method::Cvodes(1e-8),
                    Method::Cvodes(1e-10),
                ] {
                    row(
                        &name,
                        steps,
                        method,
                        1,
                        &best(&set, method, steps, 1),
                        &reference,
                        n_trees,
                    );
                }
            }
            references.push(reference);
        }
        println!(
            "{name}\tsplitting: 1.2 s against 0.25 s at the reference tolerance\t{:.2e}",
            error(&references[0], &references[1])
        );
    }
}
