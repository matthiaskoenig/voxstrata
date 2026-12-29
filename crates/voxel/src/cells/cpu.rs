//! The cells on the CPU: the cell of each tissue cell of the transports of the linked fields,
//! stepped in pieces on a rayon pool, the cells of a piece in blocks which the integrator takes
//! in one call, each cell as [`couple`] steps it in double precision, the reference.
//!
//! [`couple`]: super::coupling::couple

use std::sync::Arc;

use contracts::Phase;
use rayon::ThreadPool;
use rayon::prelude::*;

use super::coupling::{
    HostIntegrator, Points, amount_of, close, concentration, link_of, phase_index, prepare, span,
};
use super::neighborhood::NeighborhoodPlan;
use super::{
    CellAmounts, CellInitial, CellModel, CellStats, EachState, PhaseShares, failure, size,
};
use crate::VoxelError;
use crate::reduce::{Accumulator, Neumaier, grid_sum};
use crate::transport::plan::NONE;
use crate::transport::{PhasePlan, as_value};

/// The cells of a block, the points of one call of the integrator: their states and parameters
/// stay in the first cache of a core. Measured on 2026-12-29 (set 10 with trees at 400 um, 2.97e6
/// cells of the gadoxetate and ICG model, two split steps of 5 s on 16 threads of a shared Intel
/// Core i7-12700): the CPU time of the cells' steps is 70.7, 70.5, 69.8, 70.3 and 71.2 s with
/// blocks of 1, 4, 16, 64 and 256 cells, the same within the noise of the host, as the 69.2 s
/// of a call and a set of working arrays per cell: the cells take about 40 step attempts each
/// in a split step, some 0.3 us of a core per attempt, which is all of the time.
const BLOCK: usize = 16;

/// The pieces of the cells per thread of the pool ([`CpuCells::step`]): the cells differ in
/// their step attempts, so a thread which ends its piece early takes another.
const PIECES: usize = 16;

/// The cells of the transports of the linked fields on the CPU ([`super::Cells::Cpu`]), in
/// double precision.
#[derive(Debug)]
pub struct CpuCells {
    /// The cell model.
    model: Arc<CellModel>,
    /// Its integrator, in double.
    integrator: HostIntegrator<f64>,
    /// The plan of the phase of each linked field, in the order of the model's links: their
    /// tissue cells are the same, in the same order.
    plans: Vec<Arc<PhasePlan>>,
    /// The porosity of each linked field, of which its storages follow
    /// ([`PhasePlan::storage`]), in the order of the model's links.
    porosity: Vec<f64>,
    /// The shares of the tissue's phases, the blood's the porosity of the fields of the blood
    /// phase.
    shares: PhaseShares,
    /// The pool the blocks run on.
    pool: ThreadPool,
    /// The voxel of each cell, its position in the whole grid ([`crate::Grid::index`]).
    voxels: Vec<u64>,
    /// Per cell its step and then its stored states, a cell after the other.
    cells: Vec<f64>,
    neighborhoods: Vec<NeighborhoodPlan>,
    /// Per cell the frozen spatial inputs, empty for a model without spatial parameters.
    mapped: Vec<f64>,
    /// The point parameters the cells share ([`CellModel::shared_point`]).
    point: Vec<f64>,
    /// The links in no law ([`super::CellLink::law`]), by their places among the model's links:
    /// the fields whose exchange with the cells the cells book.
    unlawed: Vec<usize>,
    /// Per link of `unlawed` the amount each cell gave its field in the last split step, `A' -
    /// A` in mM um^3.
    exchange: Vec<Vec<f64>>,
    /// Per link of `unlawed` the amount the cells gave its field since time 0, the sum of each
    /// split step's fixed-brick sum ([`grid_sum`]).
    exchanged: Vec<Neumaier>,
    /// The counts of the steps so far.
    stats: CellStats,
}

/// The rows `[cell][lanes]` of the tissue cells of a batch of fields, in mM
/// ([`crate::transport::Transport::tissue_rows_mut`]), which the cells step in place.
#[derive(Debug)]
pub(crate) struct Rows<'a> {
    /// The rows, a cell after the other.
    pub(crate) values: &'a mut [f64],
    /// The lanes of a row.
    pub(crate) lanes: usize,
}

/// The field of a link among the rows a split step takes ([`CpuCells::step`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct RowLane {
    /// The rows of its batch, by their place among the step's.
    pub(crate) rows: usize,
    /// Its lane in a row.
    pub(crate) lane: usize,
}

/// What a piece of the cells did in a split step.
#[derive(Debug, Clone, Copy, Default)]
struct Stepped {
    /// The accepted step attempts.
    accepted: u64,
    /// The rejected step attempts.
    rejected: u64,
    /// The largest projection.
    projection: f64,
    /// The first cell of the piece which failed and its status.
    failure: Option<(usize, i32)>,
}

/// A piece of the cells, the unit of work of the pool: cells one after the other, whole blocks
/// but the last piece's last.
#[derive(Debug)]
struct Piece<'a> {
    /// Its first cell.
    first: usize,
    /// Per cell its step and then its stored states.
    cells: &'a mut [f64],
    /// Per batch of the linked fields the rows of its cells.
    rows: Vec<&'a mut [f64]>,
    /// Per link in no law what each of its cells gave the field.
    exchange: Vec<&'a mut [f64]>,
}

/// What a split step of the cells reads, the same for every cell: computed once a step, not in
/// every cell.
struct Step<'a> {
    /// The cell model.
    model: &'a CellModel,
    /// Its integrator.
    integrator: &'a HostIntegrator<f64>,
    /// The plan of the phase of each linked field ([`CpuCells::plans`]).
    plans: &'a [Arc<PhasePlan>],
    /// The porosity of each linked field.
    porosity: &'a [f64],
    /// The shares of the tissue's phases.
    shares: PhaseShares,
    /// The voxel of each cell.
    voxels: &'a [u64],
    /// Per cell the frozen spatial inputs ([`CpuCells::mapped`]).
    mapped: &'a [f64],
    /// The point parameters the cells share ([`CellModel::shared_point`]).
    point: &'a [f64],
    /// The links in no law, by their places among the model's links.
    unlawed: &'a [usize],
    /// Per link its field: the rows of its batch among a piece's and its lane.
    fields: &'a [RowLane],
    /// Per batch of the linked fields the lanes of its rows.
    lanes: &'a [usize],
    /// The first link of the blood phase and of the bile phase: the storage of a cell in a
    /// field of each phase is that of the plan and the porosity of a linked field of the phase.
    phase_link: [Option<usize>; 2],
    /// The volume of a voxel in um^3.
    volume: f64,
    /// The integrator's absolute tolerance ([`CellModel::integration_atol`]).
    atol: f64,
    /// The length of the split step in the model's time.
    span: f64,
}

/// The working arrays of a thread for the cells of a model, made once per thread and split step:
/// those of a cell ([`couple`]'s) and the points of a block
/// ([`HostIntegrator::integrate_points`]).
///
/// [`couple`]: super::coupling::couple
struct Work {
    /// Per state the link it is.
    link_of: Vec<Option<usize>>,
    /// The parameters of a cell's point: the shared ones stay, each cell sets its own.
    p: Vec<f64>,
    /// The states of a cell's point.
    y: Vec<f64>,
    /// The amount of each linked field in a cell's voxel before the step.
    amounts: Vec<f64>,
    /// The amount of each linked field in a cell's voxel after the step.
    after: Vec<f64>,
    /// Per cell of the block the total of each law.
    totals: Vec<f64>,
    /// Per cell of the block its storage in a field of the blood and of the bile.
    storage: Vec<[f64; 2]>,
    /// The states of the block's points, the state `k` of the cell `i` of `n` at `k * n + i`.
    ys: Vec<f64>,
    /// The parameters of the block's points, as the states.
    ps: Vec<f64>,
    /// Per cell of the block its step.
    hs: Vec<f64>,
    /// Per cell of the block the status of its integration.
    status: Vec<i32>,
    /// Per cell of the block its accepted and rejected step attempts.
    steps: Vec<i32>,
}

impl Work {
    /// The working arrays for the cells of `step`.
    fn new(step: &Step<'_>) -> Work {
        let model = step.model;
        let (states, parameters) = (model.source.state_ids.len(), step.point.len());
        Work {
            link_of: link_of(model),
            p: step.point.to_vec(),
            y: vec![0.0; states],
            amounts: vec![0.0; model.links.len()],
            after: vec![0.0; model.links.len()],
            totals: vec![0.0; model.laws.len() * BLOCK],
            storage: vec![[0.0; 2]; BLOCK],
            ys: vec![0.0; states * BLOCK],
            ps: vec![0.0; parameters * BLOCK],
            hs: vec![0.0; BLOCK],
            status: vec![0; BLOCK],
            steps: vec![0; 2 * BLOCK],
        }
    }
}

impl Step<'_> {
    /// The storage in um^3 of the cell `c` in the field of the link `l`, from the link's plan
    /// and porosity.
    fn storage(&self, l: usize, c: usize) -> f64 {
        self.plans[l].storage(c, self.porosity[l])
    }

    /// The place in the rows of its batch of the field of the link `l` in the cell `at` of a
    /// piece.
    fn place(&self, l: usize, at: usize) -> (usize, usize) {
        let RowLane { rows, lane } = self.fields[l];
        (rows, at * self.lanes[rows] + lane)
    }

    /// The step of the cells of `piece` with the working arrays `work`, block after block: each
    /// cell of a block made a point as [`couple`] makes it (the same operations in the same
    /// order), the block's points integrated in one call, each with its own step control
    /// ([`HostIntegrator::integrate_points`]), and each cell closed as [`couple`] closes it. A
    /// failing cell is left as it was, and the piece ends with its block.
    ///
    /// [`couple`]: super::coupling::couple
    fn piece(&self, piece: Piece<'_>, work: &mut Work) -> Stepped {
        let Piece {
            first,
            cells,
            mut rows,
            mut exchange,
        } = piece;
        let model = self.model;
        let (width, laws) = (model.stored.len() + 1, model.laws.len());
        let (states, parameters) = (work.y.len(), work.p.len());
        let per_cell = model.input_count();
        let plan = &self.plans[0];
        let mut stepped = Stepped::default();
        for (b, cells) in cells.chunks_mut(BLOCK * width).enumerate() {
            let n = cells.len() / width;
            for (i, cell) in cells.chunks(width).enumerate() {
                let at = b * BLOCK + i;
                let c = first + at;
                let tissue = f64::from(plan.fractions.tissue(self.voxels[c] as usize));
                let storage = self
                    .phase_link
                    .map(|l| l.map_or(0.0, |l| self.storage(l, c)));
                work.storage[i] = storage;
                let mapped = &self.mapped[c * per_cell..(c + 1) * per_cell];
                model.vary_point(self.shares, tissue, mapped, &mut work.p);
                for (l, (amount, link)) in work.amounts.iter_mut().zip(&model.links).enumerate() {
                    let (r, k) = self.place(l, at);
                    // The fields in double: no rounding for a register to keep.
                    *amount = amount_of(storage[phase_index(link.phase)], rows[r][k], 0.0);
                }
                // The amount of each field in no law before the step.
                for (e, &l) in exchange.iter_mut().zip(self.unlawed) {
                    let (r, k) = self.place(l, at);
                    e[at] = self.storage(l, c) * rows[r][k];
                }
                let totals = &mut work.totals[i * laws..(i + 1) * laws];
                let (h, stored) = cell.split_first().expect("a cell's step");
                let (link_of, amounts) = (&work.link_of, &work.amounts);
                prepare(
                    model,
                    link_of,
                    self.volume,
                    amounts,
                    stored,
                    &mut work.y,
                    totals,
                );
                for (k, &value) in work.y.iter().enumerate() {
                    work.ys[k * n + i] = value;
                }
                for (k, &value) in work.p.iter().enumerate() {
                    work.ps[k * n + i] = value;
                }
                work.hs[i] = *h;
            }
            let points = Points {
                y: &mut work.ys[..states * n],
                p: &work.ps[..parameters * n],
                h: &mut work.hs[..n],
                status: &mut work.status[..n],
                steps: &mut work.steps[..2 * n],
            };
            let (rtol, atol, most) = (model.rtol, self.atol, model.max_steps);
            (self.integrator).integrate_points([0.0, self.span], points, rtol, atol, most);
            for (i, cell) in cells.chunks_mut(width).enumerate() {
                let at = b * BLOCK + i;
                let c = first + at;
                stepped.accepted += work.steps[2 * i] as u64;
                stepped.rejected += work.steps[2 * i + 1] as u64;
                if work.status[i] != 0 {
                    stepped.failure.get_or_insert((c, work.status[i]));
                    continue;
                }
                for (k, value) in work.y.iter_mut().enumerate() {
                    *value = work.ys[k * n + i];
                }
                let totals = &work.totals[i * laws..(i + 1) * laws];
                let (volume, atol) = (self.volume, self.atol);
                let moved = close(model, volume, atol, totals, &mut work.y, &mut work.after);
                stepped.projection = stepped.projection.max(moved);
                for (l, (&after, link)) in work.after.iter().zip(&model.links).enumerate() {
                    let (r, k) = self.place(l, at);
                    rows[r][k] = concentration(after, work.storage[i][phase_index(link.phase)]);
                }
                for (e, &l) in exchange.iter_mut().zip(self.unlawed) {
                    let (r, k) = self.place(l, at);
                    e[at] = self.storage(l, c) * rows[r][k] - e[at];
                }
                let (h, stored) = cell.split_first_mut().expect("a cell's step");
                for (&k, value) in model.stored.iter().zip(stored) {
                    *value = work.y[k];
                }
                *h = work.hs[i];
            }
            if stepped.failure.is_some() {
                break;
            }
        }
        stepped
    }
}

impl CpuCells {
    /// Evaluate one assignment image at the live state, with linked species in the same
    /// normalized amounts as the integrator. Each worker reuses one scratch point.
    pub(crate) fn output(
        &self,
        index: usize,
        lanes: &[crate::transport::CpuLane<'_>],
    ) -> Result<Vec<f32>, VoxelError> {
        use sbmlsim_ir::Symbol;
        let model = &self.model;
        let output = &model.outputs[index];
        let plan = self.plan();
        let volume = plan.grid.voxel_volume_um3();
        let mapped = model.input_count();
        self.pool.install(|| {
            plan.voxel_cell
                .par_iter()
                .enumerate()
                .map_init(
                    || (output.initial.clone(), vec![0.0; model.species.len()]),
                    |(p, y), (v, &c)| {
                        let Some(stored) = self.stored(v as u64) else {
                            return Ok(f32::NAN);
                        };
                        let c = c as usize;
                        let values = &self.mapped[c * mapped..(c + 1) * mapped];
                        let tissue = f64::from(plan.fractions.tissue(v));
                        for (&i, value) in output.point.iter().zip(model.point(
                            self.shares,
                            tissue,
                            volume,
                            values,
                        )) {
                            p[i] = value;
                        }
                        for (&k, &value) in model.stored.iter().zip(stored) {
                            y[k] = value;
                        }
                        for (link, lane) in model.links.iter().zip(lanes) {
                            y[link.state] = lane.value(c) * lane.storage(c) / volume;
                        }
                        for rule in &output.rules {
                            let value = sbmlsim_ir::eval::eval(&rule.expr, &|s| match s {
                                Symbol::Param(i) => p[i as usize],
                                Symbol::State(i) => y[i as usize],
                                _ => f64::NAN,
                            });
                            match rule.target {
                                Symbol::Param(i) => p[i as usize] = value,
                                Symbol::State(i) => y[i as usize] = value,
                                _ => unreachable!("a rule sets a state or parameter"),
                            }
                        }
                        let value = as_value(p[output.target]);
                        if !value.is_finite() {
                            return Err(super::invalid(format!(
                                "voxel.cell_outputs[{index}] is not finite at voxel {v}"
                            )));
                        }
                        Ok(value)
                    },
                )
                .collect()
        })
    }

    /// Resolve the operators and freeze the first input after spatial initialization.
    pub(crate) fn set_neighborhoods(
        &mut self,
        inputs: &[contracts::Neighborhood],
    ) -> Result<(), VoxelError> {
        if inputs.is_empty() {
            return Ok(());
        }
        let grid = self.plan().grid;
        // Avascular cells fill the box, one per voxel in grid order.
        if self.model.mapped_count() != 0
            || self.voxels.len() != grid.len()
            || self.voxels.iter().enumerate().any(|(i, &v)| i as u64 != v)
        {
            return Err(super::invalid(
                "voxel.neighborhoods requires a full avascular grid".into(),
            ));
        }
        self.neighborhoods = inputs
            .iter()
            .map(|n| NeighborhoodPlan::new(n, &self.model, grid))
            .collect::<Result<_, _>>()?;
        let len = grid
            .len()
            .checked_mul(self.model.neighborhood_inputs)
            .ok_or_else(|| super::invalid("voxel.neighborhoods input count overflow".into()))?;
        self.mapped.try_reserve_exact(len).map_err(|e| {
            super::invalid(format!(
                "voxel.neighborhoods cannot allocate {len} inputs: {e}"
            ))
        })?;
        self.mapped.resize(len, 0.0);
        self.refresh_neighborhoods()
    }

    /// No worker sees a partially updated neighbour. All states have reached the same
    /// split time before this pass, which writes only the next frozen input buffer.
    fn refresh_neighborhoods(&mut self) -> Result<(), VoxelError> {
        if self.neighborhoods.is_empty() {
            return Ok(());
        }
        let grid = self.plan().grid;
        let width = self.model.stored.len() + 1;
        let states = &self.cells;
        let plans = &self.neighborhoods;
        let inputs = &mut self.mapped;
        self.pool.install(|| {
            inputs
                .par_chunks_mut(self.model.neighborhood_inputs)
                .enumerate()
                .try_for_each(|(v, row)| {
                    let xyz = grid.ijk(v);
                    let mut at = 0;
                    for p in plans {
                        at += p.evaluate(grid, xyz, states, width, &mut row[at..])?;
                    }
                    Ok(())
                })
        })
    }

    /// Apply spatial starts once to the live cells in their grid coordinates.
    pub(crate) fn initialize(&mut self, profiles: &[(usize, &contracts::InitialState)]) {
        if profiles.is_empty() {
            return;
        }
        let grid = self.plan().grid;
        let width = self.model.stored.len() + 1;
        let regions: Vec<_> = profiles
            .iter()
            .map(|&(j, start)| (j, start, start.region()))
            .collect();
        for (cell, &v) in self.cells.chunks_mut(width).zip(&self.voxels) {
            let xyz = grid.centre_um(grid.ijk(v as usize));
            for &(j, start, ref region) in &regions {
                cell[1 + j] = if region.contains(xyz) {
                    start.inside
                } else {
                    start.outside
                };
            }
        }
    }

    /// The cells of the tissue cells of the linked fields `lanes`, each the plan of its phase and
    /// its porosity (one per link of `model`, in their order), with the cell model `model` and the
    /// tissue's phases `shares`, on a pool of `threads` threads, each cell's stored states from
    /// [`CellModel::initial`] in its voxel, its step 0, its values of the mapped parameters at the
    /// value of `map` (one per voxel of the grid; `None` for a model without mapped parameters) in
    /// its voxel.
    ///
    /// Errors: [`VoxelError::Contract`] for other than a field per link, for plans whose tissue
    /// cells are not the first's, and for a model with mapped parameters without a map or a map of
    /// another number of values than the grid's voxels; [`VoxelError::Cells`] where the host build
    /// of the model fails; [`VoxelError::Solver`] where the pool cannot be built.
    pub(crate) fn new(
        model: Arc<CellModel>,
        lanes: Vec<(Arc<PhasePlan>, f64)>,
        shares: PhaseShares,
        threads: usize,
        map: Option<&[f32]>,
    ) -> Result<CpuCells, VoxelError> {
        if lanes.len() != model.links.len() {
            return Err(super::invalid(format!(
                "the cells take a transport per linked field, {}, got {}",
                model.links.len(),
                lanes.len()
            )));
        }
        let (plans, porosity): (Vec<_>, Vec<_>) = lanes.into_iter().unzip();
        let plan = &plans[0];
        for other in &plans[1..] {
            if !(other.fractions.shares_samples_with(&plan.fractions)
                && other.dims == plan.dims
                && other.tissue_cells == plan.tissue_cells)
            {
                return Err(super::invalid(
                    "the cells link the fields of one tissue: the linked fields' plans have \
                     other tissue cells"
                        .into(),
                ));
            }
        }
        // The map again here, the cells' own: a mapped parameter read without one would read past
        // the cells' values.
        let map = super::check_map(&model, map, plan.voxel_cell.len())?;
        let integrator = HostIntegrator::new(&model)?;
        let pool = (rayon::ThreadPoolBuilder::new().num_threads(threads).build())
            .map_err(|e| VoxelError::Solver(format!("a pool of {threads} threads: {e}")))?;
        // The voxel of each cell, its 64-bit position in the whole grid.
        let mut voxels = vec![0u64; plan.tissue_cells];
        for (v, &c) in plan.voxel_cell.iter().enumerate() {
            if c != NONE {
                voxels[c as usize] = v as u64;
            }
        }
        let width = model.stored.len() + 1;
        let volume = plan.grid.voxel_volume_um3();
        let mut cells = vec![0.0; voxels.len() * width];
        for (cell, &v) in cells.chunks_mut(width).zip(&voxels) {
            let t = f64::from(plan.fractions.tissue(v as usize));
            for (value, &k) in cell[1..].iter_mut().zip(&model.stored) {
                *value = match model.initial[k] {
                    CellInitial::Concentration(c) => c * size(&model, shares, k, t, volume),
                    CellInitial::Value(value) => value,
                };
            }
        }
        let mapped: Vec<f64> = match map {
            Some(map) => (voxels.iter())
                .flat_map(|&v| model.mapped_at(f64::from(map[v as usize])))
                .collect(),
            None => Vec::new(),
        };
        let unlawed: Vec<usize> = (model.links.iter().enumerate())
            .filter(|(_, l)| l.law.is_none())
            .map(|(l, _)| l)
            .collect();
        Ok(CpuCells {
            point: model.shared_point(volume),
            exchange: vec![vec![0.0; voxels.len()]; unlawed.len()],
            exchanged: vec![Neumaier::default(); unlawed.len()],
            unlawed,
            model,
            integrator,
            plans,
            porosity,
            shares,
            pool,
            voxels,
            cells,
            mapped,
            neighborhoods: Vec::new(),
            stats: CellStats::default(),
        })
    }

    /// The plans of the phases of the linked fields, in the order of the model's links.
    pub(crate) fn plans(&self) -> &[Arc<PhasePlan>] {
        &self.plans
    }

    /// The plan the cells' voxels and tissue fractions are read from, the first link's.
    fn plan(&self) -> &PhasePlan {
        &self.plans[0]
    }

    /// The step of every cell from `t0` s to `t1` s with the concentrations of the tissue cells
    /// of the linked fields, the rows `rows` of their batches and the field of each link at its
    /// place of `fields`, one per link in their order ([`couple`]): the cells cut into pieces of
    /// whole blocks, some per thread of the pool, each piece stepped by a thread block after
    /// block ([`Step::piece`]) with the working arrays of its thread, the fields read and
    /// written in their rows. For each link in no law the amount each cell gave its field, its
    /// amount after less that before, summed per fixed brick of the grid into what the cells
    /// gave it since time 0 ([`CellAmounts::exchanged`]). A cell's step does not depend on the
    /// pieces or the blocks, so the cells and the counts are the same bits on any number of
    /// threads.
    ///
    /// Errors: [`VoxelError::CellStep`] naming the lowest failing voxel;
    /// [`VoxelError::Solver`] for a status the integrator does not define. After an error the
    /// cells and the fields are partly stepped (the pieces before and beside the failing one
    /// have stepped, a failing piece up to the block of its failing cell but that cell), so the
    /// run cannot continue from them.
    ///
    /// # Panics
    ///
    /// Where `fields` is not one per link, or the rows are not those of the cells.
    ///
    /// [`couple`]: super::coupling::couple
    pub(crate) fn step(
        &mut self,
        rows: Vec<Rows<'_>>,
        fields: &[RowLane],
        t0: f64,
        t1: f64,
    ) -> Result<(), VoxelError> {
        let model = &*self.model;
        assert_eq!(fields.len(), model.links.len(), "a field per link");
        let count = self.voxels.len();
        let lanes: Vec<usize> = rows.iter().map(|r| r.lanes).collect();
        for (r, rows) in rows.iter().enumerate() {
            assert_eq!(rows.values.len(), count * lanes[r], "a row per cell");
        }
        assert!(
            (fields.iter()).all(|f| f.rows < lanes.len() && f.lane < lanes[f.rows]),
            "a lane of the rows per link"
        );
        let width = model.stored.len() + 1;
        let plan = &self.plans[0];
        let of_phase = |phase: Phase| (model.phase_links(phase).next()).map(|(l, _)| l);
        let step = Step {
            model,
            integrator: &self.integrator,
            plans: &self.plans,
            porosity: &self.porosity,
            shares: self.shares,
            voxels: &self.voxels,
            mapped: &self.mapped,
            point: &self.point,
            unlawed: &self.unlawed,
            fields,
            lanes: &lanes,
            phase_link: [of_phase(Phase::Blood), of_phase(Phase::Bile)],
            volume: plan.grid.voxel_volume_um3(),
            atol: model.integration_atol(self.shares),
            span: span(model, t0, t1),
        };
        // The pieces: whole blocks, so many that a thread which ends early finds another, and
        // their number that of the threads, not of the cells.
        let pieces = self.pool.current_num_threads() * PIECES;
        let piece = count.div_ceil(pieces).div_ceil(BLOCK).max(1) * BLOCK;
        let mut rows: Vec<_> = (rows.into_iter())
            .map(|r| r.values.chunks_mut(piece * r.lanes))
            .collect();
        let mut exchange: Vec<_> = (self.exchange.iter_mut())
            .map(|e| e.chunks_mut(piece))
            .collect();
        let pieces: Vec<Piece<'_>> = (self.cells.chunks_mut(piece * width))
            .enumerate()
            .map(|(k, cells)| Piece {
                first: k * piece,
                cells,
                rows: (rows.iter_mut())
                    .map(|r| r.next().expect("a piece of each batch's rows"))
                    .collect(),
                exchange: (exchange.iter_mut())
                    .map(|e| e.next().expect("a piece of each exchange"))
                    .collect(),
            })
            .collect();
        let stepped: Vec<Stepped> = self.pool.install(|| {
            (pieces.into_par_iter())
                .map_init(|| Work::new(&step), |work, piece| step.piece(piece, work))
                .collect()
        });
        if let Some((c, status)) = stepped.iter().filter_map(|s| s.failure).min() {
            let voxel = plan.grid.ijk(self.voxels[c] as usize);
            return Err(failure(model, voxel, t0, t1, status));
        }
        // What the cells gave each field in no law, per fixed brick of the grid.
        let (dims, exchange) = (plan.dims, &self.exchange);
        let sums: Vec<Neumaier> = self.pool.install(|| {
            (exchange.iter())
                .map(|e| {
                    grid_sum::<Neumaier>(dims, |v| {
                        let c = plan.voxel_cell[v as usize];
                        (c != NONE).then(|| e[c as usize])
                    })
                })
                .collect()
        });
        for (total, sum) in self.exchanged.iter_mut().zip(sums) {
            total.merge(sum);
        }
        let stats = &mut self.stats;
        stats.split_steps += 1;
        for piece in &stepped {
            stats.accepted += piece.accepted;
            stats.rejected += piece.rejected;
            stats.projection = stats.projection.max(piece.projection);
        }
        self.refresh_neighborhoods()
    }

    /// The cell model.
    pub(crate) fn model(&self) -> &CellModel {
        &self.model
    }

    /// The stored states of the cell in the voxel `v`, `None` where it holds none.
    pub(crate) fn stored(&self, v: u64) -> Option<&[f64]> {
        let c = self.plan().voxel_cell[v as usize];
        let width = self.model.stored.len() + 1;
        (c != NONE).then(|| &self.cells[c as usize * width + 1..(c as usize + 1) * width])
    }

    /// The amounts of the cells ([`CellAmounts`]), each a fixed-brick sum over the voxels.
    pub(crate) fn amounts(&self) -> CellAmounts {
        let model = &self.model;
        let (dims, volume) = (self.plan().dims, self.plan().grid.voxel_volume_um3());
        self.pool.install(|| {
            let states = (model.stored.iter().enumerate())
                .filter(|&(_, &k)| model.species[k])
                .map(|(j, _)| {
                    volume * grid_sum::<Neumaier>(dims, |v| self.stored(v).map(|y| y[j])).value()
                })
                .collect();
            let coupled = (0..model.links.len())
                .filter(|&l| model.closes(l))
                .map(|l| {
                    let terms = coupled_terms(model, l);
                    let sum =
                        grid_sum::<Neumaier>(dims, |v| self.stored(v).map(|y| coupled(&terms, y)));
                    volume * sum.value()
                })
                .collect();
            let exchanged = self.exchanged.iter().map(|e| e.value()).collect();
            CellAmounts {
                states,
                coupled,
                exchanged,
            }
        })
    }

    /// The concentration in its compartment per voxel of each stored state of `states`, NaN
    /// where the voxel holds no cell, handed to `each` one state after the other
    /// ([`super::Cells::each_state`]).
    ///
    /// Errors: those of `each`.
    pub(crate) fn each_state(
        &self,
        states: &[usize],
        each: &mut EachState<'_>,
    ) -> Result<(), VoxelError> {
        let (model, plan, shares) = (&self.model, self.plan(), self.shares);
        let volume = plan.grid.voxel_volume_um3();
        for &j in states {
            let k = model.stored[j];
            let values = self.pool.install(|| {
                (0..plan.voxel_cell.len())
                    .into_par_iter()
                    .map(|v| match self.stored(v as u64) {
                        None => f32::NAN,
                        Some(y) => {
                            let t = f64::from(plan.fractions.tissue(v));
                            as_value(y[j] / size(model, shares, k, t, volume))
                        }
                    })
                    .collect()
            });
            each(j, values)?;
        }
        Ok(())
    }

    /// The value of each stored state per voxel, NaN where the voxel holds none
    /// ([`super::Cells::stored`]).
    pub(crate) fn stored_values(&self) -> Vec<Vec<f64>> {
        self.pool.install(|| {
            (0..self.model.stored.len())
                .map(|j| {
                    (0..self.plan().voxel_cell.len())
                        .into_par_iter()
                        .map(|v| self.stored(v as u64).map_or(f64::NAN, |y| y[j]))
                        .collect()
                })
                .collect()
        })
    }

    pub(crate) fn set_identity(&mut self, codes: &[u8]) {
        for (&voxel, value) in self.voxels.iter().zip(&mut self.mapped) {
            *value = f64::from(codes[voxel as usize]);
        }
    }

    /// Per mapped parameter its value per voxel, NaN where the voxel holds no cell
    /// ([`super::Cells::mapped_values`]).
    pub(crate) fn mapped_values(&self) -> Vec<Vec<f64>> {
        let per_cell = self.model.mapped_count();
        let plan = self.plan();
        (0..per_cell)
            .map(|m| {
                (plan.voxel_cell.iter())
                    .map(|&c| match c {
                        NONE => f64::NAN,
                        c => self.mapped[c as usize * per_cell + m],
                    })
                    .collect()
            })
            .collect()
    }

    /// The counts of the steps so far.
    pub(crate) fn stats(&self) -> CellStats {
        self.stats
    }

    /// Sets the stored states of every cell to `values`, a value per voxel of each stored
    /// state as [`CpuCells::stored_values`] gives them (a voxel without a cell left out).
    ///
    /// Errors: [`VoxelError::Contract`] for other than a value per voxel of each stored state.
    pub(crate) fn set_stored(&mut self, values: &[Vec<f64>]) -> Result<(), VoxelError> {
        let voxels = self.plan().voxel_cell.len();
        if values.len() != self.model.stored.len() || values.iter().any(|v| v.len() != voxels) {
            return Err(super::invalid(format!(
                "the cells' stored states are {} values of each of {voxels} voxels",
                self.model.stored.len()
            )));
        }
        let width = self.model.stored.len() + 1;
        for (c, &v) in self.voxels.iter().enumerate() {
            for (j, state) in values.iter().enumerate() {
                self.cells[c * width + 1 + j] = state[v as usize];
            }
        }
        Ok(())
    }
}

/// The states of the law of the closing link `link` of `model` but the linked ones, by their
/// place among the stored states, each with its coefficient over the closing species': the
/// closing field's amount in a cell is `sum w y_j` over them ([`coupled`]).
///
/// # Panics
///
/// Where `link` closes no law.
pub(crate) fn coupled_terms(model: &CellModel, link: usize) -> Vec<(usize, f64)> {
    let law = &model.laws[model.links[link].law.expect("a closing link's law")];
    let closing = model.links[link].state;
    let w_link = (law.states.iter())
        .find(|&&(k, _)| k == closing)
        .map(|&(_, w)| w)
        .expect("the closing species in its law");
    (law.states.iter())
        .filter(|&&(k, _)| !model.is_linked(k))
        .map(|&(k, w)| (stored_index(model, k), w / w_link))
        .collect()
}

/// The coupled field's amount in a cell of the stored states `y` over the voxel's volume: the
/// sum of `w y_j` over `terms` ([`coupled_terms`]) in their order.
pub(crate) fn coupled(terms: &[(usize, f64)], y: &[f64]) -> f64 {
    let mut sum = 0.0;
    for &(j, w) in terms {
        sum += w * y[j];
    }
    sum
}

/// The place of the state `k` of `model` among its stored states.
fn stored_index(model: &CellModel, k: usize) -> usize {
    (model.stored.iter())
        .position(|&s| s == k)
        .expect("a stored state")
}
