//! The implicit advection on the CPU, in double precision: first-order upwind backward Euler,
//! solved exactly by one sweep over the wavefronts of the plan's order ([`super::SweepOrder`]).
//! It is the reference a device's sweep equals bit for bit in double. The diffusion is not the
//! sweep's: an implicit step of its own follows each sweep ([`super::Diffusion`]).
//!
//! A step of `dt` from `t` gives each cell `c` of storage `S_c` its value
//!
//! ```text
//! u_c' = u_c + dt (adv - q_out u_c) / (S_c + dt q_out),   0 where that is below 0
//! q_in  = sum over the in-flows of q_f
//! q_out = q_in + Q_c   (q_in itself without a volume source)
//! adv   = sum over the in-flows of q_f v_f,    v_f = u_up' (a boundary's inflow at t + dt)
//! ```
//!
//! the solution of `S_c (u_c' - u_c) = dt sum_in q_f v_f - dt q_out u_c'`: the
//! in-flows of a cell come from cells of earlier wavefronts, whose new values the sweep has, and
//! the out-flows, which carry the cell's new value, are balanced by its in-flows, its volume
//! source `Q_c` ([`super::PhasePlan::source`]: agent-free water, which dilutes the cell where it
//! enters and concentrates it where it leaves) and its continuity residual `d_c` (R19,
//! [`super::PhasePlan::continuity`], net of the source), which the cell drops at `u_c'`: the amount
//! `dt d_c u_c'` is added to the compensation's. Without a source the step computes `q_in` where
//! it has `q_out`, the same operations and bits. The form of the update (an increment of the
//! value) keeps a value whose cell exchanges nothing bit for bit, and a constant field constant
//! where nothing has a source. A tissue cell's sums start from its in-flows from its well links,
//! summed from 0 in the order of the wells ("links first"), then run in the order of its row: its
//! tissue faces towards -z, -y, -x, +x, +y, +z, its boundary faces. A node's run over its edges
//! ascending, then its wells in their order, then its roots, each
//! well's terms in the shape of every ball sum ([`crate::wells::ball_sum`]): per segment of each
//! row of its ball's box between the grid's multiples of 16 along x, the segments' sums along the
//! row and the rows' sums (along x, by y and then z) combined in the fixed tree of
//! [`tree_combine`], the shape a device, or the cards holding parts of the ball, sum a node's
//! ball in. The parts of a partition ([`super::parts`]) step their cells with the same sums
//! ([`sums_in`]) and update ([`update`]), a cell's volume source included.
//!
//! A sweep steps the lanes of a batch side by side ([`super::batch::Lanes`]): the fields of one
//! phase that share its plan, each with its own porosity, initial value and inflows. Their values
//! are rows of `K` values per cell, `[cell][K]`, the lanes in the batch's order. A cell's operator
//! (its faces, links and boundary faces, their flows and its source) is read once for a chunk of
//! its lanes ([`width`]: all of them up to 8, chunks of 8 beyond), each lane's terms in a fixed
//! array the compiler keeps in registers: its out-flows `q_out` are every lane's, and each lane's
//! advected amount `adv` is summed in the order above, the operations of its field swept alone,
//! so that each lane has the bits of its field alone. The boundary faces' amounts, the
//! compensation's and the amounts are summed per lane, each in the shape of its field alone.
//!
//! Where the plan takes the trees apart ([`super::TreesApart`]) a step sweeps the inflow trees'
//! nodes, then sums each tissue cell's in-flows from its well links in a pass of their own
//! ([`links_before_at`], a part's [`links_before`]), sweeps the tissue starting from them, then
//! sums each draining well's
//! in-flows from its ball ([`balls_after`]) and sweeps the draining trees' nodes with them: the
//! same operations in the same order as the one chain, so the same bits.
//! Either way a step reads the well links with a flow and their flows from the plan's table
//! ([`super::wells::WellTable`]), which keeps the order of the walks of the wells' balls, and
//! walks no ball; a plan built without the table ([`super::PhasePlan::with_well_links`], where
//! the host does not hold it) walks the balls at each step for the same links, flows and bits.
//! In single precision a device carries the rounding of each new value as a remainder (R26),
//! `(S_c + dt q_out) (u_c'' - u_c')` of its value `u_c''` in double, into the cell's next step; in
//! double there is none.
//!
//! The boundary faces' amounts are summed per face over the steps (R27): blood entering carries
//! `dt q c_in(t + dt)` in, blood leaving `dt |q| u_c'` out. A boundary's totals sum its faces in
//! the order of their keys ([`super::PhasePlan::boundary_order`]).
//!
//! Every sum over the cells has a shape that does not depend on how the grid is cut
//! ([`crate::reduce`]): the tissue's per fixed brick of the grid, the nodes' per chunk of 4096
//! nodes, each combined in the fixed tree. The amounts are such sums of `S_c u_c`; the
//! compensation's amount is per brick and per chunk a compensated sum over the steps of the
//! step's sum of `dt d_c u_c'`, the bricks then the chunks combined in the fixed tree.
//!
//! A sweep reads its cells from a table in the order of its wavefronts
//! ([`super::fronts::FrontTable`]): by the position of each cell its faces with a flow into it
//! (the upwind cell and the flow), its boundary faces with one, its storage and its out-flows
//! `q_out`, each the `f64` the walk through the plan's faces computes ([`sums_in`]), so a step
//! over the table has the bits of the walk. The sweep of the whole grid writes each new value
//! twice, by the cell and by its position ([`InOrder`]): the faces read the upwind values by
//! their positions, in the wavefronts just before the cell's, and no value by the cell stands
//! between a cell and the next wavefront.
//!
//! The wavefronts of a sweep are one region of the rayon pool ([`sweep_fronts`]): the threads
//! take the blocks of the table, runs of [`CELLS_PER_TASK`] cells of a wavefront, one after the
//! other, and each block is swept once the wavefronts before its own are, by the thread that took
//! it or by one that would else wait for it. Each cell reads the values at `t` and the new values
//! of the earlier wavefronts and its thread writes its own: no value depends on the threads. A
//! block takes each part of its cells' rows over all its cells before the next
//! ([`sweep_block`]): the tissue cells' well links ([`link_in_flow`], or as the pass before the
//! tissue summed them), the faces, the nodes' balls ([`ball_sums`]), then the boundary faces and
//! the new values; each cell's sums still run in its row's order, as [`sums_in`] takes them for
//! one cell.
//!
//! A part of a partition sweeps its cells with the same step ([`sweep_fronts`],
//! [`super::parts`]): the new values of the cells of other parts upwind of its own stand where
//! its own cells' do, as received, and a node's ball segments of other parts' voxels are their
//! sums received ([`LinkSums::received`]).

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use rayon::prelude::*;

use super::batch::Lane;
use super::fronts::FrontTable;
use super::plan::{BoundaryFace, PhasePlan};
use crate::perfusion::BLOCK;
use crate::reduce::{
    Accumulator, Neumaier, Plain, brick_count, brick_sum, brick_sums, chunk_sum, chunk_sums,
    chunks, tree_combine,
};
use crate::wells::BallSum;

/// The cells of a block of a wavefront, which a thread of the pool sweeps at once
/// ([`super::fronts::FrontTable::blocks`]).
pub(crate) const CELLS_PER_TASK: usize = 64;

// The cells of a block that are due are the bits of a `u64` ([`sweep_block`]).
const _: () = assert!(CELLS_PER_TASK <= u64::BITS as usize);

/// The in-flows of a list of cells or wells summed in a pass of their own, per lane of a batch:
/// a row `[q, q u'_0, .., q u'_{K-1}]` of each, the in-flows `q` once, every lane's, and each
/// lane's advected amount, side by side so that a cell reads its sums at one place.
#[derive(Debug, Clone, Default)]
pub(crate) struct InFlows {
    /// The lanes, `K`.
    lanes: usize,
    /// The rows, `1 + K` values each.
    rows: Vec<f64>,
}

impl InFlows {
    /// The in-flows of `n` cells or wells of `lanes` lanes, each 0.
    pub(crate) fn new(n: usize, lanes: usize) -> InFlows {
        InFlows {
            lanes,
            rows: vec![0.0; n * (1 + lanes)],
        }
    }

    /// The in-flows of the `i`-th and the row of its lanes' advected amounts.
    pub(crate) fn get(&self, i: usize) -> (f64, &[f64]) {
        let row = &self.rows[i * (1 + self.lanes)..(i + 1) * (1 + self.lanes)];
        (row[0], &row[1..])
    }

    /// Whether it holds none (the trees in the chain, or no wells).
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// The state of an implicit transport of a batch's lanes on the CPU, each lane's values a column
/// of rows `[cell][K]`.
#[derive(Debug)]
pub(crate) struct Sweep {
    /// The porosity of each lane, of which its tissue cells' storages follow
    /// ([`super::PhasePlan::cell_storage`]).
    porosity: Vec<f64>,
    /// The concentration of each cell and lane in mM, `[cell][K]`.
    pub(crate) u: Vec<f64>,
    /// The new values of a step by the cell, `[cell][K]`, which become the cells' at its end.
    next: Vec<f64>,
    /// The new values of a step in the order of the sweep, by each cell's position in the
    /// sweep's table ([`super::PhasePlan::front_table`]), `[position][K]` ([`InOrder`]).
    swept: Vec<f64>,
    /// The amount that entered through each boundary face since time 0 in mM um^3, per lane
    /// (`[face][K]`), a compensated sum over the steps.
    inflow: Vec<Neumaier>,
    /// The amount that left through each boundary face since time 0 in mM um^3, `[face][K]`.
    outflow: Vec<Neumaier>,
    /// The amount the compensation of the continuity residual added since time 0 in mM um^3,
    /// per brick of the grid and then per chunk of the nodes ([`crate::reduce`]), per lane
    /// (`[part][K]`): each a compensated sum over the steps of the brick's or the chunk's sum of
    /// the step ([`Sweep::book`]).
    continuity: Vec<Neumaier>,
    /// The boundary faces in the order of their keys, which the totals sum them in
    /// ([`super::PhasePlan::boundary_order`]).
    face_order: Vec<u32>,
    /// Whether the sweep takes the trees apart from the tissue ([`Sweep::apart`]), else the one
    /// chain.
    apart: bool,
    /// With the trees apart ([`super::PhasePlan::trees_apart`]) the advected amounts of each
    /// tissue cell's in-flows from the nodes of its well links, summed in the pass before the
    /// tissue ([`links_before_at`]), by the cell's position among the tissue's wavefronts,
    /// `[position][K]`; empty with the trees in the chain or without wells.
    links: Vec<f64>,
    /// The positions among the tissue's wavefronts of the cells with a well link into them
    /// ([`linked_positions`]), found at the first step with the trees apart.
    linked: Option<Vec<u32>>,
    /// With the trees apart the in-flows of each well's node from its ball, those of the draining
    /// trees' wells summed in the pass after the tissue ([`balls_after`]); empty with the trees
    /// in the chain or without wells.
    balls: InFlows,
    /// Whether each well's node is of a draining tree, whose ball the pass after the tissue sums
    /// ([`super::order::phase_of`]); empty where `balls` is.
    draining: Vec<bool>,
}

/// Where the sums of a cell's well links come from: a tissue cell's in-flows from its nodes
/// summed by the cell itself or in the pass before the tissue ([`LinkSums::links`]), a node's
/// in-flows from its ball summed by the node itself or in the pass after the tissue
/// ([`LinkSums::ball`]); a node summing its ball takes the sums of the segments of its rows
/// ([`in_flow_segments`]): a segment of the sweep's own voxels summed from its links, one of
/// another part's voxels the sum that part sent. Each sum is the in-flows `q`, every lane's, and
/// the row of the lanes' advected amounts `q u'`.
pub(crate) trait LinkSums: Sync {
    /// Whether the voxel `voxel` (its position in the whole grid) is the sweep's own.
    fn own(&self, voxel: u64) -> bool;

    /// The sums `q` and `q u'` (a row of the lanes) received of the `k`-th segment of the well
    /// `well`'s ball whose links flow into its node, a segment of another part's voxels.
    fn received(&self, well: usize, k: usize) -> (f64, &[f64]);

    /// The in-flows of the tissue cell `c` from the nodes of its well links summed in the pass
    /// before the tissue ([`link_in_flow`]); `None` where the cell sums them itself.
    fn links(&self, _c: usize) -> Option<(f64, &[f64])> {
        None
    }

    /// The advected amounts of [`LinkSums::links`] of the tissue cell `c` for a sweep that has
    /// it at the position `p` of its table ([`sweep_fronts`]), which reads no in-flows (its
    /// table holds each cell's out-flows): as [`LinkSums::links`] holds them, or by the position.
    fn links_at(&self, _p: usize, c: usize) -> Option<&[f64]> {
        self.links(c).map(|(_, adv)| adv)
    }

    /// The in-flows of the node of the well `w` from its ball summed in the pass after the tissue
    /// ([`ball_in_flow`]); `None` where the node sums them itself.
    fn ball(&self, _w: usize) -> Option<(f64, &[f64])> {
        None
    }
}

/// The links of the sweep of the whole grid with the trees in the chain: every segment its own,
/// each cell summing its links itself.
pub(crate) struct Whole;

impl LinkSums for Whole {
    fn own(&self, _: u64) -> bool {
        true
    }

    fn received(&self, well: usize, k: usize) -> (f64, &[f64]) {
        unreachable!("segment {k} of well {well}: the whole grid's are its own")
    }
}

/// The links of the sweep of the whole grid with the trees apart ([`super::TreesApart`]): the
/// tissue cells' advected in-flows from their nodes summed in the pass before the tissue, by the
/// cell's position in the sweep's table, and the draining trees' nodes' in-flows from their
/// balls in the pass after it, by well.
pub(crate) struct Summed<'a> {
    /// The advected amounts of each tissue cell's in-flows from its nodes ([`links_before_at`]),
    /// `[position - first][K]`; empty where the plan has no wells.
    pub(crate) links: &'a [f64],
    /// The first position of the tissue's wavefronts.
    pub(crate) first: usize,
    /// The lanes, `K`.
    pub(crate) lanes: usize,
    /// The sums of each well's in-flows from its ball into its node ([`ball_in_flow`]), those of
    /// the draining trees' wells alone summed.
    pub(crate) balls: &'a InFlows,
}

impl LinkSums for Summed<'_> {
    fn own(&self, _: u64) -> bool {
        true
    }

    fn received(&self, well: usize, k: usize) -> (f64, &[f64]) {
        unreachable!("segment {k} of well {well}: the whole grid's are its own")
    }

    #[inline]
    fn links_at(&self, p: usize, _: usize) -> Option<&[f64]> {
        let at = (p - self.first) * self.lanes;
        Some(&self.links[at..at + self.lanes])
    }

    fn ball(&self, w: usize) -> Option<(f64, &[f64])> {
        Some(self.balls.get(w))
    }
}

/// A segment of a ball's row ([`crate::wells::segments`]) with a link flowing into the ball's
/// node ([`in_flow_segments`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct InFlowSegment {
    /// Its row in the ball's box.
    pub(crate) row: usize,
    /// Its segment, the grid's x over [`crate::partition::ALIGN`].
    pub(crate) segment: usize,
    /// The voxel of its first link flowing into the node (its position in the whole grid).
    pub(crate) voxel: u64,
    /// Its place among the ball's segments with a link flowing into the node, from 0.
    pub(crate) k: usize,
    /// Its in-flows `q` over its links flowing into the node, from `-0.0` in the order of the
    /// voxels (its advected amounts beside it, [`in_flow_segments`]); `None` for a segment not
    /// the sweep's own, whose values it does not read.
    pub(crate) sums: Option<f64>,
}

/// The sums of a node's well links' terms over a ball's box in the shape of every ball sum
/// ([`crate::wells::ball_sum`]), per lane of a chunk, reused from cell to cell.
#[derive(Debug, Default)]
pub(crate) struct Rows {
    /// The in-flows.
    q: BallSum,
    /// The in-flows times their upwind values, per lane of the chunk.
    adv: Vec<BallSum>,
}

/// The lanes of a chunk of a batch's lanes, which the sweep takes `W` at a time ([`width`]): its
/// first lane and its count, at most `W`; the chunk's lanes past it are padding, read as 0 and
/// never written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    /// The first lane.
    pub(crate) first: usize,
    /// The lanes.
    pub(crate) len: usize,
}

impl Span {
    /// The batch's lane of the chunk's lane `j`, `None` past the span (a lane of padding).
    #[inline]
    pub(crate) fn lane(self, j: usize) -> Option<usize> {
        (j < self.len).then_some(self.first + j)
    }

    /// `value(k)` of the batch's lane `k` of the chunk's lane `j`, 0 past the span: what a lane
    /// of padding reads.
    #[inline]
    pub(crate) fn padded(self, j: usize, value: impl FnOnce(usize) -> f64) -> f64 {
        self.lane(j).map_or(0.0, value)
    }

    /// The lanes `first + j` of `row` (a row of a batch's lanes) for `j < W`, 0 past the span.
    #[inline]
    fn read<const W: usize>(self, row: &[f64]) -> [f64; W] {
        std::array::from_fn(|j| {
            if j < self.len {
                row[self.first + j]
            } else {
                0.0
            }
        })
    }

    /// Writes the lanes `j < W` of `values` in the span to the lanes `first + j` of `row` (a row
    /// of a batch's lanes).
    #[inline]
    fn write<const W: usize>(self, values: &[f64; W], row: &mut [f64]) {
        for (j, &x) in values.iter().enumerate() {
            if j < self.len {
                row[self.first + j] = x;
            }
        }
    }

    /// The chunks of `W` lanes of a batch of `lanes` lanes, in their order.
    pub(crate) fn chunks<const W: usize>(lanes: usize) -> impl Iterator<Item = Span> {
        (0..lanes).step_by(W).map(move |first| Span {
            first,
            len: W.min(lanes - first),
        })
    }
}

/// The lanes the sweep takes at a time for a batch of `lanes` lanes: each lane's terms of a cell
/// in a fixed array, which the compiler keeps in registers: 1, 2 and 4 for batches of so many
/// lanes at most, else chunks of 8.
pub(crate) fn width(lanes: usize) -> usize {
    match lanes {
        1 => 1,
        2 => 2,
        3 | 4 => 4,
        _ => 8,
    }
}

/// Calls `$f::<W>($args)` with the chunk width `W` of a batch of `$lanes` lanes ([`width`]): the
/// sweep's and the partitioned sweep's ([`super::parts`], [`crate::partition::emulate`]).
macro_rules! by_width {
    ($lanes:expr, $f:ident $(::<$($t:ty),*>)? ($($arg:expr),* $(,)?)) => {
        match $crate::transport::sweep::width($lanes) {
            1 => $f::<1 $($(, $t)*)?>($($arg),*),
            2 => $f::<2 $($(, $t)*)?>($($arg),*),
            4 => $f::<4 $($(, $t)*)?>($($arg),*),
            _ => $f::<8 $($(, $t)*)?>($($arg),*),
        }
    };
}
pub(crate) use by_width;

/// The sums of the step of a cell in one lane: its out-flows `q_out` (its in-flows and its volume
/// source, every lane's) and the in-flows' advected amounts `adv` of the lane, each per second.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sums {
    /// The out-flows, `q_out = sum q_f + Q_c`: the in-flows and the cell's volume source
    /// ([`super::PhasePlan::source`]); without a source the in-flows alone, the same operations
    /// and bits.
    pub(crate) q_out: f64,
    /// The in-flows times their upwind values, `sum q_f v_f`.
    pub(crate) adv: f64,
}

/// The sums of the step of the cell `c` of `plan` in their order, for the `W` lanes of the chunk
/// `span`: `ahead(c, j)` the new value of the chunk's lane `j` of a cell upwind of it (0 past the
/// span), `coefficient` what a flow is read as (itself in double; rounded to `float` as a device
/// in single holds it), `end(b, j)` the inflow of the boundary `b` at the step's end in the
/// chunk's lane `j`, the links of `sums`: a tissue cell's in-flows from its nodes summed first
/// ([`link_in_flow`], or as `sums` holds them, [`LinkSums::links`]), then its faces
/// ([`face_sums`]) and its boundary faces ([`boundary_sums`]); a node's faces, then its in-flows
/// from its ball ([`ball_sums`]: per segment of the ball's rows, the segments `sums` holds as its
/// own from their links, the others' sums as received, each segment's sums added to its row's as
/// one term, `-0.0 + s` is `s`, the shape of every ball sum; or as `sums` holds them,
/// [`LinkSums::ball`]), then its roots. Each lane's advected amount goes to `adv`; the out-flows
/// `q_out`, every lane's, are returned.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sums_in<const W: usize>(
    plan: &PhasePlan,
    c: usize,
    span: Span,
    ahead: impl Fn(usize, usize) -> f64,
    coefficient: impl Fn(f64) -> f64,
    end: impl Fn(usize, usize) -> f64,
    rows: &mut Rows,
    sums: &impl LinkSums,
    adv: &mut [f64; W],
) -> f64 {
    let links = tissue_links(plan, c, span, &ahead, &coefficient, sums, adv);
    let mut partial = face_sums(plan, c, links, adv, &ahead, &coefficient);
    ball_sums(
        plan,
        c,
        span,
        &ahead,
        &coefficient,
        rows,
        sums,
        &mut partial.q_in,
        adv,
    );
    boundary_sums(plan, c, &coefficient, &end, partial, adv)
}

/// The in-flows of the cell `c` from the nodes of its well links: a tissue cell's as `sums` holds
/// them ([`LinkSums::links`], the lanes of `span`) or summed here ([`link_in_flow`]); 0 for a
/// node, whose links are its ball's ([`ball_sums`]). Their advected amounts per lane go to `adv`,
/// the in-flows are returned.
#[inline]
pub(crate) fn tissue_links<const W: usize>(
    plan: &PhasePlan,
    c: usize,
    span: Span,
    ahead: &impl Fn(usize, usize) -> f64,
    coefficient: &impl Fn(f64) -> f64,
    sums: &impl LinkSums,
    adv: &mut [f64; W],
) -> f64 {
    // A node's links are its ball's; without wells there are none (and no pass summed them).
    if c >= plan.tissue_cells || plan.wells.is_none() {
        *adv = [0.0; W];
        return 0.0;
    }
    match sums.links(c) {
        Some((q, summed)) => {
            *adv = span.read(summed);
            q
        }
        None => link_in_flow(plan, c, ahead, coefficient, adv),
    }
}

/// The in-flows of the tissue cell `c` from the nodes of its well links `sum q` (returned) and
/// each lane's advected amounts `sum q u'` (into `adv`, a lane each) with `u'` the node's new
/// value `ahead`, each from 0 in the order of the wells: the first sums of the cell's step (links
/// first), which the sweep with the trees apart takes in a pass before the tissue, the nodes they
/// come from swept by then ([`super::TreesApart`]). 0 without wells or links into the cell. The
/// links are the plan's table's ([`super::wells::WellTable`]), those flowing into the cell with
/// their flows as the walk of the wells' balls gives them, or, where the plan has no table, those
/// of the walk ([`super::PhasePlan::well_links`]).
#[inline]
pub(crate) fn link_in_flow<const W: usize>(
    plan: &PhasePlan,
    c: usize,
    ahead: &impl Fn(usize, usize) -> f64,
    coefficient: &impl Fn(f64) -> f64,
    adv: &mut [f64; W],
) -> f64 {
    *adv = [0.0; W];
    let mut q_in = 0.0;
    let Some(wells) = &plan.wells else {
        return q_in;
    };
    let mut add = |up: usize, flow: f64| {
        let q = coefficient(flow);
        q_in += q;
        for (j, a) in adv.iter_mut().enumerate() {
            *a += q * ahead(up, j);
        }
    };
    match &wells.table {
        Some(table) => {
            let (nodes, flows) = table.links_into(c);
            for (&up, &flow) in nodes.iter().zip(flows) {
                add(up as usize, flow);
            }
        }
        None => plan.well_links_of(c, |link, _| {
            if link.q > 0.0 {
                add(plan.other_cell(&link, false) as usize, link.q);
            }
        }),
    }
    q_in
}

/// The sums of a cell's row taken so far, every lane's, and where its boundary faces sit in its
/// row ([`super::PhasePlan::links`]); the lanes' advected amounts so far lie beside it.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Partial {
    /// The in-flows so far.
    q_in: f64,
    /// The first of the cell's boundary faces in [`super::PhasePlan::links`].
    bounds: usize,
    /// The end of the cell's row in [`super::PhasePlan::links`].
    row_end: usize,
}

/// The sums over the tissue faces and edges of the cell `c` after its in-flows from its well
/// links' nodes `links` ([`tissue_links`]), whose advected amounts per lane `adv` holds and adds
/// the faces' to: the sums of its row before its boundary faces ([`sums_in`]).
#[inline]
pub(crate) fn face_sums<const W: usize>(
    plan: &PhasePlan,
    c: usize,
    links: f64,
    adv: &mut [f64; W],
    ahead: &impl Fn(usize, usize) -> f64,
    coefficient: &impl Fn(f64) -> f64,
) -> Partial {
    let (from, to) = (plan.offsets[c], plan.offsets[c + 1]);
    let n_faces = plan.faces.len() as u32;
    let mut q_in = links;
    let mut at = from;
    for &f in &plan.links[from..to] {
        if f >= n_faces {
            break;
        }
        at += 1;
        let face = &plan.faces[f as usize];
        let (up, down) = (face.up as usize, face.down as usize);
        if down == c && face.flow > 0.0 {
            let q = coefficient(face.flow);
            q_in += q;
            for (j, a) in adv.iter_mut().enumerate() {
                *a += q * ahead(up, j);
            }
        }
    }
    Partial {
        q_in,
        bounds: at,
        row_end: to,
    }
}

/// Adds the in-flows of the node `c` from the balls of its wells to `q_in` and their advected
/// amounts to each lane's in `adv` (the chunk `span`), after its faces ([`sums_in`]): over its
/// wells in their order, each well's as `sums` holds it ([`LinkSums::ball`]) or summed here
/// ([`ball_in_flow`]); nothing for a tissue cell, whose links come first ([`tissue_links`]).
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn ball_sums<const W: usize>(
    plan: &PhasePlan,
    c: usize,
    span: Span,
    ahead: &impl Fn(usize, usize) -> f64,
    coefficient: &impl Fn(f64) -> f64,
    rows: &mut Rows,
    sums: &impl LinkSums,
    q_in: &mut f64,
    adv: &mut [f64; W],
) {
    let Some(wells) = &plan.wells else {
        return;
    };
    if c < plan.tissue_cells {
        return;
    }
    for &w in wells.wells_of_node(c - plan.tissue_cells) {
        let w = w as usize;
        let mut ball = [0.0; W];
        let q = match sums.ball(w) {
            Some((q, summed)) => {
                ball = span.read(summed);
                q
            }
            None => ball_in_flow(plan, w, span, ahead, coefficient, rows, sums, &mut ball),
        };
        *q_in += q;
        for (a, b) in adv.iter_mut().zip(ball) {
            *a += b;
        }
    }
}

/// The in-flows into the node of the well `w` from its ball `sum q` (returned) and each lane's
/// advected amounts `sum q u'` (into `adv`, the lanes of the chunk `span`) with `u'` the new value
/// `ahead` of the link's voxel, in the shape of every ball sum: per segment of the ball's rows
/// ([`in_flow_segments`]), the segments `sums` holds as its own summed from their links, the
/// others' as received, the segments' sums combined per row and the rows in the fixed tree
/// ([`crate::wells::ball_sum`]). The sweep with the trees apart takes it for the draining trees'
/// wells in a pass after the tissue ([`super::TreesApart`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn ball_in_flow<const W: usize>(
    plan: &PhasePlan,
    w: usize,
    span: Span,
    ahead: &impl Fn(usize, usize) -> f64,
    coefficient: &impl Fn(f64) -> f64,
    rows: &mut Rows,
    sums: &impl LinkSums,
    adv: &mut [f64; W],
) -> f64 {
    let Some(wells) = &plan.wells else {
        *adv = [0.0; W];
        return 0.0;
    };
    let n = wells.box_rows(w);
    let Rows {
        q: row_q,
        adv: row_adv,
    } = rows;
    row_q.start(n);
    row_adv.resize_with(W, BallSum::default);
    for sum in row_adv.iter_mut() {
        sum.start(n);
    }
    let own = |v: u64| sums.own(v);
    in_flow_segments(plan, w, own, coefficient, ahead, |s, own_adv: &[f64; W]| {
        let (q, terms) = match s.sums {
            Some(q) => (q, *own_adv),
            None => {
                let (q, row) = sums.received(w, s.k);
                (q, span.read(row))
            }
        };
        row_q.add(s.row, s.segment, q);
        for (sum, x) in row_adv.iter_mut().zip(terms) {
            sum.add(s.row, s.segment, x);
        }
    });
    for (a, sum) in adv.iter_mut().zip(row_adv.iter_mut()) {
        *a = sum.finish();
    }
    row_q.finish()
}

/// The out-flows `q_out` of the cell `c`, every lane's, from `partial` and its boundary faces, the
/// last part of its row ([`sums_in`]), and its volume source; the boundary faces' advected
/// amounts added to each lane's in `adv` with the inflow `end(b, j)` of the boundary `b` at the
/// step's end in the chunk's lane `j`.
#[inline]
pub(crate) fn boundary_sums<const W: usize>(
    plan: &PhasePlan,
    c: usize,
    coefficient: &impl Fn(f64) -> f64,
    end: &impl Fn(usize, usize) -> f64,
    partial: Partial,
    adv: &mut [f64; W],
) -> f64 {
    let Partial {
        mut q_in,
        bounds,
        row_end,
    } = partial;
    let n_faces = plan.faces.len();
    for &f in &plan.links[bounds..row_end] {
        let face = &plan.boundary_faces[f as usize - n_faces];
        let b = face.boundary as usize;
        if face.flow > 0.0 {
            let q = coefficient(face.flow);
            q_in += q;
            for (j, a) in adv.iter_mut().enumerate() {
                *a += q * end(b, j);
            }
        }
    }
    // The out-flows carry the in-flows and the cell's volume source, read as the flows are.
    match plan.source.get(c) {
        Some(&source) => q_in + coefficient(source),
        None => q_in,
    }
}

/// A segment the walk of a ball is at ([`in_flow_segments`]): its place, its in-flows so far
/// and its advected amounts per lane of a chunk of `W`.
type Open<const W: usize> = (InFlowSegment, (Option<f64>, [f64; W]));

/// Calls `each` with each segment of the rows of the well `w`'s ball ([`crate::wells::segments`])
/// with a link flowing into its node (`q < 0`), in the order of the box's voxels, and for a
/// segment of the voxels `own` holds its sums over those links: its in-flows `q =
/// coefficient(-q_link)` ([`InFlowSegment::sums`]) and its advected amounts `q u'` per lane of a
/// chunk of `W`, `u'` the new value `ahead(cell, j)` of the link's voxel, given beside it, each
/// from `-0.0` in the order of the voxels. A segment lies in one part of any partition (the cuts
/// sit at multiples of its edge), and the voxels of a segment not its own are not read (the
/// amounts beside it are no sums). The segments and their links are the plan's table's
/// ([`super::wells::WellTable`]) or, where the plan has none, those of the walk of the ball
/// ([`super::PhasePlan::well_links`]): the same links with the same flows in the same order.
pub(crate) fn in_flow_segments<const W: usize>(
    plan: &PhasePlan,
    w: usize,
    own: impl Fn(u64) -> bool,
    coefficient: impl Fn(f64) -> f64,
    ahead: impl Fn(usize, usize) -> f64,
    mut each: impl FnMut(InFlowSegment, &[f64; W]),
) {
    let Some(wells) = &plan.wells else {
        return;
    };
    // The sums of a segment the sweep holds: its in-flows and its advected amounts, each from
    // `-0.0`, and a link added to them.
    let start = |mine: bool| (mine.then_some(-0.0), [-0.0; W]);
    let add = |sums: &mut (Option<f64>, [f64; W]), up: usize, flow: f64| {
        if let (Some(q), adv) = sums {
            let flow = coefficient(flow);
            *q += flow;
            for (j, a) in adv.iter_mut().enumerate() {
                *a += flow * ahead(up, j);
            }
        }
    };
    let Some(table) = &wells.table else {
        // The walk of the ball: a segment ends where the next one's first link is met.
        let mut open: Option<Open<W>> = None;
        let mut k = 0;
        let mut close = |(segment, (q, adv)): Open<W>| {
            each(InFlowSegment { sums: q, ..segment }, &adv);
        };
        wells.of_well_in_segments(w, &plan.fractions, |row, segment, link| {
            // A flow of 0 or no number runs into no node.
            if link.q >= 0.0 || link.q.is_nan() {
                return;
            }
            if open.as_ref().map(|(s, _)| (s.row, s.segment)) != Some((row, segment)) {
                if let Some(done) = open.take() {
                    close(done);
                    k += 1;
                }
                let at = InFlowSegment {
                    row,
                    segment,
                    voxel: link.voxel,
                    k,
                    sums: None,
                };
                open = Some((at, start(own(link.voxel))));
            }
            if let Some((_, sums)) = &mut open {
                add(sums, plan.other_cell(&link, true) as usize, -link.q);
            }
        });
        if let Some(done) = open {
            close(done);
        }
        return;
    };
    for (k, s) in table.segments_of(w).enumerate() {
        let voxel = wells.voxel_of[s.cells[0] as usize];
        let mut sums = start(own(voxel));
        for (&up, &flow) in s.cells.iter().zip(s.flows) {
            add(&mut sums, up as usize, flow);
        }
        let segment = InFlowSegment {
            row: s.row,
            segment: s.segment,
            voxel,
            k,
            sums: sums.0,
        };
        each(segment, &sums.1);
    }
}

/// The sums of the in-flows into the node of each well of `plan` from its ball and of their
/// terms `q u'` of the lane `k` (`u'` the upwind voxel's value of the lane in `next`, the cells'
/// rows `[cell][lanes]` after a step), per 32 rows of the well's box, as a CUDA device's tasks of
/// the balls hold them after the step: each row's in the shape of every ball sum (per segment its
/// links from -0.0, its segments' sums from -0.0), a chunk's rows in the tree of
/// [`tree_combine`]; of the wells of the nodes that some ball's link flows into, by well and
/// chunk. For the tests ([`super::Transport::ball_chunk_sums`]), in double.
pub(crate) fn ball_chunk_sums(
    plan: &PhasePlan,
    next: &[f64],
    lanes: usize,
    k: usize,
) -> super::BallChunkSums {
    let Some(wells) = &plan.wells else {
        return Vec::new();
    };
    let nodes = plan.cells() - plan.tissue_cells;
    let mut all = Vec::new();
    for n in 0..nodes {
        let mut node = Vec::new();
        let mut flows_in = false;
        for &w in wells.wells_of_node(n) {
            let rows = wells.box_rows(w as usize);
            let mut q = vec![Plain(-0.0); rows];
            let mut adv = vec![Plain(-0.0); rows];
            // The open segment and its sums.
            let mut open: Option<(usize, usize)> = None;
            let (mut sq, mut sadv) = (-0.0, -0.0);
            wells.of_well_in_segments(w as usize, &plan.fractions, |row, segment, link| {
                if link.q < 0.0 {
                    if open != Some((row, segment)) {
                        if let Some((r, _)) = open {
                            q[r].0 += sq;
                            adv[r].0 += sadv;
                        }
                        (sq, sadv) = (-0.0, -0.0);
                        open = Some((row, segment));
                    }
                    let flow = -link.q;
                    sq += flow;
                    sadv += flow * next[plan.other_cell(&link, true) as usize * lanes + k];
                    flows_in = true;
                }
            });
            if let Some((r, _)) = open {
                q[r].0 += sq;
                adv[r].0 += sadv;
            }
            for (chunk, (q, adv)) in q.chunks(32).zip(adv.chunks(32)).enumerate() {
                let sums = [tree_combine(q).0, tree_combine(adv).0];
                node.push(((w, chunk as u32), sums));
            }
        }
        if flows_in {
            all.extend(node);
        }
    }
    all.sort_unstable_by_key(|(key, _)| *key);
    all
}

/// The new value in double of a cell of the value `uc` and the storage `storage` after the step
/// `h` with the sums `s` of its lane: `uc + h (adv - q_out uc) / (S + h q_out)`, 0 below 0. The one
/// update of a cell's value in a lane, the sweep's and the parts'.
pub(crate) fn update(uc: f64, storage: f64, s: Sums, h: f64) -> f64 {
    let value = uc + h * (s.adv - s.q_out * uc) / (storage + h * s.q_out);
    // The new value is a convex combination of values at least 0, scaled by `(S + h q_in) /
    // (S + h q_out) > 0` where the cell has a source (the transport's sink check keeps the
    // denominator above 0), which only the rounding of a value of exactly 0 takes below it, by
    // a few ulp of the cell's value (a sum of many terms up to 5 to 8): the floor removes that
    // rounding, and a value further below or NaN is a broken plan, not to pass silently.
    debug_assert!(
        value >= -8.0 * f64::EPSILON * uc,
        "the new value {value} from {uc} is below 0 beyond rounding"
    );
    if value < 0.0 { 0.0 } else { value }
}

/// Which cells of its wavefronts a sweep computes, and what it hears of a new value that changed
/// ([`sweep_fronts`]).
pub(crate) trait Visit: Sync {
    /// Whether the sweep tells [`Visit::changed`] of the new values that differ in their bits
    /// from the ones before.
    const TRACKS: bool;

    /// Whether the sweep computes the cell `c`.
    fn due(&self, c: usize) -> bool;

    /// The new value of the cell `c` differs in its bits from the one before in some lane.
    fn changed(&self, c: usize);
}

/// Every cell computed, nothing told: the sweep of a step.
pub(crate) struct Every;

impl Visit for Every {
    const TRACKS: bool = false;

    fn due(&self, _: usize) -> bool {
        true
    }

    fn changed(&self, _: usize) {}
}

/// The values a sweep reads and writes ([`sweep_fronts`]), each of a lane of a cell: the cell's
/// by its position in the sweep's table and by the cell, a face's upwind cell's as the table
/// names it ([`Upwind`]). No step writes a value at the step's start, so a cell stepped twice has
/// the same new value twice.
pub(crate) trait Values: Sync {
    /// The value at the step's start of lane `k` of the cell `c` at the position `p`.
    fn old(&self, p: usize, c: usize, k: usize) -> f64;

    /// The new value of lane `k` of the upwind cell `up` of a face, as the table names it.
    fn upwind(&self, up: usize, k: usize) -> f64;

    /// The new value of lane `k` of the cell `c`, which a well link reads.
    fn ahead(&self, c: usize, k: usize) -> f64;

    /// The new value of lane `k` of the cell `c` at the position `p` as it stands, before the
    /// step writes it.
    fn stands(&self, p: usize, c: usize, k: usize) -> f64;

    /// Writes the new value `value` of lane `k` of the cell `c` at the position `p`.
    fn write(&self, p: usize, c: usize, k: usize, value: f64);
}

/// The values of a sweep of the whole grid: the cells' values at the step's start, the new
/// values by the cell, and the new values a second time in the order of the sweep, by each
/// cell's position in the sweep's table, `[position][K]`, where the faces read them.
///
/// In the order of the sweep the upwind cells of a wavefront lie in the wavefronts just before
/// it, a few thousand values written a moment ago, while in the order of the cells they are
/// spread over the whole grid: the sums over the faces, on which every later wavefront waits,
/// run along the new values as they run along the table. A cell's own value is one read and one
/// write by the cell, places of their own which no other cell's step waits for.
struct InOrder<'a> {
    /// The lanes, `K`.
    lanes: usize,
    /// The values at the step's start, `[cell][K]`.
    old: &'a [f64],
    /// The new values by the cell, `[cell][K]`, the bits of an `f64` each.
    cells: &'a [AtomicU64],
    /// The new values by the position, `[position][K]`.
    swept: &'a [AtomicU64],
}

impl Values for InOrder<'_> {
    #[inline]
    fn old(&self, _: usize, c: usize, k: usize) -> f64 {
        self.old[c * self.lanes + k]
    }

    #[inline]
    fn upwind(&self, up: usize, k: usize) -> f64 {
        new_value(self.swept, self.lanes, up, k)
    }

    #[inline]
    fn ahead(&self, c: usize, k: usize) -> f64 {
        new_value(self.cells, self.lanes, c, k)
    }

    #[inline]
    fn stands(&self, _: usize, c: usize, k: usize) -> f64 {
        new_value(self.cells, self.lanes, c, k)
    }

    #[inline]
    fn write(&self, p: usize, c: usize, k: usize, value: f64) {
        let bits = value.to_bits();
        self.swept[p * self.lanes + k].store(bits, Ordering::Relaxed);
        self.cells[c * self.lanes + k].store(bits, Ordering::Relaxed);
    }
}

/// The values of a sweep that steps from values it keeps (a part's, which sweeps a step in
/// several passes): the values at the step's start `old` and the new values `new`, each by the
/// cell, `[cell][K]`. A face's upwind cell may be none of the sweep's own (a cell across a cut,
/// whose new value stands in `new` as received), so its table names the upwind cells by the cell
/// ([`Upwind::Cell`]).
pub(crate) struct Stepped<'a> {
    /// The lanes, `K`.
    pub(crate) lanes: usize,
    /// The values at the step's start.
    pub(crate) old: &'a [f64],
    /// The new values, the bits of an `f64` each.
    pub(crate) new: &'a [AtomicU64],
}

impl Values for Stepped<'_> {
    #[inline]
    fn old(&self, _: usize, c: usize, k: usize) -> f64 {
        self.old[c * self.lanes + k]
    }

    #[inline]
    fn upwind(&self, up: usize, k: usize) -> f64 {
        new_value(self.new, self.lanes, up, k)
    }

    #[inline]
    fn ahead(&self, c: usize, k: usize) -> f64 {
        new_value(self.new, self.lanes, c, k)
    }

    #[inline]
    fn stands(&self, _: usize, c: usize, k: usize) -> f64 {
        new_value(self.new, self.lanes, c, k)
    }

    #[inline]
    fn write(&self, _: usize, c: usize, k: usize, value: f64) {
        self.new[c * self.lanes + k].store(value.to_bits(), Ordering::Relaxed);
    }
}

/// What the threads of a sweep share of its progress ([`sweep_fronts`]), in the blocks of its
/// table ([`FrontTable::blocks`]): how far the blocks are taken, which of them are swept and how
/// many, the counts on a cache line each, since every thread writes both.
#[derive(Debug)]
struct Progress {
    /// The first block of the sweep.
    first: usize,
    /// The first block no thread has taken.
    taken: Padded<AtomicUsize>,
    /// The blocks swept, each counted once. A block is swept only after every block of the
    /// wavefronts before its own, so the count reaches the first block of a wavefront (from
    /// `first`) exactly when all the wavefronts before it are swept.
    count: Padded<AtomicUsize>,
    /// Whether each block is swept, from `first`.
    swept: Vec<AtomicBool>,
}

/// A value on a cache line of its own.
#[derive(Debug, Default)]
#[repr(align(128))]
struct Padded<T>(T);

/// The turns a thread of a sweep waits for the wavefronts before its block before it sweeps
/// what is left of them itself: about the time of a block, which a thread that holds its core
/// ends within.
const SPINS: u32 = 128;

impl Progress {
    /// The progress of a sweep of the blocks `blocks`, none taken or swept.
    fn new(blocks: &Range<usize>) -> Progress {
        Progress {
            first: blocks.start,
            taken: Padded(AtomicUsize::new(blocks.start)),
            count: Padded(AtomicUsize::new(0)),
            swept: blocks.clone().map(|_| AtomicBool::new(false)).collect(),
        }
    }

    /// Whether every block before `block` is swept, for `block` the first of a wavefront.
    fn swept_before(&self, block: usize) -> bool {
        self.count.0.load(Ordering::Acquire) >= block - self.first
    }

    /// Whether the block `block` is swept.
    fn is_swept(&self, block: usize) -> bool {
        self.swept[block - self.first].load(Ordering::Acquire)
    }

    /// Tells that the block `block` is swept, whichever threads swept it.
    fn tell(&self, block: usize) {
        if !self.swept[block - self.first].swap(true, Ordering::AcqRel) {
            self.count.0.fetch_add(1, Ordering::AcqRel);
        }
    }
}

/// The blocks a thread of a sweep takes at once of a wavefront of `len` cells swept by `threads`
/// threads: about a quarter of a thread's share of it, so that the threads end a wavefront close
/// together, at least one and at most 16.
fn task_blocks(len: usize, threads: usize) -> usize {
    (len / (4 * threads * CELLS_PER_TASK)).clamp(1, 16)
}

/// Sweeps the cells of `plan` of the wavefronts `fronts` of `table` ([`FrontTable`], the plan's
/// cells in the order of a sweep), one wavefront after the other, for the lanes of the porosities
/// `porosity` (`K`, a lane each) and the values `values`: the step of `h` s with the boundaries'
/// inflow `end` at its end (`[boundary][K]`), the links' sums from `sums`, of the cells `visit`
/// takes as due.
///
/// The sweep is one region of the rayon pool it is called in, whatever the number of its
/// wavefronts, over the blocks of the table, the cells of a wavefront in runs of
/// [`CELLS_PER_TASK`]. Each thread takes the next blocks no thread has taken ([`task_blocks`])
/// and sweeps each of them once every wavefront before the block's is swept ([`Progress`]): it
/// waits a moment for them and then sweeps their blocks that are not swept itself, so no thread
/// waits for one that lost its core. Wavefronts of a few cells pass through one thread's task
/// after the other without a region of their own, and as many threads sweep as the mean
/// wavefront has blocks.
///
/// Every schedule gives the same bits: a cell's sums read the new values of cells of earlier
/// wavefronts alone ([`super::SweepOrder`]), which are written before its block is swept, and
/// its value at the step's start, which no step writes ([`Values`]). A block swept by two
/// threads is computed twice from the same values, so both write the same bits; and a thread
/// tells of the values of a block that changed before it writes any of them ([`sweep_block`]),
/// so whichever thread writes a changed value, it is told of by the time its block is swept.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sweep_fronts<V: Visit>(
    plan: &PhasePlan,
    table: &FrontTable,
    fronts: Range<usize>,
    porosity: &[f64],
    values: &impl Values,
    h: f64,
    end: &[f64],
    sums: &impl LinkSums,
    visit: &V,
) {
    let lanes = porosity.len();
    by_width!(
        lanes,
        sweep_fronts_in::<V>(plan, table, fronts, porosity, values, h, end, sums, visit)
    );
}

/// [`sweep_fronts`] with the lanes in chunks of `W`.
#[allow(clippy::too_many_arguments)]
fn sweep_fronts_in<const W: usize, V: Visit>(
    plan: &PhasePlan,
    table: &FrontTable,
    fronts: Range<usize>,
    porosity: &[f64],
    values: &impl Values,
    h: f64,
    end: &[f64],
    sums: &impl LinkSums,
    visit: &V,
) {
    let blocks = table.blocks(fronts.clone());
    if blocks.is_empty() {
        return;
    }
    let progress = Progress::new(&blocks);
    let threads = (rayon::current_num_threads().min(blocks.len() / fronts.len())).max(1);
    let work = || {
        let mut scratch = Scratch::default();
        let mut sweep = |block: usize, positions: Range<usize>| {
            sweep_block::<W, V>(
                plan,
                table,
                positions,
                porosity,
                values,
                h,
                end,
                sums,
                visit,
                &mut scratch,
            );
            progress.tell(block);
        };
        // Every block before it is swept.
        let mut floor = blocks.start;
        let mut taken = progress.taken.0.load(Ordering::Relaxed);
        while taken < blocks.end {
            // The task's length follows from the wavefront it starts in; it may run on into the
            // next ones.
            let len = task_blocks(table.front_of(taken).positions.len(), threads);
            let to = (taken + len).min(blocks.end);
            let took = (progress.taken.0).compare_exchange_weak(
                taken,
                to,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
            if let Err(now) = took {
                taken = now;
                continue;
            }
            for block in taken..to {
                let front = table.front_of(block);
                if floor < front.first {
                    // The wavefronts before the block's: swept by now, or in a moment by the
                    // threads that took their blocks, or else here, in their order.
                    let mut turns = 0;
                    while !progress.swept_before(front.first) && turns < SPINS {
                        turns += 1;
                        std::hint::spin_loop();
                    }
                    if !progress.swept_before(front.first) {
                        for before in floor..front.first {
                            if !progress.is_swept(before) {
                                sweep(before, table.front_of(before).block(before));
                            }
                        }
                    }
                    floor = front.first;
                }
                sweep(block, front.block(block));
            }
            taken = progress.taken.0.load(Ordering::Relaxed);
        }
    };
    if threads <= 1 {
        work();
    } else {
        rayon::scope(|scope| {
            for _ in 1..threads {
                scope.spawn(|_| work());
            }
            work();
        });
    }
}

/// What a thread of a sweep keeps from block to block ([`sweep_block`]).
#[derive(Debug, Default)]
struct Scratch {
    /// The sums of a node's ball.
    rows: Rows,
    /// The new values of a block, `[cell of the block][K]`.
    new: Vec<f64>,
}

/// The step of the cells of the positions `positions` of `table`, a block of it: cells of one
/// wavefront, at most [`CELLS_PER_TASK`] ([`sweep_fronts`]), with the lanes in chunks of `W`.
///
/// Each part of the cells' sums is taken over the whole block before the next: the tissue cells'
/// well links (none in the beads mode, or summed before), the faces, the nodes' balls, then the
/// boundary faces and the new values. The cells of a wavefront read no new value of one another,
/// so each cell's sums run in the order of its row, the bits of [`sums_in`]. Each loop stays
/// small and its own: the faces' loop, the hot one, runs along the table's arrays and is not
/// shaped by the well links' code around it. A cell's out-flows are the table's, so the parts sum
/// its advected amounts alone. Which cells are due is taken once and holds for every part.
///
/// The new values of the block are written last, all of them, after `visit` is told of the cells
/// whose values change: a value that changed is told of before it is written, whichever threads
/// sweep the block ([`sweep_fronts`]).
#[allow(clippy::too_many_arguments)]
fn sweep_block<const W: usize, V: Visit>(
    plan: &PhasePlan,
    table: &FrontTable,
    positions: Range<usize>,
    porosity: &[f64],
    values: &impl Values,
    h: f64,
    end: &[f64],
    sums: &impl LinkSums,
    visit: &V,
    scratch: &mut Scratch,
) {
    let lanes = porosity.len();
    let cells = table.cells(positions.clone());
    let Scratch { rows, new } = scratch;
    new.resize(CELLS_PER_TASK * lanes, 0.0);
    let mut due = 0u64;
    for (i, &c) in cells.iter().enumerate() {
        if visit.due(c as usize) {
            due |= 1 << i;
        }
    }
    let is_due = |i: usize| due & (1 << i) != 0;
    for span in Span::chunks::<W>(lanes) {
        let mut advs = [[0.0f64; W]; CELLS_PER_TASK];
        let advs = &mut advs[..cells.len()];
        let ahead = |c: usize, j: usize| span.padded(j, |k| values.ahead(c, k));
        let coefficient = |x: f64| x;
        if plan.wells.is_some() {
            let rest = cells.iter().zip(advs.iter_mut());
            for (i, (p, (&c, adv))) in positions.clone().zip(rest).enumerate() {
                let c = c as usize;
                // A node's links are its ball's.
                if is_due(i) && c < plan.tissue_cells {
                    match sums.links_at(p, c) {
                        Some(summed) => *adv = span.read(summed),
                        None => {
                            link_in_flow(plan, c, &ahead, &coefficient, adv);
                        }
                    }
                }
            }
        }
        for (i, (p, adv)) in positions.clone().zip(advs.iter_mut()).enumerate() {
            if is_due(i) {
                let (ups, flows) = table.faces(p);
                for (&up, &q) in ups.iter().zip(flows) {
                    for (j, a) in adv.iter_mut().enumerate() {
                        *a += q * span.padded(j, |k| values.upwind(up as usize, k));
                    }
                }
            }
        }
        if plan.wells.is_some() {
            for (i, (&c, adv)) in cells.iter().zip(advs.iter_mut()).enumerate() {
                // A tissue cell has no ball.
                if is_due(i) && c as usize >= plan.tissue_cells {
                    let (c, mut q) = (c as usize, 0.0);
                    ball_sums(plan, c, span, &ahead, &coefficient, rows, sums, &mut q, adv);
                }
            }
        }
        let rest = cells.iter().zip(advs.iter_mut().zip(new.chunks_mut(lanes)));
        for (i, (p, (&c, (adv, new)))) in positions.clone().zip(rest).enumerate() {
            if !is_due(i) {
                continue;
            }
            let (bounds, flows) = table.bounds(p);
            for (&b, &q) in bounds.iter().zip(flows) {
                for (j, a) in adv.iter_mut().enumerate() {
                    *a += q * span.padded(j, |k| end[b as usize * lanes + k]);
                }
            }
            let c = c as usize;
            let (storage, q_out) = (table.storage(p, c), table.q_out(p));
            for (j, &a) in adv.iter().enumerate().take(span.len) {
                let k = span.first + j;
                let s = Sums { q_out, adv: a };
                new[k] = update(values.old(p, c, k), storage.of(porosity[k]), s, h);
            }
        }
    }
    let rest = cells.iter().zip(new.chunks(lanes));
    if V::TRACKS {
        for (i, (p, (&c, new))) in positions.clone().zip(rest.clone()).enumerate() {
            let c = c as usize;
            let differs = |(k, x): (usize, &f64)| values.stands(p, c, k).to_bits() != x.to_bits();
            if is_due(i) && new.iter().enumerate().any(differs) {
                visit.changed(c);
            }
        }
    }
    for (i, (p, (&c, new))) in positions.zip(rest).enumerate() {
        if is_due(i) {
            for (k, &value) in new.iter().enumerate() {
                values.write(p, c as usize, k, value);
            }
        }
    }
}

/// The pass before the tissue of a sweep with the trees apart: the in-flows of each tissue cell of
/// `plan` that `due` takes from the nodes of its well links ([`link_in_flow`]) into `links`, the
/// nodes' new values in `next` (the inflow trees', swept by then, `[cell][K]` of the lanes of
/// `links`), on the threads of the rayon pool.
pub(crate) fn links_before(
    plan: &PhasePlan,
    next: &[AtomicU64],
    due: impl Fn(usize) -> bool + Sync,
    links: &mut InFlows,
) {
    by_width!(links.lanes, links_before_in(plan, next, due, links));
}

/// [`links_before`] with the lanes in chunks of `W`.
fn links_before_in<const W: usize>(
    plan: &PhasePlan,
    next: &[AtomicU64],
    due: impl Fn(usize) -> bool + Sync,
    links: &mut InFlows,
) {
    let lanes = links.lanes;
    (links.rows.par_chunks_mut(BLOCK * (1 + lanes)).enumerate()).for_each(|(b, rows)| {
        for (i, row) in rows.chunks_mut(1 + lanes).enumerate() {
            let c = b * BLOCK + i;
            if due(c) {
                let ahead = |u: usize, k: usize| new_value(next, lanes, u, k);
                link_in_flow_row::<W>(plan, c, &ahead, row);
            }
        }
    });
}

// The bits of an `f64` are an `AtomicU64`'s in place ([`bits_of`]).
const _: () = assert!(align_of::<AtomicU64>() == align_of::<f64>());

/// The values `values` as the bits of each, which the threads of a sweep read and write side by
/// side for as long as the values are borrowed.
fn bits_of(values: &mut [f64]) -> &[AtomicU64] {
    let bits = std::ptr::from_mut(values) as *const [AtomicU64];
    // SAFETY: an `AtomicU64` has the size and the bit validity of a `u64`, so of an `f64`, and
    // its alignment (asserted above); the values are borrowed exclusively for the lifetime of
    // the result, so they are read and written through the atomics alone.
    unsafe { &*bits }
}

/// Which of the positions `positions` of `table`, tissue cells of `plan`, have a well link with
/// a flow into the cell ([`link_in_flow`]), counted from the first of `positions`, ascending: the
/// cells the pass before the tissue sums ([`links_before_at`]), found once for a sweep. The
/// others' in-flows from the links are 0 at every step.
fn linked_positions(plan: &PhasePlan, table: &FrontTable, positions: Range<usize>) -> Vec<u32> {
    let cells = table.cells(positions);
    let linked = |&(_, &c): &(usize, &u32)| {
        link_in_flow::<1>(plan, c as usize, &|_, _| 0.0, &|x| x, &mut [0.0]) > 0.0
    };
    let of_run = |(run, cells): (usize, &[u32])| -> Vec<u32> {
        let at = cells.iter().enumerate().filter(linked);
        // A position is below the count of the cells, which a `u32` holds.
        at.map(|(i, _)| (run * BLOCK + i) as u32).collect()
    };
    let runs: Vec<Vec<u32>> = cells.par_chunks(BLOCK).enumerate().map(of_run).collect();
    runs.concat()
}

/// The pass before the tissue of a sweep of the whole grid with the trees apart: the advected
/// amounts of the in-flows of the tissue cells with a well link into them, at the positions
/// `linked` of `positions` of `table` ([`linked_positions`]), from the nodes of their links
/// ([`link_in_flow`]) into `links` (`[position][K]` of `lanes` lanes, from the first of
/// `positions`; the rows of the other positions stay the 0 they are), `ahead(cell, lane)` the
/// nodes' new values (the inflow trees', swept by then), on the threads of the rayon pool.
fn links_before_at(
    plan: &PhasePlan,
    table: &FrontTable,
    positions: Range<usize>,
    linked: &[u32],
    ahead: &(impl Fn(usize, usize) -> f64 + Sync),
    lanes: usize,
    links: &mut [f64],
) {
    assert_eq!(links.len(), positions.len() * lanes, "a row per position");
    by_width!(
        lanes,
        links_before_at_in(plan, table, positions, linked, ahead, lanes, links)
    );
}

/// [`links_before_at`] with the lanes in chunks of `W`.
fn links_before_at_in<const W: usize>(
    plan: &PhasePlan,
    table: &FrontTable,
    positions: Range<usize>,
    linked: &[u32],
    ahead: &(impl Fn(usize, usize) -> f64 + Sync),
    lanes: usize,
    links: &mut [f64],
) {
    let cells = table.cells(positions);
    // Each position is one thread's: the rows are written side by side.
    let rows = bits_of(links);
    linked.par_chunks(BLOCK).for_each(|run| {
        for &p in run {
            let (p, c) = (p as usize, cells[p as usize] as usize);
            for span in Span::chunks::<W>(lanes) {
                let ahead = |u: usize, j: usize| span.padded(j, |k| ahead(u, k));
                let mut adv = [0.0; W];
                link_in_flow(plan, c, &ahead, &|x| x, &mut adv);
                let row = &rows[p * lanes + span.first..][..span.len];
                for (bits, a) in row.iter().zip(adv) {
                    bits.store(a.to_bits(), Ordering::Relaxed);
                }
            }
        }
    });
}

/// The new value of lane `k` of the cell `c` in `next` (`[cell][K]` of `lanes` lanes, the bits of
/// an `f64` each).
#[inline]
fn new_value(next: &[AtomicU64], lanes: usize, c: usize, k: usize) -> f64 {
    f64::from_bits(next[c * lanes + k].load(Ordering::Relaxed))
}

/// The in-flows of the tissue cell `c` of `plan` from the nodes of its well links into `row`,
/// `[q, q u'_0, .., q u'_{K-1}]` ([`link_in_flow`]), `ahead(u, k)` the new value of lane `k` of a
/// node `u`, the lanes in chunks of `W`: the pass before the tissue of the sweep and of the
/// emulated partitions ([`crate::partition::emulate`]).
pub(crate) fn link_in_flow_row<const W: usize>(
    plan: &PhasePlan,
    c: usize,
    ahead: &impl Fn(usize, usize) -> f64,
    row: &mut [f64],
) {
    for span in Span::chunks::<W>(row.len() - 1) {
        let ahead = |u: usize, j: usize| span.padded(j, |k| ahead(u, k));
        let mut adv = [0.0; W];
        row[0] = link_in_flow(plan, c, &ahead, &|x| x, &mut adv);
        span.write(&adv, &mut row[1..]);
    }
}

/// The in-flows into the node of the well `w` of `plan` from its ball into `row`, `[q, q u'_0,
/// .., q u'_{K-1}]` ([`ball_in_flow`], every segment its own), `ahead(u, k)` the new value of
/// lane `k` of a voxel's cell `u`, `rows` the scratch of its sums, the lanes in chunks of `W`: the
/// pass after the tissue of the sweep and of the emulated partitions
/// ([`crate::partition::emulate`]).
pub(crate) fn ball_in_flow_row<const W: usize>(
    plan: &PhasePlan,
    w: usize,
    ahead: &impl Fn(usize, usize) -> f64,
    rows: &mut Rows,
    row: &mut [f64],
) {
    for span in Span::chunks::<W>(row.len() - 1) {
        let ahead = |u: usize, j: usize| span.padded(j, |k| ahead(u, k));
        let mut adv = [0.0; W];
        row[0] = ball_in_flow(plan, w, span, &ahead, &|x| x, rows, &Whole, &mut adv);
        span.write(&adv, &mut row[1..]);
    }
}

/// The pass after the tissue of a sweep with the trees apart: the in-flows into the node of each
/// well of `plan` that `due` takes from its ball ([`ball_in_flow`]) into `balls`, the voxels' new
/// values in `next` (the tissue's, swept by then, `[cell][K]` of the lanes of `balls`), every
/// segment its own, on the threads of the rayon pool.
pub(crate) fn balls_after(
    plan: &PhasePlan,
    next: &[AtomicU64],
    due: impl Fn(usize) -> bool + Sync,
    balls: &mut InFlows,
) {
    by_width!(balls.lanes, balls_after_in(plan, next, due, balls));
}

/// [`balls_after`] with the lanes in chunks of `W`.
fn balls_after_in<const W: usize>(
    plan: &PhasePlan,
    next: &[AtomicU64],
    due: impl Fn(usize) -> bool + Sync,
    balls: &mut InFlows,
) {
    let lanes = balls.lanes;
    (balls.rows.par_chunks_mut(1 + lanes).enumerate())
        .filter(|(w, _)| due(*w))
        .for_each_init(Rows::default, |rows, (w, row)| {
            let ahead = |u: usize, k: usize| new_value(next, lanes, u, k);
            ball_in_flow_row::<W>(plan, w, &ahead, rows, row);
        });
}

/// Books the step of `h` s of the boundary face `face` into its sums over the steps of each lane,
/// `inflow` and `outflow` (a lane each), with the new values `new(cell, lane)` and the
/// boundaries' inflow `end` at the step's end (`[boundary][K]`): blood entering carries `h q
/// c_in(t + h)` in, blood leaving `h |q| u_c'` out.
pub(crate) fn book_face(
    face: &BoundaryFace,
    new: impl Fn(usize, usize) -> f64,
    h: f64,
    end: &[f64],
    inflow: &mut [Neumaier],
    outflow: &mut [Neumaier],
) {
    let (c, b, lanes) = (face.cell as usize, face.boundary as usize, inflow.len());
    if face.flow > 0.0 {
        for (sum, &e) in inflow.iter_mut().zip(&end[b * lanes..(b + 1) * lanes]) {
            sum.add(h * (face.flow * e));
        }
    } else if face.flow < 0.0 {
        for (k, sum) in outflow.iter_mut().enumerate() {
            sum.add(h * (-face.flow * new(c, k)));
        }
    }
}

/// The compensation's sums of the step of `h` s over the tissue cells of the brick `brick` of
/// `plan`'s grid, `sum_c h d_c u_c'` with the new values `new(cell, lane)`, of each lane (into
/// `sums`, a lane each), each in the shape of [`crate::reduce`]; `running`, as long as `sums`,
/// the scratch of its running sums.
///
/// Every voxel of the brick is visited, the empty ones included: the bricks' shape is the
/// voxels' (a lane takes every 32nd voxel of its brick, a cell or not), which is what keeps the
/// sum the same however a partition cuts the grid. A list of each brick's cells in that order
/// would skip the empty voxels at 4 bytes per cell; the map of the voxels' cells, which the plan
/// holds anyway, costs nothing more.
pub(crate) fn brick_continuity(
    plan: &PhasePlan,
    brick: u64,
    h: f64,
    new: impl Fn(usize, usize) -> f64,
    sums: &mut [Neumaier],
    running: &mut [Neumaier],
) {
    let d = &plan.continuity;
    brick_sums(plan.dims, brick, sums, running, |v, lanes| {
        if let Some(c) = plan.cell_of_voxel(v as usize) {
            for (k, sum) in lanes.iter_mut().enumerate() {
                sum.add(h * d[c] * new(c, k));
            }
        }
    });
}

/// The compensation's sums of the step of `h` s over the nodes of the chunk `chunk` of 4096 nodes
/// of `plan`, `sum_n h d_n u_n'` with the new values `new(cell, lane)`, of each lane (into
/// `sums`), each in the shape of [`crate::reduce`]; `running` the scratch of its running sums.
pub(crate) fn chunk_continuity(
    plan: &PhasePlan,
    chunk: usize,
    h: f64,
    new: impl Fn(usize, usize) -> f64,
    sums: &mut [Neumaier],
    running: &mut [Neumaier],
) {
    let (d, tissue) = (&plan.continuity, plan.tissue_cells);
    chunk_sums(nodes(plan), chunk, sums, running, |n, lanes| {
        for (k, sum) in lanes.iter_mut().enumerate() {
            sum.add(h * d[tissue + n] * new(tissue + n, k));
        }
    });
}

/// Inflow concentrations of the step from `t` by `h`, in `[boundary][K]` order.
pub(crate) fn step_inflows(lanes: &[Lane], t: f64, h: f64) -> Vec<f64> {
    let boundaries = lanes.first().map_or(0, |lane| lane.boundaries.len());
    (0..boundaries)
        .flat_map(|b| {
            lanes
                .iter()
                .map(move |lane| lane.boundaries[b].inflow.for_step(t, h))
        })
        .collect()
}

mod channel;
#[cfg(test)]
pub(crate) mod tests;

impl Sweep {
    /// The state of `plan` for `lanes`, each at its initial concentration, its sweep the one
    /// chain ([`super::PhasePlan::order`]), the links on it.
    pub(crate) fn new(plan: &PhasePlan, lanes: &[Lane]) -> Sweep {
        let (cells, faces, k) = (plan.cells(), plan.boundary_faces.len(), lanes.len());
        let initial: Vec<f64> = lanes.iter().map(|lane| lane.initial).collect();
        Sweep {
            porosity: lanes.iter().map(|lane| lane.porosity).collect(),
            u: (0..cells).flat_map(|_| initial.iter().copied()).collect(),
            next: vec![0.0; cells * k],
            swept: vec![0.0; cells * k],
            inflow: vec![Neumaier::default(); faces * k],
            outflow: vec![Neumaier::default(); faces * k],
            continuity: vec![Neumaier::default(); (grid_bricks(plan) + chunks(nodes(plan))) * k],
            face_order: plan.boundary_order(),
            apart: false,
            links: Vec::new(),
            linked: None,
            balls: InFlows::default(),
            draining: Vec::new(),
        }
    }

    /// The state of `plan` for `lanes` at their initial concentrations for its sweep with the
    /// trees apart ([`super::PhasePlan::trees_apart`]), with room for the in-flows the passes
    /// before and after the tissue sum.
    ///
    /// # Panics
    ///
    /// Where `plan` has no order with the trees apart.
    pub(crate) fn apart(plan: &PhasePlan, lanes: &[Lane]) -> Sweep {
        assert!(
            plan.trees_apart().is_some(),
            "the plan sweeps the trees apart"
        );
        let mut sweep = Sweep::new(plan, lanes);
        sweep.apart = true;
        if let Some(wells) = &plan.wells {
            let n = wells.wells.wells().len();
            sweep.links = vec![0.0; plan.tissue_cells * lanes.len()];
            sweep.balls = InFlows::new(n, lanes.len());
            sweep.draining = (wells.wells.wells().iter())
                .map(|well| {
                    super::order::phase_of(plan, plan.tissue_cells + well.node as usize) == 2
                })
                .collect();
        }
        sweep
    }

    /// The lanes, `K`.
    pub(crate) fn lanes(&self) -> usize {
        self.porosity.len()
    }

    /// One step from `t` by `h` s of `plan` for `lanes` (the sweep's): the sweep over the
    /// wavefronts, then the boundary faces' amounts and the compensation's, and the new values.
    /// With the trees apart ([`Sweep::apart`]) the inflow trees' nodes first, the pass before the
    /// tissue ([`links_before_at`]), the tissue without its links, the pass after it
    /// ([`balls_after`]) and the draining trees' nodes; else the plan's one chain
    /// ([`super::PhasePlan::order`]), the links on it, its cells' lanes in their loop: the
    /// chain of the studies whose terminals drain against the trees apart, which uncalibrated
    /// perfusions and set 10's frozen references run. The two give the same bits.
    pub(crate) fn step(&mut self, plan: &PhasePlan, lanes: &[Lane], t: f64, h: f64) {
        let end = step_inflows(lanes, t, h);
        let apart = plan.trees_apart().filter(|_| self.apart);
        let table = plan.front_table(apart.is_some());
        let (porosity, k) = (&self.porosity, self.porosity.len());
        let cells = bits_of(&mut self.next);
        let values = InOrder {
            lanes: k,
            old: &self.u,
            cells,
            swept: bits_of(&mut self.swept),
        };
        let sweep = |fronts: Range<usize>, sums: &Summed| {
            sweep_fronts(
                plan, table, fronts, porosity, &values, h, &end, sums, &Every,
            );
        };
        match apart {
            Some(order) => {
                let fronts = order.inflow_fronts();
                sweep_fronts(
                    plan, table, fronts, porosity, &values, h, &end, &Whole, &Every,
                );
                let tissue = table.positions(order.tissue_fronts());
                if !self.links.is_empty() {
                    let ahead = |c: usize, k: usize| values.ahead(c, k);
                    let linked = (self.linked)
                        .get_or_insert_with(|| linked_positions(plan, table, tissue.clone()));
                    let links = &mut self.links;
                    links_before_at(plan, table, tissue.clone(), linked, &ahead, k, links);
                }
                let summed = Summed {
                    links: &self.links,
                    first: tissue.start,
                    lanes: k,
                    balls: &self.balls,
                };
                sweep(order.tissue_fronts(), &summed);
                let draining = &self.draining;
                if !self.balls.is_empty() {
                    balls_after(plan, cells, |w| draining[w], &mut self.balls);
                }
                let summed = Summed {
                    links: &self.links,
                    first: tissue.start,
                    lanes: k,
                    balls: &self.balls,
                };
                sweep(order.draining_fronts(), &summed);
            }
            None => {
                let fronts = 0..table.depth();
                sweep_fronts(
                    plan, table, fronts, porosity, &values, h, &end, &Whole, &Every,
                );
            }
        }
        // Every cell is swept: the new values are the cells'.
        std::mem::swap(&mut self.u, &mut self.next);
        self.book(plan, h, &end);
    }

    /// Whether the sweep takes the trees apart from the tissue ([`Sweep::apart`]).
    pub(crate) fn is_apart(&self) -> bool {
        self.apart
    }

    /// The amounts of the step of `h` s that ended the sweep, per lane: each boundary face's,
    /// with the boundaries' inflow at the step's `end` (`[boundary][K]`), and the compensation's
    /// `sum_c h d_c u_c'` of each brick of the grid and each chunk of the nodes merged into its
    /// sum over the steps; then the new values become the cells'.
    fn book(&mut self, plan: &PhasePlan, h: f64, end: &[f64]) {
        let (lanes, u) = (self.lanes(), &self.u);
        let new = |c: usize, k: usize| u[c * lanes + k];
        (plan.boundary_faces.par_chunks(BLOCK))
            .zip(self.inflow.par_chunks_mut(BLOCK * lanes))
            .zip(self.outflow.par_chunks_mut(BLOCK * lanes))
            .for_each(|((faces, inflow), outflow)| {
                let sums = inflow.chunks_mut(lanes).zip(outflow.chunks_mut(lanes));
                for (face, (i, o)) in faces.iter().zip(sums) {
                    book_face(face, new, h, end, i, o);
                }
            });
        let (bricks, chunks) = self.continuity.split_at_mut(grid_bricks(plan) * lanes);
        // The step's sums of a brick or a chunk and their running sums, a lane each.
        let scratch = || vec![Neumaier::default(); 2 * lanes];
        (bricks.par_chunks_mut(lanes).enumerate()).for_each_init(scratch, |step, (b, totals)| {
            let (step, running) = step.split_at_mut(lanes);
            brick_continuity(plan, b as u64, h, new, step, running);
            for (total, &sum) in totals.iter_mut().zip(step.iter()) {
                total.merge(sum);
            }
        });
        (chunks.par_chunks_mut(lanes).enumerate()).for_each_init(scratch, |step, (k, totals)| {
            let (step, running) = step.split_at_mut(lanes);
            chunk_continuity(plan, k, h, new, step, running);
            for (total, &sum) in totals.iter_mut().zip(step.iter()) {
                total.merge(sum);
            }
        });
    }

    /// The compensation's amount of lane `k` of each brick of the grid's tissue cells, then of
    /// each chunk of 4096 nodes, summed over the steps ([`Sweep::continuity`]).
    pub(crate) fn continuity_parts(&self, k: usize) -> Vec<Neumaier> {
        column(&self.continuity, self.lanes(), k)
    }

    /// The amounts in mM um^3 of lane `k` that entered and left through each boundary since time
    /// 0 ([`totals`]).
    pub(crate) fn totals(&self, plan: &PhasePlan, k: usize) -> (Vec<f64>, Vec<f64>) {
        let lanes = self.lanes();
        let (inflow, outflow) = (
            column(&self.inflow, lanes, k),
            column(&self.outflow, lanes, k),
        );
        totals(plan, &self.face_order, &inflow, &outflow)
    }

    /// The values of lane `k`, one per cell, on the threads of the rayon pool.
    pub(crate) fn lane(&self, k: usize) -> Vec<f64> {
        par_column(&self.u, self.lanes(), k)
    }

    /// Sets the values of lane `k` to `values`, one per cell, on the threads of the rayon pool.
    pub(crate) fn set_lane(&mut self, k: usize, values: &[f64]) {
        let lanes = self.lanes();
        set_column(&mut self.u, lanes, k, values);
    }
}

/// The column of lane `k` of the rows `rows` of `lanes` lanes.
pub(crate) fn column<T: Copy>(rows: &[T], lanes: usize, k: usize) -> Vec<T> {
    let mut out = Vec::with_capacity(rows.len() / lanes.max(1));
    column_into(rows, lanes, k, &mut out);
    out
}

/// [`column`] on the threads of the rayon pool it is called in.
pub(crate) fn par_column<T: Copy + Send + Sync>(rows: &[T], lanes: usize, k: usize) -> Vec<T> {
    rows.par_chunks(lanes).map(|row| row[k]).collect()
}

/// [`column`] into `out`, its values replaced: no allocation where `out` holds a row's count
/// already (a caller's scratch).
pub(crate) fn column_into<T: Copy>(rows: &[T], lanes: usize, k: usize, out: &mut Vec<T>) {
    out.clear();
    out.extend(rows.chunks(lanes).map(|row| row[k]));
}

/// Sets the column of lane `k` of the rows `rows` of `lanes` lanes to `values`, one per row, on
/// the threads of the rayon pool.
pub(crate) fn set_column<T: Copy + Send + Sync>(
    rows: &mut [T],
    lanes: usize,
    k: usize,
    values: &[T],
) {
    (rows.par_chunks_mut(lanes).zip(values)).for_each(|(row, &value)| row[k] = value);
}

/// The amounts in mM um^3 of the tissue's blood and of the lumen of a lane of the porosity
/// `porosity` of `plan`'s cells, `value(c)` the lane's value of the cell `c`, `sum_c S_c u_c`: the
/// tissue's per brick of the grid, the nodes' per chunk of 4096 nodes, each a compensated sum
/// combined in the fixed tree ([`crate::reduce`]).
pub(crate) fn amounts(
    plan: &PhasePlan,
    porosity: f64,
    value: impl Fn(usize) -> f64 + Sync,
) -> (f64, f64) {
    let parts = amount_parts(plan, porosity, value);
    let (bricks, chunks) = parts.split_at(grid_bricks(plan));
    (tree_combine(bricks).value(), tree_combine(chunks).value())
}

/// The amounts `sum_c S_c u_c` of a lane of the porosity `porosity` of `plan`'s cells
/// (`value(c)` the lane's value of the cell `c`) of each brick of the grid's tissue cells, then of
/// each chunk of 4096 nodes, each a compensated sum in the shape of [`crate::reduce`], on the
/// threads of the rayon pool.
pub(crate) fn amount_parts(
    plan: &PhasePlan,
    porosity: f64,
    value: impl Fn(usize) -> f64 + Sync,
) -> Vec<Neumaier> {
    let amount = |c: usize| plan.storage(c, porosity) * value(c);
    let (dims, tissue, nodes) = (plan.dims, plan.tissue_cells, nodes(plan));
    let bricks = (0..grid_bricks(plan) as u64)
        .into_par_iter()
        .map(|b| brick_sum(dims, b, |v| plan.cell_of_voxel(v as usize).map(amount)));
    let chunks = (0..chunks(nodes))
        .into_par_iter()
        .map(|k| chunk_sum(nodes, k, |n| amount(tissue + n)));
    bricks.chain(chunks).collect()
}

/// The amounts in mM um^3 that entered and left through each boundary of `plan` since time 0 of
/// the faces' sums `inflow` and `outflow` (a lane's, one per face), each a compensated sum over
/// its faces in the order of their keys `order` ([`boundary_totals`]).
pub(crate) fn totals(
    plan: &PhasePlan,
    order: &[u32],
    inflow: &[Neumaier],
    outflow: &[Neumaier],
) -> (Vec<f64>, Vec<f64>) {
    let n = plan.boundary_tags().len();
    let of = |f: usize| plan.boundary_faces[f].boundary as usize;
    let inflow = boundary_totals(n, order, of, |f| inflow[f].value());
    let outflow = boundary_totals(n, order, of, |f| outflow[f].value());
    (inflow, outflow)
}

/// The amount in mM um^3 the compensation of the continuity residual added since time 0
/// (negative where it removed) of the sums of the bricks and then of the chunks `parts`, combined
/// in the fixed tree.
pub(crate) fn continuity(parts: &[Neumaier]) -> f64 {
    tree_combine(parts).value()
}

/// The bricks of the grid of `plan` ([`crate::reduce::bricks`]).
fn grid_bricks(plan: &PhasePlan) -> usize {
    brick_count(plan.dims)
}

/// The nodes of `plan`, the cells after its tissue cells.
fn nodes(plan: &PhasePlan) -> usize {
    plan.cells() - plan.tissue_cells
}

/// The totals of `n` boundaries: per boundary a compensated sum of the `amount` of its faces
/// (`boundary` of each face) in `order` ([`super::PhasePlan::boundary_order`]), the CPU's and a
/// device's alike.
pub(crate) fn boundary_totals(
    n: usize,
    order: &[u32],
    boundary: impl Fn(usize) -> usize,
    amount: impl Fn(usize) -> f64,
) -> Vec<f64> {
    let mut sums = vec![Neumaier::default(); n];
    for &f in order {
        let f = f as usize;
        sums[boundary(f)].add(amount(f));
    }
    sums.into_iter().map(Neumaier::value).collect()
}
