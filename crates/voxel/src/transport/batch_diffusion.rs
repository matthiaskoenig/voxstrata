//! The implicit diffusion of a batch on the CPU behind one interface
//! (`docs/superpowers/specs/2026-12-12-voxel-batched-transport-design.md`, "The implicit
//! diffusion"): the lanes of the batch's diffusion set ([`super::batch::diffusion_set`]), each
//! class's tiles of lanes ([`super::batch::tiles`]) solved by a method ([`BatchDiffusion`]) from
//! the sweep's values to the solution at the step's end, and the solution applied in flux form
//! outside the method ([`apply_flux_form`]), the same for every method.
//!
//! The method of the engine is today's conjugate gradient ([`DiffusionMethod::Cg`]), the lanes of
//! a tile solved together by their class's solve ([`super::Diffusion`]) in the same passes over
//! the grid, each lane with its own scalars and stop, so each lane keeps the bits and the
//! iterations of its field alone. A test's method takes its place through
//! [`crate::testing::with_diffusion_method`] ([`TestDiffusion`]).

use std::ops::Range;
use std::sync::Arc;

use rayon::prelude::*;

use super::batch::{
    DiffusionClass, DiffusionSet, Lane, Lanes, Tile, batch_limits, diffusion_set, tiles,
};
use super::diffusion::{
    Diffusion, DiffusionOperator, DiffusionTally, HeldLink, KAPPA_VCYCLE, Sources,
};
use super::plan::NONE;
use super::{PhasePlan, Preconditioner, sweep};
use crate::VoxelError;
use crate::multigrid::OperatorView;
use crate::perfusion::BLOCK;
use crate::reduce::{Accumulator, Neumaier};

/// The lanes of a tile of the diffusion where the batch limits set none
/// ([`super::batch::BatchLimits::diffusion_tile`]), the spec's largest KD.
pub(crate) const DIFFUSION_TILE: usize = 16;

/// The method that solves the steps of a diffusion class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffusionMethod {
    /// The preconditioned conjugate gradient ([`super::Diffusion`]), by Jacobi or by a V-cycle of
    /// the tissue multigrid by the class's diffusion number ([`KAPPA_VCYCLE`]), the lanes of a
    /// tile solved together.
    Cg,
    /// Direct backward Euler line solves, combining axial advection and diffusion.
    DirectionalImplicit,
}

/// What a method's solve of a tile took, per lane of the tile in its order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct TileStats {
    /// The iterations of each lane.
    pub iterations: Vec<u32>,
    /// The conjugate gradient's restarts from its true residual of each lane
    /// ([`super::DiffusionStats::restarts`]); 0 for a method without them.
    pub restarts: Vec<u32>,
}

/// A method of the batch's diffusion for the tests, in place of the engine's
/// ([`crate::testing::with_diffusion_method`]).
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestDiffusion {
    /// `sweeps` Jacobi sweeps of the step's system from the sweep's values, no reduction and no
    /// stop rule: a method of a fixed work per step.
    FixedJacobi {
        /// The sweeps a step.
        sweeps: u32,
    },
}

/// A method of the implicit diffusion of a batch's lanes on the CPU: it solves each step's
/// system of a tile's lanes ([`Tile`]) from the sweep's values to the solution at the step's end.
/// The iterate is the batch's rows `[voxel][stride]` (lane `k` of the voxel `v` at `v * stride +
/// k`), which the step reads at the tissue cells' voxels alone; nothing of it is a global
/// reduction the interface asks for, and no method writes an amount: the step applies the solution
/// in flux form ([`apply_flux_form`]).
pub(crate) trait BatchDiffusion: Send + Sync {
    /// Takes the method's data of the class `class` to the step `dt` s (its storages over the
    /// step, its diagonal, whatever it precomputes): once per class and step length, before any
    /// tile of the class is solved at that step.
    ///
    /// Errors: [`VoxelError::Contract`] for a step that is not finite and positive.
    fn prepare(&mut self, class: &DiffusionClass, dt: f64) -> Result<(), VoxelError>;

    /// Solves the step of the lanes `tile`: from the sweep's values `values`, the rows
    /// `[cell][stride]` with the tissue cells first, to the solution at the step's end, written to
    /// the tile's lanes of `iterate`, the rows `[voxel][stride]`; `inflow` the inflow
    /// concentration of each boundary and lane at the step's end, `[boundary][stride]`.
    ///
    /// Errors: those of the method, naming the lane's field ([`VoxelError::Diffusion`] where the
    /// conjugate gradient does not reach its tolerance).
    fn solve(
        &mut self,
        tile: &Tile,
        values: &[f64],
        iterate: &mut [f64],
        stride: usize,
        inflow: &[f64],
    ) -> Result<TileStats, VoxelError>;

    /// The method's scratch in bytes per voxel and lane of a tile, which the memory rule counts.
    #[expect(dead_code, reason = "the memory rule of the batches reads it")]
    fn scratch_bytes_per_voxel_and_lane(&self) -> f64;
}

/// Lane `lane` of the rows `rows` of `stride` values: a column read in place.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Column<'a> {
    /// The rows.
    rows: &'a [f64],
    /// The values of a row.
    stride: usize,
    /// The lane.
    lane: usize,
}

impl<'a> Column<'a> {
    /// The values `values`, a row of one value each.
    pub(crate) fn of(values: &'a [f64]) -> Column<'a> {
        Column::lane(values, 1, 0)
    }

    /// Lane `lane` of the rows `rows` of `stride` values.
    pub(crate) fn lane(rows: &'a [f64], stride: usize, lane: usize) -> Column<'a> {
        Column { rows, stride, lane }
    }

    /// The value of row `i`.
    #[inline]
    fn at(self, i: usize) -> f64 {
        self.rows[i * self.stride + self.lane]
    }
}

/// What the application in flux form did ([`apply_flux_form`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Applied {
    /// The tissue cells whose value it left below 0, set to 0.
    pub(crate) floored: u64,
    /// The amount in mM um^3 the floor added, `sum S_c |u_c|` over those cells.
    pub(crate) floored_amount: f64,
    /// The amount that entered through each held link in mM um^3 (in the order of the links'
    /// keys), below 0 where it left.
    pub(crate) entering: Vec<f64>,
}

/// Applies the solution `x` (a value per voxel) of a lane's step of `dt` s on the operator `op` in
/// flux form, in double: each tissue cell's amount `S_c u'_c` of its value `u'_c` after the sweep
/// (lane `lane` of the rows `rows`, `[cell][stride]`, the tissue cells first) less its faces' and
/// its held links' fluxes `dt (D_f (x_c - w_f))` in the order of its row, `w_f` the neighbour's
/// solution or the inflow concentration `inflow` of the link's boundary at the step's end; its
/// value, written to `rows`, that amount over its storage. A tissue face's flux is given by one
/// cell and taken by the other, so the amount changes only through the held links, whatever solved
/// the system. A value below 0 (an approximate solution's, or one within the solve's tolerance) is
/// set to 0 and counted, the amount it added summed per block of the cells in their order and the
/// blocks in theirs: the same bits on any number of threads. Runs on the threads of the rayon pool
/// it is called in.
///
/// # Panics
///
/// Where `rows` holds fewer rows than the tissue cells, `x` fewer than the voxels or `inflow` fewer
/// than the boundaries of a held link.
pub(crate) fn apply_flux_form(
    op: &DiffusionOperator,
    dt: f64,
    x: Column<'_>,
    rows: &mut [f64],
    stride: usize,
    lane: usize,
    inflow: Column<'_>,
) -> Applied {
    let w = |link: &HeldLink| inflow.at(link.boundary as usize);
    let tissue = op.voxel_of.len();
    let blocks: Vec<(u64, f64)> = (rows[..tissue * stride].par_chunks_mut(BLOCK * stride))
        .enumerate()
        .map(|(b, rows)| {
            let mut block = (0, 0.0);
            for (i, row) in rows.chunks_mut(stride).enumerate() {
                let c = b * BLOCK + i;
                let v = op.voxel_of[c] as usize;
                let u = &mut row[lane];
                let mut amount = op.storage[v] * *u;
                op.faces_of(&op.face, v, |d, nb| {
                    amount -= dt * (d * (x.at(v) - x.at(nb)));
                });
                for link in op.links_of(c) {
                    amount -= dt * (link.d * (x.at(v) - w(link)));
                }
                *u = amount / op.storage[v];
                if *u < 0.0 {
                    block.0 += 1;
                    block.1 += -*u * op.storage[v];
                    *u = 0.0;
                }
            }
            block
        })
        .collect();
    let (floored, floored_amount) =
        (blocks.iter()).fold((0, 0.0), |sum, block| (sum.0 + block.0, sum.1 + block.1));
    let entering = (op.links.iter())
        .map(|link| -(dt * (link.d * (x.at(link.voxel) - w(link)))))
        .collect();
    Applied {
        floored,
        floored_amount,
        entering,
    }
}

/// The class of `class` among `classes` (their lanes), by its lanes.
///
/// # Panics
///
/// Where `class` is none of them.
fn class_index(classes: &[Range<usize>], class: &DiffusionClass) -> usize {
    (classes.iter().position(|lanes| *lanes == class.lanes)).expect("a class of the method's batch")
}

/// Today's conjugate gradient behind the interface ([`DiffusionMethod::Cg`]): each class's solve
/// ([`Diffusion`] on the class's operator), the lanes of a tile solved together in the same passes
/// over the grid, each with its own scalars and stop, so that each lane takes the operations, the
/// bits and the iterations of its field alone.
pub(crate) struct Cg {
    /// Each class's operator.
    operators: Vec<Arc<DiffusionOperator>>,
    /// Each class's lanes.
    classes: Vec<Range<usize>>,
    /// The field of each lane of the batch, which a solve's error names.
    fields: Vec<String>,
    /// The lanes of a tile.
    kd: usize,
    /// Each class's solve, built at its first step ([`BatchDiffusion::prepare`]).
    solves: Vec<Option<Diffusion>>,
    /// Whether each solve restarts once a step at its first convergence, for the tests of the
    /// restart ([`crate::testing::restart_the_diffusion_once_a_step`]).
    restart_once: bool,
}

impl Cg {
    /// The conjugate gradient of the classes of `set`, their operators `operators`, the batch's
    /// lanes of the fields `fields`, in tiles of `kd` lanes; with `restart_once` each step's solve
    /// restarts once at its first convergence.
    pub(crate) fn new(
        set: &DiffusionSet,
        operators: &[Arc<DiffusionOperator>],
        fields: Vec<String>,
        kd: usize,
        restart_once: bool,
    ) -> Cg {
        Cg {
            operators: operators.to_vec(),
            classes: set.classes.iter().map(|c| c.lanes.clone()).collect(),
            fields,
            kd,
            solves: operators.iter().map(|_| None).collect(),
            restart_once,
        }
    }
}

impl BatchDiffusion for Cg {
    fn prepare(&mut self, class: &DiffusionClass, dt: f64) -> Result<(), VoxelError> {
        let i = class_index(&self.classes, class);
        match &mut self.solves[i] {
            Some(solve) => solve.set_step(dt),
            None => {
                let op = Arc::clone(&self.operators[i]);
                let field = &self.fields[class.lanes.start];
                // The largest tile of the class.
                let lanes = class.lanes.len().min(self.kd);
                let mut solve = Diffusion::of_operator(op, field, dt, lanes)?;
                solve.restart_once = self.restart_once;
                self.solves[i] = Some(solve);
            }
        }
        Ok(())
    }

    fn solve(
        &mut self,
        tile: &Tile,
        values: &[f64],
        iterate: &mut [f64],
        stride: usize,
        inflow: &[f64],
    ) -> Result<TileStats, VoxelError> {
        let cg = (self.solves[tile.class].as_mut()).expect("a class prepared before its solve");
        let source = Sources {
            values,
            inflow,
            stride,
            first: tile.lanes.start,
            lanes: tile.lanes.len(),
        };
        let solved = cg.solve(&source).map_err(|(lane, e)| match e {
            VoxelError::Diffusion {
                time,
                kappa,
                iterations,
                residual,
                ..
            } => VoxelError::Diffusion {
                field: self.fields[tile.lanes.start + lane].clone(),
                time,
                kappa,
                iterations,
                residual,
            },
            other => other,
        })?;
        cg.solution_into(tile.lanes.len(), iterate, stride, tile.lanes.start);
        Ok(TileStats {
            iterations: solved.iter().map(|s| s.iterations).collect(),
            restarts: solved.iter().map(|s| s.restarts).collect(),
        })
    }

    fn scratch_bytes_per_voxel_and_lane(&self) -> f64 {
        // The five vectors of the conjugate gradient in double, x, b, r, p and q, of each lane
        // of a tile, which are solved together.
        40.0
    }
}

/// A test's method: `sweeps` Jacobi sweeps of the step's system `(S / dt + sum D) x = (S / dt) u'
/// + sum_held D w` from `x = u'` ([`TestDiffusion::FixedJacobi`]), each lane of a tile in turn.
struct FixedJacobi {
    /// The sweeps a step.
    sweeps: u32,
    /// Each class's operator.
    operators: Vec<Arc<DiffusionOperator>>,
    /// Each class's lanes.
    classes: Vec<Range<usize>>,
    /// Each class's storages over the step and diagonal at its step, `None` before its first.
    steps: Vec<Option<(Vec<f64>, Vec<f64>)>>,
}

impl BatchDiffusion for FixedJacobi {
    fn prepare(&mut self, class: &DiffusionClass, dt: f64) -> Result<(), VoxelError> {
        let i = class_index(&self.classes, class);
        let op = &self.operators[i];
        let volume: Vec<f64> = op.storage.par_iter().map(|&s| s / dt).collect();
        let view = OperatorView {
            dims: op.dims,
            face: &op.face,
            held: &op.held,
            volume: &volume,
            unknown: &op.unknown,
        };
        let diag = view.diagonal();
        self.steps[i] = Some((volume, diag));
        Ok(())
    }

    fn solve(
        &mut self,
        tile: &Tile,
        values: &[f64],
        iterate: &mut [f64],
        stride: usize,
        inflow: &[f64],
    ) -> Result<TileStats, VoxelError> {
        let op = &self.operators[tile.class];
        let (volume, diag) = (self.steps[tile.class].as_ref()).expect("a class prepared");
        let mut stats = TileStats::default();
        for k in tile.lanes.clone() {
            let w = sweep::column(inflow, stride, k);
            let column = Column::lane(values, stride, k);
            let start: Vec<f64> = (op.cell.iter())
                .map(|&c| match c {
                    NONE => 0.0,
                    c => column.at(c as usize),
                })
                .collect();
            let b: Vec<f64> = (0..op.cell.len())
                .into_par_iter()
                .map(|v| match op.cell[v] {
                    NONE => 0.0,
                    c => {
                        let held = op.links_of(c as usize).iter();
                        volume[v] * start[v]
                            + held.map(|l| l.d * w[l.boundary as usize]).sum::<f64>()
                    }
                })
                .collect();
            let mut x = start;
            for _ in 0..self.sweeps {
                x = (0..op.cell.len())
                    .into_par_iter()
                    .map(|v| {
                        if !op.unknown[v] {
                            return 0.0;
                        }
                        let mut sum = b[v];
                        op.faces_of(&op.face, v, |d, nb| sum += d * x[nb]);
                        sum / diag[v]
                    })
                    .collect();
            }
            (iterate.par_chunks_mut(stride))
                .zip(x.par_iter())
                .for_each(|(row, &x)| row[k] = x);
            stats.iterations.push(self.sweeps);
            stats.restarts.push(0);
        }
        Ok(stats)
    }

    fn scratch_bytes_per_voxel_and_lane(&self) -> f64 {
        // The right-hand side and two iterates in double.
        24.0
    }
}

/// What a lane's diffusion moved and took in the steps so far ([`BatchSteps`]).
#[derive(Debug, Clone)]
struct LaneBook {
    /// The lane's class, by its index in the set's classes.
    class: usize,
    /// The amount that entered through each boundary face since time 0 in mM um^3, 0 but at the
    /// held links.
    inflow: Vec<Neumaier>,
    /// The amount that left through each boundary face since time 0 in mM um^3.
    outflow: Vec<Neumaier>,
    /// The steps diffused.
    steps: u64,
    /// Their iterations in all.
    iterations: u64,
    /// The most iterations of a step.
    max_iterations: u32,
    /// The conjugate gradient's restarts over the steps.
    restarts: u64,
    /// The tissue cells floored at 0 over the steps.
    floored: u64,
    /// The amount the floor added over the steps.
    floored_amount: f64,
}

/// The implicit diffusion of the steps of a batch on the CPU: its diffusion set and each class's
/// operator, the method that solves its tiles ([`BatchDiffusion`], the engine's
/// [`DiffusionMethod::Cg`] or a test's), the iterate `[voxel][K]` its tiles share, and each
/// diffusing lane's book: the amounts its held links moved since time 0, per held link (a
/// boundary face) a compensated sum over the steps of what entered and one of what left, which a
/// boundary's totals sum in the order of their keys (`PhasePlan::boundary_order`) as the sweep's
/// faces are summed, and its iterations and floor.
pub(crate) struct BatchSteps {
    /// The diffusion set.
    set: DiffusionSet,
    /// Each class's operator, built from its first lane.
    operators: Vec<Arc<DiffusionOperator>>,
    /// The field of each lane of the batch.
    fields: Vec<String>,
    /// The method.
    method: Box<dyn BatchDiffusion>,
    /// The step each class's method data was last prepared at ([`BatchDiffusion::prepare`]),
    /// NaN before its first.
    prepared: Vec<f64>,
    /// The diffusion number of each class at the batch's step.
    kappa: Vec<f64>,
    /// The lanes of a tile.
    kd: usize,
    /// The iterate, `[voxel][K]`.
    iterate: Vec<f64>,
    /// The book of each lane of the batch, `None` outside the set.
    books: Vec<Option<LaneBook>>,
    /// The boundary of each boundary face.
    boundary: Vec<u32>,
    /// The boundary faces in the order a boundary's totals sum them.
    order: Vec<u32>,
}

impl std::fmt::Debug for BatchSteps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BatchSteps")
            .field("set", &self.set)
            .field("kappa", &self.kappa)
            .field("kd", &self.kd)
            .field("prepared", &self.prepared)
            .finish_non_exhaustive()
    }
}

impl BatchSteps {
    /// The diffusion of the steps of the batch of `lanes` over `plan`: its diffusion set
    /// ([`diffusion_set`]), each class's operator from its first lane
    /// ([`DiffusionOperator::of_lane`]), solved by the conjugate gradient in tiles of the batch
    /// limits' lanes ([`super::batch::BatchLimits::diffusion_tile`], else [`DIFFUSION_TILE`]);
    /// `None` where no lane diffuses. Built on the threads of the rayon pool it is called in.
    pub(crate) fn new(plan: &PhasePlan, lanes: &Lanes) -> Option<BatchSteps> {
        let set = diffusion_set(plan, lanes);
        if set.lanes.is_empty() {
            return None;
        }
        let operators: Vec<Arc<DiffusionOperator>> = (set.classes.iter())
            .map(|class| {
                let lane = &lanes.lanes[class.lanes.start];
                Arc::new(DiffusionOperator::of_lane(plan, lane))
            })
            .collect();
        let fields: Vec<String> = lanes.lanes.iter().map(|l| l.field.clone()).collect();
        let faces = plan.boundary_faces.len();
        let mut books = vec![None; lanes.lanes.len()];
        for (class, c) in set.classes.iter().enumerate() {
            for k in c.lanes.clone() {
                books[k] = Some(LaneBook {
                    class,
                    inflow: vec![Neumaier::default(); faces],
                    outflow: vec![Neumaier::default(); faces],
                    steps: 0,
                    iterations: 0,
                    max_iterations: 0,
                    restarts: 0,
                    floored: 0,
                    floored_amount: 0.0,
                });
            }
        }
        let kappa = operators.iter().map(|op| op.kappa(lanes.dt)).collect();
        let kd = batch_limits().diffusion_tile.unwrap_or(DIFFUSION_TILE);
        let method = Box::new(Cg::new(&set, &operators, fields.clone(), kd, false));
        let voxels = operators[0].cell.len();
        Some(BatchSteps {
            prepared: vec![f64::NAN; set.classes.len()],
            kappa,
            kd,
            iterate: vec![0.0; voxels * lanes.lanes.len()],
            books,
            boundary: plan.boundary_faces.iter().map(|f| f.boundary).collect(),
            order: plan.boundary_order(),
            method,
            operators,
            fields,
            set,
        })
    }

    /// The batch's diffusion set.
    pub(crate) fn set(&self) -> &DiffusionSet {
        &self.set
    }

    /// The lanes of the largest of the batch's tiles of the diffusion ([`tiles`]).
    pub(crate) fn largest_tile(&self) -> usize {
        (tiles(&self.set, self.kd).iter())
            .map(|tile| tile.lanes.len())
            .max()
            .unwrap_or(0)
    }

    /// Solves the steps from the next on by the test's method `method`.
    pub(crate) fn set_test_method(&mut self, method: TestDiffusion) {
        let TestDiffusion::FixedJacobi { sweeps } = method;
        self.set_method(Box::new(FixedJacobi {
            sweeps,
            operators: self.operators.clone(),
            classes: self.set.classes.iter().map(|c| c.lanes.clone()).collect(),
            steps: self.operators.iter().map(|_| None).collect(),
        }));
    }

    /// Makes each step's conjugate gradient restart once at its first convergence, for the tests
    /// of the restart ([`crate::testing::restart_the_diffusion_once_a_step`]).
    pub(crate) fn restart_once_a_step(&mut self) {
        let cg = Cg::new(
            &self.set,
            &self.operators,
            self.fields.clone(),
            self.kd,
            true,
        );
        self.set_method(Box::new(cg));
    }

    /// Solves the steps from the next on by `method`, each class prepared again.
    fn set_method(&mut self, method: Box<dyn BatchDiffusion>) {
        self.method = method;
        self.prepared.fill(f64::NAN);
    }

    /// The diffusion of the step of `h` s from `t` of the batch's lanes `lanes`, the rows `rows`
    /// (`[cell][K]`, the tissue cells first) holding their values after the sweep: each class
    /// prepared at `h`, each tile solved by the method from the rows into the iterate, then each
    /// lane's solution applied in flux form ([`apply_flux_form`]) into
    /// `rows`, its held links' amounts added to its totals since time 0 and its iterations and
    /// floor to its book. A lane outside the set keeps its values. Runs on the threads of the
    /// rayon pool it is called in.
    ///
    /// Errors: those of the method at the step's end (`rows` then hold the values after the
    /// sweep).
    pub(crate) fn step(
        &mut self,
        rows: &mut [f64],
        lanes: &[Lane],
        t: f64,
        h: f64,
    ) -> Result<(), VoxelError> {
        let k_lanes = lanes.len();
        let inflow = sweep::step_inflows(lanes, t, h);
        for (i, class) in self.set.classes.iter().enumerate() {
            if self.prepared[i].to_bits() != h.to_bits() {
                self.method.prepare(class, h)?;
                self.prepared[i] = h;
            }
        }
        let tiles = tiles(&self.set, self.kd);
        let mut solved = Vec::with_capacity(tiles.len());
        for tile in &tiles {
            let stats = (self.method).solve(tile, rows, &mut self.iterate, k_lanes, &inflow);
            solved.push(stats.map_err(|e| e.at(t + h))?);
        }
        for (tile, stats) in tiles.iter().zip(solved) {
            let op = &self.operators[tile.class];
            for (j, k) in tile.lanes.clone().enumerate() {
                let applied = apply_flux_form(
                    op,
                    h,
                    Column::lane(&self.iterate, k_lanes, k),
                    rows,
                    k_lanes,
                    k,
                    Column::lane(&inflow, k_lanes, k),
                );
                let book = self.books[k].as_mut().expect("a lane of the set");
                for (link, &amount) in op.links.iter().zip(&applied.entering) {
                    let f = link.face as usize;
                    if amount >= 0.0 {
                        book.inflow[f].add(amount);
                    } else {
                        book.outflow[f].add(-amount);
                    }
                }
                book.steps += 1;
                book.iterations += u64::from(stats.iterations[j]);
                book.max_iterations = book.max_iterations.max(stats.iterations[j]);
                book.restarts += u64::from(stats.restarts[j]);
                book.floored += applied.floored;
                book.floored_amount += applied.floored_amount;
            }
        }
        Ok(())
    }

    /// Adds the amounts the held links of lane `k` moved since time 0 to each of its boundaries'
    /// `inflow` and `outflow`: per boundary a compensated sum of its faces' in the order of their
    /// keys ([`super::sweep::boundary_totals`]). Nothing for a lane outside the set.
    pub(crate) fn add_totals(&self, k: usize, inflow: &mut [f64], outflow: &mut [f64]) {
        let Some(book) = &self.books[k] else {
            return;
        };
        let of = |f: usize| self.boundary[f] as usize;
        let n = inflow.len();
        let entered = sweep::boundary_totals(n, &self.order, of, |f| book.inflow[f].value());
        let left = sweep::boundary_totals(n, &self.order, of, |f| book.outflow[f].value());
        for (total, x) in inflow.iter_mut().zip(entered) {
            *total += x;
        }
        for (total, x) in outflow.iter_mut().zip(left) {
            *total += x;
        }
    }

    /// The tally of lane `k` in the steps so far, `None` for a lane outside the set: its class,
    /// the engine's method, its class's diffusion number and preconditioner at the batch's step,
    /// its iterations, restarts and floor.
    pub(crate) fn tally(&self, k: usize) -> Option<DiffusionTally> {
        let book = self.books[k].as_ref()?;
        let kappa = self.kappa[book.class];
        Some(DiffusionTally {
            class: book.class,
            method: DiffusionMethod::Cg,
            kappa,
            preconditioner: match kappa > KAPPA_VCYCLE {
                true => Preconditioner::VCycle,
                false => Preconditioner::Jacobi,
            },
            steps: book.steps,
            max_iterations: book.max_iterations,
            mean_iterations: match book.steps {
                0 => 0.0,
                steps => book.iterations as f64 / steps as f64,
            },
            restarts: book.restarts,
            floored: book.floored,
            floored_amount: book.floored_amount,
        })
    }
}
