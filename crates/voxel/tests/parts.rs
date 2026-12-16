//! The CPU sweep cut into the parts of a partition ([`Transport::on_parts`]): one rank per card on
//! the host's exchange, each rank's blocks on it, equal to the sweep of the whole grid bit for bit
//! within the passes the crossings of its cuts allow.

mod common;

use common::box_with_bead_faces;
use common::fields::{batch_order, pin, pin_hash, six_fields, six_options, tags};
use common::reference::{Case, Perfused};
use common::sweep::{cut, lane_results, random_state, results};
use common::transport::{
    Batch, batch_at, cpu_transport, field, one_chain_transport, parts_transport, plan_at,
    set_10_flow_on,
};
use contracts::{FieldSpec, PERFUSION_RTOL, Precision, VoxelOptions, VoxelSweepOrder};
use rayon::ThreadPoolBuilder;
use std::sync::{Arc, mpsc};
use std::time::Duration;
use voxel::partition::passes::{PassCount, count_crossings};
use voxel::partition::{Axis, Partition};
use voxel::perfusion::{self, PerfusionSolution, VolumeSource};
use voxel::transport::batch::Lanes;
use voxel::transport::{PhasePlan, SweepOrder, Transport};
use voxel::{Device, PerfusionProblem};

/// The steps of the full test, of [`DT`] each: the first 5 s, while the bolus enters.
const STEPS: usize = 20;

/// The steps of the fast tests: the bolus has entered the first cells.
const FEW_STEPS: usize = 3;

/// The steps of the test of a ball across a cut: the bolus reaches a node fed across the cut.
const BALL_STEPS: usize = 3;

/// The step in s.
const DT: f64 = 0.25;

/// The threads of the sweeps' pool and of the pool each test runs on.
const THREADS: usize = 4;

/// `f` on a rayon pool of [`THREADS`] threads: the partitions' weights and orders are built on it.
fn on_pool<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    on_threads(THREADS, f)
}

/// `f` on a rayon pool of `threads` threads.
fn on_threads<T: Send>(threads: usize, f: impl FnOnce() -> T + Send) -> T {
    let pool = ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(f)
}

/// Runs `body` on a thread and fails the test if it has not ended within `seconds`: a hang of
/// the ranks (on a thread of its own, which the test leaves behind) fails the test.
fn bounded(seconds: u64, body: impl FnOnce() + Send + 'static) {
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
        let _ = done.send(outcome);
    });
    match ended.recv_timeout(Duration::from_secs(seconds)) {
        Ok(Ok(())) => {}
        Ok(Err(payload)) => std::panic::resume_unwind(payload),
        Err(_) => panic!("the partitioned steps did not end within {seconds} s: they hang"),
    }
}

/// A box of 48 x 4 x 4 voxels of 100 um with bead faces and no tissue at x < 16, the field
/// `V_terminal` of inflow 1 on it, cut into 3 cards along x: the problem's plan at [`DT`] and the
/// partition, whose part 0 holds no tissue.
fn box_with_an_empty_part() -> (Batch, Partition) {
    box_with_an_empty_part_and(None)
}

/// [`box_with_an_empty_part`] with the volume source `source` on its unchanged flows (so the
/// continuity residual carries it).
fn box_with_an_empty_part_and(source: Option<VolumeSource>) -> (Batch, Partition) {
    let dims = [48, 4, 4];
    let mut problem = box_with_bead_faces(dims, 100.0, 0.0, 1.0);
    for v in 0..problem.grid.len() {
        if problem.grid.ijk(v)[0] < 16 {
            voxel::testing::set_lumen_samples(&mut problem.fractions, v, 64);
        }
    }
    let device = Device::Cpu { threads: 1 };
    let flow = PerfusionSolution {
        volume_source: source,
        ..perfusion::solve(&problem, &device, Precision::Double, PERFUSION_RTOL).unwrap()
    };
    let field = field(0.0, true, &["V_terminal"], 1.0);
    let plan = plan_at(&problem, &flow, &field, &VoxelOptions::default(), DT);
    let partition = cut(&problem, Axis::X, 3, 1);
    assert_eq!(partition.part_range(0), 0..16, "part 0 holds no tissue");
    (plan, partition)
}

/// Set 10 in `mode` at 400 um with the bolus of [`Case::options`]: the problem, its perfusion and
/// the plan at [`DT`].
fn set_10_bolus(mode: &'static str) -> (PerfusionProblem, PerfusionSolution, Batch) {
    bolus_of(Perfused::new(&bolus_case(mode)))
}

/// [`set_10_bolus`] on the perfusion before the calibration of the trees study
/// ([`Perfused::recorded`]), whose inflow terminals include some that drain the tissue.
fn set_10_bolus_recorded(mode: &'static str) -> (PerfusionProblem, PerfusionSolution, Batch) {
    bolus_of(Perfused::recorded(&bolus_case(mode)))
}

/// Set 10 in `mode` at 400 um with the bolus.
fn bolus_case(mode: &'static str) -> Case {
    Case {
        mode,
        voxel_um: 400.0,
        bolus: true,
    }
}

/// The problem, perfusion and plan at the step [`DT`] of `perfused`.
fn bolus_of(perfused: Perfused) -> (PerfusionProblem, PerfusionSolution, Batch) {
    let Perfused {
        case,
        problem,
        flow,
        field,
        ..
    } = perfused;
    let plan = plan_at(&problem, &flow, &field, &case.options(), DT);
    (problem, flow, plan)
}

/// The partitions of the full test: along x 2 to 5 cards and 2 cards of 3 blocks, along y 3
/// cards of 2 blocks, along z 2 and 3 cards (set 10 at 400 um has 50 voxels along z: at most 3
/// parts).
fn partitions(problem: &PerfusionProblem) -> Vec<Partition> {
    let mut all: Vec<Partition> = (2..=5).map(|n| cut(problem, Axis::X, n, 1)).collect();
    all.push(cut(problem, Axis::X, 2, 3));
    all.push(cut(problem, Axis::Y, 3, 2));
    all.push(cut(problem, Axis::Z, 2, 1));
    all.push(cut(problem, Axis::Z, 3, 1));
    all
}

/// The name of a partition in a message: its axis, cards and blocks.
fn named(partition: &Partition) -> String {
    format!(
        "{} cards of {} blocks along {}",
        partition.cards(),
        partition.blocks(),
        partition.axis().letter()
    )
}

/// `transport` after `steps` steps, one at a time, with the most passes of each step.
fn stepped(mut transport: Transport, steps: usize) -> (Transport, Vec<u32>) {
    let mut passes = Vec::with_capacity(steps);
    let mut before = 0;
    for k in 1..=steps {
        transport.advance(k as f64 * DT).unwrap();
        let stats = transport.passes();
        // One step since the last: its passes are the new most or not above it, and the mean
        // over the steps gives them exactly.
        let total = (stats.mean * k as f64).round() as u32;
        passes.push(total - before);
        before = total;
        assert!(stats.min >= 1 && stats.max >= passes[k - 1], "{stats:?}");
    }
    (transport, passes)
}

/// The results of `plan` on the whole grid after `steps` steps ([`results`]).
fn whole(plan: &Batch, steps: usize) -> Vec<u64> {
    let (transport, passes) = stepped(cpu_transport(plan.clone(), THREADS).unwrap(), steps);
    assert!(passes.iter().all(|&p| p == 1), "{passes:?}");
    results(&transport)
}

/// Set 10 in `mode` at 400 um cut into each of `partitions`, `steps` steps: the results equal
/// the whole grid's bit for bit, every step's passes lie within the count of the cuts'
/// crossings, and some step takes more than one pass.
fn equals_the_whole_within_the_count(
    mode: &'static str,
    partitions: impl Fn(&PerfusionProblem) -> Vec<Partition>,
    steps: usize,
) {
    let (problem, flow, plan) = set_10_bolus(mode);
    let reference = whole(&plan, steps);
    let mut crossed = false;
    for partition in partitions(&problem) {
        let crossings = count_crossings(&problem, &flow, &partition).unwrap();
        let count = PassCount::of(&crossings).passes;
        let parted = parts_transport(plan.clone(), &partition, THREADS).unwrap();
        let (parted, passes) = stepped(parted, steps);
        assert!(
            results(&parted) == reference,
            "{mode}, {}: not the whole grid's bits",
            named(&partition)
        );
        assert!(
            passes.iter().all(|&p| (1..=count).contains(&p)),
            "{mode}, {}: passes {passes:?} beyond 1..={count}",
            named(&partition)
        );
        crossed |= passes.iter().any(|&p| p > 1);
    }
    assert!(crossed, "{mode}: some step took more than one pass");
}

#[test]
fn the_partitioned_cpu_sweep_equals_the_whole_bit_for_bit() {
    on_pool(|| {
        for mode in ["beads", "trees"] {
            equals_the_whole_within_the_count(mode, partitions, STEPS);
        }
    });
}

#[test]
fn the_parts_apart_equal_the_chain_bit_for_bit() {
    // Set 10 in each mode at 400 um on one part and on 3 cards of 2 blocks along y with the trees
    // apart: each pass sweeps the inflow trees' nodes, the pass before the tissue and the tissue,
    // the step's end the draining tree's nodes; the results equal the whole grid's bit for bit
    // in the one chain, the links on it.
    on_pool(|| {
        for mode in ["beads", "trees"] {
            let (problem, _, plan) = set_10_bolus(mode);
            assert!(plan.0.trees_apart().is_some(), "{mode}: the trees apart");
            let chain = one_chain_transport(plan.clone(), THREADS).unwrap();
            let (chain, _) = stepped(chain, STEPS);
            let reference = results(&chain);
            let one = Partition::whole(problem.grid.dims);
            for partition in [one, cut(&problem, Axis::Y, 3, 2)] {
                let apart = partition.trees_apart();
                let parted = parts_transport(plan.clone(), &apart, THREADS).unwrap();
                assert_eq!(parted.sweep_order(), VoxelSweepOrder::TreesApart);
                let (parted, _) = stepped(parted, STEPS);
                assert!(
                    results(&parted) == reference,
                    "{mode}, {} apart: not the chain's bits",
                    named(&apart)
                );
            }
        }
    });
}

/// The fast twin of the full test: cards along x, which split the balls' rows into segments,
/// and cards of blocks along y (the cut along z in
/// `a_ball_across_a_cut_feeds_its_node_from_both_sides`).
#[test]
fn two_cuts_of_set_10_trees_equal_the_whole_within_the_count() {
    on_pool(|| {
        let two = |problem: &PerfusionProblem| {
            vec![cut(problem, Axis::X, 3, 1), cut(problem, Axis::Y, 3, 2)]
        };
        equals_the_whole_within_the_count("trees", two, FEW_STEPS);
    });
}

/// The volume sources of the tests on `voxels` voxels: a secretion of 1e-3 of the tissue's volume
/// per s on every voxel, and a sink of 1e-6 per s on the even voxels alone (the voxels' bits).
fn sources(voxels: usize) -> [VolumeSource; 2] {
    let even: Arc<[u64]> = vec![0x5555_5555_5555_5555; voxels.div_ceil(64)].into();
    [
        VolumeSource {
            rate_per_s: 1e-3,
            voxels: None,
        },
        VolumeSource {
            rate_per_s: -1e-6,
            voxels: Some(even),
        },
    ]
}

/// The name of a volume source in a message.
fn source_named(source: &VolumeSource) -> String {
    let on = if source.voxels.is_some() {
        " on the even voxels"
    } else {
        ""
    };
    format!("the source {} per s{on}", source.rate_per_s)
}

/// Set 10 in each mode at 400 um with the bolus and each of [`sources`] on its unchanged flows
/// (so the continuity residual carries it), cut along x (the balls' rows split into segments)
/// and into blocks along y: each part sweeps its cells with their sources, so the parts equal the
/// whole grid bit for bit, which the source moves.
#[test]
fn a_partitioned_sweep_with_a_volume_source_equals_the_whole_bit_for_bit() {
    on_pool(|| {
        for mode in ["beads", "trees"] {
            let case = Case {
                mode,
                voxel_um: 400.0,
                bolus: true,
            };
            let Perfused {
                problem,
                flow,
                field,
                ..
            } = Perfused::new(&case);
            let without = whole(
                &plan_at(&problem, &flow, &field, &case.options(), DT),
                FEW_STEPS,
            );
            for source in sources(problem.grid.len()) {
                let what = format!("{mode} with {}", source_named(&source));
                let flow = PerfusionSolution {
                    volume_source: Some(source),
                    ..flow.clone()
                };
                let plan = plan_at(&problem, &flow, &field, &case.options(), DT);
                let reference = whole(&plan, FEW_STEPS);
                assert!(reference != without, "{what}: the source moves no bit");
                for partition in [cut(&problem, Axis::X, 3, 1), cut(&problem, Axis::Y, 3, 2)] {
                    let parted = parts_transport(plan.clone(), &partition, THREADS).unwrap();
                    let (parted, _) = stepped(parted, FEW_STEPS);
                    assert!(
                        results(&parted) == reference,
                        "{what}, {}: not the whole grid's bits",
                        named(&partition)
                    );
                }
            }
        }
    });
}

/// The fast twin of the test of set 10 with a volume source: the box with a part without
/// tissue with each of [`sources`], 3 cards along x, every step's flows crossing the cuts.
#[test]
fn a_box_with_a_volume_source_on_parts_equals_the_whole_bit_for_bit() {
    on_pool(|| {
        let (plain, _) = box_with_an_empty_part();
        let without = whole(&plain, STEPS);
        for source in sources(48 * 4 * 4) {
            let what = source_named(&source);
            let (plan, partition) = box_with_an_empty_part_and(Some(source));
            let reference = whole(&plan, STEPS);
            assert!(reference != without, "{what}: the source moves no bit");
            let parted = parts_transport(plan, &partition, THREADS).unwrap();
            let (parted, passes) = stepped(parted, STEPS);
            assert!(
                results(&parted) == reference,
                "{what}: not the whole grid's bits"
            );
            assert!(
                passes.iter().any(|&p| p > 1),
                "{what}: the flows cross the cuts: {passes:?}"
            );
        }
    });
}

#[test]
fn a_part_without_tissue_takes_part_in_every_exchange() {
    on_pool(|| {
        let (plan, partition) = box_with_an_empty_part();
        let reference = whole(&plan, STEPS);
        let parted = parts_transport(plan, &partition, THREADS).unwrap();
        let (parted, passes) = stepped(parted, STEPS);
        assert!(results(&parted) == reference, "not the whole grid's bits");
        assert!(
            passes.iter().any(|&p| p > 1),
            "the flows cross the cuts: {passes:?}"
        );
    });
}

#[test]
fn a_partitioned_sweep_on_one_thread_ends_and_equals_the_whole() {
    bounded(10, || {
        on_threads(1, || {
            let (plan, partition) = box_with_an_empty_part();
            let reference = whole(&plan, STEPS);
            let parted = parts_transport(plan, &partition, 1).unwrap();
            let (parted, _) = stepped(parted, STEPS);
            assert!(results(&parted) == reference, "not the whole grid's bits");
        });
    });
}

#[test]
fn a_state_set_and_blood_changed_reach_the_parts_bit_for_bit() {
    on_pool(|| {
        let (plan, partition) = box_with_an_empty_part();
        // A state of every cell from 0 to 1 mM, in no order of the cells, then from the fifth
        // step the blood of the tissue cells halved as the cells would take it.
        let cells = plan.0.cells();
        let state: Vec<f64> = (0..cells)
            .map(|c| ((c * 7919) % 1000) as f64 / 1000.0)
            .collect();
        let run = |mut transport: Transport| {
            transport.set_state(0, &state).unwrap();
            transport.advance(5.0 * DT).unwrap();
            voxel::testing::change_blood(&mut transport, 0, |u| {
                u.iter_mut().for_each(|u| *u *= 0.5)
            });
            transport.advance(STEPS as f64 * DT).unwrap();
            results(&transport)
        };
        let reference = run(cpu_transport(plan.clone(), THREADS).unwrap());
        let parted = run(parts_transport(plan, &partition, THREADS).unwrap());
        assert!(parted == reference, "not the whole grid's bits");
    });
}

#[test]
fn a_field_without_advection_takes_one_pass_and_equals_the_whole() {
    on_pool(|| {
        let case = Case {
            mode: "trees",
            voxel_um: 400.0,
            bolus: true,
        };
        let Perfused {
            problem,
            flow,
            mut field,
            ..
        } = Perfused::new(&case);
        field.advection = false;
        let plan = plan_at(&problem, &flow, &field, &case.options(), DT);
        // Without advection the bolus enters by diffusion alone: the cells start from a state
        // that varies from cell to cell, which the diffusion carries across the cuts.
        let state: Vec<f64> = (0..plan.0.cells())
            .map(|c| ((c * 7919) % 1000) as f64 / 1000.0)
            .collect();
        let from_state = |mut transport: Transport| {
            transport.set_state(0, &state).unwrap();
            transport
        };
        let (whole, passes) = stepped(
            from_state(cpu_transport(plan.clone(), THREADS).unwrap()),
            FEW_STEPS,
        );
        assert!(passes.iter().all(|&p| p == 1), "{passes:?}");
        let partition = cut(&problem, Axis::X, 4, 1);
        let parted = from_state(parts_transport(plan, &partition, THREADS).unwrap());
        let (parted, passes) = stepped(parted, FEW_STEPS);
        assert!(passes.iter().all(|&p| p == 1), "{passes:?}");
        assert!(
            results(&parted) == results(&whole),
            "not the whole grid's bits"
        );
        assert!(
            parted.state(0).unwrap() != state,
            "the diffusion has changed the state"
        );
    });
}

#[test]
fn a_ball_across_a_cut_feeds_its_node_from_both_sides() {
    on_pool(|| {
        // On set 10 with trees at 400 um no cut along x has such a well: 2 cards along z have two.
        // Wells whose node feeds the tissue and also drains it: the perfusion before the
        // calibration has them, the calibrated study none (every terminal flows with its tree).
        let (problem, flow, plan) = set_10_bolus_recorded("trees");
        let partition = cut(&problem, Axis::Z, 2, 1);
        // A well whose links flowing into its node (q < 0) lie in two parts, and whose node feeds
        // the tissue: its segment sums cross the cut in every pass, not once after the last.
        let venous = voxel::testing::venous_nodes(&plan.0);
        let wells = problem.wells.wells();
        let fed_across: Vec<usize> = (0..wells.len())
            .filter(|&w| {
                let (voxels, flows) = flow.well_flows(&problem, w);
                let mut parts: Vec<usize> = (voxels.iter().zip(&flows))
                    .filter(|&(_, &q)| q < 0.0)
                    .map(|(&v, _)| partition.part_of(problem.grid.ijk(v as usize)))
                    .collect();
                parts.sort_unstable();
                parts.dedup();
                parts.len() > 1 && !venous[wells[w].node as usize]
            })
            .collect();
        assert!(
            !fed_across.is_empty(),
            "a ball across a cut feeds a node that feeds the tissue"
        );
        let reference = whole(&plan, BALL_STEPS);
        let parted = parts_transport(plan.clone(), &partition, THREADS).unwrap();
        let (parted, passes) = stepped(parted, BALL_STEPS);
        assert!(results(&parted) == reference, "not the whole grid's bits");
        assert!(passes.iter().any(|&p| p > 1), "{passes:?}");
        // The bolus has reached such a node: its segment sums were not all zero.
        let state = parted.state(0).unwrap();
        let tissue = plan.0.tissue_cells();
        assert!(
            (fed_across.iter()).any(|&w| state[tissue + wells[w].node as usize] > 0.0),
            "the bolus reaches a node fed across the cut within {BALL_STEPS} steps"
        );
    });
}

#[test]
fn a_parts_order_from_the_pressures_is_that_of_the_plans_order() {
    on_pool(|| {
        let (problem, flow, plan) = set_10_bolus("trees");
        let partition = cut(&problem, Axis::Y, 3, 2);
        let mut cells = 0;
        for part in 0..partition.parts() {
            let of_part = SweepOrder::of_part(&plan.0, &flow, &partition, part).unwrap();
            let in_plan = voxel::testing::part_order_in_plan(&plan.0, &partition, part);
            assert_eq!(of_part.depth(), in_plan.depth(), "part {part}");
            assert_eq!(of_part.cells(), in_plan.cells(), "part {part}");
            cells += of_part.cells().len();
        }
        let nodes = plan.0.cells() - plan.0.tissue_cells();
        assert_eq!(
            cells,
            plan.0.tissue_cells() + partition.parts() * nodes,
            "each tissue cell in its part, every node in every part"
        );
    });
}

/// The six fields of [`six_fields`] on set 10 trees at 400 um as one batch, its lanes in their
/// batch's order: the problem, the plan of the phase at [`DT`] and the lanes.
fn six_trees_400() -> (PerfusionProblem, Arc<PhasePlan>, Lanes) {
    let (problem, flow, _) = set_10_flow_on("trees", 400.0, THREADS);
    let fields = six_fields();
    let options = six_options(&fields, tags("trees"));
    let ids = ["f0", "f1", "f2", "f3", "f4", "f5"];
    let specs = batch_order(&fields, &ids);
    let (phase, lanes) = batch_at(&problem, &flow, &specs, &options, DT);
    (problem, phase, lanes)
}

/// The batch of the lane `k` of `lanes` alone.
fn lane_alone(lanes: &Lanes, k: usize) -> Lanes {
    Lanes {
        lanes: vec![lanes.lanes[k].clone()],
        ..lanes.clone()
    }
}

/// The six fields of set 10 trees at 400 um batched as six lanes, cut into 3 cards of 2 blocks
/// along y, `steps` steps in double: every lane's state, amounts, boundary totals and
/// compensation equal the whole sweep's lane bit for bit, and so its field's pin.
fn batched_parts_equal_the_whole_sweep_per_lane(steps: usize) {
    on_pool(|| {
        let (problem, phase, lanes) = six_trees_400();
        let whole = Transport::new(Arc::clone(&phase), lanes.clone(), THREADS).unwrap();
        let (whole, _) = stepped(whole, steps);
        let partition = cut(&problem, Axis::Y, 3, 2);
        let parted = Transport::on_parts(phase, lanes, &partition, THREADS).unwrap();
        let (parted, passes) = stepped(parted, steps);
        assert_eq!(parted.lanes(), 6);
        for k in 0..parted.lanes() {
            let field = parted.field(k);
            assert_eq!(field, whole.field(k), "lane {k}");
            assert!(
                lane_results(&parted, k) == lane_results(&whole, k),
                "{field} as lane {k}: not the whole sweep's bits"
            );
            let hash = pin_hash(
                &parted.state(k).unwrap(),
                None,
                &parted.boundary(k).unwrap(),
            );
            let steps = steps as u32;
            assert_eq!(
                hash,
                pin("cpu-six-trees-400", field, steps),
                "{field} as lane {k} after {steps} steps: its pin"
            );
        }
        assert!(passes.iter().any(|&p| p > 1), "{passes:?}");
    });
}

#[test]
fn the_batched_parts_equal_the_whole_sweep_per_lane() {
    batched_parts_equal_the_whole_sweep_per_lane(STEPS);
}

/// `transport` with each lane `k` set to [`distinct_state`]`(k)`: every lane of a batch, or the
/// lane `k` of a batch of it alone (`alone`).
fn from_distinct_states(mut transport: Transport, alone: Option<usize>) -> Transport {
    let cells = transport.state(0).unwrap().len();
    for k in 0..transport.lanes() {
        let state = distinct_state(cells, alone.unwrap_or(k));
        transport.set_state(k, &state).unwrap();
    }
    transport
}

/// The state of lane `k` of the tests that start every lane from its own state: every cell from 0
/// to 1 mM, a sequence of its own per lane.
fn distinct_state(cells: usize, k: usize) -> Vec<f64> {
    random_state(cells, 0x5eed + k as u64)
}

/// The six fields of set 10 trees at 400 um batched as six lanes, every lane from its own state
/// ([`distinct_state`]), cut into 3 cards of 2 blocks along y (with the trees apart where
/// `apart`), `steps` steps in double: every lane's state, amounts, boundary totals and
/// compensation equal the whole sweep's lane bit for bit, and each step takes the most passes of
/// its lanes' steps alone, each lane crossing the cuts.
fn batched_parts_from_distinct_states(apart: bool, steps: usize) {
    on_pool(|| {
        let (problem, phase, lanes) = six_trees_400();
        let partition = cut(&problem, Axis::Y, 3, 2);
        let partition = if apart {
            partition.trees_apart()
        } else {
            partition
        };
        let whole = Transport::new(Arc::clone(&phase), lanes.clone(), THREADS).unwrap();
        let (whole, _) = stepped(from_distinct_states(whole, None), steps);
        let parted = Transport::on_parts(Arc::clone(&phase), lanes.clone(), &partition, THREADS);
        let (parted, batched) = stepped(from_distinct_states(parted.unwrap(), None), steps);
        let expected = match apart {
            true => VoxelSweepOrder::TreesApart,
            false => VoxelSweepOrder::Chain,
        };
        assert_eq!(parted.sweep_order(), expected);
        for k in 0..parted.lanes() {
            let field = parted.field(k);
            assert!(
                lane_results(&parted, k) == lane_results(&whole, k),
                "{field} as lane {k}: not the whole sweep's bits"
            );
        }
        let alone: Vec<Vec<u32>> = (0..lanes.lanes.len())
            .map(|k| {
                let one = lane_alone(&lanes, k);
                let parted = Transport::on_parts(Arc::clone(&phase), one, &partition, THREADS);
                stepped(from_distinct_states(parted.unwrap(), Some(k)), steps).1
            })
            .collect();
        for (s, &passes) in batched.iter().enumerate() {
            let most = alone.iter().map(|a| a[s]).max().unwrap();
            assert_eq!(passes, most, "step {}: the lanes alone {alone:?}", s + 1);
        }
        assert!(
            alone.iter().all(|a| a.iter().any(|&p| p > 1)),
            "every lane crosses the cuts: {alone:?}"
        );
    });
}

#[test]
fn a_batch_of_twelve_lanes_on_parts_equals_the_whole_sweep_per_lane() {
    // The six fields of set 10 trees at 400 um and their copies (ids of their own, no inflow of
    // theirs), twelve lanes: a chunk of 8 and one of 4 of each row, in the parts' own segments of
    // a well and their exchanges too. Every lane from its own state, cut into 3 cards of 2 blocks
    // along y in the chain and with the trees apart: every lane the whole sweep's bits.
    on_pool(|| {
        let (problem, flow, _) = set_10_flow_on("trees", 400.0, THREADS);
        let mut fields = six_fields();
        let options = six_options(&fields, tags("trees"));
        let copies: Vec<FieldSpec> = (fields.iter())
            .map(|f| FieldSpec {
                id: f.id.replace('f', "g"),
                ..f.clone()
            })
            .collect();
        fields.extend(copies);
        let ids = [
            "f0", "f1", "f2", "f3", "f4", "f5", "g0", "g1", "g2", "g3", "g4", "g5",
        ];
        let specs = batch_order(&fields, &ids);
        let (phase, lanes) = batch_at(&problem, &flow, &specs, &options, DT);
        let whole = Transport::new(Arc::clone(&phase), lanes.clone(), THREADS).unwrap();
        let (whole, _) = stepped(from_distinct_states(whole, None), FEW_STEPS);
        for apart in [false, true] {
            let partition = cut(&problem, Axis::Y, 3, 2);
            let partition = if apart {
                partition.trees_apart()
            } else {
                partition
            };
            let parted =
                Transport::on_parts(Arc::clone(&phase), lanes.clone(), &partition, THREADS);
            let (parted, passes) = stepped(from_distinct_states(parted.unwrap(), None), FEW_STEPS);
            assert_eq!(parted.lanes(), 12);
            for k in 0..parted.lanes() {
                let field = parted.field(k);
                assert!(
                    lane_results(&parted, k) == lane_results(&whole, k),
                    "apart {apart}: {field} as lane {k} not the whole sweep's bits"
                );
            }
            assert!(passes.iter().any(|&p| p > 1), "apart {apart}: {passes:?}");
        }
    });
}

#[test]
fn the_batched_parts_from_distinct_states_equal_the_whole_and_take_their_lanes_most_passes() {
    batched_parts_from_distinct_states(false, FEW_STEPS);
}

#[test]
fn the_batched_parts_apart_from_distinct_states_equal_the_whole_and_take_their_lanes_most_passes() {
    batched_parts_from_distinct_states(true, FEW_STEPS);
}

#[test]
fn a_batchs_passes_are_the_most_of_its_lanes() {
    // A pass settles when no lane of any value received changed, so each step of the batch takes
    // the most passes of its lanes' steps alone: 20 steps of the six fields from their own states.
    batched_parts_from_distinct_states(false, STEPS);
}
