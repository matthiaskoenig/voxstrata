//! Measures the rewritten equations of `crates/vascular` on a vessel set: the trees and the
//! terminals as one system against the coupling by time steps, the two exchanges of the
//! coupling, the exponential scheme against the Radau scheme, and several substances.
//!
//! `round2 <vessel set directory> [threads]` prints one row per run.

#[path = "../set.rs"]
mod set;

use std::path::Path;
use std::time::Instant;

use vascular::{
    Dose, Exchange, SaveOptions, Scheme, SinusoidTerminals, SolverOptions, System, TerminalPart,
    TimeGrid, Tree, TreeData, TreeIntegrator, simulate_coupled,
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

fn tree(table: &TreeTable) -> Tree {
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
    Tree::new(&data, false).expect("tree")
}

fn inflow_index(set: &Set) -> Vec<usize> {
    let ids = &set.terminals.inflow_ids;
    let index = |table: &TreeTable| ids.iter().position(|id| *id == table.id).unwrap_or(0);
    set.trees.iter().map(index).collect()
}

fn adaptive(reltol: f64) -> SolverOptions {
    SolverOptions::Adaptive {
        abstol: reltol * 1e-2,
        reltol,
        max_steps: 10_000_000,
    }
}

struct Run {
    seconds: f64,
    steps: (usize, usize),
    /// The integrated values of all trees and the terminals at every checkpoint, of the first
    /// substance.
    snapshots: Vec<Vec<f64>>,
    /// The amount which is neither in the system nor left it, relative to the dose.
    defect: f64,
}

/// The integrated values of the first substance of the trees.
fn snapshot<'a>(trees: impl Iterator<Item = &'a TreeIntegrator>, set: &Set) -> Vec<f64> {
    let mut out = Vec::new();
    for (tree, table) in trees.zip(&set.trees) {
        let k = tree.substances();
        let mut all = vec![0.0; table.groups.len() * k];
        tree.write_state(&mut all);
        // not the terminal edges, and not the marginal edge of an inflow tree
        let is_state =
            |row: usize| !(table.groups[row] == 3 || (table.groups[row] == 0 && table.is_inflow));
        out.extend(
            (0..table.groups.len())
                .filter(|&row| is_state(row))
                .map(|row| all[k * row]),
        );
    }
    out
}

/// The system of all trees: `steps` time steps, each of `options`.
fn system(
    set: &Set,
    options: SolverOptions,
    steps: usize,
    substances: usize,
    parallel: bool,
) -> Run {
    let doses = vec![DOSE; substances];
    let terminals = &set.terminals;
    let terminal_tree =
        Tree::terminals(&terminals.flows, terminals.n_rows, terminals.volume).expect("terminals");
    let n_in = terminal_tree.len() - terminal_tree.n_terminals();
    let trees = set.trees.iter().map(tree).collect();
    let mut system =
        System::new(trees, &inflow_index(set), terminal_tree, &doses, options).expect("system");
    let dt = T_END / steps as f64;
    let every = steps / CHECKPOINTS;
    let mut snapshots = Vec::new();
    let (mut entered, mut left) = (vec![0.0; substances], vec![0.0; substances]);
    let (mut dosed, mut lost) = (0.0, 0.0);
    let mut seconds = 0.0;
    for k in 0..steps {
        let start = Instant::now();
        system
            .advance(k as f64 * dt, (k + 1) as f64 * dt, parallel)
            .expect("advance");
        seconds += start.elapsed().as_secs_f64();
        system.amounts(&mut entered, &mut left);
        dosed += entered[0];
        lost += left[0];
        if (k + 1) % every == 0 {
            let mut values = snapshot(system.trees().iter(), set);
            let mut state = vec![0.0; system.terminals().tree().len() * substances];
            system.terminals().write_state(&mut state);
            values.extend(state[n_in * substances..].iter().step_by(substances));
            snapshots.push(values);
        }
    }
    let mut content = vec![0.0; substances];
    system.content(&mut content);
    Run {
        seconds,
        steps: system.n_steps(),
        snapshots,
        defect: (dosed - lost - content[0]) / dosed,
    }
}

/// The coupling by time steps: `steps` time steps, each of `options`.
fn coupled(
    set: &Set,
    options: SolverOptions,
    steps: usize,
    exchange: Exchange,
    parallel: bool,
) -> Run {
    let mut trees: Vec<TreeIntegrator> = set
        .trees
        .iter()
        .map(|table| TreeIntegrator::new(tree(table), &[DOSE], options).expect("integrator"))
        .collect();
    let table = &set.terminals;
    let mut terminals =
        SinusoidTerminals::new(&table.flows, table.n_rows, table.volume).expect("terminals");
    let every = steps / CHECKPOINTS;
    let mut snapshots = Vec::new();
    let mut seconds = 0.0;
    let save = SaveOptions {
        abstol: 0.0,
        reltol: 0.0,
        max_gap: usize::MAX,
    };
    let index = inflow_index(set);
    for checkpoint in 0..CHECKPOINTS {
        let grid = TimeGrid {
            t_min: (checkpoint * every) as f64 * T_END / steps as f64,
            dt: T_END / steps as f64,
            steps: every,
        };
        let start = Instant::now();
        simulate_coupled(
            &mut trees,
            &index,
            &mut terminals,
            &grid,
            save,
            exchange,
            None,
            parallel,
            &mut |_, _| true,
        )
        .expect("coupled");
        seconds += start.elapsed().as_secs_f64();
        let mut values = snapshot(trees.iter(), set);
        values.extend(terminals.state().iter().step_by(table.n_rows));
        snapshots.push(values);
    }
    let steps = trees.iter().map(|tree| tree.n_steps());
    Run {
        seconds,
        steps: steps.fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)),
        snapshots,
        defect: f64::NAN,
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

fn name(options: SolverOptions) -> String {
    match options {
        SolverOptions::Fixed { steps, scheme } => format!("{scheme:?} fixed {steps}"),
        SolverOptions::Adaptive { reltol, .. } => format!("Radau {reltol:e}"),
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("vessel set directory");
    let threads: usize = args.next().map_or(1, |n| n.parse().expect("threads"));
    let set = Set::load(Path::new(&dir));
    let label = Path::new(&dir)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .expect("pool");
    let parallel = threads > 1;
    // the best of some repeats: the machine is shared
    let repeats = 3;
    let best = |run: &(dyn Fn() -> Run + Sync)| {
        let mut runs: Vec<Run> = (0..repeats).map(|_| pool.install(run)).collect();
        runs.sort_by(|a, b| a.seconds.total_cmp(&b.seconds));
        runs.swap_remove(0)
    };
    println!(
        "set\tthreads\tform\tsubstances\tdt_s\tmethod\tseconds\tseconds_per_substance\tsteps\t\
         rejected\terror\tdefect"
    );
    // the system has no error of an exchange: its solution at a tight tolerance is the reference
    let reference = pool.install(|| system(&set, adaptive(1e-11), CHECKPOINTS * 8, 1, parallel));
    let row = |form: &str, k: usize, steps: usize, options: SolverOptions, run: &Run| {
        println!(
            "{label}\t{threads}\t{form}\t{k}\t{:.3}\t{}\t{:.3}\t{:.3}\t{}\t{}\t{:.2e}\t{:.1e}",
            T_END * 60.0 / steps as f64,
            name(options),
            run.seconds,
            run.seconds / k as f64,
            run.steps.0,
            run.steps.1,
            error(run, &reference),
            run.defect,
        );
    };
    let exponential = |steps: usize| SolverOptions::Fixed {
        steps,
        scheme: Scheme::Exponential,
    };
    // the coupling by time steps of 1.2 s and 0.25 s, and with a tight tolerance
    for steps in [800, 3840] {
        for (form, exchange) in [
            ("coupled end", Exchange::End),
            ("coupled mean", Exchange::Mean),
        ] {
            for options in [SolverOptions::fixed(1), exponential(1)] {
                let run = best(&|| coupled(&set, options, steps, exchange, parallel));
                row(form, 1, steps, options, &run);
            }
        }
    }
    // on the smaller sets: the error of the coupling is that of its exchange, not of its steps
    if set
        .trees
        .iter()
        .map(|table| table.groups.len())
        .sum::<usize>()
        < 20_000
    {
        let run = pool.install(|| coupled(&set, adaptive(1e-9), 3840, Exchange::End, parallel));
        row("coupled end", 1, 3840, adaptive(1e-9), &run);
    }
    // the system with one step per time step, from 12 s to 0.25 s
    for steps in [80, 160, 400, 800, 1600, 3840] {
        for options in [SolverOptions::fixed(1), exponential(1)] {
            let run = best(&|| system(&set, options, steps, 1, parallel));
            row("system", 1, steps, options, &run);
        }
    }
    // the system with steps by the error estimate, with values every 1.2 s and every 2 min
    for steps in [800, CHECKPOINTS] {
        for reltol in [1e-4, 1e-6, 1e-8] {
            let run = best(&|| system(&set, adaptive(reltol), steps, 1, parallel));
            row("system", 1, steps, adaptive(reltol), &run);
        }
    }
    // several substances
    for k in [2, 4, 8, 16] {
        let options = SolverOptions::fixed(1);
        let run = best(&|| system(&set, options, 800, k, parallel));
        row("system", k, 800, options, &run);
    }
}
