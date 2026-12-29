//! The implicit diffusion of a transport's step on the CPU: after the upwind sweep has advected
//! the field (`transport::sweep`, the values `u'`), one backward Euler step of the diffusion alone
//! takes the tissue cells to the step's end (`u''`), solved by the preconditioned conjugate
//! gradient. The nodes of the trees do not diffuse.
//!
//! Over the tissue cells `c` of storage `S_c` with the faces `f` of their rows:
//!
//! ```text
//! (S_c / dt) u''_c + sum_f D_f (u''_c - w_f) = (S_c / dt) u'_c
//!   w_f = u''_nb across a tissue face; the inflow concentration at t + dt across an inflow held
//!   link (a bead's of A or P, a lobule's portal wall); no term across an outflow held link (a
//!   venous bead's, a central wall), nor across a root
//! ```
//!
//! with the diffusive conductances `D_f` of the lane over the plan of its phase
//! ([`PhasePlan::diffusive_conductances`]). The matrix is
//! symmetric, and with its two-point fluxes an M-matrix: the step keeps every value at least 0
//! and, without sources, within the range of the values and inflows at any step.
//!
//! The solve runs on the voxels of the grid, a voxel that is no tissue cell no unknown, every
//! vector a value per voxel: the conjugate gradient from `u'` with its dot products the sums of
//! [`crate::reduce`] in their brick shape (those of one pass together, [`RowSums`]),
//! preconditioned by one V-cycle of the tissue multigrid of the system ([`Multigrid::of_operator`])
//! where the step couples the cells, `kappa = dt max_c sum_f D_f / S_c` above [`KAPPA_VCYCLE`],
//! else by the diagonal (Jacobi): the vessel sets' fields (kappa 0.088 or less at the shipped step)
//! converge in a few iterations of it and pay no V-cycle. The diagonal is the operator's
//! ([`crate::multigrid::Operator::diagonal`]); a row `(A x)_c = diag_c x_c - sum_f D_f x_nb` sums
//! its neighbours in the order `-x, +x, -y, +y, -z, +z`. The solve stops at `||r|| <= rtol ||b||`
//! (rtol at least [`DIFFUSION_RESIDUAL_FLOOR`] `eps (1 + 2 kappa)`) of the true residual `r = b - A
//! x` in double ([`DIFFUSION_RTOL_DOUBLE`]; single precision below), after at most
//! [`DIFFUSION_MAX_ITERATIONS`] iterations ([`VoxelError::Diffusion`]).
//!
//! The solution is applied in flux form: each face moves `F_f = dt D_f (u''_c - w_f)` out of its
//! cell, the cell's amount `S_c u'_c - sum_f F_f` over its row in its order (the tissue faces
//! towards -z, -y, -x, +x, +y, +z, then its held links), its value that amount over its storage
//! (0 where the solve's tolerance leaves it below 0). A tissue face's flux is taken from one cell
//! and given to the other, its bits negated, so the amount changes only through the held links:
//! a held link's `-F_f` is booked as its boundary's inflow where it is at least 0, as its outflow
//! (`F_f`) where it is below, each boundary's links summed in the order of their keys
//! (`PhasePlan::boundary_order`).
//!
//! In single precision the solve runs in float as a device runs it, so that the CPU's copy of the
//! single path (the emulated sweep, [`crate::partition::emulate`]) is a device's bits: the faces'
//! and the held links' conductances and the storages over the step rounded to float from double,
//! the diagonal a float sum of them in its order ([`crate::multigrid::Operator::diagonal`]'s), each
//! coarser level of the multigrid built in double from the one before as float holds it and rounded
//! to float once (`Multigrid::of_finest`), the vectors, the operator, the V-cycle and Jacobi in
//! float operation for operation; the dot products of two floats in double, each product exact,
//! summed in the brick shape of [`crate::reduce`]; `alpha` and `beta` in double, rounded to float
//! where they scale a vector. The true residual of float values cannot fall far below `eps_f (1 + 2
//! kappa)` of `||b||` (1e-4 at kappa 1680), so single precision stops on the recurrence's residual,
//! which keeps falling, at [`DIFFUSION_RTOL_SINGLE`], without the true residual's check: the same
//! iterations on any device that repeats the operations. Each face's flux is then rounded once to
//! the field's fixed point (`transport::gpu::fixed_scale`, a unit `2^-e` mM um^3), `rint(k x)` of
//! its float term `x = D_f (u''_c - w_f)` and `k = dt 2^e` as a device's sweep rounds its amounts
//! (R2): the amounts given and taken are integers, so the balance stays exact in fixed point, and a
//! cell's value moves by the units it gave and took over its storage in float. Its value is not its
//! amount over its storage: the sweep keeps a cell's remainder, its amount less its value times its
//! storage, from one step to the next (`new_value_fixed`), up to 1e-5 of the value at a front; a
//! value set from the amount lost that lag, and set 10 trees at 400 um drifted 1.7e-5 from double's
//! over 20 s, against 8.3e-7 with the value moved.
//!
//! Every sum and every cell's operations run in a fixed order and every vector operation per
//! voxel, so the results are the same bit for bit on any number of threads.
//!
//! # The passes
//!
//! A solve converges in a few iterations, so its cost is its passes over the vectors, and it is
//! laid out to take few and to read little in each:
//!
//! - **Lanes together.** The lanes of a class's tile, which share the operator, are solved in the
//!   same passes (`Diffusion::solve`): the vectors hold the grid's rows along x, each row its
//!   values of each lane in turn (`Layout`), so that a pass reads a row's coefficients once for
//!   all its lanes. Each lane keeps its own `alpha`, `beta`, norms, iterations and stop, takes of
//!   a pass what its own solve asks for (an iteration, the check of its true residual, a restart)
//!   and is written no more once it is done: the operations and the bits of the lane alone.
//! - **Fused passes.** An iteration is three passes: `q = A p` with `p . q`; `x += alpha p`, `r -=
//!   alpha q` with `r . r` and, by Jacobi, `r . z` of the new residual; `p = z + beta p`. The
//!   start is two (the right-hand side and the iterate; the true residual with `r . r`, `b . b`
//!   and by Jacobi the first direction and `r . z`), the check of the true residual one. Jacobi's
//!   preconditioned residual `z = r / diag` is no vector: the passes that read it divide, the
//!   same quotient each time. A row's operations run one after the other over the row, which the
//!   cache holds, each the operation of the lane alone on each voxel.
//! - **Rows.** The stencil runs over a row with the rows beside it (`stencil_row`), no index
//!   taken apart per voxel: the row's two ends, which lack a neighbour along x, outside the loop
//!   over its inside, and the rows beyond the grid along y and z rows of zeros, whose terms add
//!   `+0` to a sum that is never `-0` (the bits of the sum without them). A voxel that is no
//!   unknown takes its value's bits or none ([`Real::keep`]), not a branch, so the loops are
//!   vectorised.
//! - **Sums.** A pass adds its dot products row by row to the running sums of
//!   [`crate::reduce::RowSums`], the brick shape's lanes side by side, and a row of bricks along
//!   x is one task of the pool (`pass`), which takes its rows in the shape's order.
//!
//! The V-cycle preconditions a lane at a time (`Solver::precondition`): the multigrid takes a
//! value per voxel, so the lane's residual is copied out for it.
//!
//! A transport's lanes take it through their batch's diffusion (`batch_diffusion::BatchSteps`):
//! a class's lanes share one operator (`DiffusionOperator`), the lanes of a tile solved together
//! by the class's [`Diffusion`] and each solution applied in flux form by
//! `batch_diffusion::apply_flux_form`, which [`Diffusion::step`] takes too.

use std::sync::Arc;

use contracts::{
    Coefficient, ContractError, DIFFUSION_RTOL_DOUBLE, DIFFUSION_RTOL_SINGLE, FieldSpec, Precision,
};
use rayon::prelude::*;

use super::batch::{Lane, lane_diffuses};
use super::batch_diffusion::{Column, DiffusionMethod, apply_flux_form};
use super::plan::{FaceKind, NONE, PhasePlan, TissueCoefficients};
use super::{BoundaryTotals, gpu};
use crate::VoxelError;
use crate::cuda::memory::Diffusing;
use crate::multigrid::{Multigrid, OperatorView, Real, diagonal_of, open_faces};

/// The single precision's float.
type R32 = f32;
use crate::partition::emulate::units;
use crate::perfusion::BLOCK;
use crate::reduce::{Accumulator, BRICK, Neumaier, RowSums, Running, bricks};

/// The factor `c` of the floor of the tolerance in double, `c eps (1 + 2 kappa)` relative to
/// `||b||`: the true residual of the solution in double cannot fall far below `eps ||A|| ||x||`,
/// which is about `eps (1 + 2 kappa) ||b||`, and the residual computed of a row of seven terms
/// carries a few such roundings, so the tolerance rises to eight times that bound where it lies
/// above [`DIFFUSION_RTOL_DOUBLE`]: at a diffusion number above about 280 (the lobule's 1680 stops
/// at 6e-12, a kappa of 1e6 at 3.6e-9), where a floor at the bound itself left the solve within a
/// rounding of never meeting it.
pub const DIFFUSION_RESIDUAL_FLOOR: f64 = 8.0;

/// The most iterations of the diffusion's conjugate gradient in a step.
pub const DIFFUSION_MAX_ITERATIONS: u32 = 200;

/// The diffusion number `kappa = dt max_c sum_f D_f / S_c` above which the solve is
/// preconditioned by a V-cycle of the tissue multigrid, at or below which by Jacobi, on the CPU
/// and the device alike (the two take the same operations for the same bits), ruling L6-c. Per
/// step on an RTX 4090 of hu-gpu with the device's passes in the order of the voxels
/// (`measure_the_device_preconditioners_cost_by_kappa`, 2026-12-11), set 10 trees at 200 um after
/// 20 s of the bolus in single, ms per step (mean iterations):
///
/// | kappa | Jacobi       | V-cycle     | ratio |
/// |------:|-------------:|------------:|------:|
/// | 0.022 | 24.14 (1.0)  | 27.80 (1.0) |  1.15 |
/// | 0.088 | 26.03 (2.0)  | 27.78 (1.0) |  1.07 |
/// | 0.35  | 27.54 (2.8)  | 27.74 (1.0) |  1.01 |
/// | 1.41  | 34.23 (6.2)  | 33.70 (2.0) |  0.98 |
/// | 5.63  | 50.36 (14.4) | 39.62 (2.9) |  0.79 |
/// | 22.5  | 83.72 (31.4) | 45.60 (3.9) |  0.54 |
///
/// The device is indifferent between the two from 0.35 to 1.4 (a ratio within 2 % of 1, inside the
/// noise of a shared card); on the CPU the crossover lies at 1 to 2, near 1 in double and near 2 in
/// single (`measure_the_preconditioners_cost_by_kappa`, 2026-12-10, 4 threads, set 10 trees at 400
/// um: at 0.57 Jacobi took 544 ms a step against the V-cycle's 571 in double, 229 against 232 in
/// single; at 1.14 745 against 610 in double, 283 against 322 in single). The constant sits at 1
/// for both: within 2 % of the cheaper on the device, and it keeps set 1000 at 100 um on Jacobi up
/// to a step of about 2.8 s (the early check counts the V-cycle from twice a full voxel's kappa,
/// [`diffusing_of`]), where the V-cycle's 7.4 bytes per voxel would take the run past the device's
/// 64 bytes per voxel. A pulse of 1 mM at the SPT's 700 um^2/s, whose field holds the grid's
/// highest frequencies, favours the V-cycle earlier (the same measure, 2026-12-11): in a block of
/// 64^3 voxels of 5 um it takes 0.46 to 0.53 of Jacobi's time from 0.084 to 1.7 in single and 0.36
/// to 0.38 in double; one voxel thick (512 x 512 x 1) the two cost about alike in single up to 1.1
/// (a ratio of 1.0 to 1.45 on steps of under 1 ms) and the V-cycle less from 5.6 on, in double from
/// 0.22 on (0.99 at 0.056, 0.79 at 0.22). The vessel sets' fields at the shipped step (0.088 for
/// set 1000 at 100 um, 0.022 for set 10 at 200 um, kappa scaling with `dt / h^2`) are smooth on the
/// grid's scale and take Jacobi in one iteration or two, and the lobule's 1680 the V-cycle (Jacobi
/// does not converge within [`DIFFUSION_MAX_ITERATIONS`]).
pub const KAPPA_VCYCLE: f64 = 1.0;

/// The preconditioner of a diffusion's conjugate gradient ([`KAPPA_VCYCLE`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preconditioner {
    /// The diagonal of the system.
    Jacobi,
    /// One V-cycle of the tissue multigrid of the system from zero.
    VCycle,
    /// No preconditioner for a direct solve.
    None,
}

/// What a step's solve took ([`Diffusion::step`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiffusionStats {
    /// The iterations of the conjugate gradient (0 where its start met the tolerance).
    pub iterations: u32,
    /// The conjugate gradient's restarts from its true residual, in double where the recurrence's
    /// residual met the tolerance and the true one did not (0 in single, which stops on the
    /// recurrence's).
    pub restarts: u32,
    /// The true residual of the solution relative to the right-hand side, `||b - A x|| / ||b||`
    /// (its absolute value where `b` is 0).
    pub residual: f64,
    /// The preconditioner.
    pub preconditioner: Preconditioner,
    /// The tissue cells whose value the solve's tolerance left below 0, set to 0.
    pub floored: u64,
    /// The amount in mM um^3 the floor added, `sum S_c |u_c|` over those cells, at most `2 dt
    /// ||r|| / S_min` per cell of the solve's residual `r` (0 in single precision, whose amounts
    /// keep their units and whose floor is of the values alone).
    pub floored_amount: f64,
}

/// An inflow held link: a tissue cell's face to a held voxel of an inflow (an arterial or
/// portal bead, a lobule's portal vein), diffusing towards
/// its boundary's inflow concentration.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeldLink {
    /// The voxel of its tissue cell.
    pub(crate) voxel: usize,
    /// The boundary, by its index in [`Lane::boundaries`].
    pub(crate) boundary: u32,
    /// The diffusive conductance in um^3/s.
    pub(crate) d: f64,
    /// The boundary face of the link, by its index in the plan's boundary faces.
    pub(crate) face: u32,
}

/// The fixed point of single precision.
#[derive(Debug, Clone, Copy)]
struct Fixed {
    /// The exponent: a unit is `2^-e` mM um^3.
    e: i32,
    /// `2^e`.
    two_e: f32,
    /// `2^-e`.
    inv_two_e: f32,
    /// A tissue cell's storage per tissue fraction, `porosity volume` in float, as a device's
    /// sweep holds it (`emulate/fixed.rs`).
    sv: f32,
}

/// The conjugate gradient of a diffusion in the precision `R`: the operator's coefficients in
/// it, the preconditioner and the vectors of the lanes it solves together, each a value per voxel
/// and lane in the layout of the lanes ([`Layout`]).
#[derive(Debug)]
struct Solver<R: Real> {
    /// The conductance between each voxel and its neighbour along `+d`, 0 where either is no
    /// tissue cell: the operator's own in double ([`DiffusionOperator::face`]).
    face: Arc<[Vec<R>; 3]>,
    /// The diagonal of each voxel ([`crate::multigrid::Operator::diagonal`], rounded to `R`).
    diag: Vec<R>,
    /// The storage over the step of each voxel, `S / dt`, rounded to `R`.
    volume: Vec<R>,
    /// The multigrid where the V-cycle preconditions, `None` for Jacobi.
    multigrid: Option<Box<Multigrid<R>>>,
    /// The most lanes of a solve.
    lanes: usize,
    /// The iterate.
    x: Vec<R>,
    /// The right-hand side.
    b: Vec<R>,
    /// The residual.
    r: Vec<R>,
    /// The direction.
    p: Vec<R>,
    /// The operator times the direction.
    q: Vec<R>,
    /// The residual of the lane the V-cycle preconditions, a value per voxel (empty by Jacobi,
    /// whose preconditioned residual `r / diag` is no vector: each pass that reads it divides).
    lane_r: Vec<R>,
    /// The preconditioned residual of that lane, a value per voxel (empty by Jacobi).
    lane_z: Vec<R>,
    /// A row of zeros: the neighbouring row of a row at an end of the grid.
    zeros: Vec<R>,
    /// The sums of a pass, [`SUMS`] per lane.
    sums: RowSums,
}

/// The solver in the diffusion's precision.
#[derive(Debug)]
enum Precise {
    /// Double precision.
    Double(Solver<f64>),
    /// Single precision, with the fixed point of its amounts.
    Single(Solver<f32>, Fixed),
}

/// The diffusion number `dt sum_f D_f / S` of a full tissue voxel inside a grid of `dims` voxels
/// of edge `h` um, for the diffusion coefficient `d` um^2/s at the step `dt` s: `dt 2 a d / h^2`
/// with the `a` axes of more than one voxel (the porosity cancels). A field's diffusion number
/// ([`Diffusion::kappa`]) is at least this where the grid has such a voxel (a partial voxel's is
/// up to twice it): what a run knows of its fields' preconditioners before it builds anything
/// ([`crate::host::HostRun::vcycle`]).
pub fn full_voxel_kappa(d: f64, h: f64, dims: [usize; 3], dt: f64) -> f64 {
    let axes = dims.iter().filter(|&&n| n > 1).count() as f64;
    dt * 2.0 * axes * d / (h * h)
}

/// What the implicit diffusion of `field` holds at the step `dt` s on a grid of `dims` voxels of
/// edge `h` um, as a run counts it before it builds anything: nothing where its diffusion
/// coefficient is 0; the V-cycle's levels where its diffusion number may take them, twice a full
/// voxel's ([`full_voxel_kappa`], a partial voxel's being up to twice it) above
/// [`KAPPA_VCYCLE`]; else Jacobi's arrays alone. A coefficient that is a table over a map counts
/// at its table's largest output (`contracts::voxel_field` refuses one today), so the count never
/// falls below what the run holds.
pub fn diffusing_of(field: &FieldSpec, h: f64, dims: [usize; 3], dt: f64) -> Diffusing {
    let d = match &field.diffusion {
        Coefficient::Constant(d) => *d,
        Coefficient::Table(table) => (table.points.iter())
            .map(|&[_, output]| output)
            .fold(0.0, f64::max),
    };
    if d.is_nan() || d <= 0.0 {
        Diffusing::No
    } else if 2.0 * full_voxel_kappa(d, h, dims, dt) > KAPPA_VCYCLE {
        Diffusing::VCycle
    } else {
        Diffusing::Jacobi
    }
}

/// The operator of a field's implicit diffusion in double, as its lane over the plan of its phase
/// gives it ([`DiffusionOperator::of_lane`]): the grid's tissue cells, their storages, the faces'
/// conductances and the inflow held links. The lanes of a diffusion class (one porosity and one
/// diffusion coefficient, [`super::batch::DiffusionClass`]) have the same operator to the bit, so a
/// class holds one, which its method and the application in flux form
/// ([`apply_flux_form`]) read.
#[derive(Debug)]
pub(crate) struct DiffusionOperator {
    /// The voxels of the grid along x, y and z.
    pub(crate) dims: [usize; 3],
    /// The tissue cell of each voxel, [`NONE`] where it is none.
    pub(crate) cell: Vec<u32>,
    /// The voxel of each tissue cell.
    pub(crate) voxel_of: Vec<u32>,
    /// Whether each voxel is a tissue cell, an unknown.
    pub(crate) unknown: Vec<bool>,
    /// The storage of each voxel's tissue cell in um^3, 0 where it is none.
    pub(crate) storage: Vec<f64>,
    /// The sum of the conductances of each voxel's inflow held links in the order of its row, 0
    /// where it has none: the operator's held part.
    pub(crate) held: Vec<f64>,
    /// The greatest `sum_f D_f / S_c` over the cells in 1/s: the diffusion number per s.
    pub(crate) rate: f64,
    /// The inflow held links of the tissue cells, in the order of the cells and then of their
    /// rows: the order of their keys.
    pub(crate) links: Vec<HeldLink>,
    /// Where each tissue cell's held links start in `links`, and their end.
    pub(crate) link_offsets: Vec<u32>,
    /// The conductance between each voxel and its neighbour along `+d` in um^3/s, 0 where either
    /// is no tissue cell.
    pub(crate) face: Arc<[Vec<f64>; 3]>,
}

impl DiffusionOperator {
    /// The operator of the lane `lane` over `plan`, the plan of its phase, from the lane's
    /// diffusive conductances (its tissue faces' and its inflow held links', the lane's `open`
    /// times each face's weight) and its storages ([`PhasePlan::storage`]), of a lane that
    /// diffuses (`super::batch::lane_diffuses`, which its callers ask first). Built on the
    /// threads of the rayon pool it is called in.
    pub(crate) fn of_lane(plan: &PhasePlan, lane: &Lane) -> DiffusionOperator {
        // A face's conductance is the lane's `open` times the face's weight.
        let open = TissueCoefficients::of_lane(&plan.grid, lane.porosity, lane.diffusion).open;
        let tissue_faces = &plan.faces[..plan.tissue_faces];
        let dims = plan.dims;
        let n = plan.voxel_cell.len();
        let cell = plan.voxel_cell.clone();
        let mut voxel_of = vec![0u32; plan.tissue_cells];
        for (v, &c) in cell.iter().enumerate() {
            if c != NONE {
                voxel_of[c as usize] = v as u32;
            }
        }
        // The tissue faces' conductances, each at its voxel below along its axis.
        let mut face: [Vec<f64>; 3] = std::array::from_fn(|_| vec![0.0; n]);
        for f in tissue_faces {
            let d = match f.kind {
                FaceKind::TissueX => 0,
                FaceKind::TissueY => 1,
                FaceKind::TissueZ => 2,
                FaceKind::Edge => unreachable!("the tissue faces come first"),
            };
            let below = voxel_of[f.up as usize].min(voxel_of[f.down as usize]) as usize;
            face[d][below] = open * f.weight;
        }
        // The inflow held links of each tissue cell in the order of its row, and their sums.
        let n_faces = plan.faces.len();
        let mut links = Vec::new();
        let mut link_offsets = Vec::with_capacity(plan.tissue_cells + 1);
        let mut held = vec![0.0; n];
        for (c, &v) in voxel_of.iter().enumerate() {
            let v = v as usize;
            link_offsets.push(links.len() as u32);
            let (_, bounds) = plan.row(c);
            for &f in bounds {
                let face = &plan.boundary_faces[f as usize - n_faces];
                let d = open * face.weight;
                if d > 0.0 {
                    held[v] += d;
                    links.push(HeldLink {
                        voxel: v,
                        boundary: face.boundary,
                        d,
                        face: f - n_faces as u32,
                    });
                }
            }
        }
        link_offsets.push(links.len() as u32);
        let storage: Vec<f64> = (cell.par_iter())
            .map(|&c| {
                if c == NONE {
                    0.0
                } else {
                    plan.storage(c as usize, lane.porosity)
                }
            })
            .collect();
        let unknown: Vec<bool> = cell.par_iter().map(|&c| c != NONE).collect();
        // The diffusion number per s: sum_f D_f / S_c over the cells, from the sums alone.
        let view = OperatorView {
            dims,
            face: &face,
            held: &held,
            volume: &[],
            unknown: &unknown,
        };
        let rate = (0..n)
            .into_par_iter()
            .filter(|&v| unknown[v])
            .map(|v| diffusive_sum(&view, v) / storage[v])
            .reduce(|| 0.0, f64::max);
        DiffusionOperator {
            dims,
            cell,
            voxel_of,
            unknown,
            storage,
            held,
            rate,
            links,
            link_offsets,
            face: Arc::new(face),
        }
    }

    /// The diffusion number at the step `dt` s, `dt max_c sum_f D_f / S_c`.
    pub(crate) fn kappa(&self, dt: f64) -> f64 {
        dt * self.rate
    }

    /// Calls `each(d, nb)` with each tissue face of the voxel `v` of a conductance above 0 in
    /// `face` and its neighbour, in the order of its row.
    pub(crate) fn faces_of<R: Real>(
        &self,
        face: &[Vec<R>; 3],
        v: usize,
        mut each: impl FnMut(R, usize),
    ) {
        let [nx, ny, _] = self.dims;
        let stride = [1, nx, nx * ny];
        let ijk = [v % nx, v / nx % ny, v / (nx * ny)];
        for (d, above) in ROW {
            if above {
                if ijk[d] + 1 < self.dims[d] {
                    let g = face[d][v];
                    if g > R::ZERO {
                        each(g, v + stride[d]);
                    }
                }
            } else if ijk[d] > 0 {
                let g = face[d][v - stride[d]];
                if g > R::ZERO {
                    each(g, v - stride[d]);
                }
            }
        }
    }

    /// The held links of the tissue cell `c`, in the order of its row.
    pub(crate) fn links_of(&self, c: usize) -> &[HeldLink] {
        &self.links[self.link_offsets[c] as usize..self.link_offsets[c + 1] as usize]
    }

    /// Books each held link's amount into its boundary's totals, `entering` the amount that
    /// entered its cell through each (in the order of the links): inflow where at least 0, else
    /// outflow, each boundary's links summed in the order of their keys.
    fn book(&self, totals: &mut BoundaryTotals, entering: &[f64]) {
        let boundaries = totals.inflow.len();
        let mut inflow = vec![Neumaier::default(); boundaries];
        let mut outflow = vec![Neumaier::default(); boundaries];
        for (link, &amount) in self.links.iter().zip(entering) {
            let b = link.boundary as usize;
            if amount >= 0.0 {
                inflow[b].add(amount);
            } else {
                outflow[b].add(-amount);
            }
        }
        for (total, sum) in totals.inflow.iter_mut().zip(inflow) {
            *total += sum.value();
        }
        for (total, sum) in totals.outflow.iter_mut().zip(outflow) {
            *total += sum.value();
        }
    }
}

/// The implicit diffusion of the steps of a transport's field on the CPU ([`Diffusion::new`]),
/// at its step.
#[derive(Debug)]
pub struct Diffusion {
    /// The id of the field.
    field: String,
    /// The step in s.
    dt: f64,
    /// The tolerance of the solve.
    rtol: f64,
    /// The diffusion number `dt max_c sum_f D_f / S_c`.
    kappa: f64,
    /// The operator, shared by the lanes of its class.
    op: Arc<DiffusionOperator>,
    /// The held part of each voxel's diagonal in single precision, the float sum of its inflow
    /// held links' conductances in float in the order of its row (empty in double).
    held_single: Vec<f32>,
    /// The preconditioner given in place of the diffusion number's choice (the measures of
    /// [`crate::testing::diffusion_with`]).
    forced: Option<Preconditioner>,
    /// Whether the solve in double restarts once a step at its first convergence, for the tests
    /// of the restart ([`crate::testing::restart_the_diffusion_once_a_step`]).
    pub(crate) restart_once: bool,
    /// The tissue fraction of each voxel, for the storages of single precision (empty in double).
    tissue: Vec<f32>,
    /// The solver.
    precise: Precise,
}

/// The neighbours of a voxel in the order of a transport cell's row, `-z, -y, -x, +x, +y, +z`:
/// the axis and whether it lies above.
const ROW: [(usize, bool); 6] = [
    (2, false),
    (1, false),
    (0, false),
    (0, true),
    (1, true),
    (2, true),
];

/// Errors: [`VoxelError::Contract`] with `message`.
fn invalid(message: String) -> VoxelError {
    VoxelError::Contract(ContractError::Invalid(message))
}

/// Errors: [`VoxelError::Contract`] for a step `dt` of the diffusion of `field` that is not
/// finite and positive.
fn check_step(field: &str, dt: f64) -> Result<(), VoxelError> {
    if dt.is_finite() && dt > 0.0 {
        return Ok(());
    }
    Err(invalid(format!(
        "the diffusion step of field '{field}' must be finite and > 0, got {dt} s"
    )))
}

impl Diffusion {
    /// The implicit diffusion of the lane `lane` over `plan`, the plan of its phase, at the step
    /// `dt` s in `precision`: its operator from the lane's diffusive conductances (its tissue
    /// faces' and its inflow held links') and storages (`DiffusionOperator::of_lane`), its
    /// diffusion number and its preconditioner ([`KAPPA_VCYCLE`]); in single precision the
    /// operator rounded to float and the fixed point of a device's sweep of the lane at `dt`
    /// (`transport::gpu::fixed_scale`). `None` for a lane that does not diffuse (no face of a
    /// diffusive conductance above 0): no solve, the sweep's values are the step's. Built on the
    /// threads of the rayon pool it is called in.
    ///
    /// Errors: [`VoxelError::Contract`] for a step that is not finite and positive and, in single
    /// precision, a lane whose fixed point is refused.
    pub fn new(
        plan: &PhasePlan,
        lane: &Lane,
        dt: f64,
        precision: Precision,
    ) -> Result<Option<Diffusion>, VoxelError> {
        Diffusion::build(plan, lane, dt, precision, None)
    }

    /// [`Diffusion::new`], its preconditioner `preconditioner` where given (for the measures of
    /// the preconditioners' costs, [`crate::testing::diffusion_with`]).
    ///
    /// Errors: those of [`Diffusion::new`].
    pub(crate) fn build(
        plan: &PhasePlan,
        lane: &Lane,
        dt: f64,
        precision: Precision,
        preconditioner: Option<Preconditioner>,
    ) -> Result<Option<Diffusion>, VoxelError> {
        check_step(&lane.field, dt)?;
        if !lane_diffuses(plan, lane) {
            return Ok(None);
        }
        let op = DiffusionOperator::of_lane(plan, lane);
        let n = op.cell.len();
        let (precise, rtol, tissue, held_single) = match precision {
            Precision::Double => (
                Precise::Double(Solver::new(Arc::clone(&op.face), op.dims, 1)),
                DIFFUSION_RTOL_DOUBLE,
                Vec::new(),
                Vec::new(),
            ),
            Precision::Single => {
                let e = gpu::fixed_scale(&gpu::FixedBounds::of_lane(plan, lane, dt))?;
                let fixed = Fixed {
                    e,
                    two_e: 2f32.powi(e),
                    inv_two_e: 2f32.powi(-e),
                    sv: (lane.porosity * plan.grid.voxel_volume_um3()) as f32,
                };
                let tissue = (0..n)
                    .into_par_iter()
                    .map(|v| plan.fractions.tissue(v))
                    .collect();
                let single: [Vec<R32>; 3] =
                    std::array::from_fn(|d| R32::of_vec(op.face[d].clone()));
                // The held part of the diagonal is a float sum of the held links' conductances
                // in float, as a device sums them.
                let mut held = vec![0.0f32; n];
                for (c, &v) in op.voxel_of.iter().enumerate() {
                    for link in op.links_of(c) {
                        held[v as usize] += link.d as R32;
                    }
                }
                (
                    Precise::Single(Solver::new(Arc::new(single), op.dims, 1), fixed),
                    DIFFUSION_RTOL_SINGLE,
                    tissue,
                    held,
                )
            }
        };
        let mut diffusion = Diffusion {
            field: lane.field.clone(),
            dt: f64::NAN,
            rtol,
            kappa: f64::NAN,
            op: Arc::new(op),
            held_single,
            forced: preconditioner,
            restart_once: false,
            tissue,
            precise,
        };
        diffusion.set_step(dt);
        Ok(Some(diffusion))
    }

    /// The implicit diffusion in double of the operator `op`, of a lane of `field` (or of the
    /// class of its lanes, which share it), at the step `dt` s, solving up to `lanes` lanes
    /// together ([`Diffusion::solve`]): [`Diffusion::new`] of a lane whose operator `op` is, the
    /// same bits. Built on the threads of the rayon pool it is called in.
    ///
    /// Errors: [`VoxelError::Contract`] for a step that is not finite and positive.
    pub(crate) fn of_operator(
        op: Arc<DiffusionOperator>,
        field: &str,
        dt: f64,
        lanes: usize,
    ) -> Result<Diffusion, VoxelError> {
        check_step(field, dt)?;
        let mut diffusion = Diffusion {
            field: field.to_string(),
            dt: f64::NAN,
            rtol: DIFFUSION_RTOL_DOUBLE,
            kappa: f64::NAN,
            precise: Precise::Double(Solver::new(Arc::clone(&op.face), op.dims, lanes)),
            op,
            held_single: Vec::new(),
            forced: None,
            restart_once: false,
            tissue: Vec::new(),
        };
        diffusion.set_step(dt);
        Ok(diffusion)
    }

    /// Takes the diffusion to the step `h` s: the storages over the step, the diagonal, the
    /// diffusion number and the preconditioner it chooses ([`KAPPA_VCYCLE`]) with the multigrid
    /// built anew where it is the V-cycle, in place of those of the step before; the faces, the
    /// held links and the vectors of the conjugate gradient stay, so a rest of the steps (a step
    /// shortened to a stop) holds no second set of them. Nothing where `h` is the step already.
    /// Runs on the threads of the rayon pool it is called in.
    pub(crate) fn set_step(&mut self, h: f64) {
        if h.to_bits() == self.dt.to_bits() {
            return;
        }
        let kappa = self.op.kappa(h);
        // The step before's coefficients go first: the step's own are built in their place, so
        // the two sets never stand side by side.
        match &mut self.precise {
            Precise::Double(solver) => solver.clear(),
            Precise::Single(solver, _) => solver.clear(),
        }
        let vcycle = match self.forced {
            Some(p) => p == Preconditioner::VCycle,
            None => kappa > KAPPA_VCYCLE,
        };
        let op = &self.op;
        let volume: Vec<f64> = op.storage.par_iter().map(|&s| s / h).collect();
        let (dims, unknown) = (op.dims, &op.unknown[..]);
        match &mut self.precise {
            Precise::Double(solver) => {
                let view = OperatorView {
                    dims,
                    face: &solver.face,
                    held: &op.held,
                    volume: &volume,
                    unknown,
                };
                let diag = view.diagonal();
                let multigrid = vcycle.then(|| Multigrid::of_view(view));
                solver.set(diag, volume, multigrid);
            }
            Precise::Single(solver, _) => {
                // Every coefficient in float as a device holds it: the storages over the step
                // rounded from double, the diagonal a float sum of the float terms, each level of
                // the multigrid from the one before in float.
                let volume = R32::of_vec(volume);
                let held = &self.held_single;
                let diag = diagonal_of(dims, &solver.face, held, &volume, unknown);
                let multigrid = vcycle.then(|| {
                    let face = open_faces(dims, &solver.face, unknown);
                    Multigrid::of_finest(dims, face, diag.clone(), held.clone(), volume.clone())
                });
                solver.set(diag, volume, multigrid);
            }
        }
        (self.dt, self.kappa) = (h, kappa);
    }

    /// The step in s.
    pub fn dt(&self) -> f64 {
        self.dt
    }

    /// The diffusion number of the step, `kappa = dt max_c sum_f D_f / S_c` over the tissue
    /// cells with the conductances of their faces and their inflow held links: how far a step
    /// spreads a cell into its neighbours, which decides the preconditioner ([`KAPPA_VCYCLE`]).
    pub fn kappa(&self) -> f64 {
        self.kappa
    }

    /// The preconditioner of the solve.
    pub fn preconditioner(&self) -> Preconditioner {
        let vcycle = match &self.precise {
            Precise::Double(solver) => solver.multigrid.is_some(),
            Precise::Single(solver, _) => solver.multigrid.is_some(),
        };
        if vcycle {
            Preconditioner::VCycle
        } else {
            Preconditioner::Jacobi
        }
    }

    /// One step from the values `u` after the sweep (`u'`, the cells' values in the order of
    /// [`super::Transport::state`], the tissue cells first) to the step's end, written to `u`;
    /// `inflow_at_end` the inflow concentration of each boundary at the step's end; the amounts
    /// of the held links added to `totals`' inflow and outflow of their boundaries. In single
    /// precision each cell's amount is its fixed point's of its value, `rint(2^e S u)`
    /// (`Diffusion::step_fixed`). Runs on the threads of the rayon pool it is called in.
    ///
    /// Errors: [`VoxelError::Diffusion`] where the solve does not reach its tolerance (`u` then
    /// holds the values after the sweep).
    ///
    /// # Panics
    ///
    /// Where `inflow_at_end` or `totals` do not have a value per boundary of the plan, or `u`
    /// has fewer values than the tissue cells.
    pub fn step(
        &mut self,
        u: &mut [f64],
        inflow_at_end: &[f64],
        totals: &mut BoundaryTotals,
    ) -> Result<DiffusionStats, VoxelError> {
        let (stats, entering) = self.step_links(u, inflow_at_end)?;
        self.op.book(totals, &entering);
        Ok(stats)
    }

    /// [`Diffusion::step`], nothing booked: what its solve took and the amount that entered
    /// through each held link (in the order of the links' keys), below 0 where it left.
    ///
    /// Errors: those of [`Diffusion::step`].
    fn step_links(&mut self, u: &mut [f64], inflow_at_end: &[f64]) -> Result<Solved, VoxelError> {
        let fixed = match &self.precise {
            Precise::Double(_) => None,
            Precise::Single(_, fixed) => Some(*fixed),
        };
        match fixed {
            None => {
                let stats = self.solve_cells(u, inflow_at_end)?;
                let Precise::Double(solver) = &self.precise else {
                    unreachable!("the solve in double");
                };
                let applied = apply_flux_form(
                    &self.op,
                    self.dt,
                    Column::of(&solver.x),
                    u,
                    1,
                    0,
                    Column::of(inflow_at_end),
                );
                let stats = DiffusionStats {
                    floored: applied.floored,
                    floored_amount: applied.floored_amount,
                    ..stats
                };
                Ok((stats, applied.entering))
            }
            Some(fixed) => {
                let mut amounts: Vec<i64> = (self.op.voxel_of.par_iter().enumerate())
                    .map(|(c, &v)| {
                        let storage = fixed.sv * self.tissue[v as usize];
                        units(storage * u[c] as f32, fixed.two_e)
                    })
                    .collect();
                self.step_fixed(u, &mut amounts, inflow_at_end)
            }
        }
    }

    /// [`Diffusion::step`] in single precision on the fixed-point amounts `amounts` of the tissue
    /// cells (a unit `2^-e` mM um^3), which the step's fluxes change in integers: the amounts of
    /// the emulated sweep of a device ([`crate::partition::emulate`]). Each value moves by the
    /// units its cell gave and took over its storage in float. Nothing is booked: returns what its
    /// solve took and the amount that entered through each held link (`Diffusion::step_links`).
    ///
    /// Errors: those of [`Diffusion::step`].
    ///
    /// # Panics
    ///
    /// Those of [`Diffusion::step`], in double precision, and where `amounts` has fewer values
    /// than the tissue cells.
    pub(crate) fn step_fixed(
        &mut self,
        u: &mut [f64],
        amounts: &mut [i64],
        inflow_at_end: &[f64],
    ) -> Result<Solved, VoxelError> {
        let stats = self.solve_cells(u, inflow_at_end)?;
        let (floored, entering) = self.apply_fixed(u, amounts, inflow_at_end);
        Ok((DiffusionStats { floored, ..stats }, entering))
    }

    /// Solves the step's system from the values `u` after the sweep, a value per tissue cell
    /// ([`Diffusion::solve`] of one lane).
    ///
    /// Errors: those of [`Diffusion::solve`].
    fn solve_cells(
        &mut self,
        u: &[f64],
        inflow_at_end: &[f64],
    ) -> Result<DiffusionStats, VoxelError> {
        let solved = self.solve(&Sources::one(u, inflow_at_end));
        solved.map(|stats| stats[0]).map_err(|(_, e)| e)
    }

    /// Solves the step's systems of the lanes of `source` together in the diffusion's precision,
    /// each from its values after the sweep (read at the tissue cells) and its inflow
    /// concentration of each boundary at the step's end, with the operations, the iterations and
    /// the bits of the lane solved alone: the solutions in the solver's `x`
    /// ([`Diffusion::solution_into`] in double), 0 where the voxel is no tissue cell. Returns what
    /// each lane's solve took. Runs on the threads of the rayon pool it is called in.
    ///
    /// Errors: the first lane of `source` that does not reach its tolerance, by its position in
    /// it, with its [`VoxelError::Diffusion`] (naming the diffusion's field).
    ///
    /// # Panics
    ///
    /// Where `source` holds more lanes than the diffusion was built for.
    pub(crate) fn solve(
        &mut self,
        source: &Sources<'_>,
    ) -> Result<Vec<DiffusionStats>, (usize, VoxelError)> {
        let preconditioner = self.preconditioner();
        let grid = &*self.op;
        let solves = match &mut self.precise {
            Precise::Double(solver) => {
                let floor = DIFFUSION_RESIDUAL_FLOOR * f64::EPSILON * (1.0 + 2.0 * self.kappa);
                let rtol = self.rtol.max(floor);
                solver.solve(grid, source, rtol, true, self.restart_once)
            }
            Precise::Single(solver, _) => solver.solve(grid, source, self.rtol, false, false),
        };
        if let Some((lane, failed)) = solves.iter().enumerate().find(|(_, s)| !s.solved) {
            let error = VoxelError::Diffusion {
                field: self.field.clone(),
                time: f64::NAN,
                kappa: self.kappa,
                iterations: failed.iterations,
                residual: failed.residual,
            };
            return Err((lane, error));
        }
        Ok((solves.iter())
            .map(|solve| DiffusionStats {
                iterations: solve.iterations,
                restarts: solve.restarts,
                residual: solve.residual,
                preconditioner,
                floored: 0,
                floored_amount: 0.0,
            })
            .collect())
    }

    /// Writes the solutions of the last solve in double, of `lanes` lanes, to the lanes from
    /// `first` on of the rows `rows`, `[voxel][stride]` ([`Diffusion::solve`]). Runs on the
    /// threads of the rayon pool it is called in.
    ///
    /// # Panics
    ///
    /// Where the diffusion is one of single precision.
    pub(crate) fn solution_into(
        &self,
        lanes: usize,
        rows: &mut [f64],
        stride: usize,
        first: usize,
    ) {
        let Precise::Double(solver) = &self.precise else {
            panic!("the solution of a diffusion in double");
        };
        solver.solution_into(self.op.dims, lanes, rows, stride, first);
    }

    /// Applies the solution in single precision: each face's flux in units of the fixed point,
    /// `rint(k D (u''_c - w_f))` in float with `k = dt 2^e` and the conductances in float, taken
    /// from each cell's amount in the order of its row; its value moved by the units it moved over
    /// its storage in float, `u' + (m 2^-e) / S` (0 below 0, the amount kept: the balance stays
    /// exact), so that the amount's remainder over its value, which the sweep carries from step to
    /// step, stays the sweep's. Returns the cells floored and the amount that entered through
    /// each held link, its units'.
    fn apply_fixed(
        &self,
        u: &mut [f64],
        amounts: &mut [i64],
        inflow_at_end: &[f64],
    ) -> (u64, Vec<f64>) {
        let Precise::Single(solver, fixed) = &self.precise else {
            unreachable!("a step in fixed point is one of single precision");
        };
        let op = &*self.op;
        let k = self.dt as f32 * fixed.two_e;
        let x = &solver.x;
        let w = |link: &HeldLink| inflow_at_end[link.boundary as usize] as f32;
        let flux = |d: f32, a: f32, b: f32| units(d * (a - b), k);
        let tissue = op.voxel_of.len();
        let values = u[..tissue].par_chunks_mut(BLOCK);
        (values
            .zip(amounts[..tissue].par_chunks_mut(BLOCK))
            .enumerate())
        .for_each(|(k, (values, amounts))| {
            for (i, (u, amount)) in values.iter_mut().zip(amounts).enumerate() {
                let c = k * BLOCK + i;
                let v = op.voxel_of[c] as usize;
                let mut moved = 0;
                op.faces_of(&solver.face, v, |d, nb| moved -= flux(d, x[v], x[nb]));
                for link in op.links_of(c) {
                    moved -= flux(link.d as f32, x[v], w(link));
                }
                *amount += moved;
                let storage = fixed.sv * self.tissue[v];
                *u = f64::from(*u as f32 + (moved as f32 * fixed.inv_two_e) / storage);
            }
        });
        let floored = (u[..op.voxel_of.len()].par_iter_mut())
            .filter(|u| **u < 0.0)
            .map(|u| *u = 0.0)
            .count() as u64;
        let unit = 2f64.powi(-fixed.e);
        let entering = (op.links.iter())
            .map(|link| -(flux(link.d as f32, x[link.voxel], w(link)) as f64) * unit)
            .collect();
        (floored, entering)
    }
}

/// The lanes a solve takes together ([`Diffusion::solve`]): `lanes` lanes from `first` on of the
/// values after the sweep and of the inflow at the step's end.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sources<'a> {
    /// The values after the sweep, `[cell][stride]`, the tissue cells first.
    pub(crate) values: &'a [f64],
    /// The inflow concentration of each boundary at the step's end, `[boundary][stride]`.
    pub(crate) inflow: &'a [f64],
    /// The lanes of a row of the two.
    pub(crate) stride: usize,
    /// The first lane of the solve.
    pub(crate) first: usize,
    /// The lanes of the solve.
    pub(crate) lanes: usize,
}

impl<'a> Sources<'a> {
    /// One lane: the values `values` of the cells and the inflow `inflow` of the boundaries.
    fn one(values: &'a [f64], inflow: &'a [f64]) -> Sources<'a> {
        Sources {
            values,
            inflow,
            stride: 1,
            first: 0,
            lanes: 1,
        }
    }
}

/// The layout of the vectors of a solve of `lanes` lanes on a grid of `dims` voxels: by the rows
/// along x of the grid in the order of the voxels, a row holding its `nx` values of each lane in
/// turn, so that one pass over the rows serves every lane, each loop over a row runs over
/// neighbouring values of one lane, and a lane that is solved is skipped a row at a time. One
/// lane's layout is the order of the voxels.
#[derive(Debug, Clone, Copy)]
struct Layout {
    /// The voxels of the grid along x, y and z.
    dims: [usize; 3],
    /// The lanes.
    lanes: usize,
}

impl Layout {
    /// The values of a row: its lanes'.
    fn row_len(self) -> usize {
        self.dims[0] * self.lanes
    }

    /// The values of a vector.
    fn len(self) -> usize {
        self.dims.iter().product::<usize>() * self.lanes
    }

    /// The row `row` (`y + ny z`) of lane `lane` of the vector `v`.
    fn lane<R>(self, v: &[R], row: usize, lane: usize) -> &[R] {
        let nx = self.dims[0];
        &v[(row * self.lanes + lane) * nx..][..nx]
    }
}

/// A row along x of the grid.
#[derive(Debug, Clone, Copy)]
struct Row {
    /// Its y.
    y: usize,
    /// Its z.
    z: usize,
}

/// The parts of the vector `v` of `layout` of each row of bricks along x of the grid (the rows
/// of bricks by y and then z, [`RowSums::brick_rows`]): per layer of voxels of the row of bricks
/// its rows of that layer, which lie side by side in the vector.
fn brick_rows_mut<R>(layout: Layout, v: &mut [R]) -> Vec<Vec<&mut [R]>> {
    let [_, ny, _] = layout.dims;
    let [_, by, bz] = bricks(layout.dims);
    let mut parts: Vec<Vec<&mut [R]>> = (0..by * bz).map(|_| Vec::with_capacity(BRICK)).collect();
    let row_len = layout.row_len();
    for (z, layer) in v[..layout.len()].chunks_mut(ny * row_len).enumerate() {
        for (j, rows) in layer.chunks_mut(BRICK * row_len).enumerate() {
            parts[j + by * (z / BRICK)].push(rows);
        }
    }
    parts
}

/// One pass over the rows of the grid on the threads of the rayon pool it is called in:
/// `each(row, out, running)` with each row along x, its values of each vector of `out` (vectors
/// of `layout`, the row's lanes in turn) and the running sums its values add to
/// ([`Running::row`], `[component][x]`), whose sums over the grid `sums` holds after the pass
/// ([`RowSums::totals`]). A row of bricks along x is one task, which takes its rows by z and then
/// y, the order the sums of [`crate::reduce`] ask for; the rows of bricks are disjoint in every
/// vector, so the tasks write them side by side.
fn pass<R: Real, const W: usize>(
    layout: Layout,
    out: [&mut [R]; W],
    sums: &mut RowSums,
    each: impl Fn(Row, [&mut [R]; W], &mut [f64]) + Sync,
) {
    let [nx, ny, nz] = layout.dims;
    let [_, by, bz] = bricks(layout.dims);
    let components = sums.components();
    let row_len = layout.row_len();
    let mut parts = out.map(|v| brick_rows_mut(layout, v).into_iter());
    let units: Vec<[Vec<&mut [R]>; W]> = (0..by * bz)
        .map(|_| {
            parts
                .each_mut()
                .map(|p| p.next().expect("a part per row of bricks"))
        })
        .collect();
    (units.into_par_iter().zip(sums.brick_rows()))
        .enumerate()
        .for_each_init(
            || Running::new(nx, components),
            |running, (unit, (mut layers, partials))| {
                running.clear();
                let (j, k) = (unit % by, unit / by);
                for (layer, z) in (BRICK * k..nz.min(BRICK * (k + 1))).enumerate() {
                    let mut rows = layers.each_mut().map(|v| v[layer].chunks_mut(row_len));
                    for y in BRICK * j..ny.min(BRICK * (j + 1)) {
                        let out = rows
                            .each_mut()
                            .map(|r| r.next().expect("a row of the layer"));
                        each(Row { y, z }, out, running.row(y));
                    }
                }
                running.merge_into(partials);
            },
        );
}

/// The coefficients of the operator of a solve, read a row at a time.
#[derive(Debug, Clone, Copy)]
struct Coefficients<'a, R: Real> {
    /// The voxels of the grid along x, y and z.
    dims: [usize; 3],
    /// [`Solver::face`].
    face: &'a [Vec<R>; 3],
    /// [`Solver::diag`].
    diag: &'a [R],
    /// [`DiffusionOperator::unknown`].
    unknown: &'a [bool],
    /// [`Solver::zeros`].
    zeros: &'a [R],
}

/// The coefficients of the operator on `grid` of the faces' conductances `face` and the diagonal
/// `diag`, `zeros` a row of zeros.
fn coefficients<'a, R: Real>(
    grid: &'a DiffusionOperator,
    face: &'a [Vec<R>; 3],
    diag: &'a [R],
    zeros: &'a [R],
) -> Coefficients<'a, R> {
    Coefficients {
        dims: grid.dims,
        face,
        diag,
        unknown: &grid.unknown,
        zeros,
    }
}

/// The coefficients of a row's stencil ([`Coefficients::stencil`]).
#[derive(Debug, Clone, Copy)]
struct StencilRow<'a, R: Real> {
    /// The conductance of each voxel towards `+x`.
    x: &'a [R],
    /// The conductances towards `-y` and `+y`, zeros where the grid ends there.
    y: [&'a [R]; 2],
    /// The conductances towards `-z` and `+z`, zeros where the grid ends there.
    z: [&'a [R]; 2],
    /// The diagonal.
    diag: &'a [R],
    /// Whether each voxel is an unknown.
    unknown: &'a [bool],
}

/// A row of a lane of a vector with its four neighbouring rows ([`Coefficients::around`]).
#[derive(Debug, Clone, Copy)]
struct Around<'a, R: Real> {
    /// The row.
    row: &'a [R],
    /// The rows at `-y` and `+y`, zeros where the grid ends there.
    y: [&'a [R]; 2],
    /// The rows at `-z` and `+z`, zeros where the grid ends there.
    z: [&'a [R]; 2],
}

impl<'a, R: Real> Coefficients<'a, R> {
    /// The index of the row `row`, `y + ny z`.
    fn index(&self, row: Row) -> usize {
        row.y + self.dims[1] * row.z
    }

    /// The row `row` of the coefficient `values`, a value per voxel.
    fn row<T>(&self, values: &'a [T], row: Row) -> &'a [T] {
        let nx = self.dims[0];
        &values[self.index(row) * nx..][..nx]
    }

    /// Whether the row `row` has a row before it and one after it along y, and along z.
    fn neighbours(&self, row: Row) -> [[bool; 2]; 2] {
        let [_, ny, nz] = self.dims;
        [[row.y > 0, row.y + 1 < ny], [row.z > 0, row.z + 1 < nz]]
    }

    /// The coefficients of the stencil of the row `row`. Where the grid ends along y or z the
    /// conductances are a row of zeros, as the neighbouring row of [`Coefficients::around`] is,
    /// so that the term adds `+0`, which changes no bit of a sum from 0 of such terms (it is
    /// never `-0`): the bits of the sum without the term.
    fn stencil(&self, row: Row) -> StencilRow<'a, R> {
        let Row { y, z } = row;
        let [has_y, has_z] = self.neighbours(row);
        let of = |d: usize, has: bool, y: usize, z: usize| match has {
            true => self.row(&self.face[d], Row { y, z }),
            false => self.zeros,
        };
        StencilRow {
            x: self.row(&self.face[0], row),
            y: [
                of(1, has_y[0], y.saturating_sub(1), z),
                of(1, has_y[1], y, z),
            ],
            z: [
                of(2, has_z[0], y, z.saturating_sub(1)),
                of(2, has_z[1], y, z),
            ],
            diag: self.row(self.diag, row),
            unknown: self.row(self.unknown, row),
        }
    }

    /// The row `row` of lane `lane` of the vector `v` of `layout` and its neighbouring rows.
    fn around(&self, layout: Layout, v: &'a [R], row: Row, lane: usize) -> Around<'a, R> {
        let Row { y, z } = row;
        let [has_y, has_z] = self.neighbours(row);
        let of = |has: bool, y: usize, z: usize| match has {
            true => layout.lane(v, self.index(Row { y, z }), lane),
            false => self.zeros,
        };
        Around {
            row: of(true, y, z),
            y: [of(has_y[0], y.saturating_sub(1), z), of(has_y[1], y + 1, z)],
            z: [of(has_z[0], y, z.saturating_sub(1)), of(has_z[1], y, z + 1)],
        }
    }
}

/// The terms of a row's stencil but those along x: the coefficients and the rows, each cut to
/// the row's voxels.
struct Terms<'a, R: Real> {
    /// The conductances towards `-y`, `+y`, `-z` and `+z`.
    face: [&'a [R]; 4],
    /// The rows at `-y`, `+y`, `-z` and `+z`.
    rows: [&'a [R]; 4],
    /// The diagonal.
    diag: &'a [R],
    /// The row.
    row: &'a [R],
    /// Whether each voxel is an unknown.
    unknown: &'a [bool],
}

impl<R: Real> Terms<'_, R> {
    /// The value of the voxel `i` of the row: its diagonal times its value less `off`, the sum of
    /// its terms along x, with its terms along y and z added in their order; 0 where it is no
    /// unknown.
    #[inline(always)]
    fn at(&self, off: R, i: usize) -> R {
        let mut off = off;
        off += self.face[0][i] * self.rows[0][i];
        off += self.face[1][i] * self.rows[1][i];
        off += self.face[2][i] * self.rows[2][i];
        off += self.face[3][i] * self.rows[3][i];
        (self.diag[i] * self.row[i] - off).keep(self.unknown[i])
    }
}

/// `out = A s` of a row: per voxel `diag s` less its neighbours' conductances times their values
/// summed from 0 in the order `-x, +x, -y, +y, -z, +z`, 0 where the voxel is no unknown. The
/// row's ends, which have no neighbour along x on one side, are taken outside the loop over its
/// inside, which then holds no branch ([`Real::keep`]) and is vectorised.
#[inline(never)]
fn stencil_row<R: Real>(c: &StencilRow<'_, R>, s: &Around<'_, R>, out: &mut [R]) {
    let nx = out.len();
    let (fx, row) = (&c.x[..nx], &s.row[..nx]);
    let terms = Terms {
        face: [&c.y[0][..nx], &c.y[1][..nx], &c.z[0][..nx], &c.z[1][..nx]],
        rows: [&s.y[0][..nx], &s.y[1][..nx], &s.z[0][..nx], &s.z[1][..nx]],
        diag: &c.diag[..nx],
        row,
        unknown: &c.unknown[..nx],
    };
    if nx == 1 {
        out[0] = terms.at(R::ZERO, 0);
        return;
    }
    let mut off = R::ZERO;
    off += fx[0] * row[1];
    out[0] = terms.at(off, 0);
    for i in 1..nx - 1 {
        let mut off = R::ZERO;
        off += fx[i - 1] * row[i - 1];
        off += fx[i] * row[i + 1];
        out[i] = terms.at(off, i);
    }
    let mut off = R::ZERO;
    off += fx[nx - 2] * row[nx - 2];
    out[nx - 1] = terms.at(off, nx - 1);
}

/// Adds the products `a b` of a row to the running sums `running`, each in double (exact of two
/// floats), a zero where the voxel is no unknown: the bits of nothing added, since a running sum
/// from 0 is never `-0`.
fn dot_row<R: Real>(running: &mut [f64], unknown: &[bool], a: &[R], b: &[R]) {
    for (((sum, &unknown), &a), &b) in running.iter_mut().zip(unknown).zip(a).zip(b) {
        *sum += (a.wide() * b.wide()).keep(unknown);
    }
}

/// The Jacobi preconditioned residual of a voxel, `r / diag`, 0 where it is no unknown.
#[inline(always)]
fn jacobi_of<R: Real>(unknown: bool, r: R, diag: R) -> R {
    (r / diag).keep(unknown)
}

/// [`dot_row`] of the residual `r` of a row and its Jacobi preconditioned residual
/// ([`jacobi_of`] over `diag`).
fn dot_jacobi_row<R: Real>(running: &mut [f64], unknown: &[bool], r: &[R], diag: &[R]) {
    for (((sum, &unknown), &r), &diag) in running.iter_mut().zip(unknown).zip(r).zip(diag) {
        let z = jacobi_of(unknown, r, diag);
        *sum += (r.wide() * z.wide()).keep(unknown);
    }
}

/// `y += a x` of a row.
fn axpy_row<R: Real>(a: R, x: &[R], y: &mut [R]) {
    for (y, &x) in y.iter_mut().zip(x) {
        *y += a * x;
    }
}

/// The true residual of a row, `r = b - A x`, from `r = A x` ([`stencil_row`]).
fn residual_row<R: Real>(b: &[R], r: &mut [R]) {
    for (r, &b) in r.iter_mut().zip(b) {
        *r = b - *r;
    }
}

/// What a lane takes of a pass over the stencil ([`Solver::stencil`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stencil {
    /// Nothing: the lane is solved, or failed.
    Idle,
    /// `q = A p` and `p . q`.
    Matvec,
    /// The true residual `r = b - A x` and `r . r`.
    Residual,
}

/// What a lane takes of a pass over the directions ([`Solver::directions`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Direction<R: Real> {
    /// Nothing.
    Idle,
    /// `p = z + beta p`.
    Step(R),
    /// `p = z` and `r . z`: the conjugate gradient started anew from the residual.
    Restart,
}

/// What a lane of the conjugate gradient does next.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Next {
    /// An iteration.
    Iterate,
    /// The check of its true residual, the recurrence's being within the tolerance.
    Verify,
    /// Nothing: it converged, or failed.
    Done(bool),
}

/// A lane of the conjugate gradient: its own scalars, iterations and stop.
#[derive(Debug, Clone, Copy)]
struct LaneCg {
    /// What it does next.
    next: Next,
    /// `||b||`.
    b_norm: f64,
    /// The tolerance of `||r||`.
    tolerance: f64,
    /// `||r||`.
    r_norm: f64,
    /// `r . z`.
    rz: f64,
    /// Its iterations.
    iterations: u32,
    /// Its restarts.
    restarts: u32,
}

/// What a lane's solve took ([`Solver::solve`]).
#[derive(Debug, Clone, Copy)]
struct LaneSolve {
    /// Whether it converged.
    solved: bool,
    /// Its iterations.
    iterations: u32,
    /// Its restarts from the true residual.
    restarts: u32,
    /// Its residual relative to `||b||` (its absolute value where `b` is 0).
    residual: f64,
}

/// The sums a lane takes of a pass at most: `r . r` or `p . q`, then `b . b` and `r . z`.
const SUMS: usize = 3;

impl<R: Real> Solver<R> {
    /// The solver of the faces' conductances `face` on a grid of `dims` voxels for `lanes` lanes
    /// solved together, its diagonal, storages and preconditioner set by [`Solver::set`].
    fn new(face: Arc<[Vec<R>; 3]>, dims: [usize; 3], lanes: usize) -> Solver<R> {
        let n = dims.iter().product::<usize>() * lanes;
        Solver {
            face,
            diag: Vec::new(),
            volume: Vec::new(),
            multigrid: None,
            lanes,
            x: vec![R::ZERO; n],
            b: vec![R::ZERO; n],
            r: vec![R::ZERO; n],
            p: vec![R::ZERO; n],
            q: vec![R::ZERO; n],
            lane_r: Vec::new(),
            lane_z: Vec::new(),
            zeros: vec![R::ZERO; dims[0]],
            sums: RowSums::new(dims, SUMS * lanes),
        }
    }

    /// Drops the diagonal, the storages over the step and the multigrid of the step before.
    fn clear(&mut self) {
        (self.diag, self.volume, self.multigrid) = (Vec::new(), Vec::new(), None);
        (self.lane_r, self.lane_z) = (Vec::new(), Vec::new());
    }

    /// Sets the diagonal `diag`, the storages over the step `volume` and the multigrid of the
    /// V-cycle (`None` for Jacobi) of a step, dropping those of the step before first.
    fn set(&mut self, diag: Vec<R>, volume: Vec<R>, multigrid: Option<Multigrid<R>>) {
        let n = diag.len();
        (self.diag, self.volume) = (diag, volume);
        self.multigrid = multigrid.map(Box::new);
        if self.multigrid.is_some() {
            (self.lane_r, self.lane_z) = (vec![R::ZERO; n], vec![R::ZERO; n]);
        }
    }

    /// Solves the systems of the lanes of `source` together, each from `x = u'` of its values
    /// after the sweep and its inflow to the tolerance `rtol`, the solutions in `x` in the layout
    /// of the lanes ([`Layout`]); `verify` the stop of double precision on the true residual
    /// (restarting from it where the recurrence's was below the tolerance and it is not, and with
    /// `restart_once` at the first such stop whatever it is), else the stop of single precision on
    /// the recurrence's residual. Each pass over the grid serves every lane that takes it, each
    /// lane with its own scalars, iterations and stop: the operations and the bits of the lane
    /// solved alone, and a lane that is done is no longer written. Returns of each lane whether
    /// it converged, its iterations and restarts and its residual relative to `||b||`.
    ///
    /// A round is three passes at most: the stencil (`q = A p` with `p . q`, or the true residual
    /// of a lane that checks it), the update (`x`, `r` and by Jacobi the sums `r . r` and `r . z`
    /// of the new residual) and the directions (`p = z + beta p`); the start is two (the right-hand
    /// side and the iterate; the residual with its norms and by Jacobi the first direction). The
    /// V-cycle preconditions a lane at a time ([`Solver::precondition`]).
    fn solve(
        &mut self,
        grid: &DiffusionOperator,
        source: &Sources<'_>,
        rtol: f64,
        verify: bool,
        restart_once: bool,
    ) -> Vec<LaneSolve> {
        assert!(
            source.lanes <= self.lanes,
            "the lanes the solver was built for"
        );
        let layout = Layout {
            dims: grid.dims,
            lanes: source.lanes,
        };
        let jacobi = self.multigrid.is_none();
        self.load(grid, layout, source);
        self.start(grid, layout);
        let mut totals = self.sums.totals().to_vec();
        let mut cg: Vec<LaneCg> = (0..layout.lanes)
            .map(|l| {
                let [r2, b2, rz] = [0, 1, 2].map(|c| totals[SUMS * l + c]);
                let (b_norm, r_norm) = (b2.sqrt(), r2.sqrt());
                let tolerance = rtol * b_norm;
                LaneCg {
                    next: match r_norm <= tolerance {
                        true => Next::Done(true),
                        false => Next::Iterate,
                    },
                    b_norm,
                    tolerance,
                    r_norm,
                    rz,
                    iterations: 0,
                    restarts: 0,
                }
            })
            .collect();
        if !jacobi {
            for (l, lane) in cg.iter_mut().enumerate() {
                if lane.next == Next::Iterate {
                    lane.rz = self.precondition(grid, layout, l, None);
                }
            }
        }
        let mut stencil = vec![Stencil::Idle; layout.lanes];
        let mut alpha: Vec<Option<f64>> = vec![None; layout.lanes];
        let mut direction = vec![Direction::Idle; layout.lanes];
        loop {
            for (lane, stencil) in cg.iter_mut().zip(&mut stencil) {
                if lane.next == Next::Iterate {
                    if lane.iterations == DIFFUSION_MAX_ITERATIONS {
                        lane.next = Next::Done(false);
                    } else {
                        lane.iterations += 1;
                    }
                }
                *stencil = match lane.next {
                    Next::Iterate => Stencil::Matvec,
                    Next::Verify => Stencil::Residual,
                    Next::Done(_) => Stencil::Idle,
                };
            }
            if stencil.iter().all(|&s| s == Stencil::Idle) {
                break;
            }
            self.stencil(grid, layout, &stencil);
            totals.copy_from_slice(self.sums.totals());
            for (l, lane) in cg.iter_mut().enumerate() {
                (alpha[l], direction[l]) = (None, Direction::Idle);
                match lane.next {
                    Next::Iterate => {
                        let pq = totals[SUMS * l];
                        if pq > 0.0 && lane.rz.is_finite() {
                            alpha[l] = Some(lane.rz / pq);
                        } else {
                            lane.next = Next::Done(false);
                        }
                    }
                    // The recurrence's residual drifts from the true one: the true one decides,
                    // and where it is not within the tolerance the conjugate gradient restarts
                    // from it.
                    Next::Verify => {
                        lane.r_norm = totals[SUMS * l].sqrt();
                        if lane.r_norm <= lane.tolerance && !(restart_once && lane.restarts == 0) {
                            lane.next = Next::Done(true);
                        } else {
                            lane.restarts += 1;
                            direction[l] = Direction::Restart;
                            lane.next = Next::Iterate;
                        }
                    }
                    Next::Done(_) => {}
                }
            }
            if alpha.iter().any(Option::is_some) {
                self.update(grid, layout, &alpha);
                totals.copy_from_slice(self.sums.totals());
                for (l, lane) in cg.iter_mut().enumerate() {
                    if alpha[l].is_none() {
                        continue;
                    }
                    lane.r_norm = totals[SUMS * l].sqrt();
                    if lane.r_norm <= lane.tolerance {
                        lane.next = match verify {
                            true => Next::Verify,
                            false => Next::Done(true),
                        };
                    } else if jacobi {
                        let rz = totals[SUMS * l + 1];
                        direction[l] = Direction::Step(R::of(rz / lane.rz));
                        lane.rz = rz;
                    } else {
                        lane.rz = self.precondition(grid, layout, l, Some(lane.rz));
                    }
                }
            }
            if jacobi {
                if direction.iter().any(|&d| d != Direction::Idle) {
                    self.directions(grid, layout, &direction);
                    totals.copy_from_slice(self.sums.totals());
                    for (l, lane) in cg.iter_mut().enumerate() {
                        if direction[l] == Direction::Restart {
                            lane.rz = totals[SUMS * l];
                        }
                    }
                }
            } else {
                for (l, lane) in cg.iter_mut().enumerate() {
                    if direction[l] == Direction::Restart {
                        lane.rz = self.precondition(grid, layout, l, None);
                    }
                }
            }
        }
        cg.iter()
            .map(|lane| LaneSolve {
                solved: lane.next == Next::Done(true),
                iterations: lane.iterations,
                restarts: lane.restarts,
                residual: match lane.b_norm > 0.0 {
                    true => lane.r_norm / lane.b_norm,
                    false => lane.r_norm,
                },
            })
            .collect()
    }

    /// The right-hand sides `b` and the first iterates `x` of the lanes of `source` from their
    /// values after the sweep, in the precision: `x_v = u'_c` and `b_v = (S_c / dt) u'_c` plus
    /// `D_f w_f` of each inflow held link of the cell in the order of its row, 0 where the voxel
    /// is no cell.
    fn load(&mut self, grid: &DiffusionOperator, layout: Layout, source: &Sources<'_>) {
        let [nx, ny, _] = grid.dims;
        let volume = &self.volume;
        let (x, b) = (&mut self.x[..], &mut self.b[..]);
        pass(layout, [x, b], &mut self.sums, |row, [x, b], _| {
            let first = (row.y + ny * row.z) * nx;
            for i in 0..nx {
                let v = first + i;
                let c = grid.cell[v];
                if c == NONE {
                    for l in 0..layout.lanes {
                        (x[l * nx + i], b[l * nx + i]) = (R::ZERO, R::ZERO);
                    }
                    continue;
                }
                let c = c as usize;
                for l in 0..layout.lanes {
                    let k = source.first + l;
                    let uc = R::of(source.values[c * source.stride + k]);
                    let mut rhs = volume[v] * uc;
                    for link in grid.links_of(c) {
                        let w = source.inflow[link.boundary as usize * source.stride + k];
                        rhs += R::of(link.d) * R::of(w);
                    }
                    (x[l * nx + i], b[l * nx + i]) = (uc, rhs);
                }
            }
        });
    }

    /// The start of every lane in one pass: its true residual `r = b - A x` with the sums
    /// `r . r` and `b . b`, and by Jacobi its first direction `p = z = r / diag` with `r . z`.
    fn start(&mut self, grid: &DiffusionOperator, layout: Layout) {
        let nx = grid.dims[0];
        let jacobi = self.multigrid.is_none();
        let (r, p) = (&mut self.r[..], &mut self.p[..]);
        let (x, b) = (&self.x[..], &self.b[..]);
        let of = coefficients(grid, &self.face, &self.diag, &self.zeros);
        pass(layout, [r, p], &mut self.sums, |row, [r, p], running| {
            let c = of.stencil(row);
            let at = of.index(row);
            for l in 0..layout.lanes {
                let (r, p) = (&mut r[l * nx..][..nx], &mut p[l * nx..][..nx]);
                let b = layout.lane(b, at, l);
                stencil_row(&c, &of.around(layout, x, row, l), r);
                residual_row(b, r);
                let mut sums = running[SUMS * l * nx..][..SUMS * nx].chunks_mut(nx);
                let mut sum = || sums.next().expect("a lane's sums");
                dot_row(sum(), c.unknown, r, r);
                dot_row(sum(), c.unknown, b, b);
                if jacobi {
                    for (((p, &unknown), &r), &diag) in
                        p.iter_mut().zip(c.unknown).zip(&*r).zip(c.diag)
                    {
                        *p = jacobi_of(unknown, r, diag);
                    }
                    dot_jacobi_row(sum(), c.unknown, r, c.diag);
                }
            }
        });
    }

    /// The pass over the stencil of the lanes `ops`: `q = A p` with `p . q` of a lane that
    /// iterates, the true residual `r = b - A x` with `r . r` of a lane that checks it.
    fn stencil(&mut self, grid: &DiffusionOperator, layout: Layout, ops: &[Stencil]) {
        let nx = grid.dims[0];
        let (q, r) = (&mut self.q[..], &mut self.r[..]);
        let (x, b, p) = (&self.x[..], &self.b[..], &self.p[..]);
        let of = coefficients(grid, &self.face, &self.diag, &self.zeros);
        pass(layout, [q, r], &mut self.sums, |row, [q, r], running| {
            let c = of.stencil(row);
            let at = of.index(row);
            for (l, &op) in ops.iter().enumerate() {
                let sum = &mut running[SUMS * l * nx..][..nx];
                match op {
                    Stencil::Idle => {}
                    Stencil::Matvec => {
                        let q = &mut q[l * nx..][..nx];
                        let p = of.around(layout, p, row, l);
                        stencil_row(&c, &p, q);
                        dot_row(sum, c.unknown, p.row, q);
                    }
                    Stencil::Residual => {
                        let r = &mut r[l * nx..][..nx];
                        stencil_row(&c, &of.around(layout, x, row, l), r);
                        residual_row(layout.lane(b, at, l), r);
                        dot_row(sum, c.unknown, r, r);
                    }
                }
            }
        });
    }

    /// The pass of the update of the lanes with a step `alpha`: `x += alpha p`, `r -= alpha q`
    /// and the sum `r . r` of the new residual, by Jacobi also its `r . z` with `z = r / diag`.
    fn update(&mut self, grid: &DiffusionOperator, layout: Layout, alpha: &[Option<f64>]) {
        let nx = grid.dims[0];
        let jacobi = self.multigrid.is_none();
        let (x, r) = (&mut self.x[..], &mut self.r[..]);
        let (p, q) = (&self.p[..], &self.q[..]);
        let (diag, unknown) = (&self.diag[..], &grid.unknown[..]);
        let ny = grid.dims[1];
        pass(layout, [x, r], &mut self.sums, |row, [x, r], running| {
            let at = row.y + ny * row.z;
            let (diag, unknown) = (&diag[at * nx..][..nx], &unknown[at * nx..][..nx]);
            for (l, alpha) in alpha.iter().enumerate() {
                let Some(alpha) = *alpha else {
                    continue;
                };
                let (x, r) = (&mut x[l * nx..][..nx], &mut r[l * nx..][..nx]);
                axpy_row(R::of(alpha), layout.lane(p, at, l), x);
                axpy_row(R::of(-alpha), layout.lane(q, at, l), r);
                let (rr, rz) = running[SUMS * l * nx..][..2 * nx].split_at_mut(nx);
                dot_row(rr, unknown, r, r);
                if jacobi {
                    dot_jacobi_row(rz, unknown, r, diag);
                }
            }
        });
    }

    /// The pass of the directions of the lanes `ops` by Jacobi, `z = r / diag`: `p = z + beta p`
    /// of a lane that goes on, `p = z` with `r . z` of one that restarts.
    fn directions(&mut self, grid: &DiffusionOperator, layout: Layout, ops: &[Direction<R>]) {
        let [nx, ny, _] = grid.dims;
        let r = &self.r[..];
        let (diag, unknown) = (&self.diag[..], &grid.unknown[..]);
        pass(
            layout,
            [&mut self.p[..]],
            &mut self.sums,
            |row, [p], running| {
                let at = row.y + ny * row.z;
                let (diag, unknown) = (&diag[at * nx..][..nx], &unknown[at * nx..][..nx]);
                for (l, &op) in ops.iter().enumerate() {
                    let p = &mut p[l * nx..][..nx];
                    let r = layout.lane(r, at, l);
                    let rows = p.iter_mut().zip(unknown).zip(r).zip(diag);
                    match op {
                        Direction::Idle => {}
                        Direction::Step(beta) => {
                            for (((p, &unknown), &r), &diag) in rows {
                                *p = jacobi_of(unknown, r, diag) + beta * *p;
                            }
                        }
                        Direction::Restart => {
                            for (((p, &unknown), &r), &diag) in rows {
                                *p = jacobi_of(unknown, r, diag);
                            }
                            dot_jacobi_row(&mut running[SUMS * l * nx..][..nx], unknown, r, diag);
                        }
                    }
                }
            },
        );
    }

    /// Preconditions lane `lane` by one V-cycle on its residual from zero, `z = M r`, and sets
    /// its direction: `p = z + beta p` with `beta = r . z` over `before`, the `r . z` before it,
    /// or `p = z` where `before` is `None` (the start, a restart). The multigrid takes a value per
    /// voxel, so the lane's residual is copied out for it. Returns `r . z`.
    fn precondition(
        &mut self,
        grid: &DiffusionOperator,
        layout: Layout,
        lane: usize,
        before: Option<f64>,
    ) -> f64 {
        let nx = grid.dims[0];
        let multigrid = self.multigrid.as_mut().expect("the V-cycle's multigrid");
        let r = &self.r[..];
        (self.lane_r.par_chunks_mut(nx))
            .zip(self.lane_z.par_chunks_mut(nx))
            .enumerate()
            .for_each(|(at, (lane_r, lane_z))| {
                lane_r.copy_from_slice(layout.lane(r, at, lane));
                lane_z.fill(R::ZERO);
            });
        multigrid.vcycle(&self.lane_r, &mut self.lane_z);
        let z = &self.lane_z[..];
        let (unknown, ny) = (&grid.unknown[..], grid.dims[1]);
        pass::<R, 0>(layout, [], &mut self.sums, |row, [], running| {
            let at = row.y + ny * row.z;
            let unknown = &unknown[at * nx..][..nx];
            let sum = &mut running[SUMS * lane * nx..][..nx];
            dot_row(sum, unknown, layout.lane(r, at, lane), &z[at * nx..][..nx]);
        });
        let rz = self.sums.totals()[SUMS * lane];
        let beta = before.map(|before| R::of(rz / before));
        (self.p[..layout.len()].par_chunks_mut(layout.row_len()))
            .zip(z.par_chunks(nx))
            .for_each(|(p, z)| {
                let p = &mut p[lane * nx..][..nx];
                match beta {
                    None => p.copy_from_slice(z),
                    Some(beta) => {
                        for (p, &z) in p.iter_mut().zip(z) {
                            *p = z + beta * *p;
                        }
                    }
                }
            });
        rz
    }

    /// Writes the solutions of the last solve of `lanes` lanes on the grid of `dims` voxels to
    /// the lanes from `first` on of the rows `rows`, `[voxel][stride]`.
    fn solution_into(
        &self,
        dims: [usize; 3],
        lanes: usize,
        rows: &mut [f64],
        stride: usize,
        first: usize,
    ) {
        let nx = dims[0];
        let layout = Layout { dims, lanes };
        let x = &self.x[..];
        (rows.par_chunks_mut(nx * stride).enumerate()).for_each(|(at, rows)| {
            for l in 0..lanes {
                let x = layout.lane(x, at, l);
                for (row, &x) in rows.chunks_mut(stride).zip(x) {
                    row[first + l] = x.wide();
                }
            }
        });
    }
}

/// The sum of the conductances of the voxel `v`'s faces and held links of `op`.
fn diffusive_sum(op: &OperatorView, v: usize) -> f64 {
    let [nx, ny, _] = op.dims;
    let stride = [1, nx, nx * ny];
    let ijk = [v % nx, v / nx % ny, v / (nx * ny)];
    let mut sum = 0.0;
    for d in 0..3 {
        if ijk[d] > 0 && op.unknown[v - stride[d]] {
            sum += op.face[d][v - stride[d]];
        }
        if ijk[d] + 1 < op.dims[d] && op.unknown[v + stride[d]] {
            sum += op.face[d][v];
        }
    }
    sum + op.held[v]
}

/// What a step's solve took and the amount that entered through each held link
/// (`Diffusion::step_links`).
type Solved = (DiffusionStats, Vec<f64>);

/// The diffusion of one step ([`crate::partition::emulate::PartedSweep::step`]): what its solve
/// took and what its held links moved in the step, per link and per boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct DiffusedStep {
    /// What the solve took.
    pub stats: DiffusionStats,
    /// The amount that entered through each held link in the step in mM um^3 (in the order of
    /// the links' keys), below 0 where it left.
    pub links: Vec<f64>,
    /// The amounts the held links moved in the step, per boundary (no continuity).
    pub totals: BoundaryTotals,
}

/// The implicit diffusion of a transport's lane in its steps so far
/// ([`super::Transport::diffusion`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiffusionTally {
    /// The lane's diffusion class, by its index in the batch's classes
    /// ([`super::batch::DiffusionSet::classes`]); 0 on a CUDA device, whose transport takes one
    /// lane.
    pub class: usize,
    /// The method that solves its class's steps.
    pub method: DiffusionMethod,
    /// The diffusion number of the transport's step ([`Diffusion::kappa`]).
    pub kappa: f64,
    /// The preconditioner at the transport's step.
    pub preconditioner: Preconditioner,
    /// The steps diffused.
    pub steps: u64,
    /// The most iterations of a step (0 before the first).
    pub max_iterations: u32,
    /// The mean iterations of a step (0 before the first).
    pub mean_iterations: f64,
    /// The conjugate gradient's restarts from its true residual over the steps
    /// ([`DiffusionStats::restarts`]).
    pub restarts: u64,
    /// The tissue cells floored at 0 over the steps ([`DiffusionStats::floored`]).
    pub floored: u64,
    /// The amount in mM um^3 the floor added over the steps, outside the balance's terms
    /// ([`DiffusionStats::floored_amount`]).
    pub floored_amount: f64,
}

/// The diffusion of the steps of a field's emulated sweep on the CPU
/// ([`crate::partition::emulate::PartedSweep`]), one diffusion taken to the step of each step
/// ([`Diffusion::set_step`]: a rest of the steps, a step shortened to an output or a curve time
/// or one of two halves, rebuilds the step's coefficients alone, and the next whole step those of
/// the plan's step). A transport's lanes diffuse through their batch's diffusion
/// ([`super::batch_diffusion::BatchSteps`]).
#[derive(Debug)]
pub(crate) struct DiffusionSteps {
    /// The diffusion, at the step of the last step taken.
    diffusion: Diffusion,
}

impl DiffusionSteps {
    /// The diffusion of the steps of the lane `lane` over `plan` at the step `dt` s in
    /// `precision`, `None` where its field does not diffuse ([`Diffusion::new`]).
    ///
    /// Errors: those of [`Diffusion::new`].
    pub(crate) fn new(
        plan: &PhasePlan,
        lane: &Lane,
        dt: f64,
        precision: Precision,
    ) -> Result<Option<DiffusionSteps>, VoxelError> {
        let diffusion = Diffusion::new(plan, lane, dt, precision)?;
        Ok(diffusion.map(|diffusion| DiffusionSteps { diffusion }))
    }

    /// The diffusion of the step of `h` s from `t` of the cells of the lane `lane`, their values
    /// `u` after the sweep, and what it took and moved, nothing booked: a step of its own (the
    /// emulated sweep's, [`crate::partition::emulate::PartedSweep::step`]).
    ///
    /// Errors: those of [`Diffusion::step`], at the step's end.
    pub(crate) fn diffuse(
        &mut self,
        lane: &Lane,
        u: &mut [f64],
        t: f64,
        h: f64,
    ) -> Result<DiffusedStep, VoxelError> {
        self.diffuse_with(lane, t, h, |diffusion, end| diffusion.step_links(u, end))
    }

    /// [`DiffusionSteps::diffuse`] of the values `u` and their fixed-point amounts `amounts` in
    /// single precision (`Diffusion::step_fixed`).
    ///
    /// Errors: those of [`DiffusionSteps::diffuse`].
    pub(crate) fn diffuse_fixed(
        &mut self,
        lane: &Lane,
        u: &mut [f64],
        amounts: &mut [i64],
        t: f64,
        h: f64,
    ) -> Result<DiffusedStep, VoxelError> {
        self.diffuse_with(lane, t, h, |diffusion, end| {
            diffusion.step_fixed(u, amounts, end)
        })
    }

    /// The step of `h` s from `t` by `solve` of the diffusion at `h` and the inflow of the lane
    /// `lane` at the step's end, which returns what it took and each held link's amount; those
    /// booked per boundary into the step's totals.
    ///
    /// Errors: those of `solve`, at the step's end.
    fn diffuse_with(
        &mut self,
        lane: &Lane,
        t: f64,
        h: f64,
        solve: impl FnOnce(&mut Diffusion, &[f64]) -> Result<Solved, VoxelError>,
    ) -> Result<DiffusedStep, VoxelError> {
        let end: Vec<f64> = (lane.boundaries.iter())
            .map(|b| b.inflow.for_step(t, h))
            .collect();
        let n = end.len();
        let mut totals = BoundaryTotals {
            inflow: vec![0.0; n],
            outflow: vec![0.0; n],
            continuity: 0.0,
        };
        self.diffusion.set_step(h);
        let (stats, links) = solve(&mut self.diffusion, &end).map_err(|e| e.at(t + h))?;
        self.diffusion.op.book(&mut totals, &links);
        Ok(DiffusedStep {
            stats,
            links,
            totals,
        })
    }
}
