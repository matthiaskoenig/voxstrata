//! The transport of a field by the flow of its phase: conservative implicit finite volumes
//! through the tissue's share of the phase (a concentration per free voxel) and the lumen of the
//! phase's trees (one per vessel node), with the phase's steady flows: the blood's perfusion
//! through A, P and V, or the bile's flow through B ([`PhasePlan::new`]).
//!
//! The scheme is first-order upwind backward Euler in flux form over the faces of each cell `c`
//! with its storage `S_c` ([`PhasePlan::storage`]), split per step into the advection and the
//! diffusion.
//! The advection `S_c (u_c' - u_c) = dt sum_in Q_f u_up' - dt q_out u_c'` with `q_out = sum_in Q_f
//! + Q_c`, blood entering at the prescribed step concentration (end value or step mean), is
//! solved exactly by one sweep; the diffusion `S_c (u_c'' - u_c') = dt sum_f D_f (w_f - u_c'')`
//! over the tissue cells after it by the conjugate gradient ([`Diffusion`]). The cell's volume
//! source `Q_c` ([`PhasePlan::source`], 0 without one) is agent-free water its out-flows carry
//! beyond its in-flows: the bile's secretion, which dilutes it, or the blood's loss of that water,
//! which concentrates it. Each face's flux is taken from one cell and added to the other, so the
//! amount changes only through the boundary. The advection is implicit and solved exactly by one
//! sweep over the wavefronts of the plan's order ([`SweepOrder`]), each cell after the cells upwind
//! of it: it takes any step, and so does the implicit diffusion, whose two-point fluxes keep every
//! concentration at least 0 and, without sources, within the range of the initial and the inflow
//! values. Only a sink its cell's in-flow cannot carry bounds the step
//! ([`PhasePlan::sinks_within`]).
//!
//! The perfusion's flows carry the source per cell only to its residual: a cell's net outflow
//! less its source, its continuity residual `d_c` ([`PhasePlan::continuity`]), is small but
//! not 0, and in flux form a constant field would drift by `u d_c / S_c`. As finite volume codes
//! do with an imperfectly continuous flux field (OpenFOAM's `- Sp(div(phi), T)`), the scheme
//! compensates it: the cell drops its continuity residual's term at its new value, a constant
//! field stays constant to rounding, and the amount changes through the boundary and by the
//! compensation's integral, which the transport accounts for ([`BoundaryTotals::continuity`]).
//!
//! The CPU runs the sweep in double precision, the reference. A CUDA device runs it a launch per
//! wavefront, the launches of a step captured once into a CUDA graph, its concentrations in
//! `float` or `double`: in double the CPU's bits, the amounts, the boundary's inflow and outflow
//! and the compensation's amount summed in double in a fixed order; in single its values within
//! 1e-5 of them, computed in `float` alone, and each cell's amount in i64 fixed point, so every
//! sum of amounts is an integer and the balance closes exactly ([`Transport::fixed_balance`]).
//!
//! On the CPU the plan of a phase is built on the host ([`PhasePlan`]) and a transport steps a
//! batch of its fields over it, the fields' values side by side (its lanes, [`batch::Lanes`],
//! [`Transport::new`]), each lane the bits of its field alone. On a CUDA device the plan's flows,
//! the order of its sweep and its rows are built on the device once, from the perfusion's
//! pressures and conductances left there ([`DeviceFlows`]), and shared by the fields; each
//! field's storages and diffusive conductances are computed on the device too
//! ([`Transport::on_device`]), a transport per field (a batch of one lane). Its flows, its order
//! and its residuals are the host plan's bits.
//!
//! A run steps its fields in batches ([`batch::batches`]) and finds a field by its batch and its
//! lane ([`FieldRef`]).
//!
//! At an output time the levels of the field's multiscale image ([`Transport::field_levels`]) are
//! made on the CPU from its concentrations, or on a CUDA device by a kernel queued after the
//! step, the host's bits, and copied to page-locked host memory on a stream of their own while
//! the sweep steps on.

pub mod batch;
pub(crate) mod batch_diffusion;
pub(crate) mod compartments;
pub(crate) mod device_plan;
pub mod diffusion;
pub(crate) mod diffusion_gpu;
pub(crate) mod fronts;
pub(crate) mod gpu;
pub mod order;
pub(crate) mod parts;
pub(crate) mod pass_loop;
pub(crate) mod plan;
pub(crate) mod pyramid;
pub(crate) mod sweep;

/// The sums of the in-flows into a ball's node from one of its wells and of their terms `q u'`
/// per 32 rows of the well's box, by (well, chunk) ascending: `[q, q u']` each
/// ([`crate::testing::sweep_ball_chunks`]).
pub type BallChunkSums = Vec<((u32, u32), [f64; 2])>;
mod wells;

use std::sync::Arc;

use contracts::{ContractError, Precision};
use rayon::ThreadPool;
use rayon::prelude::*;

use crate::cuda::download::Download;
use crate::fractions::tissue_of;
use crate::partition::Partition;
use crate::store::multiscale::{self, ImageSource};
use crate::{PerfusionProblem, VoxelError};

pub use batch_diffusion::DiffusionMethod;
pub use device_plan::{DeviceFlows, FlowsView, Upwind, check_sizes};
pub use diffusion::{
    DIFFUSION_MAX_ITERATIONS, DIFFUSION_RESIDUAL_FLOOR, DiffusedStep, Diffusion, DiffusionStats,
    DiffusionTally, KAPPA_VCYCLE, Preconditioner, diffusing_of, full_voxel_kappa,
};
pub use order::{OrderTimes, SweepOrder, TreesApart};
pub use plan::{Boundary, InflowTable, PhasePlan, PlanSizes};

use batch::{DiffusionSet, Lane, Lanes};
use batch_diffusion::{BatchSteps, TestDiffusion};
use device_plan::FlowsIn;
use plan::{NONE, TissueCoefficients};

/// The amounts of the field in the two compartments its phase carries it in, in mM um^3.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Amounts {
    /// In the tissue's share of the field's phase, the sinusoidal blood or the bile: `sum S_c
    /// u_c` over the tissue cells.
    pub tissue: f64,
    /// In the lumen of the trees: `sum S_n u_n` over the vessel nodes.
    pub lumen: f64,
}

/// The sums of a transport's sweep per part, before they are combined in the fixed tree
/// ([`crate::reduce`]): the parts are the bricks of the grid (their tissue cells), then the chunks
/// of 4096 nodes. For the tests, which compare a device's parts with the CPU's bit for bit.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq)]
pub struct SumParts {
    /// The amount `sum S u` of each part at the current state.
    pub amounts: Vec<crate::reduce::Neumaier>,
    /// The compensation's amount of each part since time 0.
    pub continuity: Vec<crate::reduce::Neumaier>,
}

/// The amounts of the field that crossed each boundary since time 0, in mM um^3, in the order of
/// [`Lane::boundaries`] (per held tag, then per root), and the amount the compensation
/// of the continuity residual added: the balance `amount(t) - amount(0) - inflow + outflow -
/// continuity` closes to rounding.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundaryTotals {
    /// The amount that entered through each boundary.
    pub inflow: Vec<f64>,
    /// The amount that left through each boundary.
    pub outflow: Vec<f64>,
    /// The amount the compensation `u_c d_c` added over all cells (negative where it removed),
    /// at most `t max_c |d_c| / S_c` ([`PhasePlan::continuity_rate`]) of the amount.
    pub continuity: f64,
}

/// The output times whose levels may wait to be read at once ([`Transport::field_levels`]): on a
/// CUDA device the page-locked host buffers their copies go to, each held until its levels are
/// read ([`PendingLevels::wait`]); the writer of a run's store holds at most as many outputs
/// unwritten ([`crate::run::output::Writer`]).
pub const PINNED_BUFFERS: usize = 2;

/// The levels of a field's multiscale image at an output time from a level on
/// ([`Transport::field_levels`]): made on the CPU, or made on a CUDA device up to the alignment
/// and on their way to the host, the coarser ones made there once they have come.
pub struct PendingLevels {
    /// The first level.
    first: usize,
    /// The levels or their copy.
    levels: Pending,
}

/// The levels of [`PendingLevels`] or their copy.
enum Pending {
    /// Made on the host.
    Ready(Vec<Vec<f32>>),
    /// Copied from the device, where they lie in its host buffer as `layout` says.
    Copied {
        /// The copy.
        download: Download,
        /// Where the levels lie in its host buffer.
        layout: pyramid::Layout,
    },
}

impl PendingLevels {
    /// The levels `levels` from `first` on, made on the host.
    pub fn ready(first: usize, levels: Vec<Vec<f32>>) -> PendingLevels {
        PendingLevels {
            first,
            levels: Pending::Ready(levels),
        }
    }

    /// The levels from `first` on, on their way to the host by `download`, lying in its host
    /// buffer as `layout` says.
    pub(crate) fn copied(
        first: usize,
        download: Download,
        layout: pyramid::Layout,
    ) -> PendingLevels {
        PendingLevels {
            first,
            levels: Pending::Copied { download, layout },
        }
    }

    /// The first level.
    pub fn first(&self) -> usize {
        self.first
    }

    /// The levels from [`PendingLevels::first`] on, finest first, each a value per voxel of its
    /// level in the order of [`crate::Grid::index`] over its dims; from a CUDA device once their
    /// copy has run, read from its host buffer on the threads of the rayon pool this is called
    /// in (the levels past [`crate::partition::ALIGN_LEVELS`] made there from its means and
    /// weights, [`multiscale::levels_past`]), the buffer then free for the next.
    ///
    /// Errors: [`VoxelError::Cuda`] where the copy, or the device's work before it, failed.
    pub fn wait(self) -> Result<Vec<Vec<f32>>, VoxelError> {
        match self.levels {
            Pending::Ready(levels) => Ok(levels),
            Pending::Copied { download, layout } => download.read(|values| layout.read(values)),
        }
    }
}

/// The passes of the steps of a transport so far ([`Transport::passes`]): those of a sweep cut
/// into the parts of a partition ([`Transport::on_parts`]), each 0 before its first step; 1 each
/// of a sweep of the whole grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PassStats {
    /// The fewest passes of a step.
    pub min: u32,
    /// The mean passes of a step.
    pub mean: f64,
    /// The most passes of a step.
    pub max: u32,
}

/// The state of a sweep of a batch's lanes on the CPU: of the whole grid, or cut into the parts of
/// a partition, each the rows `[cell][K]`.
#[derive(Debug)]
enum CpuState {
    /// The sweep of the whole grid.
    Whole(Box<sweep::Sweep>),
    /// The sweep cut into parts, one rank per card.
    Parts(Box<parts::Parts>),
}

impl CpuState {
    /// The lanes, `K`.
    fn lanes(&self) -> usize {
        match self {
            CpuState::Whole(sweep) => sweep.lanes(),
            CpuState::Parts(parts) => parts.lanes(),
        }
    }

    /// The concentration of each cell and lane in mM, the rows `[cell][K]` of the cells in the
    /// order of [`Transport::state`].
    fn rows(&self) -> &[f64] {
        match self {
            CpuState::Whole(sweep) => &sweep.u,
            CpuState::Parts(parts) => &parts.u,
        }
    }

    /// The rows to set from outside, `[cell][K]`: cut into parts, they reach the parts before
    /// the next step.
    fn rows_mut(&mut self) -> &mut [f64] {
        match self {
            CpuState::Whole(sweep) => &mut sweep.u,
            CpuState::Parts(parts) => parts.values_mut(),
        }
    }

    /// The value of lane `k` of a cell in mM by the cell, read from the rows in place (no copy,
    /// unlike [`sweep::column`]).
    fn lane_reader(&self, k: usize) -> impl Fn(usize) -> f64 + Sync + '_ {
        let (rows, lanes) = (self.rows(), self.lanes());
        move |c| rows[c * lanes + k]
    }

    /// The concentration of each cell of lane `k` in mM, in the order of [`Transport::state`].
    fn lane(&self, k: usize) -> Vec<f64> {
        match self {
            CpuState::Whole(sweep) => sweep.lane(k),
            CpuState::Parts(parts) => sweep::par_column(&parts.u, parts.lanes(), k),
        }
    }

    /// Sets the concentration of each cell of lane `k` to `values` in mM, in the order of
    /// [`Transport::state`]: cut into parts, they reach the parts before the next step.
    fn set_lane(&mut self, k: usize, values: &[f64]) {
        match self {
            CpuState::Whole(sweep) => sweep.set_lane(k, values),
            CpuState::Parts(parts) => {
                let lanes = parts.lanes();
                sweep::set_column(parts.values_mut(), lanes, k, values);
            }
        }
    }

    /// One step of the batch of `plan` and `lanes` of `h` s from `t` on the threads of `pool`:
    /// the sweep, then the diffusion of the batch's diffusion set (`diffusion`, `None` where no
    /// lane diffuses) on the whole grid, the balls' sums of the sweep's values of each lane
    /// written to `ball_chunks` between them where it is some
    /// ([`Transport::keep_ball_chunk_sums`]). A partitioned sweep runs its ranks on threads of
    /// their own, which install their sweeps into `pool`; it runs on the caller's thread, since a
    /// worker of `pool` waiting for the ranks would leave them one thread fewer, none on a pool of
    /// one.
    ///
    /// Errors: those of a partitioned step ([`pass_loop::step_on_rank`]) and of the diffusion
    /// ([`BatchSteps::step`]).
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        pool: &ThreadPool,
        plan: &PhasePlan,
        lanes: &[Lane],
        diffusion: Option<&mut BatchSteps>,
        ball_chunks: Option<&mut Vec<BallChunkSums>>,
        t: f64,
        h: f64,
    ) -> Result<(), VoxelError> {
        match self {
            CpuState::Whole(sweep) if plan.channel.is_some() => {
                return sweep.channel_step(plan, lanes, h);
            }
            CpuState::Whole(sweep) => pool.install(|| sweep.step(plan, lanes, t, h)),
            CpuState::Parts(parts) => parts.step(t, h)?,
        }
        if let Some(chunks) = ball_chunks {
            let (rows, k) = (self.rows(), self.lanes());
            *chunks = pool.install(|| {
                (0..k)
                    .map(|lane| sweep::ball_chunk_sums(plan, rows, k, lane))
                    .collect()
            });
        }
        if let Some(diffusion) = diffusion {
            let rows = self.rows_mut();
            pool.install(|| diffusion.step(rows, lanes, t, h))?;
        }
        Ok(())
    }

    /// Whether the sweep takes the trees apart from the tissue ([`crate::transport::TreesApart`]).
    fn is_apart(&self) -> bool {
        match self {
            CpuState::Whole(sweep) => sweep.is_apart(),
            CpuState::Parts(parts) => parts.is_apart(),
        }
    }

    /// The amounts of lane `k` that entered and left through each boundary since time 0.
    fn totals(&self, plan: &PhasePlan, k: usize) -> (Vec<f64>, Vec<f64>) {
        match self {
            CpuState::Whole(sweep) => sweep.totals(plan, k),
            CpuState::Parts(parts) => parts.totals(k),
        }
    }

    /// The compensation's amount of lane `k` of each brick of the grid, then of each chunk of the
    /// nodes, since time 0.
    fn continuity_parts(&self, k: usize) -> Vec<crate::reduce::Neumaier> {
        match self {
            CpuState::Whole(sweep) => sweep.continuity_parts(k),
            CpuState::Parts(parts) => parts.continuity_parts(k),
        }
    }

    /// The passes of the steps so far.
    fn passes(&self) -> PassStats {
        match self {
            CpuState::Whole(_) => ONE_PASS,
            CpuState::Parts(parts) => parts.passes(),
        }
    }
}

/// The passes of every step of a sweep of the whole grid.
const ONE_PASS: PassStats = PassStats {
    min: 1,
    mean: 1.0,
    max: 1,
};

/// Where a transport runs and its state there.
#[derive(Debug)]
enum Backend {
    /// The CPU, on a rayon pool of its threads.
    Cpu {
        /// The pool, shared with the parts of a partitioned sweep.
        pool: Arc<ThreadPool>,
        /// The state.
        state: CpuState,
        /// The plan of the batch's phase: its finite volumes, every lane's.
        plan: Arc<PhasePlan>,
        /// The implicit diffusion of the batch's diffusion set after each sweep, `None` where no
        /// lane diffuses.
        diffusion: Option<Box<BatchSteps>>,
        /// The balls' sums of each lane of the last step's sweep, before its diffusion, for the
        /// tests: kept from the call of [`Transport::keep_ball_chunk_sums`] on, `None` before it.
        ball_chunks: Option<Vec<BallChunkSums>>,
    },
    /// A CUDA device, in the precision of its flows.
    Cuda {
        /// The sweep.
        state: Box<dyn gpu::DeviceTransport>,
        /// Its flows, shared with the cells coupled to the transport.
        flows: FlowsIn,
    },
}

/// A transport of a batch of fields (its lanes, [`batch::Lanes`]), advanced in steps of its
/// step, each one sweep of every lane and the implicit diffusion after it: on the CPU over the
/// plan of its phase ([`Transport::new`]), each lane equal bit for bit to its field alone; on a
/// CUDA device, of one lane, over the flows built there ([`Transport::on_device`]). Every
/// result of a field is read by its lane `k`, `0..`[`Transport::lanes`], in the batch's order
/// ([`Transport::field`], [`Transport::lane_of`]).
///
/// On the CPU the concentrations are doubles and every result is the same bit for bit on any
/// number of threads. On a CUDA device they are in the precision of the flows, `float` or
/// `double`, and every result is the same bit for bit on every run of the same build on the same
/// device; in double the concentrations are the CPU's bits. The amounts and the boundary totals
/// are sums in double in a fixed order on either.
#[derive(Debug)]
pub struct Transport {
    /// The trees as compartment equations beside the sweep, on the CPU
    /// ([`Transport::with_compartments`]).
    compartments: Option<Box<compartments::Compartments>>,
    /// The device's state.
    backend: Backend,
    /// The lanes: each field's id, constants and boundaries ([`Lane::boundaries`]), in the
    /// batch's order.
    lanes: Vec<Lane>,
    /// The step in s.
    dt: f64,
    /// The wavefronts of the sweep.
    depth: usize,
    /// The Courant number of the step, from a CUDA device; computed when asked on the CPU.
    courant: f64,
    /// The cells: the tissue cells, then the nodes.
    cells: usize,
    /// The voxels of the grid along x, y and z.
    dims: [usize; 3],
    /// The time in s.
    time: f64,
    /// The steps taken since time 0.
    steps: u64,
    /// The longest step taken since time 0, in s (0 before the first).
    longest: f64,
    /// The time in s at which the fixed point was last found within its range
    /// ([`Transport::check_fixed_point`]), 0 before the first check.
    checked: f64,
}

/// A field of a run by its place: its batch, by its place among the run's batches (each a
/// [`Transport`]), and its lane in the batch ([`Transport::field`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldRef {
    /// The batch, by its place among the run's batches.
    pub batch: usize,
    /// The lane of the field in its batch.
    pub lane: usize,
}

/// The values of one lane of a batch on the CPU, as the observation reads them
/// ([`Transport::cpu_lane`]): the batch's rows `[cell][K]`, the plan of its phase and the lane's
/// porosity, of which its storages follow.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CpuLane<'a> {
    /// The rows `[cell][K]` of the batch.
    rows: &'a [f64],
    /// The lanes of the batch, `K`.
    lanes: usize,
    /// The lane.
    lane: usize,
    /// The plan of the batch's phase.
    pub(crate) plan: &'a PhasePlan,
    /// The lane's coefficients and boundary values.
    settings: &'a Lane,
    /// The trees as compartments, where they are.
    compartments: Option<&'a compartments::Compartments>,
}

impl CpuLane<'_> {
    /// Signed total flux density at the current state of an avascular run, in mM um/s.
    /// Each interior face contributes the same signed flux to the two neighbouring
    /// centres. The boundary faces carry the half-cell conductance from `immerse`.
    pub(crate) fn avascular_flux(&self, axis: usize) -> Vec<f32> {
        use plan::FaceKind;
        let p = self.plan;
        let lane = self.settings;
        let kind = [FaceKind::TissueX, FaceKind::TissueY, FaceKind::TissueZ][axis];
        let open = TissueCoefficients::of_lane(&p.grid, lane.porosity, lane.diffusion).open;

        let mut sum = vec![0.0; p.tissue_cells];
        for face in &p.faces {
            if face.kind == kind {
                // In an avascular grid all voxels are cells, ordered by voxel index.
                let lo = face.up.min(face.down) as usize;
                let hi = face.up.max(face.down) as usize;
                let direction = if face.up as usize == lo { 1.0 } else { -1.0 };
                let q = open * face.weight * (self.value(lo) - self.value(hi))
                    + direction * face.flow * self.value(face.up as usize);
                sum[lo] += q;
                sum[hi] += q;
            }
        }
        // Follow the order of PhasePlan::immerse, including both faces of a unit axis.
        let mut exterior = p.boundary_faces.iter();
        for (v, value) in sum.iter_mut().enumerate() {
            for (d, i) in p.grid.ijk(v).into_iter().enumerate() {
                if p.channel.is_some_and(|c| c.axis != d) {
                    continue;
                }
                for (outside, sign) in [(i == 0, 1.0), (i + 1 == p.dims[d], -1.0)] {
                    if outside {
                        let face = exterior.next().expect("bath face");
                        debug_assert_eq!(face.cell as usize, v);
                        if d == axis {
                            let outside = lane.boundaries[face.boundary as usize].inflow.at(0.0);
                            let (adv, diff) = face.solute_rates(open, outside, self.value(v));
                            *value += sign * (adv + diff);
                        }
                    }
                }
            }
        }
        let area = p.grid.voxel_um.powi(2);
        sum.into_iter().map(|q| (q / (2.0 * area)) as f32).collect()
    }

    /// The concentration of the lane at the cell `c` in mM.
    #[inline]
    pub(crate) fn value(&self, c: usize) -> f64 {
        self.rows[c * self.lanes + self.lane]
    }

    /// The concentration of the lane in the vessel piece `n` of the phase's graph in mM: that
    /// of its cell, or of its compartment where the trees are compartments.
    #[inline]
    pub(crate) fn node(&self, n: usize) -> f64 {
        let tissue = self.plan.tissue_cells;
        match self.compartments {
            Some(of) => of.node(n, self.lane, |node| self.value(tissue + node)),
            None => self.value(tissue + n),
        }
    }

    /// The storage of the cell `c` in um^3 for the lane's porosity ([`PhasePlan::storage`]).
    #[inline]
    pub(crate) fn storage(&self, c: usize) -> f64 {
        self.plan.storage(c, self.settings.porosity)
    }
}

/// A wait until the device has run the launches queued, which [`Transport::advance_with`] passes
/// to its callback.
pub type Wait<'a> = dyn Fn() -> Result<(), VoxelError> + 'a;

/// The blood of a transport's tissue cells on a CUDA device, which the cells exchange with
/// ([`Transport::device_blood`]): the device addresses of its buffers after the steps queued and
/// the field's constants. A slot is a tissue cell where its word is no node's
/// ([`device_plan::NODE`]); its storage is `porosity * tissue * volume`, its tissue fraction the
/// `float` of its word's bits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DeviceBlood {
    /// The concentration of each slot in mM, in the precision's `REAL`: the buffer of the current
    /// values, which the next step reads.
    pub u: u64,
    /// The amount of each slot in fixed point, an i64 of `1 / scale` mM um^3 (single precision
    /// alone): what the cells take the blood's amount from and write it back to.
    pub amount: u64,
    /// Where the cells book the amounts they take from the blood in fixed point (single precision
    /// alone): `transport::gpu::CONTINUITY_SLOTS` i64, a warp's sum added to one of them.
    pub exchanged: u64,
    /// The scale of the fixed point, `2^e`: an amount in mM um^3 is its units over it (1 in
    /// double).
    pub scale: f64,
    /// The transport's overflow word (single precision alone, else 0): set where an amount the
    /// cells write back leaves the fixed point's range (`transport::gpu::OVERFLOW_WORD`).
    pub overflow: u64,
    /// The word of each slot (`u32`).
    pub word: u64,
    /// The slot of each voxel (`u32`, [`plan::NONE`] where it is no cell): the flows' one map
    /// ([`device_plan::Flows::voxel_slots`]).
    pub voxel_slot: u64,
    /// The slots.
    pub slots: u64,
    /// The field's porosity.
    pub porosity: f64,
    /// The volume of a voxel in um^3.
    pub volume: f64,
    /// Whether the values are in single precision, with a fixed-point amount per slot.
    pub single: bool,
}

/// What the scale of the fixed-point amounts of a transport of `problem` on the flows `flows` with
/// the coefficients `coefficients`, the boundaries `boundaries`, the initial concentration
/// `initial` and the step `dt` follows from ([`gpu::FixedBounds::of`]): the tissue of every
/// voxel, the nodes' lumen, the flows into the cells across the boundaries (read from the device)
/// and the volume source, and the largest of the initial and the inflow concentrations.
///
/// Errors: [`VoxelError::Cuda`] where the copy of the boundary faces' flows fails.
fn fixed_bounds(
    problem: &PerfusionProblem,
    flows: &FlowsIn,
    coefficients: &TissueCoefficients,
    boundaries: &[Boundary],
    initial: f64,
    dt: f64,
) -> Result<gpu::FixedBounds, VoxelError> {
    let samples = crate::fractions::SAMPLES as u64;
    let tissue_samples: u64 = (problem.fractions.lumen_samples().par_iter())
        .map(|&m| samples - u64::from(m))
        .sum();
    let lumen: f64 = problem.graph.nodes.iter().map(|n| n.volume_um3).sum();
    let (inflows, rate) = match flows {
        FlowsIn::Single(f) => (f.boundary_flows()?, f.source.as_ref().map(|q| q.rate_per_s)),
        FlowsIn::Double(f) => (f.boundary_flows()?, f.source.as_ref().map(|q| q.rate_per_s)),
    };
    let c_max = (boundaries.iter()).fold(initial, |c, b| c.max(b.inflow.max()));
    Ok(gpu::FixedBounds::of(
        tissue_samples,
        coefficients.volume,
        coefficients.porosity,
        lumen,
        inflows,
        rate.unwrap_or(0.0),
        dt,
        c_max,
    ))
}

/// Errors: [`VoxelError::Contract`] with `message`.
fn invalid(message: String) -> VoxelError {
    VoxelError::Contract(ContractError::Invalid(message))
}

/// Refuses a partition with the trees apart ([`Partition::trees_apart`]) for the order of one
/// part with every node ([`SweepOrder::of_part`]): with the trees apart a part's order is its
/// [`TreesApart`] order.
///
/// Errors: [`VoxelError::Contract`] for a partition with the trees apart.
pub(crate) fn refuse_trees_apart(partition: &Partition) -> Result<(), VoxelError> {
    if partition.has_trees_apart() {
        return Err(invalid(
            "a partition with the trees apart: a part's order with every node in its chain \
             takes the trees in the chain; with the trees apart a part sweeps in the order of \
             the trees apart"
                .into(),
        ));
    }
    Ok(())
}

/// Checks the batch of `lanes` over `plan`: what every CPU transport of it takes
/// ([`Transport::new`], [`Transport::on_parts`]) and its emulation on partitions
/// ([`crate::partition::emulate::PartedSweep::new`]); the sinks on the threads of the rayon pool
/// it is called in.
///
/// Errors: [`VoxelError::Contract`] for no lane, lanes of another phase or advection than `plan`'s,
/// a field's lane twice, a lane with boundaries other than `plan`'s, a step that is not finite and
/// positive (as of lanes built without one), and a step at which a tissue cell's sink exceeds what
/// its in-flow carries for a lane's storages (each naming the field, [`PhasePlan::sinks_within`]).
pub(crate) fn check_batch(plan: &PhasePlan, lanes: &Lanes) -> Result<(), VoxelError> {
    let Some(first) = lanes.lanes.first() else {
        return Err(invalid(
            "a transport of a batch of no lane: a batch holds at least one".into(),
        ));
    };
    let advected = |advection: bool| match advection {
        true => "advected",
        false => "not advected",
    };
    if (lanes.phase, lanes.advection) != (plan.phase(), plan.advection()) {
        return Err(invalid(format!(
            "the lanes of field '{}' ({} phase, {}) on the plan of the {} phase, {}: a batch \
             steps on the plan of its phase and advection",
            first.field,
            lanes.phase.name(),
            advected(lanes.advection),
            plan.phase().name(),
            advected(plan.advection()),
        )));
    }
    let tags = plan.boundary_tags().len();
    for (k, lane) in lanes.lanes.iter().enumerate() {
        if lanes.lanes[..k]
            .iter()
            .any(|other| other.field == lane.field)
        {
            return Err(invalid(format!(
                "field '{}' twice in a batch: a batch holds a lane per field, found by its id",
                lane.field
            )));
        }
        plan::check_dt(&lane.field, lanes.dt)?;
        if lane.boundaries.len() != tags {
            return Err(invalid(format!(
                "field '{}' has {} boundaries, the plan of its phase {tags}: a lane of another \
                 problem",
                lane.field,
                lane.boundaries.len()
            )));
        }
    }
    // Without a volume source no cell has a sink, and no lane's storages are needed.
    if !plan.source().is_empty() {
        (lanes.lanes.iter()).try_for_each(|lane| {
            plan.sinks_within(&lane.field, &plan.storages(lane.porosity), lanes.dt)
        })?;
    }
    Ok(())
}

/// Checks the batch of `lanes` over `plan` for a transport on the CPU ([`check_batch`]), and the
/// rayon pool of `threads` threads it runs on, which checks the sinks.
///
/// Errors: those of [`check_batch`]; [`VoxelError::Contract`] for 0 threads;
/// [`VoxelError::Solver`] where the pool cannot be built.
fn cpu_pool(plan: &PhasePlan, lanes: &Lanes, threads: usize) -> Result<ThreadPool, VoxelError> {
    if threads == 0 {
        return Err(invalid(
            "a CPU device needs at least 1 thread, got 0 threads".into(),
        ));
    }
    let pool = (rayon::ThreadPoolBuilder::new().num_threads(threads).build())
        .map_err(|e| VoxelError::Solver(format!("a pool of {threads} threads: {e}")))?;
    pool.install(|| check_batch(plan, lanes))?;
    Ok(pool)
}

impl Transport {
    /// The transport of the batch of `lanes` over `plan`, the plan of their phase, on the CPU at
    /// time 0 on a rayon pool of `threads` threads, every cell of each lane at its field's
    /// initial concentration, in double precision: the reference. Each step sweeps every lane,
    /// its values `[cell][K]` side by side, and then diffuses the batch's diffusion set
    /// ([`batch::diffusion_set`]) class by class, each lane by its class's conjugate gradient
    /// ([`Diffusion`] at the lanes' step). Each lane's results are its field's alone, a batch of
    /// one lane, bit for bit.
    ///
    /// Errors: [`VoxelError::Contract`] for no lane, lanes of another phase or advection than
    /// `plan`'s (`lanes.advection != plan.advection()`), a field's lane twice, a lane of another
    /// problem, a step that is not finite and positive and a step at which a tissue cell's sink
    /// exceeds what its in-flow carries for a lane's storages, naming the field
    /// (`PhasePlan::sinks_within`), and 0 threads; [`VoxelError::Solver`] where the pool cannot be
    /// built.
    pub fn new(
        plan: Arc<PhasePlan>,
        lanes: Lanes,
        threads: usize,
    ) -> Result<Transport, VoxelError> {
        let pool = cpu_pool(&plan, &lanes, threads)?;
        let sweep = match plan.trees_apart() {
            Some(_) => pool.install(|| sweep::Sweep::apart(&plan, &lanes.lanes)),
            None => sweep::Sweep::new(&plan, &lanes.lanes),
        };
        let state = CpuState::Whole(Box::new(sweep));
        Ok(Transport::on_cpu_with(plan, lanes, pool, state))
    }

    /// [`Transport::new`] on the plan `plan` of the graph `cut` cut to the pieces of the
    /// terminals, the rest of the trees compartment equations beside the sweep
    /// ([`compartments`], [`contracts::TreeTransport::Compartments`]); `lanes` those of the
    /// whole graph. Its nodes, amounts, boundaries and totals are those of the whole graph;
    /// [`Transport::state`] and [`Transport::cells`] those of the plan.
    ///
    /// Errors: those of [`Transport::new`]; [`VoxelError::Solver`] where the flows of a tree
    /// are no network of compartments.
    pub(crate) fn with_compartments(
        plan: Arc<PhasePlan>,
        mut lanes: Lanes,
        threads: usize,
        cut: Arc<compartments::Cut>,
    ) -> Result<Transport, VoxelError> {
        let of = compartments::Compartments::new(cut, &plan, &mut lanes)?;
        let mut transport = Transport::new(plan, lanes, threads)?;
        transport.compartments = Some(Box::new(of));
        Ok(transport)
    }

    /// [`Transport::new`] with the trees in one chain with the tissue ([`PhasePlan::order`],
    /// the well links on it) whatever the plan's links: the reference the sweep with the trees
    /// apart equals bit for bit, for the tests ([`crate::testing::transport_in_one_chain`]).
    ///
    /// Errors: those of [`Transport::new`].
    pub(crate) fn in_one_chain(
        plan: Arc<PhasePlan>,
        lanes: Lanes,
        threads: usize,
    ) -> Result<Transport, VoxelError> {
        let pool = cpu_pool(&plan, &lanes, threads)?;
        let state = CpuState::Whole(Box::new(sweep::Sweep::new(&plan, &lanes.lanes)));
        Ok(Transport::on_cpu_with(plan, lanes, pool, state))
    }

    /// The transport of the batch of `lanes` over `plan` on the CPU at time 0 as
    /// [`Transport::new`], its sweep cut into the parts of `partition`: one rank per card on a
    /// host thread of its own, the ranks exchanging what crosses the cuts on a
    /// [`crate::partition::HostExchange`], each rank's blocks on it, their sweeps on a rayon pool
    /// of `threads` threads. With the trees apart ([`Partition::trees_apart`]) each pass sweeps
    /// the inflow trees' nodes, the pass before the tissue and every block's tissue, and the
    /// step's end the draining trees' nodes, where the plan takes the trees apart
    /// ([`PhasePlan::trees_apart`]); else, and for a partition with the trees in the chain, each
    /// pass sweeps the tissue and the nodes that feed it in one chain ([`Transport::sweep_order`]
    /// names which). The parts sweep the batch's lanes side by side and exchange rows of them; a
    /// pass settles when no lane of any value received changed, so a step takes the most passes
    /// of its lanes. Every result of each lane equals [`Transport::new`]'s bit for bit;
    /// [`Transport::passes`] counts the passes of its steps.
    ///
    /// Errors: those of [`Transport::new`]; [`VoxelError::Contract`] for a partition of another
    /// grid.
    pub fn on_parts(
        plan: Arc<PhasePlan>,
        lanes: Lanes,
        partition: &Partition,
        threads: usize,
    ) -> Result<Transport, VoxelError> {
        if partition.dims() != plan.dims {
            return Err(invalid(format!(
                "a partition of a grid of {:?} voxels for a plan of {:?}",
                partition.dims(),
                plan.dims
            )));
        }
        let pool = Arc::new(cpu_pool(&plan, &lanes, threads)?);
        let parts = pool.install(|| parts::Parts::new(&plan, &lanes.lanes, partition, &pool));
        let state = CpuState::Parts(Box::new(parts));
        Ok(Transport::on_cpu_with(plan, lanes, pool, state))
    }

    /// The transport of the batch of `lanes` over `plan` on the CPU at time 0 with the pool
    /// `pool` and the state `state`, and the diffusion of its diffusion set in double precision.
    fn on_cpu_with(
        plan: Arc<PhasePlan>,
        lanes: Lanes,
        pool: impl Into<Arc<ThreadPool>>,
        state: CpuState,
    ) -> Transport {
        let pool = pool.into();
        let diffusion = if plan.channel.is_some() {
            None
        } else {
            pool.install(|| BatchSteps::new(&plan, &lanes).map(Box::new))
        };
        Transport {
            compartments: None,
            dt: lanes.dt,
            depth: match state.is_apart() {
                true => plan.trees_apart().map_or(0, |a| a.order().depth()),
                false => plan.order().depth(),
            },
            courant: f64::NAN,
            cells: plan.cells(),
            dims: plan.dims,
            lanes: lanes.lanes,
            backend: Backend::Cpu {
                pool,
                state,
                plan,
                diffusion,
                ball_chunks: None,
            },
            time: 0.0,
            steps: 0,
            longest: 0.0,
            checked: 0.0,
        }
    }

    /// The transport of the batch of `lanes` through `problem`, the problem of their phase, on the
    /// flows `flows` built on a CUDA device ([`DeviceFlows::build`]), the device's operator, at
    /// time 0, in steps of the lanes' step, every cell at its field's initial concentration, in
    /// `precision`, the flows': the lane's storages and diffusive conductances computed on the
    /// device from the tissue fractions, its Courant number there as a fixed-order extremum, its
    /// arrays checked against the device's free memory before any is allocated
    /// ([`crate::cuda::memory::transport_bytes`]). A batch that is not advected steps every cell
    /// in one launch, the flows unread. A device takes a batch of one lane
    /// (`run::transport::DEVICE_RUN_LANES`).
    ///
    /// Errors: [`VoxelError::Contract`] for a batch of more than one lane, naming its fields, lanes
    /// of another phase than `problem`'s ([`PerfusionProblem::phase`]), a `precision` other than
    /// the flows', flows of another problem, a step that is not finite and positive and a step
    /// at which a tissue cell's sink exceeds what its in-flow carries (the CPU's
    /// `PhasePlan::sinks_within`, naming the field, the voxel of the first such cell, its
    /// in-flow and its source); [`VoxelError::Memory`] where the
    /// transport does not fit the device beside its flows; [`VoxelError::Cuda`] where NVRTC or the
    /// driver fail.
    pub fn on_device(
        flows: &DeviceFlows,
        problem: &PerfusionProblem,
        lanes: Lanes,
        precision: Precision,
    ) -> Result<Transport, VoxelError> {
        if lanes.lanes.len() != 1 {
            let fields: Vec<&str> = lanes.lanes.iter().map(|l| l.field.as_str()).collect();
            return Err(invalid(format!(
                "a transport on a CUDA device takes a batch of one lane, got the batch of \
                 {fields:?}"
            )));
        }
        if precision != flows.precision() {
            return Err(invalid(format!(
                "a transport in {precision:?} on flows built in {:?}: build them in the \
                 transport's precision",
                flows.precision()
            )));
        }
        let Lanes {
            lanes,
            dt,
            advection: advect,
            phase,
        } = lanes;
        let lane = lanes.into_iter().next().expect("a batch of one lane");
        if phase != problem.phase {
            return Err(invalid(format!(
                "field '{}' of the {} phase: a transport on the problem of the {} phase",
                lane.field,
                phase.name(),
                problem.phase.name()
            )));
        }
        let coefficients =
            TissueCoefficients::of_lane(&problem.grid, lane.porosity, lane.diffusion);
        let boundaries = &lane.boundaries;
        let (cells, count) = match &flows.inner {
            FlowsIn::Single(f) => (f.cells, f.boundaries),
            FlowsIn::Double(f) => (f.cells, f.boundaries),
        };
        if count != boundaries.len() {
            return Err(invalid(format!(
                "the flows on the device have {count} boundaries, the transport's problem {}",
                boundaries.len()
            )));
        }
        let dims = problem.grid.dims;
        plan::check_dt(&lane.field, dt)?;
        let initial = lane.initial;
        let bounds = fixed_bounds(
            problem,
            &flows.inner,
            &coefficients,
            boundaries,
            initial,
            dt,
        )?;
        let state: Box<dyn gpu::DeviceTransport> = match &flows.inner {
            FlowsIn::Single(f) => Box::new(gpu::Sweep::new(
                f.clone(),
                coefficients,
                advect,
                initial,
                bounds,
                &lane.field,
                dt,
            )?),
            FlowsIn::Double(f) => Box::new(gpu::Sweep::new(
                f.clone(),
                coefficients,
                advect,
                initial,
                bounds,
                &lane.field,
                dt,
            )?),
        };
        let rate = state.rate();
        if let Some((voxel, q_in, source)) = state.uncarried_sink(dt)? {
            return Err(plan::sink_error(&lane.field, dims, voxel, q_in, source, dt));
        }
        let depth = match (advect, cells) {
            (_, 0) => 0,
            (true, _) => flows.depth(),
            (false, _) => 1,
        };
        Ok(Transport {
            compartments: None,
            backend: Backend::Cuda {
                state,
                flows: flows.inner.clone(),
            },
            lanes: vec![lane],
            dt,
            depth,
            courant: dt * rate,
            cells,
            dims,
            time: 0.0,
            steps: 0,
            longest: 0.0,
            checked: 0.0,
        })
    }

    /// Advances the transport to the time `t_end` s, in steps of its step and the rest up to it:
    /// a rest of at most a step in one step, a rest of one to two steps in two equal steps (no
    /// sliver of a step, and no step above its step).
    ///
    /// Errors: [`VoxelError::Contract`] for a `t_end` that is not finite or before the time;
    /// [`VoxelError::Cuda`] where a copy or a launch on a CUDA device fails,
    /// [`VoxelError::Diffusion`] where a step's implicit diffusion does not reach its tolerance
    /// ([`VoxelError::FixedPoint`] in single precision on a CUDA device where an amount left the
    /// fixed point's range before it, as [`Transport::check_fixed_point`] names it), and
    /// [`VoxelError::Passes`] where a step of a partitioned sweep does not settle (the time then
    /// stays where it was, the state is undefined).
    pub fn advance(&mut self, t_end: f64) -> Result<(), VoxelError> {
        self.advance_with(t_end, |_, _, _| Ok(()))
    }

    /// [`Transport::advance`], calling `each` after each step with the time it reached in s, the
    /// steps taken since time 0 and a function that waits until the device has run them. On a
    /// CUDA device `each` comes once the step's launches are queued: a field that does not
    /// diffuse runs a few steps behind at most, one that diffuses waits for the device in each
    /// step, as the host reads its solve's dot products about twice an iteration. A caller that
    /// reports the wall time a step took waits first (on the CPU the step has run).
    ///
    /// Errors: those of [`Transport::advance`], and those of `each` and of the wait.
    pub fn advance_with(
        &mut self,
        t_end: f64,
        mut each: impl FnMut(f64, u64, &Wait<'_>) -> Result<(), VoxelError> + Send,
    ) -> Result<(), VoxelError> {
        if !(t_end.is_finite() && t_end >= self.time) {
            return Err(invalid(format!(
                "the transport advances to a finite time not before its time {} s, got {t_end} s",
                self.time
            )));
        }
        let (dt, start) = (self.dt, self.time);
        let lanes = &mut self.lanes;
        let mut compartments = self.compartments.as_deref_mut();
        let (steps, longest) = (&mut self.steps, &mut self.longest);
        let mut count = |t: f64, h: f64, wait: &Wait<'_>| {
            *steps += 1;
            *longest = longest.max(h);
            each(t + h, *steps, wait)
        };
        match &mut self.backend {
            Backend::Cpu {
                pool,
                state,
                plan,
                diffusion,
                ball_chunks,
                ..
            } => steps_to(start, t_end, dt, |t, h| {
                let chunks = ball_chunks.as_mut();
                let diffusion = diffusion.as_deref_mut();
                if let Some(of) = compartments.as_deref_mut() {
                    pool.install(|| of.before(lanes, t, h))?;
                }
                state.step(pool, plan, lanes, diffusion, chunks, t, h)?;
                if let Some(of) = compartments.as_deref_mut() {
                    pool.install(|| of.after(|k| state.totals(plan, k), t, h))?;
                }
                count(t, h, &|| Ok(()))
            })?,
            Backend::Cuda { state, .. } => {
                let (lane, checked) = (&lanes[0], self.checked);
                steps_to(start, t_end, dt, |t, h| {
                    match state.step(&lane.boundaries, t, h) {
                        // A diffusion broken by an amount past the fixed point's range (a value
                        // gone NaN or past the scale) names that range, its cause.
                        Err(VoxelError::Diffusion { .. }) if state.fixed_overflow()? => {
                            return Err(VoxelError::FixedPoint {
                                field: lane.field.clone(),
                                from: checked,
                                to: t + h,
                                c_max: state.concentration_bound().unwrap_or(f64::NAN),
                            });
                        }
                        other => other?,
                    }
                    count(t, h, &|| state.synchronize())
                })?
            }
        }
        self.time = t_end;
        Ok(())
    }

    /// Waits until the steps queued have run: on a CUDA device, which runs them behind the host;
    /// nothing on the CPU, whose steps have run when they return.
    ///
    /// Errors: [`VoxelError::Cuda`] where a step queued on the device failed.
    pub(crate) fn synchronize(&self) -> Result<(), VoxelError> {
        match &self.backend {
            Backend::Cpu { .. } => Ok(()),
            Backend::Cuda { state, .. } => state.synchronize(),
        }
    }

    /// The time in s.
    pub fn time(&self) -> f64 {
        self.time
    }

    /// The number of steps taken since time 0.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// The free device memory in bytes the driver gave up for the graph of the step (its capture,
    /// instantiation and upload), measured as it was built; `None` on the CPU.
    pub fn graph_memory(&self) -> Option<u64> {
        match &self.backend {
            Backend::Cpu { .. } => None,
            Backend::Cuda { state, .. } => Some(state.graph_memory()),
        }
    }

    /// The longest step taken since time 0 in s, at most the step; 0 before the first.
    pub fn longest_step(&self) -> f64 {
        self.longest
    }

    /// The passes of the steps so far: of a sweep cut into the parts of a partition
    /// ([`Transport::on_parts`]), the fewest, the mean and the most of a step until no value
    /// received across a cut changed; 1 each for a sweep of the whole grid, on the CPU or a CUDA
    /// device.
    pub fn passes(&self) -> PassStats {
        match &self.backend {
            Backend::Cpu { state, .. } => state.passes(),
            Backend::Cuda { .. } => ONE_PASS,
        }
    }

    /// Whether the sweep is cut into the parts of a partition ([`Transport::on_parts`]).
    pub fn is_parted(&self) -> bool {
        matches!(
            &self.backend,
            Backend::Cpu {
                state: CpuState::Parts(_),
                ..
            }
        )
    }

    /// The plan of the batch's phase on the CPU, `None` on a CUDA device, whose flows are on the
    /// device.
    pub fn plan(&self) -> Option<&PhasePlan> {
        match &self.backend {
            Backend::Cpu { plan, .. } => Some(plan),
            Backend::Cuda { .. } => None,
        }
    }

    /// The lanes of the batch, `K`: its fields, each read by its lane `0..K`.
    pub fn lanes(&self) -> usize {
        self.lanes.len()
    }

    /// The id of the field of lane `k`.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn field(&self, k: usize) -> &str {
        &self.lane(k).field
    }

    /// The lane of the field `field`, `None` where the batch has none.
    pub fn lane_of(&self, field: &str) -> Option<usize> {
        self.lanes.iter().position(|lane| lane.field == field)
    }

    /// The porosity of lane `k`: the share of the tissue its field lives in.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub(crate) fn lane_porosity(&self, k: usize) -> f64 {
        self.lane(k).porosity
    }

    /// The lane `k`: its field's id and constants.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    fn lane(&self, k: usize) -> &Lane {
        let lanes = self.lanes.len();
        assert!(k < lanes, "lane {k} of a batch of {lanes} lanes");
        &self.lanes[k]
    }

    /// On the CPU the values of lane `k` as the observation reads them ([`CpuLane`]); `None` on a
    /// CUDA device.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub(crate) fn cpu_lane(&self, k: usize) -> Option<CpuLane<'_>> {
        match &self.backend {
            Backend::Cpu { state, plan, .. } => Some(CpuLane {
                rows: state.rows(),
                lanes: state.lanes(),
                lane: k,
                plan,
                settings: self.lane(k),
                compartments: self.compartments.as_deref(),
            }),
            Backend::Cuda { .. } => None,
        }
    }

    /// On the CPU the plan of the batch's phase, which the cells coupled to its lanes share;
    /// `None` on a CUDA device.
    pub(crate) fn cpu_plan(&self) -> Option<&Arc<PhasePlan>> {
        match &self.backend {
            Backend::Cpu { plan, .. } => Some(plan),
            Backend::Cuda { .. } => None,
        }
    }

    /// On the CPU the rows `[cell][K]` of the tissue cells (the first cells, in the order of their
    /// voxels) in mM and the lanes `K`, for the cells to exchange with: cut into parts, they reach
    /// the parts before the next step; `None` on a CUDA device, whose
    /// [`Transport::device_blood`] they take.
    pub(crate) fn tissue_rows_mut(&mut self) -> Option<(&mut [f64], usize)> {
        match &mut self.backend {
            Backend::Cpu { state, plan, .. } => {
                let lanes = state.lanes();
                Some((&mut state.rows_mut()[..plan.tissue_cells * lanes], lanes))
            }
            Backend::Cuda { .. } => None,
        }
    }

    /// On a CUDA device the blood of the tissue cells and the nodes after the steps queued
    /// ([`DeviceBlood`]) and the flows, of the batch's one lane
    /// ([`Transport::on_device`]); `None` on the CPU.
    pub(crate) fn device_blood(&self) -> Option<(DeviceBlood, &FlowsIn)> {
        match &self.backend {
            Backend::Cpu { .. } => None,
            Backend::Cuda { state, flows } => Some((state.blood(), flows)),
        }
    }

    /// The step in s.
    pub fn dt(&self) -> f64 {
        self.dt
    }

    /// The implicit diffusion of lane `k` in the steps so far ([`DiffusionTally`]): its class,
    /// the method, its diffusion number, its preconditioner, its iterations and its floor; `None`
    /// where its field does not diffuse (outside the batch's diffusion set,
    /// [`batch::diffusion_set`]).
    ///
    /// Errors: [`VoxelError::Cuda`] where a copy from the device fails.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn diffusion(&self, k: usize) -> Result<Option<DiffusionTally>, VoxelError> {
        self.lane(k);
        match &self.backend {
            Backend::Cpu { plan, .. } if plan.channel.is_some() => {
                let lane = &self.lanes[k];
                let set = self.diffusion_set()?;
                let Some(class) = set.classes.iter().position(|c| c.lanes.contains(&k)) else {
                    return Ok(None);
                };
                let max = plan
                    .diffusive_conductances(lane)
                    .into_iter()
                    .fold(0.0, f64::max);
                Ok(Some(DiffusionTally {
                    class,
                    method: DiffusionMethod::DirectionalImplicit,
                    kappa: self.dt * max / plan.storage(0, lane.porosity),
                    preconditioner: Preconditioner::None,
                    steps: self.steps,
                    max_iterations: 0,
                    mean_iterations: 0.0,
                    restarts: 0,
                    floored: 0,
                    floored_amount: 0.0,
                }))
            }
            Backend::Cpu { diffusion, .. } => Ok(diffusion.as_ref().and_then(|d| d.tally(k))),
            Backend::Cuda { state, .. } => state.diffusion(),
        }
    }

    /// The diffusion set of the batch ([`batch::diffusion_set`]): its lanes that diffuse and their
    /// classes. On a CUDA device the batch's one lane where it diffuses, a class of its own.
    ///
    /// Errors: [`VoxelError::Cuda`] where a copy from the device fails.
    pub fn diffusion_set(&self) -> Result<DiffusionSet, VoxelError> {
        let set = match &self.backend {
            Backend::Cpu { plan, .. } if plan.channel.is_some() => Some(batch::diffusion_set(
                plan,
                &Lanes {
                    lanes: self.lanes.clone(),
                    dt: self.dt,
                    advection: true,
                    phase: plan.phase,
                },
            )),
            Backend::Cpu { diffusion, .. } => diffusion.as_ref().map(|d| d.set().clone()),
            Backend::Cuda { state, .. } => state.diffusion()?.map(|_| {
                let lane = &self.lanes[0];
                DiffusionSet {
                    lanes: vec![0],
                    classes: vec![batch::DiffusionClass {
                        porosity: lane.porosity,
                        diffusion: lane.diffusion,
                        lanes: 0..1,
                    }],
                }
            }),
        };
        Ok(set.unwrap_or(DiffusionSet {
            lanes: Vec::new(),
            classes: Vec::new(),
        }))
    }

    /// The lanes of a tile of the sweep, the lanes one chain takes together: every lane of the
    /// batch on the CPU, the one lane on a CUDA device.
    pub fn tile(&self) -> usize {
        self.lanes.len()
    }

    /// The lanes of the batch's largest tile of the implicit diffusion
    /// ([`batch::tiles`]), the lanes one solve takes together; 0 where no lane diffuses.
    ///
    /// Errors: [`VoxelError::Cuda`] where a copy from the device fails.
    pub fn diffusion_tile(&self) -> Result<usize, VoxelError> {
        match &self.backend {
            Backend::Cpu { plan, .. } if plan.channel.is_some() => {
                Ok(usize::from(!self.diffusion_set()?.lanes.is_empty()))
            }
            Backend::Cpu { diffusion, .. } => {
                Ok(diffusion.as_ref().map_or(0, |d| d.largest_tile()))
            }
            Backend::Cuda { state, .. } => Ok(usize::from(state.diffusion()?.is_some())),
        }
    }

    /// The number of wavefronts of the sweep (one where the field is not advected, a single
    /// launch on a CUDA device): with the trees apart the inflow trees', the tissue's and the
    /// draining trees' together ([`crate::transport::TreesApart`]).
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// How the sweep orders the trees' nodes and the tissue: the trees apart where its plan takes
    /// them apart (on the CPU [`PhasePlan::trees_apart`], on a CUDA device
    /// [`DeviceFlows::apart`], each from the same flows), else the one chain.
    pub fn sweep_order(&self) -> contracts::VoxelSweepOrder {
        let apart = match &self.backend {
            Backend::Cpu { state, .. } => state.is_apart(),
            Backend::Cuda { flows, .. } => flows.apart().is_some(),
        };
        match apart {
            true => contracts::VoxelSweepOrder::TreesApart,
            false => contracts::VoxelSweepOrder::Chain,
        }
    }

    /// Opens the exchange of the blood on a CUDA device for a launch of the cells
    /// ([`gpu::DeviceTransport::open_exchange`]); nothing on the CPU.
    ///
    /// Errors: [`VoxelError::Contract`] where the cells launched since the transport's last step.
    pub(crate) fn open_exchange(&mut self) -> Result<(), VoxelError> {
        match &mut self.backend {
            Backend::Cpu { .. } => Ok(()),
            Backend::Cuda { state, .. } => state.open_exchange(),
        }
    }

    /// The way the sweep comes by the well links: on the CPU its plan's
    /// ([`PhasePlan::well_links`]), on a CUDA device its flows' ([`DeviceFlows::well_links`]);
    /// `None` without wells.
    pub fn well_links(&self) -> Option<contracts::VoxelWellLinks> {
        match &self.backend {
            Backend::Cpu { plan, .. } => plan.well_links(),
            Backend::Cuda { flows, .. } => flows.well_links(),
        }
    }

    /// The Courant number of the step of lane `k` ([`PhasePlan::courant`], the greatest rate
    /// `q_in / S` of its storages times the step): on a CUDA device of the flows it holds, in its
    /// precision.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn courant(&self, k: usize) -> f64 {
        let porosity = self.lane(k).porosity;
        match &self.backend {
            Backend::Cpu { plan, pool, .. } => pool.install(|| plan.courant(porosity, self.dt)),
            Backend::Cuda { .. } => self.courant,
        }
    }

    /// The number of cells: the tissue cells, then the nodes.
    pub fn cells(&self) -> usize {
        self.cells
    }

    /// The number of voxels of the grid.
    pub(crate) fn voxels(&self) -> usize {
        match &self.backend {
            Backend::Cpu { plan, .. } => plan.voxel_cell.len(),
            Backend::Cuda { flows, .. } => flows.voxels(),
        }
    }

    /// The boundaries of lane `k`, in the order of its [`BoundaryTotals`]
    /// ([`Lane::boundaries`]): the plan's, each with the inflow of the lane's field.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn boundaries(&self, k: usize) -> &[Boundary] {
        match &self.compartments {
            Some(of) => of.boundaries(self.lane_index(k)),
            None => &self.lane(k).boundaries,
        }
    }

    /// `k`, a lane of the batch.
    fn lane_index(&self, k: usize) -> usize {
        self.lane(k);
        k
    }

    /// The concentration of each voxel's blood of lane `k` in mM ([`crate::Grid::index`]
    /// order), `f32::NAN` outside the blood compartment (a held voxel, a voxel without tissue)
    /// and where a value is NaN.
    ///
    /// Errors: those of [`Transport::state`].
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn tissue(&self, k: usize) -> Result<Vec<f32>, VoxelError> {
        self.lane(k);
        match &self.backend {
            Backend::Cpu {
                state, plan, pool, ..
            } => Ok(pool.install(|| voxel_values(state.lane_reader(k), plan))),
            Backend::Cuda { state, .. } => state.tissue(),
        }
    }

    /// The levels of the multiscale image of the field of lane `k` now, from level `first` to
    /// the coarsest ([`crate::store::OutputPlan::first`]), as the store writes them
    /// ([`crate::store::Store::write_field_levels`]): level 0 the concentration of each voxel's
    /// blood ([`Transport::tissue`]), each coarser level the mean of its blocks weighted by their
    /// blood volume fractions `porosity * tissue`, the bits of [`multiscale::coarse_levels`]. On
    /// the CPU they are made on its pool before this returns ([`multiscale::levels_from`]). On a
    /// CUDA device they are made on the device's stream after the steps queued and
    /// copied to one of [`PINNED_BUFFERS`] page-locked host buffers on a stream of their own,
    /// while the steps after go on; this waits only while every buffer holds levels not yet read
    /// ([`PendingLevels::wait`]).
    ///
    /// Errors: [`VoxelError::Cuda`] where a launch, the copy or a host buffer's allocation fails
    /// on a CUDA device.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch, and where `first` is past the coarsest level.
    pub fn field_levels(&mut self, k: usize, first: usize) -> Result<PendingLevels, VoxelError> {
        let porosity = self.lane(k).porosity;
        let dims = contracts::level_dims(self.dims);
        assert!(
            first < dims.len(),
            "first level {first} of an image of {} levels",
            dims.len()
        );
        match &mut self.backend {
            Backend::Cpu {
                pool, state, plan, ..
            } => Ok(PendingLevels::ready(
                first,
                pool.install(|| {
                    let values = voxel_values(state.lane_reader(k), plan);
                    let share = ImageSource::Field
                        .weight()
                        .share(porosity, 1.0 - porosity, 0.0);
                    let share = share.expect("a field is weighed by its blood");
                    let weights: Vec<f32> = (plan.fractions.lumen_samples().par_iter())
                        .map(|&m| multiscale::image_weight(share, tissue_of(m)))
                        .collect();
                    multiscale::levels_from(&dims, values, Some(&weights), first)
                }),
            )),
            Backend::Cuda { state, .. } => state.field_levels(first),
        }
    }

    /// The concentration of each node's lumen of lane `k` in mM, in the order of the graph's
    /// nodes.
    ///
    /// Errors: those of [`Transport::state`].
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn nodes(&self, k: usize) -> Result<Vec<f32>, VoxelError> {
        self.lane(k);
        match &self.backend {
            Backend::Cpu { state, plan, .. } => {
                let lanes = self.lanes.len();
                let rows = &state.rows()[plan.tissue_cells * lanes..];
                Ok(match &self.compartments {
                    Some(of) => (0..of.nodes())
                        .map(|n| of.node(n, k, |node| rows[node * lanes + k]) as f32)
                        .collect(),
                    None => rows.chunks(lanes).map(|row| row[k] as f32).collect(),
                })
            }
            Backend::Cuda { state, .. } => state.nodes(),
        }
    }

    /// The concentration of each cell of lane `k` in mM, in double: the tissue cells in the
    /// order of their voxels, then the nodes ([`PhasePlan::cells`]); from a CUDA device its
    /// values in the precision it runs in.
    ///
    /// Errors: [`VoxelError::Cuda`] where the copy from a CUDA device fails.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn state(&self, k: usize) -> Result<Vec<f64>, VoxelError> {
        self.lane(k);
        match &self.backend {
            Backend::Cpu { state, pool, .. } => Ok(pool.install(|| state.lane(k))),
            Backend::Cuda { state, .. } => state.state(),
        }
    }

    /// The remainder of each cell's amount over its storage times its concentration in mM um^3,
    /// in the order of [`Transport::state`]: in single precision on a CUDA device its amount in
    /// fixed point less `S u` (its storage in double), so that its amount is its storage times its
    /// concentration plus its remainder; 0 for each in double precision, on the CPU as on a
    /// device. Of a transport of one lane, as every device's until it takes a batch's lanes.
    ///
    /// Errors: [`VoxelError::Cuda`] where a copy from a CUDA device fails.
    ///
    /// For the tests alone (a voxel's conserved pool checked from outside), not part of the
    /// crate's API.
    #[doc(hidden)]
    pub fn remainders(&self) -> Result<Vec<f64>, VoxelError> {
        match &self.backend {
            Backend::Cpu { .. } => Ok(vec![0.0; self.cells]),
            Backend::Cuda { state, .. } => state.remainders(),
        }
    }

    /// Sets the concentration of each cell of lane `k` to `values` in mM, in the order of
    /// [`Transport::state`], the other lanes untouched; on a CUDA device rounded to the
    /// precision it runs in.
    ///
    /// Errors: [`VoxelError::Contract`] for a length other than the cells' and a value that is
    /// not finite and `>= 0`, naming the field; [`VoxelError::Cuda`] where the copy to a CUDA
    /// device fails.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn set_state(&mut self, k: usize, values: &[f64]) -> Result<(), VoxelError> {
        let field = &self.lane(k).field;
        if values.len() != self.cells {
            return Err(invalid(format!(
                "the state of field '{field}' has a concentration per cell, {}, got {}",
                self.cells,
                values.len()
            )));
        }
        if let Some((c, u)) =
            (values.iter().enumerate()).find(|(_, u)| !(u.is_finite() && **u >= 0.0))
        {
            return Err(invalid(format!(
                "a concentration of field '{field}' must be finite and >= 0, got {u} at cell {c}"
            )));
        }
        match &mut self.backend {
            Backend::Cpu { state, pool, .. } => pool.install(|| state.set_lane(k, values)),
            Backend::Cuda { state, .. } => state.set_state(values)?,
        }
        Ok(())
    }

    /// The amounts of lane `k` in the tissue's share of its field's phase and in the lumen.
    ///
    /// Errors: [`VoxelError::Cuda`] where a launch or a copy on a CUDA device fails.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn amounts(&self, k: usize) -> Result<Amounts, VoxelError> {
        let porosity = self.lane(k).porosity;
        let (tissue, lumen) = match &self.backend {
            Backend::Cpu {
                pool, state, plan, ..
            } => pool.install(|| sweep::amounts(plan, porosity, state.lane_reader(k))),
            Backend::Cuda { state, .. } => state.amounts()?,
        };
        let lumen = match &self.compartments {
            Some(of) => lumen + of.lumen(k),
            None => lumen,
        };
        Ok(Amounts { tissue, lumen })
    }

    /// The balance residual of lane `k` in the units of the fixed-point amounts of single
    /// precision on a CUDA device: `amount(t) - amount(0) - inflow + outflow - continuity -
    /// exchanged`, every term an integer sum, so exactly 0 where the step books what it moves;
    /// `None` in double and on the CPU, whose amounts are floating-point sums.
    ///
    /// Errors: [`VoxelError::Cuda`] where a launch or a copy on a CUDA device fails.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn fixed_balance(&self, k: usize) -> Result<Option<i128>, VoxelError> {
        self.lane(k);
        match &self.backend {
            Backend::Cpu { .. } => Ok(None),
            Backend::Cuda { state, .. } => state.fixed_balance(),
        }
    }

    /// Solves the diffusion of the steps from the next on by the test's method `method` in place
    /// of the engine's, for the tests ([`crate::testing::with_diffusion_method`]); nothing where
    /// nothing diffuses. The tally still names the engine's method and preconditioner.
    ///
    /// # Panics
    ///
    /// For a transport on a CUDA device, whose diffusion takes no other method.
    pub(crate) fn set_diffusion_method(&mut self, method: TestDiffusion) {
        match &mut self.backend {
            Backend::Cpu { diffusion, .. } => {
                if let Some(diffusion) = diffusion {
                    diffusion.set_test_method(method);
                }
            }
            Backend::Cuda { .. } => panic!("a test's diffusion method on a CUDA device"),
        }
    }

    /// Makes each step's diffusion in double restart its conjugate gradient once, at its first
    /// convergence, on the CPU and on a CUDA device alike, for the tests
    /// ([`crate::testing::restart_the_diffusion_once_a_step`]); nothing where nothing diffuses.
    pub(crate) fn restart_the_diffusion_once_a_step(&mut self) {
        match &mut self.backend {
            Backend::Cpu { diffusion, .. } => {
                if let Some(diffusion) = diffusion {
                    diffusion.restart_once_a_step();
                }
            }
            Backend::Cuda { state, .. } => state.restart_once_a_step(),
        }
    }

    /// On a CUDA device the graph of a step dropped, as flows without cells have none, for the
    /// tests ([`crate::testing::drop_step_graph`]); nothing on the CPU.
    pub(crate) fn drop_step_graph(&mut self) {
        if let Backend::Cuda { state, .. } = &mut self.backend {
            state.drop_graph();
        }
    }

    /// Checks that the fixed-point amounts of single precision on a CUDA device stayed within
    /// their range since time 0 (`transport::gpu::OVERFLOW_WORD`, read from the device): a run
    /// checks at every stop, its output times and its end among them. Nothing to check in double
    /// and on the CPU.
    ///
    /// Errors: [`VoxelError::FixedPoint`] where an amount left the range, naming the field of
    /// the first lane out of it, the time of the last check and the time now, and the largest
    /// concentration the scale holds; [`VoxelError::Cuda`] where the copy fails.
    pub fn check_fixed_point(&mut self) -> Result<(), VoxelError> {
        let Backend::Cuda { state, .. } = &self.backend else {
            return Ok(());
        };
        if state.fixed_overflow()? {
            return Err(VoxelError::FixedPoint {
                field: self.lanes[0].field.clone(),
                from: self.checked,
                to: self.time,
                c_max: state.concentration_bound().unwrap_or(f64::NAN),
            });
        }
        self.checked = self.time;
        Ok(())
    }

    /// The largest concentration in mM the scale of the fixed-point amounts holds in single
    /// precision on a CUDA device (1 mM for a field whose initial and inflow concentrations are
    /// 0), of a transport of one lane, as every device's until it takes a batch's lanes; `None`
    /// in double and on the CPU.
    pub(crate) fn concentration_bound(&self) -> Option<f64> {
        match &self.backend {
            Backend::Cpu { .. } => None,
            Backend::Cuda { state, .. } => state.concentration_bound(),
        }
    }

    /// In single precision on a CUDA device the scale of the fixed-point amounts of lane `k` set
    /// for the concentrations up to `c_max` mM, before the first step: for a field the cells
    /// feed, whose concentrations no initial or inflow value bounds ([`crate::cells::Cells::new`]);
    /// nothing in double and on the CPU.
    ///
    /// Errors: [`VoxelError::Contract`] after the first step, and where the scale refuses `c_max`
    /// (its exponent out of its range); [`VoxelError::Cuda`] where a copy or a launch fails.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub(crate) fn bound_concentrations(&mut self, k: usize, c_max: f64) -> Result<(), VoxelError> {
        let field = &self.lane(k).field;
        if self.steps > 0 {
            return Err(invalid(format!(
                "the scale of field '{field}' is set before its first step, at {} steps",
                self.steps
            )));
        }
        match &mut self.backend {
            Backend::Cpu { .. } => Ok(()),
            Backend::Cuda { state, .. } => state.bound_concentrations(c_max),
        }
    }

    /// In single precision on a CUDA device the total of every slot of the continuity's amounts set
    /// to `units` and the base of the balance moved with them, as if a long run had booked so much,
    /// for the tests of long runs ([`crate::testing::preload_continuity`]); nothing otherwise.
    ///
    /// Errors: [`VoxelError::Cuda`] where the copy fails.
    pub(crate) fn preload_continuity(&mut self, units: i64) -> Result<(), VoxelError> {
        match &mut self.backend {
            Backend::Cpu { .. } => Ok(()),
            Backend::Cuda { state, .. } => state.preload_continuity(units),
        }
    }

    /// On a CUDA device the value of the first tissue cell set to NaN, its amount kept, past the
    /// checks of [`Transport::set_state`], for the tests ([`crate::testing::poison_a_value`]);
    /// nothing on the CPU.
    ///
    /// Errors: [`VoxelError::Cuda`] where the copy fails.
    pub(crate) fn poison_a_value(&mut self) -> Result<(), VoxelError> {
        match &mut self.backend {
            Backend::Cpu { .. } => Ok(()),
            Backend::Cuda { state, .. } => state.poison_a_value(),
        }
    }

    /// In single precision on a CUDA device the exponent `e` of the fixed point and each cell's
    /// amount in it, in the order of [`Transport::state`], for the tests
    /// ([`crate::testing::fixed_amounts`]); `None` in double and on the CPU.
    ///
    /// Errors: [`VoxelError::Cuda`] where the copy fails.
    pub(crate) fn fixed_amounts(&self) -> Result<Option<(i32, Vec<i64>)>, VoxelError> {
        match &self.backend {
            Backend::Cpu { .. } => Ok(None),
            Backend::Cuda { state, .. } => state.fixed_amounts(),
        }
    }

    /// The rate `q_in / S` of each cell of lane `k` in 1/s, whose greatest times the step is the
    /// Courant number ([`Transport::courant`]), for the tests ([`crate::testing::sweep_rates`]):
    /// on the CPU from the plan's in-flows ([`PhasePlan::in_flows`]) and the lane's storages,
    /// the in-flows 0 where the field is not advected (its plan carries no flows,
    /// [`PhasePlan::new`]); on a CUDA device 0 there too, as its kernel does not read the flows
    /// of a field that is not advected.
    ///
    /// Errors: [`VoxelError::Cuda`] where a launch or a copy on a CUDA device fails.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub(crate) fn rates(&self, k: usize) -> Result<Vec<f64>, VoxelError> {
        let porosity = self.lane(k).porosity;
        match &self.backend {
            Backend::Cpu { pool, plan, .. } => Ok(pool.install(|| plan.rates(porosity))),
            Backend::Cuda { state, .. } => state.rates(),
        }
    }

    /// Keeps the balls' sums of each step's sweep from the next step on, before its diffusion
    /// moves the values they are taken from, for the tests ([`Transport::ball_chunk_sums`]): on
    /// the CPU; a CUDA device keeps its tasks' sums anyway.
    pub(crate) fn keep_ball_chunk_sums(&mut self) {
        if let Backend::Cpu { ball_chunks, .. } = &mut self.backend {
            ball_chunks.get_or_insert_with(Vec::new);
        }
    }

    /// The sums of the in-flows into each ball's node from one of its wells and of their terms
    /// `q u'` of lane `k` per 32 rows of the well's box in the last step, by well and chunk, for
    /// the tests ([`crate::testing::sweep_ball_chunks`]): a CUDA device's tasks' sums as it holds
    /// them, on the CPU from the sweep's values of the step ([`sweep::ball_chunk_sums`]), kept
    /// since [`Transport::keep_ball_chunk_sums`]; of the nodes some ball's link flows into.
    ///
    /// Errors: [`VoxelError::Cuda`] where a copy on a CUDA device fails;
    /// [`VoxelError::Contract`] on the CPU where its sums were not kept before the step.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub(crate) fn ball_chunk_sums(&self, k: usize) -> Result<BallChunkSums, VoxelError> {
        self.lane(k);
        match &self.backend {
            Backend::Cpu { ball_chunks, .. } => match ball_chunks {
                Some(lanes) => Ok(lanes.get(k).cloned().unwrap_or_default()),
                None => Err(invalid(
                    "the CPU keeps the balls' sums of its sweep from the call of \
                     keep_ball_chunk_sums on"
                        .into(),
                )),
            },
            Backend::Cuda { state, .. } => state.ball_chunk_sums(),
        }
    }

    /// The sweep's sums of lane `k` per part before they are combined, for the tests
    /// ([`crate::testing::sweep_parts`]).
    ///
    /// Errors: [`VoxelError::Cuda`] where a launch or a copy on a CUDA device fails.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub(crate) fn sum_parts(&self, k: usize) -> Result<SumParts, VoxelError> {
        let porosity = self.lane(k).porosity;
        match &self.backend {
            Backend::Cpu {
                pool, state, plan, ..
            } => Ok(SumParts {
                amounts: pool.install(|| sweep::amount_parts(plan, porosity, state.lane_reader(k))),
                continuity: state.continuity_parts(k),
            }),
            Backend::Cuda { state, .. } => state.sum_parts(),
        }
    }

    /// The amounts of lane `k` that entered and left through each boundary since time 0, and
    /// the amount the compensation of the continuity residual added.
    ///
    /// Blood that enters at an inflow root or held voxel (an arterial or portal root or bead, a
    /// lobule's portal vein) carries the inflow concentration of its tag; at an outflow (a venous
    /// root or bead, a central vein: backflow), 0 unless the study gives the tag one. Blood that
    /// leaves carries the concentration of the cell it leaves. The held links of an inflow also
    /// diffuse towards the inflow concentration (a Dirichlet boundary, as the finite elements'
    /// beads); those of an outflow do not (the finite elements' natural condition), and roots do
    /// not. The sweep books each face using the same prescribed concentration as transport
    /// (end value or step mean) or the exiting cell's new value. Diffusion books the flux at the
    /// step's end ([`Diffusion`]) by its sign: a field diffusing back into an inflow's held voxel
    /// leaves through it.
    ///
    /// Errors: [`VoxelError::Cuda`] where a copy from a CUDA device fails.
    ///
    /// # Panics
    ///
    /// Where `k` is no lane of the batch.
    pub fn boundary(&self, k: usize) -> Result<BoundaryTotals, VoxelError> {
        self.lane(k);
        let (inflow, outflow, continuity) = match &self.backend {
            Backend::Cpu {
                state,
                plan,
                diffusion,
                ..
            } => {
                let (mut inflow, mut outflow) = state.totals(plan, k);
                if let Some(diffusion) = diffusion {
                    diffusion.add_totals(k, &mut inflow, &mut outflow);
                }
                let continuity = sweep::continuity(&state.continuity_parts(k));
                match &self.compartments {
                    Some(of) => {
                        let (inflow, outflow) = of.totals(k, &inflow, &outflow);
                        (inflow, outflow, continuity + of.continuity(k))
                    }
                    None => (inflow, outflow, continuity),
                }
            }
            Backend::Cuda { state, .. } => state.totals()?,
        };
        Ok(BoundaryTotals {
            inflow,
            outflow,
            continuity,
        })
    }
}

/// The concentration of each voxel's blood of a lane of `plan`'s cells, `value(c)` the lane's
/// value of the cell `c` on the CPU, `f32::NAN`
/// where the voxel is no cell or its value is NaN ([`as_value`]), on the threads of the rayon
/// pool it is called in.
fn voxel_values(value: impl Fn(usize) -> f64 + Sync, plan: &PhasePlan) -> Vec<f32> {
    (plan.voxel_cell.par_iter())
        .map(|&c| {
            if c == NONE {
                f32::NAN
            } else {
                as_value(value(c as usize))
            }
        })
        .collect()
}

/// A concentration `u` as a `float` of the store, `f32::NAN`'s bits where it is NaN (the bits a
/// conversion keeps are the CPU's or the device's own): a state that diverged has the same bits
/// on either.
pub(crate) fn as_value(u: f64) -> f32 {
    let value = u as f32;
    if value.is_nan() { f32::NAN } else { value }
}

/// Calls `step(t, h)` for each step from `start` to `t_end` in steps of `dt`, and the rest up to
/// it: a rest of at most a step (up to a relative 1e-9) in one step, a rest of one to two steps
/// in two equal steps.
///
/// Errors: the first error of `step`.
fn steps_to(
    start: f64,
    t_end: f64,
    dt: f64,
    mut step: impl FnMut(f64, f64) -> Result<(), VoxelError>,
) -> Result<(), VoxelError> {
    let mut k = 0u64;
    loop {
        let t = start + k as f64 * dt;
        let rest = t_end - t;
        if rest <= 0.0 {
            return Ok(());
        }
        // A relative tolerance, like `stops`: `start + k dt` is rounded, and a rest of
        // `dt (1 + 1e-15)` is one step.
        if rest <= dt * (1.0 + 1e-9) {
            return step(t, rest.min(dt));
        }
        if rest < 2.0 * dt {
            // Halves below `dt`: `rest / 2` is exact.
            let half = 0.5 * rest;
            step(t, half)?;
            return step(t + half, half);
        }
        step(t, dt)?;
        k += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::steps_to;

    #[test]
    fn a_step_that_is_not_exactly_representable_takes_no_extra_steps() {
        // 0.1 s to curve stops every second: `start + k dt` rounds below the stop in some
        // seconds, and a rest of `dt (1 + 1e-15)` is still one step: 300 s take 3000 steps, none
        // above dt or below dt / 2.
        let dt = 0.1;
        let mut steps = Vec::new();
        for second in 0..300 {
            let (start, end) = (f64::from(second), f64::from(second + 1));
            steps_to(start, end, dt, |_, h| {
                steps.push(h);
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(steps.len(), 3000);
        assert!(steps.iter().all(|&h| h <= dt && h >= 0.5 * dt), "{steps:?}");
    }
}
