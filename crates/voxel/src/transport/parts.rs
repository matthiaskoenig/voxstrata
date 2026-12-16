//! The CPU sweep cut into the parts of a partition ([`super::Transport::on_parts`]): the
//! reference of the sweeps of several cards, one rank per card on a [`HostExchange`], each rank's
//! blocks on it, a step of each the rule of [`super::pass_loop`]. Its values equal the sweep of the
//! whole grid's bit for bit, and so do its amounts, its boundary totals and its compensation.
//!
//! A part holds the plan of the whole grid and, over all its cells, the values of its own tissue
//! cells (those of its layers along the partition's axis), of every node and of its halo, the
//! cells of its neighbours' layers next to its cuts. Its order is that of its own cells and every
//! node, each cell's depth from the upwind cells of the part alone
//! ([`SweepOrder::of_part_in_plan`]). What it reads of another part arrives across the cut:
//!
//! - the halo's values at the step's start, the first guess of the cut values, at the step's
//!   begin;
//! - in each pass, the new values of the cells upwind of one of its own across a cut (the cut
//!   values), which a sweep reads as it reads its own cells' new values: they stand in `next` at
//!   the cells they are of, which the part never sweeps;
//! - in each pass, the sums of the segments of the balls ([`crate::wells::segments`]) whose links
//!   flow into their nodes and that the other parts' voxels hold: a node, which every part holds
//!   and sweeps alike, sums its own segments from their links and takes the others' sums received
//!   ([`super::sweep::LinkSums`]), all of them combined in the shape of every ball sum.
//!
//! A node upwind of no tissue (the venous tree) is read by no tissue cell and by no node upwind
//! of one: the parts sweep it once after the last pass, from the segment sums of its ball
//! gathered then.
//!
//! With the trees apart ([`Partition::trees_apart`]) where the plan takes them apart
//! ([`super::PhasePlan::trees_apart`]), a part's order is that of the trees apart over its own
//! tissue cells and every node ([`TreesApart::of_members`]): each pass sweeps the inflow trees'
//! nodes, then sums each of its tissue cells' in-flows from their nodes (the pass before the
//! tissue, [`sweep::links_before`]) and sweeps its tissue without the links; the draining trees'
//! nodes are those upwind of no tissue, swept once after the last pass. Each part holds the sums
//! of every tissue cell, its own among them, and its pass before the tissue asks each tissue cell
//! whether it is due: a pass costs the whole tissue's cells on every part, which the CPU's
//! reference of a partition takes for the simplicity of one index; a device holds its own part's
//! sums alone.
//!
//! The first pass of a step computes every cell of the part; a repeated pass only the cells one
//! of whose inputs changed in its bits, a value or a segment sum received or the new value of a
//! cell upwind in the part ([`Revisit`]): a cell whose inputs are the same gives its bits again.
//!
//! The booking follows the cells: a boundary face is booked by the part of its cell (a root, a
//! node's, by part 0), a brick of the grid by the part of its layers (the cuts sit at multiples of
//! the bricks' edge), the nodes' chunks by part 0; the transport's totals gather them. The
//! transport's readers read the values gathered from the parts after each step ([`Parts::u`]),
//! and a value set from outside reaches the parts before the next step.
//!
//! The parts sweep a batch's lanes side by side ([`super::batch::Lanes`]), as the sweep of the
//! whole grid does ([`super::sweep`]): their values are rows `[cell][K]`, the cut values and the
//! halo cross as rows `[cut cell][K]`, a segment's sums as a row `[q, q u'_0, .., q u'_{K-1}]`
//! (the in-flows once, every lane's, then each lane's advected amount). A pass settles when no
//! lane of any value received changed its bits, so a batch takes the most passes of its lanes; a
//! repeated pass computes a cell one of whose inputs changed in any lane, all its lanes (a lane
//! whose inputs are the same gives its bits again). The booking is per lane, each in the shape of
//! its field alone.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rayon::ThreadPool;
use rayon::prelude::*;

use super::PassStats;
use super::batch::Lane;
use super::order::{Spatial, SweepOrder, TreesApart, tissue_parts};
use super::pass_loop::{Buffers, PartSweep, step_on_rank};
use super::plan::{NONE, PhasePlan};
use super::sweep::{self, Every, InFlows, LinkSums, Span, Visit, by_width};
use crate::VoxelError;
use crate::partition::{Exchange, Gathered, HostExchange, Partition, on_ranks};
use crate::reduce::{Accumulator, BRICK, Neumaier, brick_count, bricks, chunks};

/// The bytes of a value across a cut, an `f64`: a cell's row of `K` lanes takes `K` of them, a
/// segment's sums `1 + K`.
const VALUE_BYTES: usize = 8;

/// What the parts of a partitioned sweep share: the plan, the lanes, the pool, the partition and
/// where the values of each part are.
#[derive(Debug)]
struct Shared {
    /// The plan of the whole grid, the batch's phase's.
    plan: Arc<PhasePlan>,
    /// The batch's lanes, in its order.
    lanes: Vec<Lane>,
    /// The porosity of each lane.
    porosity: Vec<f64>,
    /// The ids of the lanes' fields, joined by ", ": what a [`VoxelError::Passes`] names.
    fields: String,
    /// The pool the parts' sweeps run on.
    pool: Arc<ThreadPool>,
    /// The partition.
    partition: Partition,
    /// The part of each layer along the partition's axis.
    layer_parts: Vec<usize>,
    /// The voxels between two layers along the axis in the whole grid.
    stride: u64,
    /// The part of each tissue cell.
    tissue_part: Vec<u32>,
    /// Whether each node feeds no tissue ([`venous_nodes`]).
    venous: Vec<bool>,
    /// The segments of the balls that flow into their nodes and the parts holding them.
    layout: Layout,
    /// The cells that read each cell's new value.
    downwind: Downwind,
    /// Whether the parts sweep the trees apart ([`TreesApart`]): the partition's trees apart
    /// where the plan takes them apart.
    apart: bool,
}

impl Shared {
    /// The lanes, `K`.
    fn lanes(&self) -> usize {
        self.lanes.len()
    }

    /// The values of a segment's sums: the in-flows and each lane's advected amount, `1 + K`.
    fn segment_values(&self) -> usize {
        1 + self.lanes()
    }

    /// Whether the cell `c` is the part `part`'s: one of its tissue cells, or a node.
    fn holds(&self, part: usize, c: usize) -> bool {
        c >= self.plan.tissue_cells || self.tissue_part[c] as usize == part
    }

    /// The part of the voxel `v` (its position in the whole grid).
    fn part_of_voxel(&self, v: u64) -> usize {
        let layers = self.layer_parts.len() as u64;
        self.layer_parts[(v / self.stride % layers) as usize]
    }
}

/// The segments of the balls' rows whose links flow into their nodes
/// ([`sweep::in_flow_segments`]), each held by the part of its voxels: what each part sends of
/// them, and where.
#[derive(Debug, Default)]
struct Layout {
    /// Where the segments of each well start among the segments, and the end of the last.
    first: Vec<usize>,
    /// The well of each segment.
    well: Vec<u32>,
    /// The slot of each segment among those its part sends of its kind ([`Layout::fed`] or
    /// [`Layout::venous`]): its sums the values `(1 + K) slot ..` of the part's buffer.
    slot: Vec<u32>,
    /// The segments of each part of the balls whose nodes feed the tissue, in their order.
    fed: Vec<Vec<u32>>,
    /// The segments of each part of the balls whose nodes feed no tissue, in their order.
    venous: Vec<Vec<u32>>,
}

impl Layout {
    /// The segments of `shared`'s plan's balls and the parts holding them.
    fn of(shared: &Shared) -> Layout {
        let parts = shared.partition.parts();
        let mut layout = Layout {
            first: vec![0],
            fed: vec![Vec::new(); parts],
            venous: vec![Vec::new(); parts],
            ..Layout::default()
        };
        let plan = &*shared.plan;
        let Some(wells) = &plan.wells else {
            return layout;
        };
        for (w, well) in wells.wells.wells().iter().enumerate() {
            let venous = shared.venous[well.node as usize];
            // No segment is the part's own: the enumeration reads no value.
            sweep::in_flow_segments(
                plan,
                w,
                |_| false,
                |x| x,
                |_, _| 0.0,
                |segment, _: &[f64; 1]| {
                    let p = shared.part_of_voxel(segment.voxel);
                    let list = if venous {
                        &mut layout.venous[p]
                    } else {
                        &mut layout.fed[p]
                    };
                    layout.slot.push(list.len() as u32);
                    list.push(layout.well.len() as u32);
                    layout.well.push(w as u32);
                },
            );
            layout.first.push(layout.well.len());
        }
        layout
    }
}

/// Whether each node of `plan` feeds no tissue: no flow runs from it into a tissue cell, over a
/// well link or through the nodes downwind of it (the venous tree; with no advection every node).
/// Visited against the plan's order, each node after the nodes downwind of it.
pub(crate) fn venous_nodes(plan: &PhasePlan) -> Vec<bool> {
    let tissue = plan.tissue_cells;
    let mut feeds = vec![false; plan.cells() - tissue];
    for &c in plan.order().cells().iter().rev() {
        let c = c as usize;
        if c < tissue {
            continue;
        }
        let mut fed = false;
        let (faces, _) = plan.row(c);
        for &f in faces {
            let face = &plan.faces[f as usize];
            if face.up as usize == c && face.flow > 0.0 {
                let down = face.down as usize;
                fed |= down < tissue || feeds[down - tissue];
            }
        }
        plan.well_links_of(c, |link, node| fed |= node && link.q > 0.0);
        feeds[c - tissue] = fed;
    }
    feeds.into_iter().map(|fed| !fed).collect()
}

/// The cells that read each cell's new value in a sweep: the cells its flows run into, over a
/// tissue face, an edge or a well link, in compressed rows.
#[derive(Debug, Default)]
struct Downwind {
    /// Where each cell's row starts in `cells`, and the end of the last.
    offsets: Vec<usize>,
    /// The cells of the rows.
    cells: Vec<u32>,
}

impl Downwind {
    /// The cells downwind of the cells of `plan`: of each face and well link the one its flow runs
    /// into, the row of the cell it runs from.
    fn of(plan: &PhasePlan) -> Downwind {
        let mut rows: Vec<Vec<u32>> = (0..plan.cells())
            .into_par_iter()
            .map(|c| {
                let mut row = Vec::new();
                let (faces, _) = plan.row(c);
                for &f in faces {
                    let face = &plan.faces[f as usize];
                    if face.up as usize == c && face.flow > 0.0 {
                        row.push(face.down);
                    }
                }
                plan.well_links_of(c, |link, node| {
                    // From the node into the voxel where q > 0, from the voxel into it where q < 0.
                    if (node && link.q > 0.0) || (!node && link.q < 0.0) {
                        row.push(plan.other_cell(&link, node));
                    }
                });
                row
            })
            .collect();
        let mut offsets = Vec::with_capacity(rows.len() + 1);
        offsets.push(0);
        for row in &rows {
            offsets.push(offsets[offsets.len() - 1] + row.len());
        }
        let cells = rows.iter_mut().flat_map(std::mem::take).collect();
        Downwind { offsets, cells }
    }

    /// The cells downwind of the cell `c`.
    fn of_cell(&self, c: usize) -> &[u32] {
        &self.cells[self.offsets[c]..self.offsets[c + 1]]
    }
}

/// The cells a repeated pass of a part computes: in the first pass of a step every one, in a
/// later one those stamped with the pass, a cell that reads a value received changed or a value of
/// its own part that changed in the pass, in any lane (a cell none of whose inputs changed in any
/// lane would give its bits again, and a lane whose inputs are the same gives its bits again).
struct Revisit<'a> {
    /// Whether every cell is due: the first pass of a step.
    all: bool,
    /// The pass.
    pass: u32,
    /// The part.
    part: usize,
    /// What the parts share.
    shared: &'a Shared,
    /// The last pass each cell is due in.
    stamps: &'a [AtomicU32],
}

impl Visit for Revisit<'_> {
    const TRACKS: bool = true;

    fn due(&self, c: usize) -> bool {
        self.all || self.stamps[c].load(Ordering::Relaxed) == self.pass
    }

    fn changed(&self, c: usize) {
        for &d in self.shared.downwind.of_cell(c) {
            if self.shared.holds(self.part, d as usize) {
                self.stamps[d as usize].store(self.pass, Ordering::Relaxed);
            }
        }
    }
}

/// The cells of the layer `layer` along the axis `axis` of `plan`'s grid, in the order of their
/// voxels.
fn layer_cells(plan: &PhasePlan, axis: usize, layer: usize) -> Vec<u32> {
    let [nx, ny, nz] = plan.dims;
    let mut cells = Vec::new();
    let mut at = |i: usize, j: usize, k: usize| {
        let c = plan.voxel_cell[i + nx * (j + ny * k)];
        if c != NONE {
            cells.push(c);
        }
    };
    match axis {
        0 => (0..nz).for_each(|k| (0..ny).for_each(|j| at(layer, j, k))),
        1 => (0..nz).for_each(|k| (0..nx).for_each(|i| at(i, layer, k))),
        _ => (0..ny).for_each(|j| (0..nx).for_each(|i| at(i, j, layer))),
    }
    cells
}

/// The cells of `cells` from which a tissue face's flow runs into a cell of the part `into`.
fn flowing_into(plan: &PhasePlan, tissue_part: &[u32], cells: &[u32], into: usize) -> Vec<u32> {
    (cells.iter().copied())
        .filter(|&c| {
            let (faces, _) = plan.row(c as usize);
            faces.iter().any(|&f| {
                let face = &plan.faces[f as usize];
                let down = face.down as usize;
                face.up == c
                    && face.flow > 0.0
                    && down < plan.tissue_cells
                    && tissue_part[down] as usize == into
            })
        })
        .collect()
}

/// The values of a part's cells that cross one of its cuts, both ways: a row of the `K` lanes of
/// each cell, `[cell][K]`.
#[derive(Debug, Default)]
struct Route {
    /// The lanes, `K`.
    lanes: usize,
    /// The part's cells whose values it sends, in the order of their voxels.
    send: Vec<u32>,
    /// The neighbour's cells whose values it receives, in the order of their voxels.
    receive: Vec<u32>,
    /// The values sent, `[cell][K]`.
    outgoing: Vec<u8>,
    /// The values received, `[cell][K]`.
    incoming: Vec<u8>,
}

impl Route {
    /// The route of `send` and `receive` of `lanes` lanes, its buffers sized.
    fn new(send: Vec<u32>, receive: Vec<u32>, lanes: usize) -> Route {
        let (outgoing, incoming) = (
            vec![0; VALUE_BYTES * lanes * send.len()],
            vec![0; VALUE_BYTES * lanes * receive.len()],
        );
        Route {
            lanes,
            send,
            receive,
            outgoing,
            incoming,
        }
    }

    /// Writes the value `value(c, k)` of each lane `k` of each cell sent into the outgoing bytes.
    fn pack(&mut self, value: impl Fn(usize, usize) -> f64) {
        let (values, _) = self.outgoing.as_chunks_mut::<VALUE_BYTES>();
        for (row, &c) in values.chunks_mut(self.lanes).zip(&self.send) {
            for (k, bytes) in row.iter_mut().enumerate() {
                *bytes = value(c as usize, k).to_ne_bytes();
            }
        }
    }

    /// Each cell received with each lane and its value received: `(cell, lane, value)`.
    fn received(&self) -> impl Iterator<Item = (usize, usize, f64)> + '_ {
        let (values, _) = self.incoming.as_chunks::<VALUE_BYTES>();
        (self.receive.iter())
            .zip(values.chunks(self.lanes))
            .flat_map(|(&c, row)| {
                (row.iter().enumerate())
                    .map(move |(k, &bytes)| (c as usize, k, f64::from_ne_bytes(bytes)))
            })
    }
}

/// A part's cells in wavefronts: the wavefront `d` is `cells[offsets[d]..offsets[d + 1]]`.
#[derive(Debug, Default)]
struct Fronts {
    /// The cells, wavefront after wavefront.
    cells: Vec<u32>,
    /// Where each wavefront starts in `cells`, and the end of the last.
    offsets: Vec<usize>,
}

impl Fronts {
    /// The cells of `order` that `keep` keeps, in its wavefronts, an empty one left out.
    fn of(order: &SweepOrder, keep: impl Fn(usize) -> bool) -> Fronts {
        let mut fronts = Fronts {
            cells: Vec::new(),
            offsets: vec![0],
        };
        for d in 0..order.depth() {
            let before = fronts.cells.len();
            let wavefront = order.wavefront(d).iter();
            fronts
                .cells
                .extend(wavefront.filter(|&&c| keep(c as usize)));
            if fronts.cells.len() > before {
                fronts.offsets.push(fronts.cells.len());
            }
        }
        fronts
    }

    /// The cells of the wavefronts `range` of `order`, an empty one left out.
    fn of_range(order: &SweepOrder, range: std::ops::Range<usize>) -> Fronts {
        let mut fronts = Fronts {
            cells: Vec::new(),
            offsets: vec![0],
        };
        for d in range {
            let wavefront = order.wavefront(d);
            if !wavefront.is_empty() {
                fronts.cells.extend_from_slice(wavefront);
                fronts.offsets.push(fronts.cells.len());
            }
        }
        fronts
    }

    /// The wavefronts in their order.
    fn iter(&self) -> impl Iterator<Item = &[u32]> {
        (self.offsets.windows(2)).map(|w| &self.cells[w[0]..w[1]])
    }
}

/// The links of a part: the ball segments its own summed from their links, the others' as
/// received; with the trees apart its tissue cells' in-flows from their nodes as the pass before
/// the tissue summed them.
struct PartSegments<'a> {
    /// The part.
    part: usize,
    /// Where the parts' voxels and segments are.
    shared: &'a Shared,
    /// The sums of each segment received, a row `[q, q u'_0, .., q u'_{K-1}]` each.
    received: &'a [f64],
    /// With the trees apart the in-flows of each tissue cell from its nodes, its own cells'
    /// summed in the pass before the tissue; `None` with the trees in the chain.
    links: Option<&'a InFlows>,
}

impl LinkSums for PartSegments<'_> {
    fn own(&self, voxel: u64) -> bool {
        self.shared.part_of_voxel(voxel) == self.part
    }

    fn received(&self, well: usize, k: usize) -> (f64, &[f64]) {
        let n = self.shared.segment_values();
        let at = n * (self.shared.layout.first[well] + k);
        let row = &self.received[at..at + n];
        (row[0], &row[1..])
    }

    fn links(&self, c: usize) -> Option<(f64, &[f64])> {
        self.links.map(|links| links.get(c))
    }
}

/// The boundaries' inflow during a step: its length in s and the inflow of each boundary at its
/// end in each lane.
#[derive(Debug, Default)]
struct Inflows {
    /// The step in s.
    h: f64,
    /// The inflow of each boundary at the step's end, `[boundary][K]`.
    end: Vec<f64>,
}

/// A part of the CPU's partitioned sweep: the state of its cells and what crosses its cuts.
#[derive(Debug)]
pub(crate) struct CpuPart {
    /// The part.
    part: usize,
    /// What the parts share.
    shared: Arc<Shared>,
    /// The parts it shares a cut with, ascending.
    neighbours: Vec<usize>,
    /// Per neighbour the halo: its layer's cells and the neighbour's next to the cut, their
    /// values at the step's start.
    halo: Vec<Route>,
    /// Per neighbour the cut values: the cells of the layers next to the cut whose flow runs
    /// across it, their new values.
    cut: Vec<Route>,
    /// Its own tissue cells, ascending.
    cells: Vec<u32>,
    /// With the trees apart the wavefronts of the inflow trees' nodes, which each pass sweeps
    /// first; empty with the trees in the chain.
    trees: Fronts,
    /// The wavefronts of its own tissue cells and (with the trees in the chain) the nodes that
    /// feed the tissue, which each pass sweeps.
    fronts: Fronts,
    /// The wavefronts of the nodes that feed no tissue, which the step's end sweeps.
    venous_fronts: Fronts,
    /// The value of each cell and lane at the step's start in mM, `[cell][K]`: its own cells',
    /// the nodes' and the halo's.
    u: Vec<f64>,
    /// The value of each cell and lane at the step's end, the bits of an `f64`, `[cell][K]`: its
    /// own cells' and the nodes' as the passes sweep them, and the cut values received.
    next: Vec<AtomicU64>,
    /// The last pass each cell is due in ([`Revisit`]).
    stamps: Vec<AtomicU32>,
    /// The passes of the part so far, over the steps.
    pass: u32,
    /// Whether the next pass is the first of its step.
    first: bool,
    /// The sums of each ball segment of the other parts, as received: a row `[q, q u'_0, ..,
    /// q u'_{K-1}]` each.
    received: Vec<f64>,
    /// With the trees apart the in-flows of each tissue cell from its nodes, its own cells'
    /// summed in the pass before the tissue ([`sweep::links_before`]); empty with the trees in
    /// the chain or without wells.
    links: InFlows,
    /// The sums of its segments of the balls whose nodes feed the tissue, sent in each pass.
    segments: Vec<u8>,
    /// The sums of its segments of the balls whose nodes feed no tissue, sent at the step's end.
    venous_segments: Vec<u8>,
    /// Whether a segment sum received in the pass differs from the one used.
    segments_changed: bool,
    /// Whether the step has begun and its halo is on its way: the routes are the halo's.
    begun: bool,
    /// The step's inflows.
    inflows: Inflows,
    /// The boundary faces it books: of its own tissue cells, and the roots on part 0.
    faces: Vec<u32>,
    /// The amount that entered through each of its boundary faces since time 0 in mM um^3, per
    /// lane (`[face][K]`).
    inflow: Vec<Neumaier>,
    /// The amount that left through each of its boundary faces since time 0 in mM um^3,
    /// `[face][K]`.
    outflow: Vec<Neumaier>,
    /// The bricks of the grid it books, those of its layers.
    bricks: Vec<u64>,
    /// The compensation's amount of each of its bricks, then on part 0 of each chunk of the
    /// nodes, since time 0 in mM um^3, per lane (`[brick or chunk][K]`).
    continuity: Vec<Neumaier>,
}

impl CpuPart {
    /// The part `part` of the sweep that `shared` describes, every cell of each lane at its
    /// field's initial concentration.
    fn new(shared: &Arc<Shared>, spatial: &Spatial, part: usize) -> CpuPart {
        let plan = &*shared.plan;
        let lanes = shared.lanes();
        let partition = &shared.partition;
        let (tissue, nodes) = (plan.tissue_cells, plan.cells() - plan.tissue_cells);
        let own = |c: usize| shared.tissue_part[c] as usize == part;
        let cells: Vec<u32> = (0..tissue as u32).filter(|&c| own(c as usize)).collect();
        let (trees, fronts, venous_fronts) = if shared.apart {
            let order = TreesApart::of_members(plan, |c| shared.holds(part, c), spatial)
                .expect("the plan takes the trees apart, and so does each part");
            let of = |range| Fronts::of_range(order.order(), range);
            (
                of(order.inflow_fronts()),
                of(order.tissue_fronts()),
                of(order.draining_fronts()),
            )
        } else {
            let order =
                SweepOrder::of_part_in_plan(plan, &shared.tissue_part, &spatial.cells, part);
            let venous = |c: usize| c >= tissue && shared.venous[c - tissue];
            let fronts = Fronts::of(&order, |c| !venous(c));
            let venous_fronts = Fronts::of(&order, venous);
            (Fronts::default(), fronts, venous_fronts)
        };
        let links = match shared.apart && plan.wells.is_some() {
            true => InFlows::new(tissue, lanes),
            false => InFlows::default(),
        };

        let axis = partition.axis().index();
        let range = partition.part_range(part);
        let mut sides = Vec::new();
        if part > 0 {
            sides.push((part - 1, range.start, range.start - 1));
        }
        if part + 1 < partition.parts() {
            sides.push((part + 1, range.end - 1, range.end));
        }
        let (mut neighbours, mut halo, mut cut) = (Vec::new(), Vec::new(), Vec::new());
        for (n, mine, theirs) in sides {
            let (send, receive) = (
                layer_cells(plan, axis, mine),
                layer_cells(plan, axis, theirs),
            );
            let tp = &shared.tissue_part;
            cut.push(Route::new(
                flowing_into(plan, tp, &send, n),
                flowing_into(plan, tp, &receive, part),
                lanes,
            ));
            halo.push(Route::new(send, receive, lanes));
            neighbours.push(n);
        }

        let faces: Vec<u32> = (0..plan.boundary_faces.len() as u32)
            .filter(|&f| {
                let c = plan.boundary_faces[f as usize].cell as usize;
                if c < tissue { own(c) } else { part == 0 }
            })
            .collect();
        let [bx, by, _] = bricks(plan.dims);
        let range = partition.part_range(part);
        let brick_list: Vec<u64> = (0..brick_count(plan.dims) as u64)
            .filter(|&b| {
                let at = [
                    b % bx as u64,
                    b / bx as u64 % by as u64,
                    b / (bx * by) as u64,
                ];
                range.contains(&(at[axis] as usize * BRICK))
            })
            .collect();
        let node_chunks = if part == 0 { chunks(nodes) } else { 0 };
        let layout = &shared.layout;
        let initial: Vec<f64> = shared.lanes.iter().map(|lane| lane.initial).collect();
        let n = shared.segment_values();
        CpuPart {
            part,
            shared: Arc::clone(shared),
            neighbours,
            halo,
            cut,
            cells,
            trees,
            fronts,
            venous_fronts,
            u: (0..plan.cells())
                .flat_map(|_| initial.iter().copied())
                .collect(),
            next: (0..plan.cells() * lanes)
                .map(|_| AtomicU64::new(0))
                .collect(),
            stamps: (0..plan.cells()).map(|_| AtomicU32::new(0)).collect(),
            pass: 0,
            first: false,
            received: vec![0.0; n * layout.well.len()],
            links,
            segments: vec![0; VALUE_BYTES * n * layout.fed[part].len()],
            venous_segments: vec![0; VALUE_BYTES * n * layout.venous[part].len()],
            segments_changed: false,
            begun: false,
            inflows: Inflows::default(),
            inflow: vec![Neumaier::default(); faces.len() * lanes],
            outflow: vec![Neumaier::default(); faces.len() * lanes],
            faces,
            continuity: vec![Neumaier::default(); (brick_list.len() + node_chunks) * lanes],
            bricks: brick_list,
        }
    }

    /// The routes of the values crossing its cuts now: the halo's from the step's begin until it
    /// settles, the cut values' after.
    fn routes(&self) -> &[Route] {
        if self.begun { &self.halo } else { &self.cut }
    }

    /// The route of the neighbour `n` among `routes`.
    fn route_of(&self, n: usize) -> usize {
        (self.neighbours.iter().position(|&m| m == n))
            .unwrap_or_else(|| panic!("part {n} is no neighbour of part {}", self.part))
    }

    /// Sweeps the cells of `fronts` that `visit` takes as due with the values received, on the
    /// pool.
    fn sweep_fronts(&self, fronts: &Fronts, visit: &impl Visit) {
        let segments = PartSegments {
            part: self.part,
            shared: &self.shared,
            received: &self.received,
            links: self.shared.apart.then_some(&self.links),
        };
        let Inflows { h, end } = &self.inflows;
        self.shared.pool.install(|| {
            sweep::sweep_fronts(
                &self.shared.plan,
                &self.shared.porosity,
                &self.u,
                &self.next,
                *h,
                end,
                &segments,
                visit,
                fronts.iter(),
            );
        });
    }

    /// Writes the sums of its own segments among `list` (its segments of one kind, [`Layout`])
    /// from the new values into `out`, of the wells `due` takes (the others keep theirs): each
    /// segment's row of sums, its lanes in chunks ([`sweep::width`]).
    fn own_segments(&self, list: &[u32], due: impl Fn(usize) -> bool, out: &mut [u8]) {
        let layout = &self.shared.layout;
        let mut wells: Vec<u32> = list.iter().map(|&s| layout.well[s as usize]).collect();
        wells.dedup();
        let (values, _) = out.as_chunks_mut::<VALUE_BYTES>();
        for w in wells.into_iter().map(|w| w as usize).filter(|&w| due(w)) {
            let (shared, part, next) = (&*self.shared, self.part, &self.next[..]);
            by_width!(
                shared.lanes(),
                own_segments_of_well(shared, part, next, w, &mut *values)
            );
        }
    }

    /// Takes in the sums of the other parts' segments of one kind (`of` gives each part's list)
    /// from every part's buffer in `all`; returns whether one differs in its bits from the one
    /// used, in any lane.
    fn take_segments(&mut self, all: &Gathered, of: impl Fn(&Layout, usize) -> &[u32]) -> bool {
        let partition = &self.shared.partition;
        let (cards, blocks) = (partition.cards(), partition.blocks());
        let layout = &self.shared.layout;
        let wells = (self.shared.plan.wells.as_ref()).map_or(&[][..], |w| w.wells.wells());
        let n = self.shared.segment_values();
        let mut changed = false;
        for rank in 0..cards {
            let bytes = all.of(rank);
            let mut at = 0;
            for p in rank * blocks..(rank + 1) * blocks {
                let list = of(layout, p);
                let len = VALUE_BYTES * n * list.len();
                if p != self.part {
                    let (theirs, _) = bytes[at..at + len].as_chunks::<VALUE_BYTES>();
                    for (&s, sums) in list.iter().zip(theirs.chunks(n)) {
                        let s = s as usize;
                        let used = &mut self.received[n * s..n * (s + 1)];
                        let mut differs = false;
                        for (used, &bytes) in used.iter_mut().zip(sums) {
                            let new = f64::from_ne_bytes(bytes);
                            if new.to_bits() != used.to_bits() {
                                *used = new;
                                differs = true;
                            }
                        }
                        if differs {
                            changed = true;
                            let well = &wells[layout.well[s] as usize];
                            let node = self.shared.plan.tissue_cells + well.node as usize;
                            self.stamps[node].store(self.pass + 1, Ordering::Relaxed);
                        }
                    }
                }
                at += len;
            }
            debug_assert_eq!(at, bytes.len(), "the segment sums of rank {rank}");
        }
        changed
    }

    /// Books the step's boundary faces, its bricks' and on part 0 the nodes' chunks'
    /// compensation, per lane, then commits the new values of its cells and the nodes.
    fn book(&mut self) {
        let plan = &*self.shared.plan;
        let lanes = self.shared.lanes();
        let Inflows { h, end } = &self.inflows;
        let h = *h;
        let next = &self.next;
        let new = |c: usize, k: usize| f64::from_bits(next[c * lanes + k].load(Ordering::Relaxed));
        (self.faces.par_iter())
            .zip(self.inflow.par_chunks_mut(lanes))
            .zip(self.outflow.par_chunks_mut(lanes))
            .for_each(|((&f, i), o)| {
                let face = &plan.boundary_faces[f as usize];
                sweep::book_face(face, new, h, end, i, o);
            });
        let (bricks, chunks) = self.continuity.split_at_mut(self.bricks.len() * lanes);
        // The step's sums of a brick or a chunk and their running sums, a lane each.
        let scratch = || vec![Neumaier::default(); 2 * lanes];
        (bricks.par_chunks_mut(lanes).zip(&self.bricks)).for_each_init(
            scratch,
            |step, (totals, &b)| {
                let (step, running) = step.split_at_mut(lanes);
                sweep::brick_continuity(plan, b, h, new, step, running);
                for (total, &sum) in totals.iter_mut().zip(step.iter()) {
                    total.merge(sum);
                }
            },
        );
        (chunks.par_chunks_mut(lanes).enumerate()).for_each_init(scratch, |step, (k, totals)| {
            let (step, running) = step.split_at_mut(lanes);
            sweep::chunk_continuity(plan, k, h, new, step, running);
            for (total, &sum) in totals.iter_mut().zip(step.iter()) {
                total.merge(sum);
            }
        });
        let u = &mut self.u;
        for &c in &self.cells {
            let c = c as usize;
            for k in 0..lanes {
                u[c * lanes + k] = new(c, k);
            }
        }
        for (i, u) in u.iter_mut().enumerate().skip(plan.tissue_cells * lanes) {
            *u = new(i / lanes, i % lanes);
        }
    }
}

/// Writes the sums of the part `part`'s own segments of the well `w` whose links flow into its
/// node from the new values `next` (`[cell][K]`) into `values`, its buffer of rows of sums
/// ([`Layout::slot`]), the lanes in chunks of `W`: per segment the in-flows `q` and each lane's
/// advected amount ([`sweep::in_flow_segments`]).
fn own_segments_of_well<const W: usize>(
    shared: &Shared,
    part: usize,
    next: &[AtomicU64],
    w: usize,
    values: &mut [[u8; VALUE_BYTES]],
) {
    let (plan, layout) = (&*shared.plan, &shared.layout);
    let (lanes, n) = (shared.lanes(), shared.segment_values());
    let own = |v: u64| shared.part_of_voxel(v) == part;
    for span in Span::chunks::<W>(lanes) {
        let ahead = |c: usize, j: usize| {
            span.padded(j, |k| {
                f64::from_bits(next[c * lanes + k].load(Ordering::Relaxed))
            })
        };
        sweep::in_flow_segments(
            plan,
            w,
            own,
            |x| x,
            ahead,
            |segment, adv: &[f64; W]| {
                if let Some(q) = segment.sums {
                    let slot = layout.slot[layout.first[w] + segment.k] as usize;
                    let row = &mut values[n * slot..n * (slot + 1)];
                    row[0] = q.to_ne_bytes();
                    for (j, &a) in adv.iter().enumerate().take(span.len) {
                        row[1 + span.first + j] = a.to_ne_bytes();
                    }
                }
            },
        );
    }
}

impl PartSweep for CpuPart {
    fn part(&self) -> usize {
        self.part
    }

    fn field(&self) -> &str {
        &self.shared.fields
    }

    fn neighbours(&self) -> &[usize] {
        &self.neighbours
    }

    fn begin(&mut self, t: f64, h: f64) -> Result<(), VoxelError> {
        self.inflows = Inflows {
            h,
            end: sweep::step_inflows(&self.shared.lanes, t, h),
        };
        let (u, lanes) = (&self.u, self.shared.lanes());
        for route in &mut self.halo {
            route.pack(|c, k| u[c * lanes + k]);
        }
        self.begun = true;
        self.first = true;
        Ok(())
    }

    fn sweep(&mut self) -> Result<(), VoxelError> {
        self.pass += 1;
        let revisit = Revisit {
            all: std::mem::take(&mut self.first),
            pass: self.pass,
            part: self.part,
            shared: &self.shared,
            stamps: &self.stamps,
        };
        if self.shared.apart {
            // The inflow trees' nodes, then the pass before the tissue: each of its own tissue
            // cells that is due sums its in-flows from their new values.
            self.sweep_fronts(&self.trees, &revisit);
            if !self.links.is_empty() {
                let (shared, part) = (&*self.shared, self.part);
                let due = |c: usize| shared.holds(part, c) && revisit.due(c);
                let links = &mut self.links;
                let next = &self.next;
                shared
                    .pool
                    .install(|| sweep::links_before(&shared.plan, next, due, links));
            }
        }
        self.sweep_fronts(&self.fronts, &revisit);
        let (next, lanes) = (&self.next, self.shared.lanes());
        for route in &mut self.cut {
            route.pack(|c, k| f64::from_bits(next[c * lanes + k].load(Ordering::Relaxed)));
        }
        // A segment's sums change only with the new value of a voxel flowing into the node,
        // which stamps the node with the pass.
        let (shared, all) = (&*self.shared, revisit.all);
        let wells = (shared.plan.wells.as_ref()).map_or(&[][..], |w| w.wells.wells());
        let due = |w: usize| {
            let node = shared.plan.tissue_cells + wells[w].node as usize;
            all || self.stamps[node].load(Ordering::Relaxed) == self.pass
        };
        let mut segments = std::mem::take(&mut self.segments);
        self.own_segments(&shared.layout.fed[self.part], due, &mut segments);
        self.segments = segments;
        Ok(())
    }

    fn outgoing(&self, to: usize) -> &[u8] {
        &self.routes()[self.route_of(to)].outgoing
    }

    fn segments(&self) -> &[u8] {
        &self.segments
    }

    fn incoming(&mut self, from: usize) -> &mut [u8] {
        let r = self.route_of(from);
        let routes = if self.begun {
            &mut self.halo
        } else {
            &mut self.cut
        };
        &mut routes[r].incoming
    }

    fn set_segments(&mut self, all: &Gathered) {
        let changed = self.take_segments(all, |layout, p| &layout.fed[p]);
        self.segments_changed |= changed;
    }

    fn settle(&mut self) -> bool {
        let lanes = self.shared.lanes();
        if self.begun {
            self.begun = false;
            for route in &self.halo {
                for (c, k, value) in route.received() {
                    self.u[c * lanes + k] = value;
                    self.next[c * lanes + k].store(value.to_bits(), Ordering::Relaxed);
                }
            }
            return true;
        }
        let mut changed = std::mem::take(&mut self.segments_changed);
        let (shared, next) = (&*self.shared, self.pass + 1);
        for route in &self.cut {
            for (c, k, value) in route.received() {
                let slot = &self.next[c * lanes + k];
                if slot.swap(value.to_bits(), Ordering::Relaxed) != value.to_bits() {
                    changed = true;
                    for &d in shared.downwind.of_cell(c) {
                        if shared.holds(self.part, d as usize) {
                            self.stamps[d as usize].store(next, Ordering::Relaxed);
                        }
                    }
                }
            }
        }
        changed
    }

    fn venous_segments(&mut self) -> Result<&[u8], VoxelError> {
        let mut segments = std::mem::take(&mut self.venous_segments);
        self.own_segments(
            &self.shared.layout.venous[self.part],
            |_| true,
            &mut segments,
        );
        self.venous_segments = segments;
        Ok(&self.venous_segments)
    }

    fn set_venous_segments(&mut self, all: &Gathered) -> Result<(), VoxelError> {
        self.take_segments(all, |layout, p| &layout.venous[p]);
        Ok(())
    }

    fn finish(&mut self) -> Result<(), VoxelError> {
        self.sweep_fronts(&self.venous_fronts, &Every);
        let pool = Arc::clone(&self.shared.pool);
        pool.install(|| self.book());
        Ok(())
    }
}

/// The tally of the passes of the steps so far.
#[derive(Debug, Default, Clone, Copy)]
struct Tally {
    /// The steps.
    steps: u64,
    /// The fewest passes of a step.
    min: u32,
    /// The most passes of a step.
    max: u32,
    /// The passes of all the steps.
    sum: u64,
}

/// A rank of [`Parts`]: its blocks and the buffers of its exchanges.
struct Rank {
    /// The parts of the rank, its blocks in their order.
    blocks: Vec<CpuPart>,
    /// The buffers its steps reuse.
    buffers: Buffers,
}

/// The CPU's sweep of a batch's lanes cut into the parts of a partition, one rank per card, and
/// the values gathered from them after each step.
pub(crate) struct Parts {
    /// What the parts share.
    shared: Arc<Shared>,
    /// The exchange between the ranks.
    exchange: Arc<HostExchange>,
    /// Each rank: its blocks in their order and its buffers.
    ranks: Vec<Mutex<Rank>>,
    /// The value of each cell and lane in mM, `[cell][K]`, gathered from the parts after each
    /// step; set from outside, it reaches the parts before the next step.
    pub(crate) u: Vec<f64>,
    /// Whether `u` was set from outside since the last gather.
    dirty: bool,
    /// The boundary faces in the order of their keys ([`super::PhasePlan::boundary_order`]).
    face_order: Vec<u32>,
    /// The passes of the steps so far.
    tally: Tally,
}

impl std::fmt::Debug for Parts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parts")
            .field("partition", &self.shared.partition)
            .field("cells", &self.u.len())
            .field("tally", &self.tally)
            .finish_non_exhaustive()
    }
}

/// The lock of `m`; a lock poisoned by a rank that panicked still holds its parts.
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Parts {
    /// The sweep of the batch of `lanes` over `plan` cut by `partition` on the threads of `pool`,
    /// every cell of each lane at its field's initial concentration; built on the threads of the
    /// rayon pool it is called in. With the partition's trees apart ([`Partition::trees_apart`])
    /// the parts sweep them apart where the plan does ([`super::PhasePlan::trees_apart`]), else in
    /// the chain.
    pub(crate) fn new(
        plan: &Arc<PhasePlan>,
        lanes: &[Lane],
        partition: &Partition,
        pool: &Arc<ThreadPool>,
    ) -> Parts {
        let [nx, ny, _] = plan.dims;
        let axis = partition.axis().index();
        let fields: Vec<&str> = lanes.iter().map(|lane| lane.field.as_str()).collect();
        let mut shared = Shared {
            plan: Arc::clone(plan),
            lanes: lanes.to_vec(),
            porosity: lanes.iter().map(|lane| lane.porosity).collect(),
            fields: fields.join(", "),
            pool: Arc::clone(pool),
            partition: partition.clone(),
            layer_parts: partition.layer_parts(),
            stride: [1, nx, nx * ny][axis] as u64,
            tissue_part: tissue_parts(plan, partition),
            venous: venous_nodes(plan),
            layout: Layout::default(),
            downwind: Downwind::of(plan),
            apart: partition.has_trees_apart() && plan.trees_apart().is_some(),
        };
        shared.layout = Layout::of(&shared);
        let shared = Arc::new(shared);
        // The order of a wavefront's cells, the same for every part: sorted once.
        let spatial = Spatial::of(plan).expect("the plan's own order took its keys");
        let blocks = partition.blocks();
        let ranks = (0..partition.cards())
            .map(|card| {
                let blocks = (card * blocks..(card + 1) * blocks)
                    .map(|p| CpuPart::new(&shared, &spatial, p))
                    .collect();
                Mutex::new(Rank {
                    blocks,
                    buffers: Buffers::default(),
                })
            })
            .collect();
        let initial: Vec<f64> = lanes.iter().map(|lane| lane.initial).collect();
        Parts {
            exchange: HostExchange::new(partition.cards()),
            ranks,
            u: (0..plan.cells())
                .flat_map(|_| initial.iter().copied())
                .collect(),
            dirty: false,
            face_order: plan.boundary_order(),
            tally: Tally::default(),
            shared,
        }
    }

    /// Whether the parts sweep the trees apart from the tissue ([`TreesApart`]).
    pub(crate) fn is_apart(&self) -> bool {
        self.shared.apart
    }

    /// The lanes, `K`.
    pub(crate) fn lanes(&self) -> usize {
        self.shared.lanes()
    }

    /// The values to set from outside, `[cell][K]`: they reach the parts before the next step.
    pub(crate) fn values_mut(&mut self) -> &mut [f64] {
        self.dirty = true;
        &mut self.u
    }

    /// One step of `h` s from `t` on every rank, then the values gathered.
    ///
    /// Errors: those of [`step_on_rank`].
    pub(crate) fn step(&mut self, t: f64, h: f64) -> Result<(), VoxelError> {
        if self.dirty {
            self.scatter();
        }
        let exchange: Arc<dyn Exchange> = self.exchange.clone();
        let ranks = &self.ranks;
        let passes = on_ranks(Arc::clone(&exchange), |rank| {
            let Rank { blocks, buffers } = &mut *locked(&ranks[rank]);
            step_on_rank(rank, &*exchange, blocks, buffers, t, h)
        })?;
        debug_assert!(passes.windows(2).all(|w| w[0] == w[1]), "{passes:?}");
        let passes = passes[0];
        let tally = &mut self.tally;
        (tally.min, tally.max) = if tally.steps == 0 {
            (passes, passes)
        } else {
            (tally.min.min(passes), tally.max.max(passes))
        };
        tally.steps += 1;
        tally.sum += u64::from(passes);
        self.gather();
        Ok(())
    }

    /// The passes of the steps so far; 0 each before the first.
    pub(crate) fn passes(&self) -> PassStats {
        let Tally {
            steps,
            min,
            max,
            sum,
        } = self.tally;
        let mean = if steps == 0 {
            0.0
        } else {
            sum as f64 / steps as f64
        };
        PassStats { min, mean, max }
    }

    /// Calls `f` with each part.
    fn each_part(&self, mut f: impl FnMut(&CpuPart)) {
        for rank in &self.ranks {
            locked(rank).blocks.iter().for_each(&mut f);
        }
    }

    /// The parts' rows into `u`: each tissue cell's from its part, the nodes' from part 0.
    fn gather(&mut self) {
        let (tissue, lanes) = (self.shared.plan.tissue_cells, self.shared.lanes());
        let mut u = std::mem::take(&mut self.u);
        self.each_part(|part| {
            for &c in &part.cells {
                let row = c as usize * lanes..(c as usize + 1) * lanes;
                u[row.clone()].copy_from_slice(&part.u[row]);
            }
            if part.part == 0 {
                u[tissue * lanes..].copy_from_slice(&part.u[tissue * lanes..]);
            }
        });
        self.u = u;
    }

    /// `u` into the parts: each its own tissue cells' rows and every node's.
    fn scatter(&mut self) {
        let (tissue, lanes) = (self.shared.plan.tissue_cells, self.shared.lanes());
        for rank in &self.ranks {
            for part in locked(rank).blocks.iter_mut() {
                for &c in &part.cells {
                    let row = c as usize * lanes..(c as usize + 1) * lanes;
                    part.u[row.clone()].copy_from_slice(&self.u[row]);
                }
                part.u[tissue * lanes..].copy_from_slice(&self.u[tissue * lanes..]);
            }
        }
        self.dirty = false;
    }

    /// The amounts of lane `k` that entered and left through each boundary since time 0, each
    /// face's sums gathered from its part ([`sweep::boundary_totals`]).
    pub(crate) fn totals(&self, k: usize) -> (Vec<f64>, Vec<f64>) {
        let plan = &*self.shared.plan;
        let (n, lanes) = (plan.boundary_faces.len(), self.shared.lanes());
        let (mut inflow, mut outflow) =
            (vec![Neumaier::default(); n], vec![Neumaier::default(); n]);
        self.each_part(|part| {
            for (i, &f) in part.faces.iter().enumerate() {
                let at = i * lanes + k;
                (inflow[f as usize], outflow[f as usize]) = (part.inflow[at], part.outflow[at]);
            }
        });
        sweep::totals(plan, &self.face_order, &inflow, &outflow)
    }

    /// The compensation's amount of lane `k` of each brick of the grid, then of each chunk of the
    /// nodes, since time 0, gathered from their parts.
    pub(crate) fn continuity_parts(&self, k: usize) -> Vec<Neumaier> {
        let plan = &*self.shared.plan;
        let lanes = self.shared.lanes();
        let bricks = brick_count(plan.dims);
        let nodes = plan.cells() - plan.tissue_cells;
        let mut all = vec![Neumaier::default(); bricks + chunks(nodes)];
        self.each_part(|part| {
            let own = part.bricks.len();
            let column = sweep::column(&part.continuity, lanes, k);
            for (&b, &total) in part.bricks.iter().zip(&column[..own]) {
                all[b as usize] = total;
            }
            if part.part == 0 {
                all[bricks..].copy_from_slice(&column[own..]);
            }
        });
        all
    }
}
