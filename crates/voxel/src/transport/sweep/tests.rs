//! The sweep over its table ([`FrontTable`]) against the walk through the plan's faces
//! ([`sums_in`]), cell after cell on one thread, and on any number of threads.

use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use contracts::{Phase, VoxelWellLinks};

use super::*;
use crate::perfusion::PerfusionSolution;
use crate::transport::fronts::Upwind;
use crate::transport::order::SweepOrder;
use crate::transport::plan::tests::{block, plan as tree_line};
use crate::transport::wells::tests::balls;
use crate::transport::{Boundary, InflowTable};
use crate::{Fractions, Grid, PerfusionProblem, VesselGraph, Wells};

/// A number in `(0, 1)` of the hash of `i`, so that sums of such numbers in another order round
/// otherwise.
fn scattered(i: u64) -> f64 {
    let h = (i ^ 0x9e37_79b9).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    ((h >> 11) as f64 + 0.5) / (1u64 << 53) as f64
}

/// A box of `dims` tissue voxels of 100 um without vessels whose pressure falls along every
/// axis, with a flow of its own along each face: the cells of a wavefront are those of a plane
/// across the box, a few hundred in a box of some ten thousand voxels, so that a sweep has
/// several blocks per wavefront and its threads work side by side.
pub(crate) fn slanted_box(dims: [usize; 3]) -> (PerfusionProblem, PerfusionSolution) {
    let size = dims.map(|n| 100.0 * n as f64);
    let grid = Grid::new([[0.0; 3], size], 100.0).unwrap();
    let n = grid.len();
    let pressure = |v: usize| -(grid.ijk(v).iter().sum::<usize>() as f64);
    let flux = |d: usize| -> Vec<f64> {
        (0..n)
            .map(|v| match grid.ijk(v)[d] + 1 == dims[d] {
                true => 0.0,
                false => 1.0 + 100.0 * scattered((3 * v + d) as u64),
            })
            .collect()
    };
    let problem = PerfusionProblem {
        grid,
        face_g: std::array::from_fn(|_| vec![0.0; n]),
        held_tag: Vec::new(),
        held: Vec::new(),
        wall_faces: Vec::new(),
        wells: Arc::new(Wells::default()),
        graph: VesselGraph {
            nodes: Vec::new(),
            edges: Vec::new(),
            roots: Vec::new(),
            terminals: Vec::new(),
        },
        root_pa: Vec::new(),
        fractions: Fractions::new(&grid, &[], &[], false),
        phase: Phase::Blood,
        volume_source: None,
        bile: None,
    };
    let flow = PerfusionSolution {
        tissue_pa: (0..n).map(pressure).collect(),
        node_pa: Vec::new(),
        face_flux: [flux(0), flux(1), flux(2)],
        edge_flow: Vec::new(),
        held_flow: Vec::new(),
        root_flow: Vec::new(),
        terminal_flow: Vec::new(),
        iterations: 0,
        residual: 0.0,
        imbalance: 0.0,
        imbalance_tolerance: 0.0,
        volume_source: None,
        well_links: None,
    };
    (problem, flow)
}

/// `k` lanes of `plan` of porosities of their own, each boundary's inflow rising with the time.
fn lanes_of(plan: &PhasePlan, k: usize) -> Vec<Lane> {
    (0..k)
        .map(|lane| Lane {
            field: format!("u{lane}"),
            porosity: 0.5 / (1 + lane) as f64,
            diffusion: 0.0,
            initial: 0.0,
            boundaries: (plan.boundary_tags().iter().enumerate())
                .map(|(b, tag)| Boundary {
                    tag: tag.clone(),
                    inflow: InflowTable::new(vec![
                        [0.0, scattered((7 * b + lane) as u64)],
                        [10.0, 1.0 + scattered((5 * b + lane) as u64)],
                    ])
                    .unwrap(),
                })
                .collect(),
        })
        .collect()
}

/// Values of the cells of `plan` in `k` lanes, `[cell][K]`, each of its own.
fn values_of(plan: &PhasePlan, k: usize) -> Vec<f64> {
    (0..plan.cells() * k)
        .map(|i| scattered(i as u64 + 13))
        .collect()
}

fn bits(values: &[f64]) -> Vec<u64> {
    values.iter().map(|x| x.to_bits()).collect()
}

/// The step of `h` s from `t` of the values `u` (`[cell][K]`) of `lanes` of `plan` by the walk
/// through each cell's row ([`sums_in`], [`update`]), a lane at a time, the cells one after the
/// other in `order`.
fn walked(
    plan: &PhasePlan,
    order: &SweepOrder,
    lanes: &[Lane],
    u: &[f64],
    t: f64,
    h: f64,
) -> Vec<f64> {
    let k = lanes.len();
    let end = step_inflows(lanes, t, h);
    let mut new = u.to_vec();
    let mut rows = Rows::default();
    for &c in order.cells() {
        let c = c as usize;
        for (lane, of) in lanes.iter().enumerate() {
            let span = Span {
                first: lane,
                len: 1,
            };
            let ahead = |up: usize, _: usize| new[up * k + lane];
            let inflow = |b: usize, _: usize| end[b * k + lane];
            let mut adv = [0.0];
            let q_out = sums_in(
                plan,
                c,
                span,
                ahead,
                |x| x,
                inflow,
                &mut rows,
                &Whole,
                &mut adv,
            );
            let s = Sums { q_out, adv: adv[0] };
            new[c * k + lane] = update(u[c * k + lane], plan.storage(c, of.porosity), s, h);
        }
    }
    new
}

/// Steps `sweep` of `plan` and `lanes` three times from scattered values and checks each step
/// against the walk in `order`.
fn assert_steps_as_walked(
    mut sweep: Sweep,
    plan: &PhasePlan,
    order: &SweepOrder,
    lanes: &[Lane],
    what: &str,
) {
    sweep.u = values_of(plan, lanes.len());
    for step in 0..3 {
        let (t, h) = (0.5 * step as f64, 0.5);
        let expected = walked(plan, order, lanes, &sweep.u, t, h);
        sweep.step(plan, lanes, t, h);
        assert_eq!(bits(&sweep.u), bits(&expected), "{what}, step {step}");
        assert!(sweep.u.iter().all(|x| x.is_finite()), "{what}");
    }
}

#[test]
fn a_step_over_the_table_has_the_bits_of_the_walk_through_the_faces() {
    let (boxed, box_flow) = slanted_box([9, 7, 5]);
    let (blocked, block_flow) = block();
    let (wells, wells_flow) = balls();
    let plan = |problem, flow| PhasePlan::new(problem, flow, true).unwrap();
    let walking = PhasePlan::with_well_links(&wells, &wells_flow, true, VoxelWellLinks::Bins);
    let plans = [
        ("a slanted box", plan(&boxed, &box_flow)),
        ("a block of every face", plan(&blocked, &block_flow)),
        ("a tree over a line", tree_line(1.0, 1000.0)),
        ("a tree against a line", tree_line(-1.0, 1000.0)),
        (
            "overlapping balls from their table",
            plan(&wells, &wells_flow),
        ),
        ("overlapping balls walked", walking.unwrap()),
    ];
    let mut apart = 0;
    for (what, plan) in &plans {
        // One lane, lanes with padding in their chunk, and more lanes than a chunk.
        for k in [1, 3, 9] {
            let lanes = lanes_of(plan, k);
            let chain = Sweep::new(plan, &lanes);
            let what = format!("{what}, {k} lanes");
            assert_steps_as_walked(chain, plan, &plan.order, &lanes, &what);
            if let Some(order) = plan.trees_apart() {
                let what = format!("{what}, the trees apart");
                let sweep = Sweep::apart(plan, &lanes);
                assert_steps_as_walked(sweep, plan, order.order(), &lanes, &what);
                apart += 1;
            }
        }
    }
    assert!(apart > 0, "no plan takes the trees apart");
}

#[test]
fn the_pass_before_the_tissue_sums_the_cells_with_a_link_into_them_alone() {
    // A line of five voxels, two of them with a well of the tree that feeds them.
    for way in ["with the flows", "against the flows"] {
        let plan = tree_line(if way == "with the flows" { 1.0 } else { -1.0 }, 1000.0);
        let order = plan.trees_apart().expect("the trees apart");
        let table = plan.front_table(true);
        let tissue = table.positions(order.tissue_fronts());
        let linked = linked_positions(&plan, table, tissue.clone());
        // The cells with a link flowing into them, as the walk of the balls finds them.
        let cells = table.cells(tissue.clone());
        let walked: Vec<u32> = (0..cells.len() as u32)
            .filter(|&p| {
                let mut into = false;
                plan.well_links_of(cells[p as usize] as usize, |link, _| into |= link.q > 0.0);
                into
            })
            .collect();
        assert_eq!(linked, walked, "{way}");
        assert!(!linked.is_empty() && linked.len() < cells.len(), "{way}");
        // Their rows are summed, the others' stay as they are.
        let lanes = 3;
        let ahead = |c: usize, k: usize| scattered((c * lanes + k) as u64);
        let mut links = vec![7.0; cells.len() * lanes];
        links_before_at(
            &plan,
            table,
            tissue.clone(),
            &linked,
            &ahead,
            lanes,
            &mut links,
        );
        for (p, row) in links.chunks(lanes).enumerate() {
            let mut adv = [0.0; 3];
            let c = cells[p] as usize;
            link_in_flow::<3>(&plan, c, &ahead, &|x| x, &mut adv);
            let expected = if walked.contains(&(p as u32)) {
                adv
            } else {
                [7.0; 3]
            };
            assert_eq!(bits(row), bits(&expected), "{way}, position {p}");
            if !walked.contains(&(p as u32)) {
                assert_eq!(bits(&adv), bits(&[0.0; 3]), "{way}, position {p}");
            }
        }
    }
}

/// The values of `plan` and `lanes` after three steps from scattered values on a pool of
/// `threads` threads.
fn swept_on(plan: &PhasePlan, lanes: &[Lane], threads: usize) -> Vec<f64> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    let mut sweep = Sweep::new(plan, lanes);
    sweep.u = values_of(plan, lanes.len());
    pool.install(|| {
        for step in 0..3 {
            sweep.step(plan, lanes, 0.5 * step as f64, 0.5);
        }
    });
    sweep.u
}

#[test]
fn the_sweep_over_the_table_has_the_same_bits_on_any_number_of_threads() {
    let (problem, flow) = slanted_box([64, 48, 12]);
    let plan = PhasePlan::new(&problem, &flow, true).unwrap();
    // Several blocks per wavefront, so that the threads share the wavefronts.
    let table = plan.front_table(false);
    assert!(table.blocks(0..table.depth()).len() >= 4 * table.depth());
    let lanes = lanes_of(&plan, 2);
    let mut expected = values_of(&plan, 2);
    for step in 0..3 {
        expected = walked(
            &plan,
            &plan.order,
            &lanes,
            &expected,
            0.5 * step as f64,
            0.5,
        );
    }
    for threads in [1, 2, 3, 4] {
        let got = swept_on(&plan, &lanes, threads);
        assert_eq!(bits(&got), bits(&expected), "{threads} threads");
    }
}

/// Every cell due, and the first thread that asks for the cell `cell` held until another one
/// asks for it too: a thread that lost its core in the middle of a block.
struct Stalled {
    /// The cell at which the first thread is held.
    cell: usize,
    /// The threads that asked for the cell.
    asked: Mutex<usize>,
    /// Told when a thread asks for the cell.
    again: Condvar,
    /// The cells asked for.
    calls: AtomicUsize,
}

impl Visit for Stalled {
    const TRACKS: bool = false;

    fn due(&self, c: usize) -> bool {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if c == self.cell {
            let mut asked = self.asked.lock().unwrap();
            *asked += 1;
            self.again.notify_all();
            if *asked == 1 {
                let wait = Duration::from_secs(60);
                let (asked, out) = (self.again)
                    .wait_timeout_while(asked, wait, |asked| *asked < 2)
                    .unwrap();
                drop(asked);
                assert!(!out.timed_out(), "no thread swept the block of a held one");
            }
        }
        true
    }

    fn changed(&self, _: usize) {}
}

#[test]
fn a_block_whose_thread_is_held_is_swept_by_another_with_the_same_bits() {
    let (problem, flow) = slanted_box([64, 48, 12]);
    let plan = PhasePlan::new(&problem, &flow, true).unwrap();
    let order = &plan.order;
    let (cells, fronts) = (order.cells().to_vec(), order.offsets().to_vec());
    let table = FrontTable::new(&plan, cells, fronts, Upwind::Cell);
    let lanes = lanes_of(&plan, 2);
    let porosity: Vec<f64> = lanes.iter().map(|lane| lane.porosity).collect();
    let u = values_of(&plan, 2);
    let (t, h) = (0.0, 0.5);
    let expected = walked(&plan, order, &lanes, &u, t, h);

    // A cell in the middle of the sweep, whose wavefront others follow.
    let visit = Stalled {
        cell: order.cells()[plan.cells() / 2] as usize,
        asked: Mutex::new(0),
        again: Condvar::new(),
        calls: AtomicUsize::new(0),
    };
    let next: Vec<AtomicU64> = (0..u.len()).map(|_| AtomicU64::new(0)).collect();
    let values = Stepped {
        lanes: 2,
        old: &u,
        new: &next,
    };
    let end = step_inflows(&lanes, t, h);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    pool.install(|| {
        let fronts = 0..table.depth();
        sweep_fronts(
            &plan, &table, fronts, &porosity, &values, h, &end, &Whole, &visit,
        );
    });
    let got: Vec<u64> = (next.iter())
        .map(|bits| bits.load(Ordering::Relaxed))
        .collect();
    assert_eq!(got, bits(&expected));
    // The held thread's block was swept again, by one thread at least.
    assert!(*visit.asked.lock().unwrap() >= 2);
    assert!(visit.calls.load(Ordering::Relaxed) > plan.cells());
}
