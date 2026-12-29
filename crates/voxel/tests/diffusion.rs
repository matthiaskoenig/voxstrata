//! The implicit diffusion of the transport on the CPU: one backward Euler step of the diffusion
//! after each sweep, solved by the conjugate gradient, preconditioned by the tissue multigrid
//! where the step couples the cells and by Jacobi where it hardly does.

use contracts::{
    Coefficient, DIFFUSION_RTOL_DOUBLE, DIFFUSION_RTOL_SINGLE, FieldSpec, Precision, VoxelOptions,
};
use voxel::perfusion::PerfusionSolution;
use voxel::testing::{TestDiffusion, with_diffusion_method};
use voxel::transport::batch::{
    BatchLimits, DiffusionClass, Tile, batches, diffusion_set, set_batch_limits, tiles,
};
use voxel::transport::{
    BoundaryTotals, DIFFUSION_MAX_ITERATIONS, DIFFUSION_RESIDUAL_FLOOR, Diffusion, DiffusionMethod,
    DiffusionTally, KAPPA_VCYCLE, Preconditioner, Transport,
};
use voxel::{PerfusionProblem, VoxelError};

mod common;

use common::box_with_bead_faces;
use common::fields::{pin_hash, six_fields, six_fields_still, six_options};
use common::reference::{Case, DEFAULT_DT};
use common::sweep::{channel_field, random_state, source_channel};
use common::transport::{
    Batch, D_SPT, balance, batch_at, block, block_of, cpu_transport, no_flow, on_one_thread,
    plan_at, set_10_flow, set_10_flow_at, set_10_flow_on, still_field, storage_of,
};

/// The plan of the block of [`block`] of 32^3 voxels of 5 um for the SPT diffusion at the step
/// `dt`, and the state of a pulse of 1 mM in its middle voxel.
fn pulse(dt: f64) -> (PerfusionProblem, Batch, Vec<f64>) {
    let problem = block(32, 5.0);
    let field = still_field(D_SPT, 0.0, &[], 0.0);
    let plan = plan_at(
        &problem,
        &no_flow(&problem),
        &field,
        &VoxelOptions::default(),
        dt,
    );
    let mut u = vec![0.0; plan.0.cells()];
    let middle = problem.grid.index([16; 3]);
    u[plan.0.cell_of_voxel(middle).unwrap()] = 1.0;
    (problem, plan, u)
}

/// No boundary's totals: a block without beads or roots.
fn no_totals() -> BoundaryTotals {
    BoundaryTotals {
        inflow: Vec::new(),
        outflow: Vec::new(),
        continuity: 0.0,
    }
}

#[test]
fn a_pure_diffusion_step_solves_backward_euler_to_its_tolerance() {
    // The pulse at 5 um, 700 um^2/s and 10 s: `d dt / h^2 = 280` per face, kappa 1680, the
    // V-cycle. The solve's true residual is within its tolerance of the right-hand side `S u' /
    // dt`, 1e-12 raised to the floor `8 eps (1 + 2 kappa)` (6e-12 at kappa 1680); the
    // values applied in flux form, `u' - dt / S sum D (x_c - x_nb)` of the solution `x`, differ
    // from it by `dt r / S`, so their own residual is within the operator's norm, `1 + 2 kappa`,
    // times that; the amount stays to rounding.
    let dt = 10.0;
    let (problem, plan, u) = pulse(dt);
    let mut diffusion =
        on_one_thread(|| Diffusion::new(&plan.0, &plan.1.lanes[0], dt, Precision::Double))
            .unwrap()
            .expect("the field diffuses");
    let kappa = diffusion.kappa();
    assert!((kappa / 1680.0 - 1.0).abs() < 1e-12, "kappa {kappa}");
    assert_eq!(diffusion.preconditioner(), Preconditioner::VCycle);
    let mut next = u.clone();
    let stats = on_one_thread(|| diffusion.step(&mut next, &[], &mut no_totals())).unwrap();
    eprintln!("the pulse at kappa {kappa}: {stats:?}");
    assert_eq!(stats.preconditioner, Preconditioner::VCycle);
    let tolerance =
        DIFFUSION_RTOL_DOUBLE.max(DIFFUSION_RESIDUAL_FLOOR * f64::EPSILON * (1.0 + 2.0 * kappa));
    assert!(stats.residual <= tolerance, "{stats:?}");
    assert!(stats.iterations >= 1, "{stats:?}");

    // The residual of the system at the values, from the grid alone: every voxel a cell of
    // storage `phi h^3`, every face of conductance `d phi h`.
    let grid = problem.grid;
    let (h, phi) = (5.0, 0.15);
    let (s, g) = (phi * h * h * h, D_SPT * phi * h);
    let [nx, ny, nz] = grid.dims;
    let stride = [1, nx, nx * ny];
    let (mut r2, mut b2) = (0.0, 0.0);
    for v in 0..grid.len() {
        let c = plan.0.cell_of_voxel(v).unwrap();
        let ijk = grid.ijk(v);
        let mut r = s / dt * (next[c] - u[c]);
        for d in 0..3 {
            for (inside, w) in [
                (ijk[d] > 0, v.wrapping_sub(stride[d])),
                (ijk[d] + 1 < [nx, ny, nz][d], v + stride[d]),
            ] {
                if inside {
                    r += g * (next[c] - next[plan.0.cell_of_voxel(w).unwrap()]);
                }
            }
        }
        r2 += r * r;
        b2 += (s / dt * u[c]).powi(2);
    }
    let relative = (r2 / b2).sqrt();
    eprintln!("the values' residual {relative:e} of the right-hand side");
    assert!(relative <= tolerance * (1.0 + 2.0 * kappa), "{relative:e}");
    let amount: f64 = next.iter().map(|x| s * x).sum();
    assert!((amount / s - 1.0).abs() <= 1e-13, "the amount {amount}");
}

#[test]
fn implicit_diffusion_keeps_a_constant_field_constant() {
    // A box between an arterial bead face (held at 5 mM, its links diffusing) and a venous one
    // (no term), no flow, every value 5 mM, 5 um and the SPT diffusion: 10 steps of 10 s keep
    // every value within 1e-14 of 5.
    let problem = box_with_bead_faces([12, 9, 7], 5.0, 0.0, 0.0);
    let field = still_field(D_SPT, 5.0, &["A_terminal"], 5.0);
    let plan = plan_at(
        &problem,
        &no_flow(&problem),
        &field,
        &VoxelOptions::default(),
        10.0,
    );
    let mut transport = cpu_transport(plan, 1).unwrap();
    transport.advance(100.0).unwrap();
    let diffusion = transport.diffusion(0).unwrap().expect("the field diffuses");
    assert_eq!(diffusion.preconditioner, Preconditioner::VCycle);
    let deviation = (transport.state(0).unwrap().iter())
        .map(|u| (u - 5.0).abs())
        .fold(0.0, f64::max);
    eprintln!("a constant field after 10 steps ({diffusion:?}): deviation {deviation:e}");
    assert!(deviation <= 1e-14, "{deviation:e}");
}

#[test]
fn implicit_diffusion_stays_positive_and_within_the_range_at_any_step() {
    // The pulse at `d dt / h^2 = 280` and at a tenth and a hundredth of it: after each of 10
    // steps every value at least 0 and at most the pulse's, the amount kept; the floor at 0
    // (the solve's tolerance alone takes a value below it) adds at most 1e-12 of the amount.
    for dt in [10.0, 1.0, 0.1] {
        let (_, plan, u) = pulse(dt);
        let s = storage_of(&plan)[0];
        let mut transport = cpu_transport(plan, 1).unwrap();
        transport.set_state(0, &u).unwrap();
        for n in 1..=10 {
            transport.advance(f64::from(n) * dt).unwrap();
            let state = transport.state(0).unwrap();
            let (least, most) = (state.iter())
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, m), &x| {
                    (l.min(x), m.max(x))
                });
            assert!(
                least >= 0.0 && most <= 1.0,
                "{dt} s, step {n}: [{least:e}, {most}]"
            );
            let amount = transport.amounts(0).unwrap().tissue;
            assert!(
                (amount / s - 1.0).abs() <= 1e-12,
                "{dt} s, step {n}: {amount}"
            );
        }
        let tally = transport.diffusion(0).unwrap().unwrap();
        eprintln!("{dt} s: {tally:?}");
        assert!(tally.floored_amount <= 1e-12 * s, "{dt} s: {tally:?}");
    }
}

#[test]
fn the_floors_amount_keeps_its_bits_on_any_number_of_threads() {
    // The pulse at kappa 1.18 (the V-cycle), 10 steps on 1, 3 and 8 threads: far from the pulse
    // the exact values lie below the solve's tolerance, which takes thousands of cells below 0
    // that the floor sets to 0, and the amount it added is summed in a fixed order (per block of
    // the cells, then the blocks in their order), so its bits do not move with the threads, nor do
    // the values', the iterations' or the cells floored.
    let dt = 0.007;
    let run = |threads| {
        let (_, plan, u) = pulse(dt);
        let mut transport = cpu_transport(plan, threads).unwrap();
        transport.set_state(0, &u).unwrap();
        transport.advance(10.0 * dt).unwrap();
        let state: Vec<u64> = (transport.state(0).unwrap().iter())
            .map(|x| x.to_bits())
            .collect();
        (state, transport.diffusion(0).unwrap().unwrap())
    };
    let (state, tally) = run(1);
    eprintln!("1 thread: {tally:?}");
    assert!(tally.floored > 1000, "{tally:?}");
    for threads in [3, 8] {
        let (other_state, other) = run(threads);
        assert!(other_state == state, "{threads} threads: the values");
        assert_eq!(other.floored, tally.floored, "{threads} threads");
        assert_eq!(
            other.max_iterations, tally.max_iterations,
            "{threads} threads"
        );
        assert_eq!(
            other.floored_amount.to_bits(),
            tally.floored_amount.to_bits(),
            "{threads} threads: {} against {}",
            other.floored_amount,
            tally.floored_amount
        );
    }
}

#[test]
fn a_restarted_solve_meets_its_tolerance_again() {
    // The pulse at kappa 0.042 (Jacobi) and at 16.8 (the V-cycle), 6 steps in double with the
    // conjugate gradient restarted from its true residual once a step, at its first convergence
    // (`restart_the_diffusion_once_a_step`, as where the recurrence's residual drifted): a restart
    // a step, at least one iteration more each, the values within 1e-12 of the pulse of the solve
    // without restarts and the amount kept.
    for dt in [2.5e-4, 0.1] {
        let run = |restart: bool| {
            let (_, plan, u) = pulse(dt);
            let mut transport = cpu_transport(plan, 1).unwrap();
            if restart {
                voxel::testing::restart_the_diffusion_once_a_step(&mut transport);
            }
            transport.set_state(0, &u).unwrap();
            transport.advance(6.0 * dt).unwrap();
            let amount = transport.amounts(0).unwrap().tissue;
            let tally = transport.diffusion(0).unwrap().unwrap();
            (transport.state(0).unwrap(), amount, tally)
        };
        let (plain, amount, plain_tally) = run(false);
        let (restarted, restarted_amount, tally) = run(true);
        eprintln!("{dt} s: {plain_tally:?} against {tally:?}");
        assert_eq!(plain_tally.restarts, 0, "{dt} s: {plain_tally:?}");
        assert_eq!(tally.restarts, 6, "{dt} s: {tally:?}");
        assert!(
            tally.mean_iterations >= plain_tally.mean_iterations + 1.0,
            "{dt} s: {tally:?}"
        );
        let deviation = (plain.iter().zip(&restarted))
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        assert!(deviation <= 1e-12, "{dt} s: {deviation:e}");
        assert!(
            (restarted_amount / amount - 1.0).abs() <= 1e-13,
            "{dt} s: {restarted_amount} against {amount}"
        );
    }
}

#[test]
fn a_diffusion_that_does_not_converge_names_its_step_and_the_remedy() {
    // The pulse at kappa 1680 under Jacobi (`diffusion_with`), which does not converge within
    // `DIFFUSION_MAX_ITERATIONS`: the error names the field, the diffusion number, the iterations
    // and the residual, and a shorter `time.dt` as the remedy; stepped on its own, outside a
    // transport, it knows no time of the step.
    let (_, plan, u) = pulse(10.0);
    let mut diffusion = voxel::testing::diffusion_with(
        &plan.0,
        &plan.1.lanes[0],
        10.0,
        Precision::Double,
        Preconditioner::Jacobi,
    )
    .unwrap()
    .unwrap();
    let mut next = u.clone();
    let error = on_one_thread(|| diffusion.step(&mut next, &[], &mut no_totals())).unwrap_err();
    let VoxelError::Diffusion {
        ref field,
        time,
        kappa,
        iterations,
        residual,
    } = error
    else {
        panic!("{error:?}");
    };
    assert_eq!(field, "ged");
    assert!(time.is_nan(), "{error}");
    assert_eq!(kappa, 1680.0);
    assert_eq!(iterations, DIFFUSION_MAX_ITERATIONS);
    assert!(residual > DIFFUSION_RTOL_DOUBLE, "{error}");
    let message = error.to_string();
    assert!(
        message.contains("diffusion number 1.680e3")
            && message.contains("200 iterations")
            && message.contains("a shorter `time.dt`"),
        "{message}"
    );
}

#[test]
fn a_field_without_diffusion_skips_the_solve() {
    // Diffusion 0: no solve, the sweep's values are the step's; a field that is not advected
    // either keeps every value's bits.
    let (problem, flow, mut field) = set_10_flow("trees");
    field.diffusion = Coefficient::Constant(0.0);
    let options = VoxelOptions::default();
    let plan = plan_at(&problem, &flow, &field, &options, DEFAULT_DT);
    for precision in [Precision::Double, Precision::Single] {
        let diffusion =
            on_one_thread(|| Diffusion::new(&plan.0, &plan.1.lanes[0], DEFAULT_DT, precision))
                .unwrap();
        assert!(diffusion.is_none(), "{precision:?}");
    }
    field.advection = false;
    let plan = plan_at(&problem, &flow, &field, &options, DEFAULT_DT);
    let u = random_state(plan.0.cells(), 5);
    let mut transport = cpu_transport(plan, 1).unwrap();
    assert_eq!(transport.diffusion(0).unwrap(), None);
    transport.set_state(0, &u).unwrap();
    transport.advance(10.0 * DEFAULT_DT).unwrap();
    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert!(bits(&transport.state(0).unwrap()) == bits(&u));
}

#[test]
fn a_tiny_kappa_converges_by_jacobi_in_3_iterations() {
    // Set 10 beads at 1000 um, the shipped step, the bolus for 60 s: kappa 4.5e-4, Jacobi, at
    // most 3 iterations a step, the balance closed.
    let case = *(Case::ALL.iter())
        .find(|c| c.mode == "beads" && c.voxel_um == 1000.0 && c.bolus)
        .unwrap();
    let (problem, flow, field) = set_10_flow("beads");
    let plan = plan_at(&problem, &flow, &field, &case.options(), DEFAULT_DT);
    let mut transport = cpu_transport(plan, 1).unwrap();
    let start = transport.amounts(0).unwrap();
    transport.advance(60.0).unwrap();
    let tally = transport.diffusion(0).unwrap().expect("the field diffuses");
    eprintln!("set 10 beads at 1000 um, {DEFAULT_DT} s: {tally:?}");
    assert!(tally.kappa < KAPPA_VCYCLE, "{tally:?}");
    assert_eq!(tally.preconditioner, Preconditioner::Jacobi);
    assert_eq!(tally.steps, 240);
    assert!(tally.max_iterations <= 3, "{tally:?}");
    let residual = balance(&transport, start.tissue + start.lumen);
    assert!(residual.abs() <= 1e-13, "{residual:e}");
}

#[test]
fn the_single_diffusion_runs_in_float_near_the_double() {
    // The pulse at kappa 1680 and at 1.68, one step in each precision: the single path's values
    // are floats, at least 0, within 1e-5 of the pulse of the double's at 1.68 and 1e-4 at 1680,
    // where float values hold the solution only to about `eps_f kappa` (measured 6.4e-5); its
    // solve stops on the recurrence's residual at 1e-6.
    for (dt, within) in [(10.0, 1e-4), (0.01, 1e-5)] {
        let (_, plan, u) = pulse(dt);
        let run = |precision| {
            let mut diffusion =
                on_one_thread(|| Diffusion::new(&plan.0, &plan.1.lanes[0], dt, precision))
                    .unwrap()
                    .unwrap();
            let mut next = u.clone();
            let stats = on_one_thread(|| diffusion.step(&mut next, &[], &mut no_totals())).unwrap();
            (next, stats)
        };
        let (double, _) = run(Precision::Double);
        let (single, stats) = run(Precision::Single);
        eprintln!("the pulse at {dt} s in single: {stats:?}");
        assert!(stats.residual <= DIFFUSION_RTOL_SINGLE, "{stats:?}");
        assert!(single.iter().all(|&x| x >= 0.0 && x == x as f32 as f64));
        let worst = (single.iter().zip(&double))
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        eprintln!("the pulse at {dt} s: single within {worst:e} of double");
        assert!(worst <= within, "{dt} s: {worst:e}");
    }
}

/// The values of the channel of [`source_channel`] (40 voxels of 100 um, an in-flow of 1e4
/// um^3/s, no source) with a field of 300 um^2/s entering at 1 mM from the arterial bead, after
/// 300 s in steps of `dt` s.
fn channel_after(dt: f64) -> Vec<f64> {
    let (problem, flow) = source_channel(40, 1e4, 0.0);
    let field = channel_field(300.0);
    let plan = plan_at(&problem, &flow, &field, &VoxelOptions::default(), dt);
    let mut transport = cpu_transport(plan, 1).unwrap();
    transport.advance(300.0).unwrap();
    transport.state(0).unwrap()
}

#[test]
fn the_time_error_of_the_split_step_falls_at_first_order() {
    // The front of the channel against a run at a 64th of the step, from steps of 10 s (two
    // thirds of a voxel's transit, and kappa 0.6): the error of the split steps (the sweep, then
    // the diffusion) falls at first order, by at least 2^0.9 per halving.
    let dt = 10.0;
    let reference = channel_after(dt / 64.0);
    let errors: Vec<f64> = [dt, dt / 2.0, dt / 4.0]
        .iter()
        .map(|&step| {
            let values = channel_after(step);
            (values.iter().zip(&reference))
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max)
        })
        .collect();
    eprintln!("the largest error at {dt} s, its half and its quarter: {errors:?}");
    for pair in errors.windows(2) {
        assert!(
            pair[0] / pair[1] >= 2f64.powf(0.9),
            "{errors:?}: a halving took the error by {}",
            pair[0] / pair[1]
        );
    }
    assert!(
        errors[0] > 1e-3,
        "the front moved too little to measure: {errors:?}"
    );
}

/// The bits of the state, the amounts and the boundary's totals of `transport`.
fn results(transport: &Transport) -> Vec<u64> {
    let amounts = transport.amounts(0).unwrap();
    let totals = transport.boundary(0).unwrap();
    (transport.state(0).unwrap().into_iter())
        .chain([amounts.tissue, amounts.lumen, totals.continuity])
        .chain(totals.inflow)
        .chain(totals.outflow)
        .map(f64::to_bits)
        .collect()
}

#[test]
fn the_diffusion_is_bitwise_alike_on_one_and_four_threads() {
    // The pulse at kappa 1680 (the V-cycle) and set 10 beads at 1000 um with its bolus (Jacobi,
    // its arterial and portal held links diffusing), 10 steps each: the same bits on one thread
    // and on four.
    let (_, pulse_plan, u) = pulse(10.0);
    let case = *(Case::ALL.iter())
        .find(|c| c.mode == "beads" && c.voxel_um == 1000.0 && c.bolus)
        .unwrap();
    let (problem, flow, field) = set_10_flow("beads");
    let beads = plan_at(&problem, &flow, &field, &case.options(), 10.0 * DEFAULT_DT);
    for (what, plan, start) in [
        ("the pulse", pulse_plan, Some(u)),
        ("set 10 beads", beads, None),
    ] {
        let run = |threads: usize| {
            let mut transport = cpu_transport(plan.clone(), threads).unwrap();
            if let Some(u) = &start {
                transport.set_state(0, u).unwrap();
            }
            transport.advance(10.0 * plan.1.dt).unwrap();
            (
                results(&transport),
                transport.diffusion(0).unwrap().unwrap(),
            )
        };
        let (one, tally) = run(1);
        let (four, _) = run(4);
        eprintln!("{what}: {tally:?}");
        assert!(
            one == four,
            "{what}: the bits differ on one and four threads"
        );
    }
}

/// The milliseconds and iterations of one step of `diffusion` from the values `u`, the least of
/// five runs, or what kept it from converging.
fn timed(diffusion: &mut Diffusion, u: &[f64], end: &[f64]) -> String {
    let mut best = f64::INFINITY;
    let mut iterations = 0;
    for _ in 0..5 {
        let mut next = u.to_vec();
        let mut totals = BoundaryTotals {
            inflow: vec![0.0; end.len()],
            outflow: vec![0.0; end.len()],
            continuity: 0.0,
        };
        let start = std::time::Instant::now();
        match diffusion.step(&mut next, end, &mut totals) {
            Ok(stats) => iterations = stats.iterations,
            Err(e) => return format!("{e}"),
        }
        best = best.min(start.elapsed().as_secs_f64() * 1e3);
    }
    format!("{best:.2} ({iterations})")
}

/// A case of the measures: its name, its plan, its values after the sweep, its boundaries'
/// inflow at the step's end and its step.
type Measured = (String, Batch, Vec<f64>, Vec<f64>, f64);

#[test]
#[ignore = "a measurement: run with --run-ignored only, alone, on a release build"]
fn measure_the_preconditioners_cost_by_kappa() {
    // One diffusion step's cost with Jacobi and with the V-cycle, by the diffusion number: set 10
    // trees at 400 um after 20 s of the bolus (the front entering the tissue) at steps that give
    // the kappas of the vessel sets (set 1000 at 100 um 0.045 and set 10 at 200 um 0.011 at the
    // shipped step, kappa scaling with dt / h^2), and the SPT pulse of 32^3 voxels of 5 um (the
    // lobule's kappa 1680 at 10 s); in double and in single, on 4 threads.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let case = *(Case::ALL.iter())
        .find(|c| c.mode == "trees" && c.voxel_um == 400.0 && c.bolus)
        .unwrap();
    let (problem, flow, field) = common::transport::set_10_flow_at("trees", 400.0);
    let options = case.options();
    let plan = pool.install(|| plan_at(&problem, &flow, &field, &options, DEFAULT_DT));
    let mut transport = cpu_transport(plan.clone(), 4).unwrap();
    transport.advance(20.0).unwrap();
    let u = transport.state(0).unwrap();
    let end: Vec<f64> = (plan.1.lanes[0].boundaries.iter())
        .map(|b| b.inflow.at(20.0))
        .collect();
    let (_, pulse_plan, pulse_u) = pulse(10.0);
    let mut cases: Vec<Measured> = Vec::new();
    for dt in [0.25, 1.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0] {
        cases.push((
            format!("set 10 at 400 um, {dt} s"),
            plan.clone(),
            u.clone(),
            end.clone(),
            dt,
        ));
    }
    for dt in [0.01, 0.1, 1.0, 10.0] {
        let name = format!("pulse at 5 um, {dt} s");
        cases.push((name, pulse_plan.clone(), pulse_u.clone(), Vec::new(), dt));
    }
    eprintln!("| case | precision | kappa | Jacobi ms (its.) | V-cycle ms (its.) |");
    for (name, plan, u, end, dt) in &cases {
        for precision in [Precision::Double, Precision::Single] {
            let build = |p| {
                pool.install(|| {
                    voxel::testing::diffusion_with(&plan.0, &plan.1.lanes[0], *dt, precision, p)
                })
                .unwrap()
                .unwrap()
            };
            let (mut jacobi, mut vcycle) =
                (build(Preconditioner::Jacobi), build(Preconditioner::VCycle));
            let kappa = jacobi.kappa();
            let j = pool.install(|| timed(&mut jacobi, u, end));
            let v = pool.install(|| timed(&mut vcycle, u, end));
            eprintln!("| {name} | {precision:?} | {kappa:.3e} | {j} | {v} |");
        }
    }
}

/// The process's resident and peak resident memory in bytes (`VmRSS`, `VmHWM`).
fn resident() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let field = |name: &str| -> u64 {
        let line = status.lines().find(|l| l.starts_with(name)).unwrap();
        line.split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u64>()
            .unwrap()
            * 1024
    };
    (field("VmRSS:"), field("VmHWM:"))
}

/// What a field's diffusion with `preconditioner` holds and peaks at in bytes per voxel of the
/// grid, on set 10 trees at 400 um: the growth of the resident memory from before its build to
/// after its first step (every vector written, the step's values among them), and of the peak
/// from a reset just before the build; in double. Alone in its process, which a test run gives.
fn bytes_of_a_diffusion(preconditioner: Preconditioner) {
    let case = *(Case::ALL.iter())
        .find(|c| c.mode == "trees" && c.voxel_um == 400.0 && c.bolus)
        .unwrap();
    let (problem, flow, field) = common::transport::set_10_flow_at("trees", 400.0);
    let plan = plan_at(&problem, &flow, &field, &case.options(), DEFAULT_DT);
    let voxels = problem.grid.len() as f64;
    let u = vec![0.5; plan.0.cells()];
    let end: Vec<f64> = (plan.1.lanes[0].boundaries.iter())
        .map(|b| b.inflow.at(1.0))
        .collect();
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    let (rss, _) = resident();
    let mut diffusion = on_one_thread(|| {
        voxel::testing::diffusion_with(
            &plan.0,
            &plan.1.lanes[0],
            DEFAULT_DT,
            Precision::Double,
            preconditioner,
        )
    })
    .unwrap()
    .unwrap();
    let mut next = u.clone();
    let mut totals = BoundaryTotals {
        inflow: vec![0.0; end.len()],
        outflow: vec![0.0; end.len()],
        continuity: 0.0,
    };
    on_one_thread(|| diffusion.step(&mut next, &end, &mut totals)).unwrap();
    let (after, peak) = resident();
    eprintln!(
        "{preconditioner:?}: {:.1} bytes per voxel held, {:.1} at the peak ({voxels:e} voxels)",
        (after as f64 - rss as f64) / voxels,
        (peak as f64 - rss as f64) / voxels
    );
}

#[test]
#[ignore = "a measurement: run with --run-ignored only, alone"]
fn measure_the_bytes_of_a_diffusion_by_jacobi_per_voxel() {
    bytes_of_a_diffusion(Preconditioner::Jacobi);
}

#[test]
#[ignore = "a measurement: run with --run-ignored only, alone"]
fn measure_the_bytes_of_a_diffusion_by_the_vcycle_per_voxel() {
    bytes_of_a_diffusion(Preconditioner::VCycle);
}

#[test]
#[ignore = "a measurement: run with --run-ignored only, alone, on a release build"]
fn measure_the_step_with_and_without_the_diffusion() {
    // The wall time of a transport's step on 8 CPU threads, set 10 at 400 um in both modes over
    // 10 s of the bolus at the shipped step: the field of 300 um^2/s against the same field
    // without diffusion, the sweep's alone.
    for mode in ["beads", "trees"] {
        let case = *(Case::ALL.iter())
            .find(|c| c.mode == mode && c.voxel_um == 400.0 && c.bolus)
            .unwrap();
        let (problem, flow, field) = common::transport::set_10_flow_at(mode, 400.0);
        for d in [300.0, 0.0] {
            let mut field = field.clone();
            field.diffusion = Coefficient::Constant(d);
            let plan = plan_at(&problem, &flow, &field, &case.options(), DEFAULT_DT);
            let mut transport = cpu_transport(plan, 8).unwrap();
            let start = std::time::Instant::now();
            transport.advance(10.0).unwrap();
            let ms = start.elapsed().as_secs_f64() * 1e3 / transport.steps() as f64;
            eprintln!("set 10 {mode} at 400 um, diffusion {d}: {ms:.1} ms per step");
        }
    }
}

#[test]
#[ignore = "a measurement: run with --run-ignored only, alone, on a release build"]
fn measure_the_diffusion_of_two_lanes_of_a_class() {
    // The wall time of a step of two still fields of one class (300 um^2/s, so the step is their
    // diffusion: one tile of two lanes) on a block of 144^3 voxels of 400 um without flow, from
    // random states at a step of 2 s (kappa 0.0225, Jacobi), on 4 and on 16 threads: the least and
    // the median of 12 steps, and the iterations.
    let problem = block(144, 400.0);
    let flow = no_flow(&problem);
    let fields: Vec<FieldSpec> = (0..2)
        .map(|k| {
            let mut field = still_field(300.0, 0.0, &[], 0.0);
            field.id = format!("s{k}");
            field
        })
        .collect();
    let dt = 2.0;
    for threads in [4, 16] {
        let fields: Vec<&FieldSpec> = fields.iter().collect();
        let batch = batch_at(&problem, &flow, &fields, &VoxelOptions::default(), dt);
        let mut transport = Transport::new(batch.0, batch.1, threads).unwrap();
        for k in 0..2 {
            let values = random_state(transport.cells(), 3 + k as u64);
            transport.set_state(k, &values).unwrap();
        }
        let mut ms: Vec<f64> = (1..=12)
            .map(|n| {
                let start = std::time::Instant::now();
                transport.advance(f64::from(n) * dt).unwrap();
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        ms.sort_by(f64::total_cmp);
        let tally = transport.diffusion(0).unwrap().unwrap();
        eprintln!(
            "{threads} threads: {:.1} ms a step at the least, {:.1} at the median; kappa {:.4}, \
             {:.2} iterations a step",
            ms[0], ms[6], tally.kappa, tally.mean_iterations
        );
    }
}

#[test]
fn the_single_diffusion_is_bitwise_alike_on_one_and_four_threads() {
    // The single path, in float as a device runs it, on the pulse at kappa 1680 (the V-cycle) and
    // at kappa 0.0168 (Jacobi): the values, the iterations and the residual the same bits on one
    // thread and on four.
    for dt in [10.0, 1e-4] {
        let (_, plan, u) = pulse(dt);
        let run = |threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                let mut diffusion =
                    Diffusion::new(&plan.0, &plan.1.lanes[0], dt, Precision::Single)
                        .unwrap()
                        .unwrap();
                let mut next = u.clone();
                let stats = diffusion.step(&mut next, &[], &mut no_totals()).unwrap();
                let bits: Vec<u64> = next.iter().map(|x| x.to_bits()).collect();
                (
                    bits,
                    stats.iterations,
                    stats.residual.to_bits(),
                    stats.preconditioner,
                )
            })
        };
        let (one, four) = (run(1), run(4));
        eprintln!("{dt} s: {:?}, {} iterations", one.3, one.1);
        assert!(
            one == four,
            "{dt} s: the single path's bits differ on one and four threads"
        );
    }
}

#[test]
fn a_pulse_at_a_kappa_of_ten_thousand_converges() {
    // The pulse at 60 s, kappa 10080: double's true residual cannot fall far below `eps (1 + 2
    // kappa)` of the right-hand side, so the tolerance rises to that floor; the solve converges
    // within it and keeps the amount.
    let dt = 60.0;
    let (_, plan, u) = pulse(dt);
    let mut diffusion =
        on_one_thread(|| Diffusion::new(&plan.0, &plan.1.lanes[0], dt, Precision::Double))
            .unwrap()
            .unwrap();
    let kappa = diffusion.kappa();
    let mut next = u.clone();
    let stats = on_one_thread(|| diffusion.step(&mut next, &[], &mut no_totals())).unwrap();
    eprintln!("the pulse at kappa {kappa}: {stats:?}");
    assert!(kappa > 1e4, "{kappa}");
    let floor = DIFFUSION_RESIDUAL_FLOOR * f64::EPSILON * (1.0 + 2.0 * kappa);
    assert!(
        stats.residual <= DIFFUSION_RTOL_DOUBLE.max(floor),
        "{stats:?}"
    );
    let s = storage_of(&plan)[0];
    let amount: f64 = next.iter().map(|x| s * x).sum();
    assert!((amount / s - 1.0).abs() <= 1e-12, "the amount {amount}");
}

#[test]
fn a_rest_step_diffuses_as_a_diffusion_built_at_its_step() {
    // The pulse (a field that is not advected: the sweep keeps every value) at a step of 10 s
    // advanced to 25 s: a whole step of 10 s and the rest of 15 s in two halves of 7.5 s, the
    // transport's one diffusion taken to 7.5 s and back. Its values are the bits of diffusions
    // built at 10 s and at 7.5 s, and a whole step after the rest those of 10 s again.
    let (_, plan, u) = pulse(10.0);
    let mut transport = cpu_transport(plan.clone(), 1).unwrap();
    transport.set_state(0, &u).unwrap();
    transport.advance(25.0).unwrap();
    transport.advance(35.0).unwrap();
    let mut by_hand = u.clone();
    for dt in [10.0, 7.5, 7.5, 10.0] {
        let mut diffusion =
            on_one_thread(|| Diffusion::new(&plan.0, &plan.1.lanes[0], dt, Precision::Double))
                .unwrap()
                .unwrap();
        on_one_thread(|| diffusion.step(&mut by_hand, &[], &mut no_totals())).unwrap();
    }
    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(transport.steps(), 4);
    assert!(
        bits(&transport.state(0).unwrap()) == bits(&by_hand),
        "not the bits of the diffusions built at each step"
    );
}

/// The step of the batched diffusion's tests on set 10 in s.
const SIX_DT: f64 = 0.25;

/// The threads of the batched diffusion's tests.
const SIX_THREADS: usize = 4;

/// A case of the batched diffusion: a problem and its flow with [`six_fields`] in the order of
/// their batch's lanes, their options and the step.
struct SixCase {
    /// The case's name.
    name: &'static str,
    /// The problem.
    problem: PerfusionProblem,
    /// Its flow.
    flow: PerfusionSolution,
    /// The six fields in the order of their batch's lanes ([`batches`]).
    fields: Vec<FieldSpec>,
    /// The options with their inflows.
    options: VoxelOptions,
    /// The step in s.
    dt: f64,
}

impl SixCase {
    /// Set 10 beads at 400 um with the six fields' boluses at the A and P terminals, at 0.25 s:
    /// their diffusion numbers far below [`KAPPA_VCYCLE`] (Jacobi).
    fn beads_400() -> SixCase {
        let (problem, flow, _) = set_10_flow_on("beads", 400.0, SIX_THREADS);
        let fields = six_fields();
        let options = six_options(&fields, ["A_terminal", "P_terminal"]);
        SixCase::of(
            "set 10 beads at 400 um",
            problem,
            flow,
            fields,
            options,
            SIX_DT,
        )
    }

    /// The block of 32^3 voxels of 5 um without flow at 10 s: diffusion numbers of about 700 and
    /// 1700 (the V-cycle).
    fn block() -> SixCase {
        let problem = block(32, 5.0);
        let flow = no_flow(&problem);
        let options = VoxelOptions::default();
        SixCase::of("the block", problem, flow, six_fields(), options, 10.0)
    }

    /// The case of `fields`, ordered as their batch's lanes.
    fn of(
        name: &'static str,
        problem: PerfusionProblem,
        flow: PerfusionSolution,
        fields: Vec<FieldSpec>,
        options: VoxelOptions,
        dt: f64,
    ) -> SixCase {
        let batch = batches(&fields, &[], usize::MAX);
        assert_eq!(batch.len(), 1, "the six fields form one batch");
        let fields = batch[0].fields.iter().map(|&i| fields[i].clone()).collect();
        SixCase {
            name,
            problem,
            flow,
            fields,
            options,
            dt,
        }
    }

    /// The transport on the CPU of the batch of `fields`, each cell of a field `f<i>` at the
    /// values of [`random_state`] of seed `i`, on [`SIX_THREADS`] threads.
    fn transport(&self, fields: &[&FieldSpec]) -> Transport {
        let (phase, lanes) = batch_at(&self.problem, &self.flow, fields, &self.options, self.dt);
        let mut transport = Transport::new(phase, lanes, SIX_THREADS).unwrap();
        for k in 0..transport.lanes() {
            let seed: u64 = transport.field(k)[1..].parse().unwrap();
            let values = random_state(transport.cells(), seed);
            transport.set_state(k, &values).unwrap();
        }
        transport
    }

    /// The transport of the six fields, batched.
    fn batched(&self) -> Transport {
        let fields: Vec<&FieldSpec> = self.fields.iter().collect();
        self.transport(&fields)
    }
}

/// The hash of lane `k`'s results ([`pin_hash`]).
fn lane_hash(transport: &Transport, k: usize) -> u64 {
    pin_hash(
        &transport.state(k).unwrap(),
        None,
        &transport.boundary(k).unwrap(),
    )
}

/// What a lane's tally says of its solves, without its class: the diffusion number's bits, the
/// preconditioner, the steps, the most and the mean iterations, the restarts and the floor.
fn solves_of(tally: Option<DiffusionTally>) -> Option<(u64, Preconditioner, [u64; 4], u64, u64)> {
    tally.map(|t| {
        (
            t.kappa.to_bits(),
            t.preconditioner,
            [
                t.steps,
                u64::from(t.max_iterations),
                t.mean_iterations.to_bits(),
                t.restarts,
            ],
            t.floored,
            t.floored_amount.to_bits(),
        )
    })
}

#[test]
fn the_batched_cg_equals_each_lane_alone_with_its_iterations() {
    // The six fields on set 10 beads at 400 um at 0.25 s (Jacobi) and on the block of 32^3 voxels
    // of 5 um at 10 s (the V-cycle), each lane from a state of its own: after every step each
    // lane's hash and its tally (its iterations, restarts and floor) equal its field's alone (a
    // batch of that one field), with tiles of the diffusion of 1, 2 and 6 lanes. The tally names
    // the lane's class and the method.
    let steps: u32 = 4;
    for (case, preconditioner) in [
        (SixCase::beads_400(), Preconditioner::Jacobi),
        (SixCase::block(), Preconditioner::VCycle),
    ] {
        let name = case.name;
        // Each field alone: its hash and its tally after each step.
        let alone: Vec<Vec<(u64, _)>> = (case.fields.iter())
            .map(|field| {
                let mut transport = case.transport(&[field]);
                (1..=steps)
                    .map(|n| {
                        transport.advance(f64::from(n) * case.dt).unwrap();
                        (lane_hash(&transport, 0), transport.diffusion(0).unwrap())
                    })
                    .collect()
            })
            .collect();
        let (phase, lanes) = batch_at(
            &case.problem,
            &case.flow,
            &case.fields.iter().collect::<Vec<_>>(),
            &case.options,
            case.dt,
        );
        let set = diffusion_set(&phase, &lanes);
        for tile in [1, 2, 6] {
            let _limits = set_batch_limits(BatchLimits {
                diffusion_tile: Some(tile),
                ..BatchLimits::default()
            });
            let mut transport = case.batched();
            for n in 1..=steps {
                transport.advance(f64::from(n) * case.dt).unwrap();
                for (k, alone) in alone.iter().enumerate() {
                    let field = transport.field(k).to_string();
                    let (hash, tally) = alone[n as usize - 1];
                    let batched = transport.diffusion(k).unwrap();
                    let at = format!("{name}: {field} as lane {k}, tiles of {tile}, step {n}");
                    assert_eq!(lane_hash(&transport, k), hash, "{at}");
                    assert_eq!(solves_of(batched), solves_of(tally), "{at}");
                    let class = set.classes.iter().position(|c| c.lanes.contains(&k));
                    match (batched, class) {
                        (None, None) => assert_eq!(field, "f4", "{at}"),
                        (Some(batched), Some(class)) => {
                            assert_eq!(batched.class, class, "{at}");
                            assert_eq!(batched.method, DiffusionMethod::Cg, "{at}");
                            assert_eq!(batched.preconditioner, preconditioner, "{at}");
                        }
                        other => panic!("{at}: a tally and a class of {other:?}"),
                    }
                }
            }
        }
    }
}

#[test]
fn lanes_that_stop_at_different_iterations_keep_the_bits_of_each_alone() {
    // Four fields of one class (one porosity and one diffusion coefficient, so one tile solved in
    // the same passes) on a block of 37 x 21 x 18 voxels of 5 um, which ends inside a brick along
    // every axis, without flow, from states that take different iterations: random values, a
    // constant (which the start meets), a pulse in one voxel and a ramp. By Jacobi (kappa 0.36)
    // and by the V-cycle (kappa 72), and with the conjugate gradient restarted once a step, where
    // a lane checks its true residual and restarts while the others iterate: after each step
    // every lane's values, boundary amounts and tally are the bits of its field alone, and the
    // lanes of the tile differ in their iterations (three counts by Jacobi, by the V-cycle the
    // constant's none and the others').
    let problem = block_of([37, 21, 18], 5.0);
    let flow = no_flow(&problem);
    let fields: Vec<FieldSpec> = (0..4)
        .map(|k| {
            let text = format!(
                r#"{{"id": "g{k}", "phase": "blood", "diffusion": 300.0, "porosity": 0.15,
                    "advection": true, "initial": 0.0}}"#
            );
            serde_json::from_str(&text).unwrap()
        })
        .collect();
    let state = |k: usize, n: usize| -> Vec<f64> {
        match k {
            0 => random_state(n, 7),
            1 => vec![0.7; n],
            2 => (0..n).map(|c| f64::from(u8::from(c == n / 3))).collect(),
            _ => (0..n).map(|c| c as f64 / n as f64).collect(),
        }
    };
    let steps: u32 = 3;
    for (dt, preconditioner) in [
        (0.005, Preconditioner::Jacobi),
        (1.0, Preconditioner::VCycle),
    ] {
        for restart in [false, true] {
            let run = |lanes: &[usize]| {
                let fields: Vec<&FieldSpec> = lanes.iter().map(|&k| &fields[k]).collect();
                let batch = batch_at(&problem, &flow, &fields, &VoxelOptions::default(), dt);
                let mut transport = Transport::new(batch.0, batch.1, SIX_THREADS).unwrap();
                if restart {
                    voxel::testing::restart_the_diffusion_once_a_step(&mut transport);
                }
                for (lane, &k) in lanes.iter().enumerate() {
                    let values = state(k, transport.cells());
                    transport.set_state(lane, &values).unwrap();
                }
                (1..=steps)
                    .map(|n| {
                        transport.advance(f64::from(n) * dt).unwrap();
                        (0..lanes.len())
                            .map(|lane| {
                                let tally = transport.diffusion(lane).unwrap();
                                (lane_hash(&transport, lane), tally)
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            };
            let together = run(&[0, 1, 2, 3]);
            let mut iterations = Vec::new();
            for k in 0..4 {
                let alone = run(&[k]);
                for (n, (together, alone)) in together.iter().zip(&alone).enumerate() {
                    let at = format!("{dt} s, restart {restart}: g{k}, step {}", n + 1);
                    let ((hash, tally), (alone_hash, alone_tally)) = (together[k], alone[0]);
                    assert_eq!(hash, alone_hash, "{at}");
                    assert_eq!(solves_of(tally), solves_of(alone_tally), "{at}");
                    let tally = tally.unwrap();
                    assert_eq!(tally.preconditioner, preconditioner, "{at}");
                    assert_eq!(tally.class, 0, "{at}");
                    let restarts = u64::from(restart && k != 1) * (n as u64 + 1);
                    assert_eq!(tally.restarts, restarts, "{at}");
                }
                iterations.push(alone[alone.len() - 1][0].1.unwrap().max_iterations);
            }
            let hashes: Vec<u64> = together[together.len() - 1].iter().map(|l| l.0).collect();
            eprintln!("{dt} s, restart {restart}: iterations {iterations:?}, hashes {hashes:x?}");
            assert_eq!(iterations[1], 0, "the constant field takes no iteration");
            let mut distinct = iterations.clone();
            distinct.sort_unstable();
            distinct.dedup();
            let least = match preconditioner {
                Preconditioner::Jacobi => 3,
                _ => 2,
            };
            assert!(distinct.len() >= least, "{dt} s: iterations {iterations:?}");
        }
    }
}

#[test]
fn a_lane_of_diffusion_zero_keeps_the_sweeps_bits_beside_diffusing_lanes() {
    // Review Focus 2: f4 (diffusion 0) batched with the five fields that diffuse ends every step
    // with the bits of the same batch in which no lane diffuses, its sweep's.
    let case = SixCase::beads_400();
    let still = six_fields_still();
    let mut diffusing_t = case.batched();
    let mut still_t = case.transport(&still.iter().collect::<Vec<_>>());
    // The still batch takes the six in the study's order: each maps f4 to its lane by its id.
    let (f4, f4_still) = (
        diffusing_t.lane_of("f4").unwrap(),
        still_t.lane_of("f4").unwrap(),
    );
    assert!(diffusing_t.diffusion(f4).unwrap().is_none());
    for n in 1..=8 {
        let t = f64::from(n) * SIX_DT;
        diffusing_t.advance(t).unwrap();
        still_t.advance(t).unwrap();
        assert_eq!(
            lane_hash(&diffusing_t, f4),
            lane_hash(&still_t, f4_still),
            "f4 after {n} steps"
        );
    }
}

#[test]
fn lanes_of_one_porosity_and_diffusion_share_a_class() {
    // The lanes f0, f2, f1, f3, f4, f5 (their batch's order): f4 (diffusion 0) outside the set,
    // the others in four classes of their porosity and diffusion, each a range of the lanes; the
    // tiles cut each class into at most `kd` lanes.
    let (problem, flow, _) = set_10_flow_at("beads", 1000.0);
    let fields = six_fields();
    let ordered: Vec<&FieldSpec> = (["f0", "f2", "f1", "f3", "f4", "f5"].iter())
        .map(|id| fields.iter().find(|f| f.id == *id).unwrap())
        .collect();
    let options = six_options(&fields, ["A_terminal", "P_terminal"]);
    let (phase, lanes) = batch_at(&problem, &flow, &ordered, &options, SIX_DT);
    let set = diffusion_set(&phase, &lanes);
    assert_eq!(set.lanes, vec![0, 1, 2, 3, 5]);
    let class = |porosity, diffusion, lanes| DiffusionClass {
        porosity,
        diffusion,
        lanes,
    };
    assert_eq!(
        set.classes,
        vec![
            class(0.15, 300.0, 0..2),
            class(0.15, 700.0, 2..3),
            class(0.1, 700.0, 3..4),
            class(0.1, 300.0, 5..6),
        ]
    );
    let tile = |class, lanes| Tile { class, lanes };
    assert_eq!(
        tiles(&set, 1),
        vec![
            tile(0, 0..1),
            tile(0, 1..2),
            tile(1, 2..3),
            tile(2, 3..4),
            tile(3, 5..6)
        ]
    );
    let in_twos = vec![tile(0, 0..2), tile(1, 2..3), tile(2, 3..4), tile(3, 5..6)];
    assert_eq!(tiles(&set, 2), in_twos);
    assert_eq!(tiles(&set, 16), in_twos);
}

/// `amount(t) - amount(0) - inflow + outflow - continuity` over `amount(0) + inflow` of lane `k`
/// of `transport`, its amount at time 0 `start`.
fn lane_balance(transport: &Transport, k: usize, start: f64) -> f64 {
    let amounts = transport.amounts(k).unwrap();
    let totals = transport.boundary(k).unwrap();
    let inflow: f64 = totals.inflow.iter().sum();
    let outflow: f64 = totals.outflow.iter().sum();
    let amount = amounts.tissue + amounts.lumen;
    (amount - start - inflow + outflow - totals.continuity) / (start + inflow)
}

#[test]
fn a_method_without_reductions_closes_the_balance_through_the_interface() {
    // Three fixed Jacobi sweeps in place of the conjugate gradient, through the interface: the
    // six fields on set 10 beads at 400 um, 20 steps; the flux form keeps every lane's balance
    // within 1e-12 and every value at least 0. Each diffusing lane's tally counts the method's
    // three sweeps a step (the method is the one taken); f4 takes none.
    let case = SixCase::beads_400();
    let mut transport = case.batched();
    with_diffusion_method(&mut transport, TestDiffusion::FixedJacobi { sweeps: 3 });
    let start: Vec<f64> = (0..transport.lanes())
        .map(|k| {
            let amounts = transport.amounts(k).unwrap();
            amounts.tissue + amounts.lumen
        })
        .collect();
    transport.advance(20.0 * SIX_DT).unwrap();
    for (k, &start) in start.iter().enumerate() {
        let field = transport.field(k);
        let balance = lane_balance(&transport, k, start);
        assert!(balance.abs() <= 1e-12, "{field}: the balance {balance:e}");
        let state = transport.state(k).unwrap();
        assert!(state.iter().all(|&u| u >= 0.0), "{field}: a value below 0");
        match transport.diffusion(k).unwrap() {
            None => assert_eq!(field, "f4"),
            Some(tally) => {
                assert_eq!(tally.steps, 20, "{field}: {tally:?}");
                assert_eq!(tally.max_iterations, 3, "{field}: {tally:?}");
                assert_eq!(tally.mean_iterations, 3.0, "{field}: {tally:?}");
            }
        }
    }
}
