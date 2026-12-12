//! The sweep of a partition emulated on the CPU: passes of every part until no value read across
//! a cut changes, which settle on the one-card sweep's bits.

mod common;

use common::fields::{batch_order, six_fields, six_options, tags};
use common::sweep::{channel_field, random_state, source_channel};
use common::transport::{
    batch_at, cpu_transport, parted_sweep, plan_at, set_10_flow_at, set_10_flow_on,
};
use contracts::{FieldSpec, Precision};
use rayon::ThreadPoolBuilder;
use std::sync::Arc;
use voxel::partition::emulate::{Change, EmulatedState, PartedSweep, PassScratch, StepPasses};
use voxel::partition::{Axis, Partition, layer_weights};
use voxel::perfusion::VolumeSource;
use voxel::transport::batch::Lanes;

/// The steps of 0.25 s each test takes: the first 2 s, while the bolus enters.
const STEPS: usize = 8;

/// The steps of the fast twin in single.
const FEW_STEPS: usize = 3;

/// The study's step in s.
const DT: f64 = 0.25;

/// The partitions of set 10 at 400 um the tests cut: in the trees mode 2 to 5 slabs along x and
/// 3 slabs of 2 blocks along y, with beads 2 and 5 slabs along y.
fn partitions(mode: &str, dims: [usize; 3], weights: impl Fn(Axis) -> Vec<u64>) -> Vec<Partition> {
    let cut =
        |axis, cards, blocks| Partition::new(dims, axis, cards, blocks, &weights(axis)).unwrap();
    if mode == "beads" {
        return vec![cut(Axis::Y, 2, 1), cut(Axis::Y, 5, 1)];
    }
    let mut all: Vec<Partition> = (2..=5).map(|cards| cut(Axis::X, cards, 1)).collect();
    all.push(cut(Axis::Y, 3, 2));
    all
}

#[test]
fn the_parted_sweep_settles_on_the_one_card_bits_in_double() {
    let pool = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    for mode in ["trees", "beads"] {
        let (problem, flow, field) = set_10_flow_at(mode, 400.0);
        let plan = plan_at(&problem, &flow, &field, &Default::default(), DT);
        let dims = problem.grid.dims;
        let parted: Vec<Partition> =
            pool.install(|| partitions(mode, dims, |axis| layer_weights(&problem, axis)));
        pool.install(|| {
            let whole_partition = Partition::whole(dims);
            let whole = parted_sweep(&plan, &whole_partition, Precision::Double).unwrap();
            let sweeps: Vec<PartedSweep> = (parted.iter())
                .map(|p| parted_sweep(&plan, p, Precision::Double).unwrap())
                .collect();
            let mut state = whole.initial();
            let mut most = vec![0u32; sweeps.len()];
            for k in 0..STEPS {
                let t = k as f64 * DT;
                let (next, one, _) = whole.step(&state, t, DT).unwrap();
                assert_eq!(one.passes, 1, "{mode}: one part, step {k}");
                for (i, sweep) in sweeps.iter().enumerate() {
                    let (cut, passes, _) = sweep.step(&state, t, DT).unwrap();
                    assert!(
                        cut.same_bits(&next),
                        "{mode}: partition {i}, step {k}: not the one card's bits"
                    );
                    most[i] = most[i].max(passes.passes);
                }
                state = next;
            }
            assert!(
                most.iter().all(|&m| m > 1),
                "{mode}: the cuts were crossed: {most:?}"
            );
            // The one-card emulation is the CPU sweep.
            let mut transport = cpu_transport(plan.clone(), 4).unwrap();
            transport.advance(STEPS as f64 * DT).unwrap();
            let reference = transport.state(0).unwrap();
            assert!(
                (reference.iter().zip(&state.u)).all(|(a, b)| a.to_bits() == b.to_bits()),
                "{mode}: the one-card emulation is not the CPU sweep"
            );
        });
    }
}

/// Set 10 with trees at 400 um in single, cut into 3 slabs along x, `steps` steps: the parted
/// emulation settles on the one card's bits, in float values and fixed-point amounts, some step
/// crossing the cuts and some amount carrying a rounding of its value.
fn settles_on_the_one_card_bits_in_single(steps: usize) {
    let pool = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    let (problem, flow, field) = set_10_flow_at("trees", 400.0);
    let plan = plan_at(&problem, &flow, &field, &Default::default(), DT);
    let dims = problem.grid.dims;
    let weights = pool.install(|| layer_weights(&problem, Axis::X));
    let partition = Partition::new(dims, Axis::X, 3, 1, &weights).unwrap();
    pool.install(|| {
        let whole_partition = Partition::whole(dims);
        let whole = parted_sweep(&plan, &whole_partition, Precision::Single).unwrap();
        let parted = parted_sweep(&plan, &partition, Precision::Single).unwrap();
        let mut state: EmulatedState = whole.initial();
        let mut most = 0;
        for k in 0..steps {
            let t = k as f64 * DT;
            let (next, _, _) = whole.step(&state, t, DT).unwrap();
            let (cut, passes, _) = parted.step(&state, t, DT).unwrap();
            assert!(cut.same_bits(&next), "step {k}");
            assert!(next.u.iter().all(|&u| u == u as f32 as f64), "float values");
            most = most.max(passes.passes);
            state = next;
        }
        assert!(most > 1, "the cuts were crossed: {most} passes");
        // The amounts in fixed point carry what the values' rounding to float leaves out: some
        // cell's amount is not the amount of its value.
        let of_values = whole.with_values(state.u.clone());
        assert!(
            state.amount != of_values.amount,
            "an amount carries a rounding of its value"
        );
    });
}

#[test]
fn the_parted_sweep_settles_on_the_one_card_bits_in_single() {
    settles_on_the_one_card_bits_in_single(STEPS);
}

/// The fast twin of the test in single: its first steps, while the bolus enters.
#[test]
fn the_parted_sweep_settles_on_the_one_card_bits_in_single_in_its_first_steps() {
    settles_on_the_one_card_bits_in_single(FEW_STEPS);
}

#[test]
fn the_passes_counted_where_values_differ_are_those_of_the_full_passes() {
    let pool = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    let (problem, flow, field) = set_10_flow_at("trees", 400.0);
    let plan = plan_at(&problem, &flow, &field, &Default::default(), DT);
    let dims = problem.grid.dims;
    let weights = |axis| pool.install(|| layer_weights(&problem, axis));
    let cuts = [
        Partition::new(dims, Axis::X, 5, 1, &weights(Axis::X)).unwrap(),
        Partition::new(dims, Axis::Y, 3, 2, &weights(Axis::Y)).unwrap(),
    ];
    pool.install(|| {
        for precision in [Precision::Double, Precision::Single] {
            let whole_partition = Partition::whole(dims);
            let whole = parted_sweep(&plan, &whole_partition, precision).unwrap();
            let sweeps: Vec<PartedSweep> = (cuts.iter())
                .map(|p| parted_sweep(&plan, p, precision).unwrap())
                .collect();
            let slots = sweeps.iter().map(PartedSweep::slots).max().unwrap();
            let mut scratch = PassScratch::new(slots, 1, plan.0.order().depth());
            let mut state = whole.initial();
            for k in 0..4 {
                let t = k as f64 * DT;
                // The passes count the sweep's, which the one-card sweep's values decide.
                let (swept, _) = whole.sweep(&state, t, DT).unwrap();
                for (i, sweep) in sweeps.iter().enumerate() {
                    let (_, full, _) = sweep.step(&state, t, DT).unwrap();
                    let counted = sweep.passes(&mut scratch, &state, &swept, t, DT).unwrap();
                    assert_eq!(counted, full, "{precision:?}: partition {i}, step {k}");
                    assert!(full.passes > 1, "{precision:?}: partition {i}, step {k}");
                }
                state = whole.step(&state, t, DT).unwrap().0;
            }
        }
    });
}

#[test]
fn a_tolerance_stops_after_the_first_pass_below_it() {
    let change = |rel: f64| Change { abs: rel, rel };
    let passes = StepPasses {
        passes: 4,
        changes: vec![change(1e-2), change(1e-9), change(1e-12), change(0.0)],
    };
    assert_eq!(passes.within(2f64.powi(-24)), 2);
    assert_eq!(passes.within(1e-13), 4);
    assert_eq!(passes.within(1.0), 1);
}

#[test]
fn an_emulated_step_returns_its_diffusion_and_books_it_nowhere() {
    // The emulated step of set 10 beads at 1000 um with the bolus, in double and in single: a
    // step taken twice from the same state gives the same state, the same diffusion and the same
    // held links' amounts (none booked between them), and its amounts are the step's alone.
    let (problem, flow, field) = common::transport::set_10_flow("beads");
    let case = *(common::reference::Case::ALL.iter())
        .find(|c| c.mode == "beads" && c.voxel_um == 1000.0 && c.bolus)
        .unwrap();
    let plan = plan_at(&problem, &flow, &field, &case.options(), DT);
    let whole = Partition::whole(problem.grid.dims);
    for precision in [Precision::Double, Precision::Single] {
        let sweep = parted_sweep(&plan, &whole, precision).unwrap();
        let mut state = sweep.initial();
        for k in 0..4 {
            state = sweep.step(&state, k as f64 * DT, DT).unwrap().0;
        }
        let t = 4.0 * DT;
        let (first, _, diffused) = sweep.step(&state, t, DT).unwrap();
        let (second, _, again) = sweep.step(&state, t, DT).unwrap();
        let diffused = diffused[0].clone().expect("ged diffuses");
        assert!(first.same_bits(&second), "{precision:?}");
        assert_eq!(Some(&diffused), again[0].as_ref(), "{precision:?}");
        let moved: f64 = (diffused.totals.inflow.iter())
            .chain(&diffused.totals.outflow)
            .sum();
        assert!(
            moved > 0.0,
            "{precision:?}: the beads' links moved nothing: {diffused:?}"
        );
    }
}

/// The steps of the batched emulation's test.
const BATCH_STEPS: usize = 20;

/// The six fields of set 10 trees at 400 um (with `twelve` and their copies `g0` to `g5` beside
/// them, twelve lanes, a second chunk of the rows) batched in their batch's order, every
/// lane from a state of its own (each cell from 0 to 1 mM, [`random_state`]), emulated on
/// `cards` slabs along x (the trees apart where `apart`) in `precision`, `steps` steps with their
/// diffusion: every lane's values, fixed-point amounts, units booked, diffusion and scale are its
/// field's emulated alone from the same state; each step takes the most passes of its lanes'
/// steps alone, every lane crossing the cuts; and the passes counted where the values differ
/// ([`PartedSweep::passes`], over the batch's rows) are the full passes.
fn batched_emulation_equals_each_lane_alone(
    cards: usize,
    apart: bool,
    precision: Precision,
    steps: usize,
    twelve: bool,
) {
    let pool = ThreadPoolBuilder::new().num_threads(4).build().unwrap();
    let (problem, flow, _) = set_10_flow_on("trees", 400.0, 4);
    let mut fields = six_fields();
    let options = six_options(&fields, tags("trees"));
    let mut ids = vec!["f0", "f1", "f2", "f3", "f4", "f5"];
    if twelve {
        // The copies under ids of their own (no inflow of theirs: 0 at their boundaries), every
        // lane from its own state.
        let copies: Vec<FieldSpec> = (fields.iter())
            .map(|f| FieldSpec {
                id: f.id.replace('f', "g"),
                ..f.clone()
            })
            .collect();
        fields.extend(copies);
        ids.extend(["g0", "g1", "g2", "g3", "g4", "g5"]);
    }
    let specs = batch_order(&fields, &ids);
    let (phase, lanes) = batch_at(&problem, &flow, &specs, &options, DT);
    let weights = pool.install(|| layer_weights(&problem, Axis::X));
    let dims = problem.grid.dims;
    let partition = Partition::new(dims, Axis::X, cards, 1, &weights).unwrap();
    let partition = if apart {
        partition.trees_apart()
    } else {
        partition
    };
    let what = format!(
        "{precision:?}, {cards} slabs, apart {apart}, {} lanes",
        ids.len()
    );
    pool.install(|| {
        let emulated = |lanes: Lanes, partition: &Partition| {
            PartedSweep::new(Arc::clone(&phase), lanes, partition, precision).unwrap()
        };
        let batch = emulated(lanes.clone(), &partition);
        let whole = emulated(lanes.clone(), &Partition::whole(dims));
        let alone: Vec<PartedSweep> = (0..lanes.lanes.len())
            .map(|k| {
                let one = Lanes {
                    lanes: vec![lanes.lanes[k].clone()],
                    ..lanes.clone()
                };
                emulated(one, &partition)
            })
            .collect();
        let k_lanes = lanes.lanes.len();
        let cells = phase.cells();
        let columns: Vec<Vec<f64>> = (0..k_lanes)
            .map(|k| random_state(cells, 0x5eed + k as u64))
            .collect();
        let rows: Vec<f64> = (0..cells)
            .flat_map(|c| columns.iter().map(move |column| column[c]))
            .collect();
        let mut state = batch.with_values(rows);
        let mut states: Vec<EmulatedState> = (alone.iter().zip(&columns))
            .map(|(sweep, column)| sweep.with_values(column.clone()))
            .collect();
        let mut scratch = PassScratch::new(batch.slots(), k_lanes, phase.order().depth());
        let mut lane_passes = vec![Vec::new(); k_lanes];
        for step in 0..steps {
            let t = step as f64 * DT;
            let (next, passes, diffused) = batch.step(&state, t, DT).unwrap();
            let (swept, _) = whole.sweep(&state, t, DT).unwrap();
            let counted = batch.passes(&mut scratch, &state, &swept, t, DT).unwrap();
            assert_eq!(counted, passes, "{what}, step {step}: the passes counted");
            for (k, sweep) in alone.iter().enumerate() {
                let field = &lanes.lanes[k].field;
                assert_eq!(batch.scale(k), sweep.scale(0), "{field}: its scale");
                let (one, one_passes, one_diffused) = sweep.step(&states[k], t, DT).unwrap();
                let bits = |u: &[f64]| u.iter().map(|x| x.to_bits()).collect::<Vec<u64>>();
                assert!(
                    bits(&next.lane(k)) == bits(&one.u),
                    "{what}, {field} as lane {k}, step {step}: not its values alone"
                );
                assert!(
                    next.amounts(k) == one.amount,
                    "{what}, {field} as lane {k}, step {step}: not its amounts alone"
                );
                assert_eq!(next.moved[k], one.moved[0], "{what}, {field}, step {step}");
                assert_eq!(diffused[k], one_diffused[0], "{what}, {field}, step {step}");
                lane_passes[k].push(one_passes.passes);
                states[k] = one;
            }
            let most = lane_passes.iter().map(|p| p[step]).max().unwrap();
            assert_eq!(
                passes.passes, most,
                "{what}, step {step}: the most of its lanes' {lane_passes:?}"
            );
            state = next;
        }
        assert!(
            lane_passes.iter().all(|p| p.iter().any(|&n| n > 1)),
            "{what}: every lane crosses the cuts: {lane_passes:?}"
        );
    });
}

#[test]
fn the_batched_emulation_in_single_equals_each_lane_alone() {
    batched_emulation_equals_each_lane_alone(5, false, Precision::Single, BATCH_STEPS, false);
}

/// The fast twin of the batched emulation's test in single: its first steps, on 2 slabs.
#[test]
fn the_batched_emulation_in_single_equals_each_lane_alone_in_its_first_steps() {
    batched_emulation_equals_each_lane_alone(2, false, Precision::Single, FEW_STEPS, false);
}

#[test]
fn the_batched_emulation_with_the_trees_apart_in_single_equals_each_lane_alone() {
    batched_emulation_equals_each_lane_alone(2, true, Precision::Single, FEW_STEPS, false);
}

#[test]
fn the_batched_emulation_with_the_trees_apart_in_double_equals_each_lane_alone() {
    batched_emulation_equals_each_lane_alone(2, true, Precision::Double, FEW_STEPS, false);
}

/// Twelve lanes, a chunk of 8 and one of 4 of each row: the emulation in double (its new values
/// a chunk at a time, `new_row_double`) and in single equal each lane alone, every lane from its
/// own state, in their first steps on 2 slabs.
#[test]
fn a_batch_of_twelve_lanes_emulated_equals_each_lane_alone() {
    for precision in [Precision::Double, Precision::Single] {
        batched_emulation_equals_each_lane_alone(2, false, precision, FEW_STEPS, true);
    }
}

#[test]
fn an_emulated_sweep_refuses_a_batch_its_plan_does_not_take() {
    // The batch's checks of a transport on the CPU: no lane, another phase's lanes, another
    // advection's, a lane with other boundaries, a step that is not finite, each refused naming
    // what is wrong.
    let (problem, flow, field) = set_10_flow_at("trees", 1000.0);
    let (phase, lanes) = batch_at(&problem, &flow, &[&field], &Default::default(), DT);
    let whole = Partition::whole(problem.grid.dims);
    let refused = |lanes: Lanes| {
        let sweep = PartedSweep::new(Arc::clone(&phase), lanes, &whole, Precision::Double);
        sweep.unwrap_err().to_string()
    };
    let none = refused(Lanes {
        lanes: Vec::new(),
        ..lanes.clone()
    });
    assert!(none.contains("a batch of no lane"), "{none}");
    let bile = refused(Lanes {
        phase: contracts::Phase::Bile,
        ..lanes.clone()
    });
    assert!(bile.contains("on the plan of the blood phase"), "{bile}");
    let still = refused(Lanes {
        advection: false,
        ..lanes.clone()
    });
    assert!(still.contains("not advected) on the plan"), "{still}");
    let mut fewer = lanes.clone();
    fewer.lanes[0].boundaries.pop();
    let fewer = refused(fewer);
    assert!(fewer.contains("a lane of another problem"), "{fewer}");
    let nan = refused(Lanes {
        dt: f64::NAN,
        ..lanes.clone()
    });
    assert!(nan.contains("ged"), "{nan}");
    assert!(PartedSweep::new(phase, lanes, &whole, Precision::Double).is_ok());
    // A sink of 0.2 of a voxel's volume per s that no flow carries exceeds a porosity of 0.15's
    // storage at 1 s (`S + dt q_out` below 0), not at 0.5 s: the emulation checks each lane's
    // sinks at the batch's step, as a transport of the batch does.
    let (problem, mut flow) = source_channel(3, 0.0, 0.0);
    flow.volume_source = Some(VolumeSource {
        rate_per_s: -0.2,
        voxels: None,
    });
    let field = channel_field(300.0);
    let whole = Partition::whole(problem.grid.dims);
    let sweep = |dt: f64| {
        let (phase, lanes) = batch_at(&problem, &flow, &[&field], &Default::default(), dt);
        PartedSweep::new(phase, lanes, &whole, Precision::Single)
    };
    let sink = sweep(1.0).unwrap_err().to_string();
    assert!(sink.contains("cannot carry its sink"), "{sink}");
    assert!(sweep(0.5).is_ok());
}
