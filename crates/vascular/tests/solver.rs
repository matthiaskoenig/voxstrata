use vascular::{simulation::CoupledSolutions, terminal::TerminalPart, *};

const DOSE: Dose = Dose {
    dose: 10.0,
    hill: 1.0,
    stop_time: 7.0,
};
const SAVE_ALL: SaveOptions = SaveOptions {
    abstol: 0.0,
    reltol: 0.0,
    max_gap: usize::MAX,
};

/// An inflow tree with one bifurcation, in the order of the Julia tables (marginal edge last):
/// 0: root, 1, 2: preterminal, 3, 4: terminal, 5: marginal.
struct Owned {
    is_inflow: bool,
    flows: Vec<f64>,
    volumes: Vec<f64>,
    groups: Vec<i16>,
    pre: Vec<i64>,
    pre_offset: Vec<i64>,
    post: Vec<i64>,
    post_offset: Vec<i64>,
}

impl Owned {
    fn inflow(volumes: [f64; 5]) -> Self {
        Self {
            is_inflow: true,
            flows: vec![3.0, 1.0, 2.0, 0.0, 0.0, 0.0],
            volumes: [volumes.as_slice(), &[1.0]].concat(),
            groups: vec![1, 2, 2, 3, 3, 0],
            pre: vec![6, 1, 1, 2, 3],
            pre_offset: vec![1, 2, 3, 4, 5, 6, 6],
            post: vec![2, 3, 4, 5, 1],
            post_offset: vec![1, 3, 4, 5, 5, 5, 6],
        }
    }

    /// The same tree with reversed edges.
    fn outflow(volumes: [f64; 5]) -> Self {
        let tree = Self::inflow(volumes);
        Self {
            is_inflow: false,
            pre: tree.post,
            pre_offset: tree.post_offset,
            post: tree.pre,
            post_offset: tree.pre_offset,
            ..tree
        }
    }

    fn data(&self) -> TreeData<'_> {
        TreeData {
            is_inflow: self.is_inflow,
            flows: &self.flows,
            volumes: &self.volumes,
            groups: &self.groups,
            predecessors: &self.pre,
            predecessors_offset: &self.pre_offset,
            successors: &self.post,
            successors_offset: &self.post_offset,
            index_base: 1,
        }
    }

    fn integrator(&self, dose: Dose, independent: bool, tol: f64) -> TreeIntegrator {
        let tree = Tree::new(&self.data(), independent).unwrap();
        let options = SolverOptions::Adaptive {
            abstol: tol,
            reltol: tol,
            max_steps: 100_000,
        };
        TreeIntegrator::new(tree, &[dose], options).unwrap()
    }
}

fn independent(tree: &Owned, dose: Dose, tol: f64, grid: TimeGrid) -> Vec<f64> {
    let mut solution = vec![0.0; 6 * (grid.steps + 1)];
    let mut integrator = tree.integrator(dose, true, tol);
    let times = simulate_independent(
        &mut integrator,
        &grid,
        SAVE_ALL,
        Some(Solution(&mut solution)),
        &mut |_, _| true,
    )
    .unwrap();
    assert_eq!(times.len(), grid.steps + 1);
    solution
}

#[test]
fn constant_dose_matches_the_exact_solution() {
    // hill = 0: constant rate 10 / 2 = 5, concentration 5 / 3 at the root
    let dose = Dose {
        dose: 10.0,
        hill: 0.0,
        stop_time: 100.0,
    };
    let tree = Owned::inflow([1.5, 2.0, 1e-6, 0.5, 4.0]);
    let grid = TimeGrid {
        t_min: 0.0,
        dt: 0.1,
        steps: 20,
    };
    let solution = independent(&tree, dose, 1e-10, grid);
    let c = 5.0 / 3.0;
    // chain root -> 1 -> terminal 3 with the rates 2, 0.5, 2 (two of them equal)
    let (a, b) = (2.0, 0.5);
    for k in 0..=grid.steps {
        let t = 0.1 * k as f64;
        let u = &solution[6 * k..6 * (k + 1)];
        let root = c * (1.0 - (-a * t).exp());
        let second = c * (1.0 - (a * (-b * t).exp() - b * (-a * t).exp()) / (a - b));
        assert!((u[0] - root).abs() < 1e-9, "t = {t}: {} != {root}", u[0]);
        assert!(
            (u[1] - second).abs() < 1e-9,
            "t = {t}: {} != {second}",
            u[1]
        );
        // the edge with the tiny volume follows the root: delay V / Q = 5e-7 min
        assert!((u[2] - root).abs() < 1e-5);
    }
}

#[test]
fn the_kink_of_the_dose_does_not_cost_accuracy() {
    let tree = Owned::inflow([1e-3, 1e-5, 2e-2, 1e-2, 1e-1]);
    // the kink is inside of a time step (0.4 min)
    let grid = TimeGrid {
        t_min: 0.0,
        dt: 0.4,
        steps: 40,
    };
    let coarse = independent(&tree, DOSE, 1e-8, grid);
    let fine = independent(&tree, DOSE, 1e-12, grid);
    let difference = coarse
        .iter()
        .zip(&fine)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max);
    assert!(difference < 1e-7, "{difference}");
}

#[test]
fn right_hand_side_follows_the_equations() {
    let u = [1.0, 2.0, 3.0, 4.0, 5.0, 0.0];
    let v = [1.0, 2.0, 4.0, 5.0, 8.0];
    let mut du = [f64::NAN; 6];
    let inflow = Owned::inflow(v);
    let tree = Tree::new(&inflow.data(), true).unwrap();
    let dose = 10.0 / 1.1 / 3.0;
    tree.rhs(dose, &u, &mut du);
    let expected = [
        3.0 * dose - 3.0,
        (1.0 - 2.0) / 2.0,
        2.0 * (1.0 - 3.0) / 4.0,
        (2.0 - 4.0) / 5.0,
        -0.5,
        0.0,
    ];
    for (du, expected) in du.iter().zip(expected) {
        assert!((du - expected).abs() < 1e-12, "{du} != {expected}");
    }
    let outflow = Owned::outflow(v);
    let tree = Tree::new(&outflow.data(), false).unwrap();
    tree.rhs(0.0, &u, &mut du);
    let expected = [
        2.0 + 6.0 - 3.0,
        (4.0 - 2.0) / 2.0,
        2.0 * (5.0 - 3.0) / 4.0,
        0.0,
        0.0,
        3.0,
    ];
    for (du, expected) in du.iter().zip(expected) {
        assert!((du - expected).abs() < 1e-12, "{du} != {expected}");
    }
}

/// Run the coupled system; returns times and the solutions of the inflow tree, the outflow tree and
/// the terminals.
fn coupled(save: SaveOptions, parallel: bool) -> (Vec<f64>, [Vec<f64>; 3]) {
    let volumes = [1e-2, 1e-4, 2e-2, 1.0, 1.0];
    let mut trees = [
        Owned::inflow(volumes).integrator(DOSE, false, 1e-9),
        Owned::outflow(volumes).integrator(DOSE, false, 1e-9),
    ];
    let flows = [1.0, 1.0, 2.0, 2.0];
    let mut terminals = SinusoidTerminals::new(&flows, 2, 0.5).unwrap();
    let grid = TimeGrid {
        t_min: 0.0,
        dt: 0.01,
        steps: 1000,
    };
    let mut out = [
        vec![0.0; 6 * 1001],
        vec![0.0; 6 * 1001],
        vec![0.0; 4 * 1001],
    ];
    let [a, v, t] = &mut out;
    let solutions = CoupledSolutions {
        trees: vec![Solution(a), Solution(v)],
        terminals: Solution(t),
    };
    let times = simulate_coupled(
        &mut trees,
        &[0, 0],
        &mut terminals,
        &grid,
        save,
        Exchange::End,
        Some(solutions),
        parallel,
        &mut |_, _| true,
    )
    .unwrap();
    (times, out)
}

#[test]
fn coupled_values_are_exchanged() {
    let (times, [a, v, t]) = coupled(SAVE_ALL, false);
    assert_eq!(times.len(), 1001);
    let k = 500;
    let (a, v, t) = (&a[6 * k..], &v[6 * k..], &t[4 * k..]);
    assert_eq!([t[1], t[3]], [a[1], a[2]]);
    assert_eq!([v[3], v[4]], [t[0], t[2]]);
    assert!(v[0] > 0.0 && v[5] > 0.0);
}

#[test]
fn adaptive_saving_keeps_first_last_and_changed_points() {
    let save = SaveOptions {
        abstol: 1e-3,
        reltol: 1e-2,
        max_gap: usize::MAX,
    };
    let (times, _) = coupled(save, false);
    assert_eq!(times[0], 0.0);
    assert_eq!(times[times.len() - 1], 10.0);
    assert!(times.len() > 10 && times.len() < 900, "{}", times.len());
    let gap = SaveOptions {
        abstol: 1e9,
        reltol: 0.0,
        max_gap: 100,
    };
    assert_eq!(coupled(gap, false).0.len(), 11);
}

/// A terminal part with different concentrations for the outflow trees, as the trait allows.
struct Split(SinusoidTerminals);

impl TerminalPart for Split {
    fn n_terminals(&self) -> usize {
        self.0.n_terminals()
    }
    fn n_inflow_trees(&self) -> usize {
        self.0.n_inflow_trees()
    }
    fn set_inflow(&mut self, tree: usize, c: &[f64]) {
        self.0.set_inflow(tree, c);
    }
    fn advance(&mut self, t: f64, t_end: f64) -> Result<(), SolverError> {
        self.0.advance(t, t_end)
    }
    fn outflow(&self, tree: usize, c: &mut [f64]) {
        self.0.outflow(tree, c);
        c.iter_mut().for_each(|c| *c *= (tree + 1) as f64);
    }
    fn state(&self) -> &[f64] {
        self.0.state()
    }
}

#[test]
fn outflow_trees_can_get_different_concentrations() {
    let volumes = [1e-2, 1e-4, 2e-2, 1.0, 1.0];
    let outflow = Owned::outflow(volumes);
    let mut trees = [
        Owned::inflow(volumes).integrator(DOSE, false, 1e-9),
        outflow.integrator(DOSE, false, 1e-9),
        outflow.integrator(DOSE, false, 1e-9),
    ];
    let mut terminals = Split(SinusoidTerminals::new(&[1.0, 1.0, 2.0, 2.0], 2, 0.5).unwrap());
    let grid = TimeGrid {
        t_min: 0.0,
        dt: 0.01,
        steps: 100,
    };
    simulate_coupled(
        &mut trees,
        &[0, 0, 0],
        &mut terminals,
        &grid,
        SAVE_ALL,
        Exchange::End,
        None,
        true,
        &mut |_, _| true,
    )
    .unwrap();
    let mut v = [[0.0; 6]; 2];
    trees[1].write_state(&mut v[0]);
    trees[2].write_state(&mut v[1]);
    assert!(v[0][5] > 0.0);
    assert!((v[1][5] - 2.0 * v[0][5]).abs() < 1e-7);
}

#[test]
fn invalid_input_is_an_error() {
    let mut cycle = Owned::inflow([1.0; 5]);
    cycle.groups[5] = 7;
    assert!(matches!(
        Tree::new(&cycle.data(), true),
        Err(SolverError::InvalidInput(_))
    ));
    let mut range = Owned::inflow([1.0; 5]);
    range.pre[0] = 9;
    assert!(matches!(
        Tree::new(&range.data(), true),
        Err(SolverError::InvalidInput(_))
    ));
    let outflow = Owned::outflow([1.0; 5]);
    assert!(matches!(
        Tree::new(&outflow.data(), true),
        Err(SolverError::InvalidInput(_))
    ));
}

/// Solute balance of the coupled system at the last time point, relative to the dosed amount:
/// dosed - contained - flowed out. `inflow`: flows from the inflow tree into the two terminals.
/// Returns the balance and the largest concentration of the terminals.
fn solute_balance(dt: f64, steps: usize, inflow: [f64; 2]) -> (f64, f64) {
    // hill = 0: constant rate of 5
    let dose = Dose {
        dose: 10.0,
        hill: 0.0,
        stop_time: 1e9,
    };
    let volumes = [1e-2, 1e-4, 2e-2, 1.0, 1.0];
    let volume = 0.5;
    let mut trees = [
        Owned::inflow(volumes).integrator(dose, false, 1e-10),
        Owned::outflow(volumes).integrator(dose, false, 1e-10),
    ];
    let flows = [1.0, inflow[0], 2.0, inflow[1]];
    let mut terminals = SinusoidTerminals::new(&flows, 2, volume).unwrap();
    let grid = TimeGrid {
        t_min: 0.0,
        dt,
        steps,
    };
    let mut a = vec![0.0; 6 * (steps + 1)];
    let mut v = vec![0.0; 6 * (steps + 1)];
    let mut t = vec![0.0; 4 * (steps + 1)];
    let solutions = CoupledSolutions {
        trees: vec![Solution(&mut a), Solution(&mut v)],
        terminals: Solution(&mut t),
    };
    simulate_coupled(
        &mut trees,
        &[0, 0],
        &mut terminals,
        &grid,
        SAVE_ALL,
        Exchange::End,
        Some(solutions),
        false,
        &mut |_, _| true,
    )
    .unwrap();
    let dosed = 5.0 * dt * steps as f64;
    let (a_end, v_end, t_end) = (&a[6 * steps..], &v[6 * steps..], &t[4 * steps..]);
    // vessels and terminals; the terminal edges of the trees are copies, the marginal edge of the
    // inflow tree is the dose
    let contained = (0..3)
        .map(|i| volumes[i] * (a_end[i] + v_end[i]))
        .sum::<f64>()
        + v_end[5] // marginal edge of the outflow tree, volume 1
        + volume * (t_end[0] + t_end[2]);
    // outflow at the root (flow 3), trapezoidal rule
    let root = |k: usize| 3.0 * v[6 * k + 5];
    let flowed_out = (0..steps)
        .map(|k| 0.5 * dt * (root(k) + root(k + 1)))
        .sum::<f64>();
    let largest = t.chunks(4).map(|t| t[0].max(t[2])).fold(0.0, f64::max);
    ((dosed - contained - flowed_out) / dosed, largest)
}

#[test]
fn solute_is_conserved_with_balanced_flows() {
    let balanced = [1.0, 2.0];
    let (coarse, largest) = solute_balance(0.01, 1000, balanced);
    let (fine, _) = solute_balance(0.005, 2000, balanced);
    // the only defect is the delay of the coupling by one time step: first order in dt
    assert!(coarse.abs() < 2e-3, "{coarse}");
    assert!((coarse / fine - 2.0).abs() < 0.1, "{coarse} / {fine}");
    // nothing is concentrated: at most the concentration of the dose, 5 / 3
    assert!(largest <= 5.0 / 3.0 * (1.0 + 1e-9), "{largest}");
}

#[test]
fn unbalanced_terminal_flows_lose_solute() {
    // the terminals take less than the inflow tree brings: the balance must show it
    let (balance, _) = solute_balance(0.01, 1000, [0.9, 2.0]);
    assert!(balance > 0.02, "{balance}");
}

/// A binary inflow tree of `leaves` terminals which grows at pseudo-random edges, in the rows
/// of the Julia tables: the edges in the order they were made, the preterminal edges among them,
/// then the terminal edges and the marginal edge. A flow of 1 per terminal, volumes over three
/// orders of magnitude.
fn grown(leaves: usize) -> Owned {
    let mut random = 0x2545f4914f6cdd1du64;
    let mut next = move || {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random
    };
    // children of every edge, edge 0 the root
    let mut children: Vec<Vec<usize>> = vec![Vec::new()];
    let mut open = vec![0usize];
    while open.len() < leaves {
        let k = open.swap_remove((next() % open.len() as u64) as usize);
        for _ in 0..2 {
            let child = children.len();
            children[k].push(child);
            open.push(child);
            children.push(Vec::new());
        }
    }
    let n_edges = children.len();
    let n = n_edges + leaves + 1;
    let marginal = n - 1;
    let mut flows = vec![0.0; n];
    for k in (0..n_edges).rev() {
        flows[k] = if children[k].is_empty() {
            1.0
        } else {
            children[k].iter().map(|&c| flows[c]).sum()
        };
    }
    let mut groups = vec![1i16; n_edges];
    let mut parent = vec![marginal; n];
    let mut terminal = n_edges;
    let mut post: Vec<Vec<usize>> = children.clone();
    for k in 0..n_edges {
        for &c in &children[k] {
            parent[c] = k;
        }
        if children[k].is_empty() {
            groups[k] = 2;
            post[k].push(terminal);
            parent[terminal] = k;
            terminal += 1;
        }
    }
    groups.extend(std::iter::repeat_n(3, leaves));
    groups.push(0);
    post.extend(std::iter::repeat_n(Vec::new(), leaves));
    post.push(vec![0]);
    let lists = |of: &dyn Fn(usize) -> Vec<usize>| {
        let (mut idx, mut offset) = (Vec::new(), vec![1i64]);
        for k in 0..n {
            idx.extend(of(k).iter().map(|&e| e as i64 + 1));
            offset.push(idx.len() as i64 + 1);
        }
        (idx, offset)
    };
    let (pre, pre_offset) = lists(&|k| {
        if k == marginal {
            Vec::new()
        } else {
            vec![parent[k]]
        }
    });
    let (post, post_offset) = lists(&|k| post[k].clone());
    let volumes = (0..n)
        .map(|_| 1e-4 * 10f64.powf(3.0 * (next() % 1000) as f64 / 1000.0))
        .collect();
    Owned {
        is_inflow: true,
        flows,
        volumes,
        groups,
        pre,
        pre_offset,
        post,
        post_offset,
    }
}

/// The same tree with reversed edges.
fn reversed(tree: Owned) -> Owned {
    Owned {
        is_inflow: false,
        pre: tree.post,
        pre_offset: tree.post_offset,
        post: tree.pre,
        post_offset: tree.pre_offset,
        ..tree
    }
}

/// The state after `steps` time steps of 0.01, an outflow tree with the concentrations
/// `0.5 + k / n` at its terminals.
fn advanced(tree: &Owned, options: SolverOptions, steps: usize, parallel: bool) -> Vec<f64> {
    let built = Tree::new(&tree.data(), false).unwrap();
    let n = built.len();
    let n_terminals = built.n_terminals();
    let mut integrator = TreeIntegrator::new(built, &[DOSE], options).unwrap();
    if !tree.is_inflow {
        let values: Vec<f64> = (0..n_terminals)
            .map(|k| 0.5 + k as f64 / n_terminals as f64)
            .collect();
        integrator.write_coupling(&values);
    }
    let mut run = || {
        for k in 0..steps {
            let (t, t_end) = (0.01 * k as f64, 0.01 * (k + 1) as f64);
            if parallel {
                integrator.advance_parallel(t, t_end).unwrap();
            } else {
                integrator.advance(t, t_end).unwrap();
            }
        }
    };
    if parallel {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build();
        pool.unwrap().install(run);
    } else {
        run();
    }
    let mut state = vec![0.0; n];
    integrator.write_state(&mut state);
    state
}

#[test]
fn a_tree_is_a_trunk_and_blocks_of_whole_subtrees() {
    for tree in [grown(4000), reversed(grown(4000))] {
        let built = Tree::new(&tree.data(), false).unwrap();
        let (trunk, blocks) = built.partition();
        // 3999 edges above the 4000 preterminal ones, and the marginal edge of an outflow tree;
        // the terminal edges are inputs
        let integrated = 7999 + usize::from(!tree.is_inflow);
        assert_eq!(trunk + blocks.iter().sum::<usize>(), integrated);
        assert!(blocks.len() >= 8, "{} blocks", blocks.len());
        assert!(trunk < 2000, "a trunk of {trunk} edges");
    }
}

#[test]
fn the_threads_give_the_values_of_one_thread() {
    let fixed = SolverOptions::fixed(1);
    let adaptive = SolverOptions::Adaptive {
        abstol: 1e-8,
        reltol: 1e-6,
        max_steps: 100_000,
    };
    for tree in [grown(4000), reversed(grown(4000))] {
        for options in [fixed, adaptive] {
            let one = advanced(&tree, options, 20, false);
            let many = advanced(&tree, options, 20, true);
            assert!(one.iter().any(|&u| u > 0.0));
            assert!(
                one.iter()
                    .zip(&many)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "inflow {}: the threads change the values",
                tree.is_inflow
            );
        }
    }
}

#[test]
fn fixed_steps_converge_to_the_adaptive_solution() {
    let reference = SolverOptions::Adaptive {
        abstol: 1e-13,
        reltol: 1e-11,
        max_steps: 1_000_000,
    };
    for tree in [grown(300), reversed(grown(300))] {
        let exact = advanced(&tree, reference, 50, false);
        let scale = exact.iter().fold(0.0f64, |a, b| a.max(b.abs()));
        let error = |steps: usize| {
            let state = advanced(&tree, SolverOptions::fixed(steps), 50, false);
            let difference = state.iter().zip(&exact).map(|(a, b)| (a - b).abs());
            difference.fold(0.0, f64::max) / scale
        };
        let (one, four) = (error(1), error(4));
        assert!(one < 1e-3, "inflow {}: {one}", tree.is_inflow);
        assert!(
            four < 0.2 * one,
            "inflow {}: {four} of {one}",
            tree.is_inflow
        );
    }
}

const VOLUMES: [f64; 5] = [1e-2, 1e-4, 2e-2, 1.0, 1.0];
/// Terminals with balanced flows: outflow and one inflow tree, for the two terminals.
const TERMINAL_FLOWS: [f64; 4] = [1.0, 1.0, 2.0, 2.0];
const TERMINAL_VOLUME: f64 = 0.5;

/// The inflow tree, the terminals and the outflow tree as one system.
fn system(doses: &[Dose], options: SolverOptions) -> System {
    let trees = vec![
        Tree::new(&Owned::inflow(VOLUMES).data(), false).unwrap(),
        Tree::new(&Owned::outflow(VOLUMES).data(), false).unwrap(),
    ];
    let terminals = Tree::terminals(&TERMINAL_FLOWS, 2, TERMINAL_VOLUME).unwrap();
    System::new(trees, &[0, 0], terminals, doses, options).unwrap()
}

/// The states of the trees and the terminals `[T1, T2]` of a system, `(row, substance)`.
fn states(system: &System) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let k = system.terminals().substances();
    let state = |part: &TreeIntegrator| {
        let mut state = vec![0.0; part.tree().len() * k];
        part.write_state(&mut state);
        state
    };
    let terminals = state(system.terminals());
    (
        state(&system.trees()[0]),
        state(&system.trees()[1]),
        terminals[2 * k..].to_vec(),
    )
}

fn adaptive(tol: f64) -> SolverOptions {
    SolverOptions::Adaptive {
        abstol: tol,
        reltol: tol,
        max_steps: 100_000,
    }
}

fn largest_difference(a: &[f64], b: &[f64]) -> f64 {
    assert_eq!(a.len(), b.len());
    let differences = a.iter().zip(b).map(|(a, b)| (a - b).abs());
    differences.fold(0.0, f64::max)
}

#[test]
fn the_terminals_are_equations_of_a_tree() {
    let terminals = Tree::terminals(&TERMINAL_FLOWS, 2, TERMINAL_VOLUME).unwrap();
    assert_eq!((terminals.len(), terminals.n_terminals()), (4, 2));
    // rows: the inflows of the two terminals, then the terminals
    let u = [0.3, 0.7, 0.1, 0.2];
    let mut du = [0.0; 4];
    terminals.rhs(0.0, &u, &mut du);
    let expected = [0.0, 0.0, (0.3 - 0.1) / 0.5, 2.0 * (0.7 - 0.2) / 0.5];
    assert!(largest_difference(&du, &expected) < 1e-15, "{du:?}");
    assert!(Tree::terminals(&TERMINAL_FLOWS, 3, 0.5).is_err());
    assert!(Tree::terminals(&TERMINAL_FLOWS, 2, 0.0).is_err());
}

#[test]
fn the_coupling_by_time_steps_converges_to_the_system() {
    // the system has no exchange: the coupled simulation approaches it with the time step
    let mut whole = system(&[DOSE], adaptive(1e-11));
    for k in 0..100 {
        whole
            .advance(0.1 * k as f64, 0.1 * (k + 1) as f64, false)
            .unwrap();
    }
    let (a, v, t) = states(&whole);
    let coupled = |exchange: Exchange, steps: usize| {
        let mut trees = [
            Owned::inflow(VOLUMES).integrator(DOSE, false, 1e-10),
            Owned::outflow(VOLUMES).integrator(DOSE, false, 1e-10),
        ];
        let mut terminals = SinusoidTerminals::new(&TERMINAL_FLOWS, 2, TERMINAL_VOLUME).unwrap();
        let grid = TimeGrid {
            t_min: 0.0,
            dt: 10.0 / steps as f64,
            steps,
        };
        simulate_coupled(
            &mut trees,
            &[0, 0],
            &mut terminals,
            &grid,
            SAVE_ALL,
            exchange,
            None,
            false,
            &mut |_, _| true,
        )
        .unwrap();
        let mut state = vec![0.0; 6];
        trees[1].write_state(&mut state);
        let terminals = [terminals.state()[0], terminals.state()[2]];
        // the integrated edges of the outflow tree, and the terminals
        largest_difference(&state[..3], &v[..3])
            .max((state[5] - v[5]).abs())
            .max(largest_difference(&terminals, &t))
    };
    assert!(a.iter().all(|a| a.is_finite()));
    for exchange in [Exchange::End, Exchange::Mean] {
        let (coarse, fine) = (coupled(exchange, 1000), coupled(exchange, 2000));
        assert!(coarse < 2e-3, "{exchange:?}: {coarse}");
        assert!(
            (coarse / fine - 2.0).abs() < 0.2,
            "{exchange:?}: {coarse} / {fine}"
        );
    }
}

#[test]
fn the_system_keeps_the_amounts() {
    for options in [
        SolverOptions::fixed(1),
        SolverOptions::Fixed {
            steps: 2,
            scheme: Scheme::Exponential,
        },
        adaptive(1e-6),
    ] {
        let mut whole = system(&[DOSE], options);
        let (mut content, mut entered, mut left) = ([0.0], [0.0], [0.0]);
        let (mut dosed, mut lost) = (0.0, 0.0);
        for k in 0..200 {
            whole
                .advance(0.05 * k as f64, 0.05 * (k + 1) as f64, false)
                .unwrap();
            whole.amounts(&mut entered, &mut left);
            dosed += entered[0];
            lost += left[0];
        }
        whole.content(&mut content);
        assert!(dosed > 1.0 && lost > 0.1 && content[0] > 0.1);
        let defect = (dosed - lost - content[0]) / dosed;
        match options {
            // the amounts are the integrals the method takes of the equations: exact to rounding
            SolverOptions::Fixed {
                scheme: Scheme::Radau,
                ..
            }
            | SolverOptions::Adaptive { .. } => assert!(defect.abs() < 1e-12, "{defect}"),
            // the exponential scheme integrates every edge on its own
            SolverOptions::Fixed { .. } => assert!(defect.abs() < 1e-4, "{defect}"),
        }
    }
}

#[test]
fn the_mean_exchange_hands_on_the_amounts() {
    let mut inflow = Owned::inflow(VOLUMES).integrator(DOSE, false, 1e-9);
    let mut terminals = SinusoidTerminals::new(&TERMINAL_FLOWS, 2, TERMINAL_VOLUME).unwrap();
    let (mut mean, mut amounts, mut end) = ([0.0; 2], [0.0; 2], [0.0; 2]);
    let mut before = [0.0; 2];
    for k in 0..20 {
        let (t0, t1) = (0.05 * k as f64, 0.05 * (k + 1) as f64);
        inflow.advance(t0, t1).unwrap();
        terminals.advance(t0, t1).unwrap();
        // the terminals: what flowed in less what flowed out is what they hold more
        terminals.outflow(0, &mut end);
        terminals.outflow_mean(0, &mut amounts);
        for i in 0..2 {
            let flow = TERMINAL_FLOWS[2 * i];
            let balance = flow * 0.05 * (mean[i] - amounts[i]);
            let held = TERMINAL_VOLUME * (end[i] - before[i]);
            assert!((balance - held).abs() < 1e-14, "{balance} {held}");
        }
        before = end;
        // the inflow tree: the mean concentrations carry the amounts which left it
        inflow.read_coupling_mean(&mut mean);
        inflow.read_coupling_amounts(&mut amounts);
        for i in 0..2 {
            let carried = TERMINAL_FLOWS[2 * i + 1] * 0.05 * mean[i];
            assert!((carried - amounts[i]).abs() < 1e-14 * (1.0 + amounts[i]));
        }
        let left = inflow.amounts().left[0];
        assert!((left - amounts[0] - amounts[1]).abs() < 1e-13 * (1.0 + left));
        terminals.set_inflow(0, &mean);
    }
    assert!(amounts[0] > 0.0 && mean[0] > 0.0);
}

#[test]
fn the_substances_do_not_see_each_other() {
    let doses = [
        DOSE,
        Dose {
            dose: 3.0,
            hill: 2.0,
            stop_time: 1.5,
        },
        Dose {
            dose: 0.5,
            hill: 0.0,
            stop_time: 1e9,
        },
        Dose {
            dose: 2.0,
            hill: 3.0,
            stop_time: 2.5,
        },
        DOSE,
    ];
    // five substances are swept by the sweep of any number of them, one by a sweep of its own;
    // fixed steps: the steps do not depend on the other substances, so the values are those of
    // every substance alone to the bit, but for the kinks of the other doses
    for scheme in [Scheme::Radau, Scheme::Exponential] {
        let options = SolverOptions::Fixed { steps: 2, scheme };
        let run = |doses: &[Dose], all: &[Dose]| {
            let mut whole = system(doses, options);
            let mut kinks: Vec<f64> = all.iter().map(|dose| dose.stop_time).collect();
            kinks.extend((1..=40).map(|k| 0.1 * k as f64));
            kinks.retain(|&t| t <= 4.0);
            kinks.sort_by(f64::total_cmp);
            let mut t = 0.0;
            for end in kinks {
                if end > t {
                    whole.advance(t, end, false).unwrap();
                    t = end;
                }
            }
            states(&whole)
        };
        let (a, v, t) = run(&doses, &doses);
        for (q, dose) in doses.iter().enumerate() {
            let (a1, v1, t1) = run(&[*dose], &doses);
            let of = |all: &[f64]| -> Vec<f64> { all.iter().skip(q).step_by(5).copied().collect() };
            assert_eq!(of(&a), a1, "{scheme:?} {q}");
            assert_eq!(of(&v), v1, "{scheme:?} {q}");
            assert_eq!(of(&t), t1, "{scheme:?} {q}");
        }
    }
    // adaptive steps: within the tolerance
    let mut whole = system(&doses, adaptive(1e-9));
    let mut alone = system(&doses[1..2], adaptive(1e-9));
    for k in 0..40 {
        whole
            .advance(0.1 * k as f64, 0.1 * (k + 1) as f64, false)
            .unwrap();
        alone
            .advance(0.1 * k as f64, 0.1 * (k + 1) as f64, false)
            .unwrap();
    }
    let (v, v1) = (states(&whole).1, states(&alone).1);
    let second: Vec<f64> = v.iter().skip(1).step_by(5).copied().collect();
    assert!(largest_difference(&second, &v1) < 1e-7);
}

#[test]
fn the_exponential_scheme_is_exact_for_a_constant_inflow() {
    // one stiff and one slow edge behind a constant dose: u' = q / v (c - u)
    let dose = Dose {
        dose: 6.0,
        hill: 0.0,
        stop_time: 1e9,
    };
    let tree = Owned::inflow([1e-6, 1e-4, 2e-2, 1.0, 1.0]);
    let run = |scheme: Scheme| {
        let built = Tree::new(&tree.data(), false).unwrap();
        let options = SolverOptions::Fixed { steps: 1, scheme };
        let mut integrator = TreeIntegrator::new(built, &[dose], options).unwrap();
        integrator.advance(0.0, 1e-6).unwrap();
        let mut state = vec![0.0; 6];
        integrator.write_state(&mut state);
        state[0]
    };
    // the root: rate 3 / 1e-6 towards the dose concentration 3 / 3
    let exact = 1.0 - (-3.0f64).exp();
    assert!((run(Scheme::Exponential) - exact).abs() < 1e-14);
    assert!((run(Scheme::Radau) - exact).abs() > 1e-6);
}

#[test]
fn the_threads_give_the_values_of_one_thread_of_the_system() {
    let run = |parallel: bool| {
        let mut whole = system(&[DOSE, DOSE], adaptive(1e-8));
        let mut advance = || {
            for k in 0..30 {
                let (t0, t1) = (0.1 * k as f64, 0.1 * (k + 1) as f64);
                whole.advance(t0, t1, parallel).unwrap();
            }
        };
        if parallel {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build();
            pool.unwrap().install(advance);
        } else {
            advance();
        }
        states(&whole)
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn a_network_keeps_constants_and_hands_on_what_leaves() {
    // two inlets into a chain of three compartments with a side branch; the flows out of
    // compartment 1 are a little less than the flows into it
    let network = Network {
        volumes: &[2.0, 0.5, 1.0, 0.25],
        edges: &[(0, 1, 3.0), (1, 2, 1.999), (1, 3, 1.0)],
        inlets: &[(0, 2.0), (0, 1.0)],
        outlets: &[(2, 1.999), (3, 0.25), (3, 0.75)],
    };
    let tree = Tree::network(&network).unwrap();
    assert_eq!(tree.len(), 6);
    let mut integrator = TreeIntegrator::with_substances(tree, 2, SolverOptions::fixed(1)).unwrap();
    // substance 0 is 1 everywhere and flows in at 1: it stays 1 to rounding
    let mut state = vec![0.0; 12];
    state.iter_mut().step_by(2).for_each(|value| *value = 1.0);
    integrator.set_state(&state);
    integrator.write_coupling(&[1.0, 4.0, 1.0, 1.0]);
    let mut content = [0.0; 2];
    integrator.content(&mut content);
    let before = content;
    let (mut entered, mut left, mut delivered) = ([0.0; 2], [0.0; 2], [0.0; 6]);
    let mut handed = [0.0; 2];
    for k in 0..40 {
        integrator
            .advance(0.1 * k as f64, 0.1 * (k + 1) as f64)
            .unwrap();
        integrator.read_coupling_amounts(&mut delivered);
        let amounts = integrator.amounts();
        for q in 0..2 {
            entered[q] += amounts.entered[q];
            left[q] += amounts.left[q];
            handed[q] += delivered[q] + delivered[2 + q] + delivered[4 + q];
        }
        // the outlets of compartment 3 share what leaves it by their flows
        assert!((delivered[5] - 3.0 * delivered[3]).abs() < 1e-14);
    }
    integrator.write_state(&mut state);
    assert!(
        state
            .iter()
            .step_by(2)
            .all(|value| (value - 1.0).abs() < 1e-13)
    );
    integrator.content(&mut content);
    for q in 0..2 {
        // what entered less what left is what the network holds more
        let balance = entered[q] - left[q] - (content[q] - before[q]);
        assert!(balance.abs() < 1e-12, "{balance}");
        // compartment 1 has no outlet: what its flows do not carry on is left, not handed on
        assert!(left[q] > handed[q]);
        assert!((left[q] - handed[q]) < 2e-3 * left[q]);
    }
    // substance 1 flows in at (2 * 4 + 1 * 1) / 3 = 3 and approaches it
    assert!(state[2 * 2 + 1] > 2.5 && state[2 * 2 + 1] < 3.0);

    let cycle = Network {
        edges: &[(0, 1, 1.0), (1, 0, 1.0)],
        ..network
    };
    assert!(Tree::network(&cycle).is_err());
    let no_flow = Network {
        inlets: &[(0, 0.0)],
        ..network
    };
    assert!(Tree::network(&no_flow).is_err());
}
