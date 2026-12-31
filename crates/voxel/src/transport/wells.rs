//! The well links of a transport plan in the trees mode ([`PlanWells`]): each link between a
//! terminal node and a voxel of its ball found from the wells' balls ([`crate::Wells`]), its flow
//! computed from the pressures, none stored but those the steps of the CPU's sweep read
//! ([`WellTable`]).
//!
//! A well link is a face as an explicit one was: oriented with its flow `q = g (p_node -
//! p_voxel)` (the perfusion's, from the link's conductance `g` and the pressures), first-order
//! upwind, without diffusion; the node its upwind cell where the flow runs from it or nothing
//! flows. A cell's row of faces runs over its tissue faces and its edges, then its well links,
//! then its boundary faces: a voxel's well links in the order of the wells
//! ([`crate::Wells::for_each_covering`]), a node's over its wells in their order and each well's
//! voxels in theirs ([`crate::Wells::for_each_link`]), the order the explicit well links had.
//!
//! The links and their flows follow from what a plan holds for good (the balls, the tissue
//! fractions, the pressures), so the walk of the balls gives the same links at every step. The
//! plan walks them once and keeps the links with a flow in flat arrays ([`WellTable`]), each on
//! the side of the cell it flows into, which is all a step of the sweep sums: a step reads the
//! arrays and walks no ball. The walks stay what the table is built from and what the plan's
//! one-time sums and the order of the sweep read.

use std::sync::Arc;

use contracts::VoxelWellLinks;
use rayon::prelude::*;

use super::plan::NONE;
use crate::perfusion::BLOCK;
use crate::wells::{link_flow_single, split_pressure};
use crate::{Fractions, Wells};

/// A link of a well between its node and a voxel of its ball, with its flow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WellLink {
    /// The well, by its index in [`crate::Wells::wells`].
    pub(crate) well: u32,
    /// The voxel (its position in the whole grid, 64-bit).
    pub(crate) voxel: u64,
    /// The well's node, by its index in the graph's nodes.
    pub(crate) node: u32,
    /// The flow from the node into the voxel in um^3/s, 0 where the field is not advected.
    pub(crate) q: f64,
}

impl WellLink {
    /// Whether the node is the link's upwind cell: where the flow runs from it or nothing flows.
    pub(crate) fn node_up(&self) -> bool {
        self.q >= 0.0 || self.q.is_nan()
    }

    /// The flow from the upwind cell to the downwind one, `|q|` (0 where `q` is no number).
    pub(crate) fn flow(&self) -> f64 {
        if self.q > 0.0 {
            self.q
        } else if self.q < 0.0 {
            -self.q
        } else {
            0.0
        }
    }

    /// The flux of the link into the cell of the voxel (`node` false) or of the node (`node`
    /// true) for the flux `flux` from its upwind cell to its downwind one.
    pub(crate) fn flux_into(&self, node: bool, flux: f64) -> f64 {
        if node == self.node_up() { -flux } else { flux }
    }
}

/// The well links of a plan with a flow, each on the side of the cell it flows into, in flat
/// arrays (compressed rows): what the steps of the CPU's sweep read in place of walking the
/// balls. A link has a flow one way or none, so it is on one side at most.
///
/// The side of the tissue holds per tissue cell its links whose flow runs from the node into it
/// (`q > 0`), in the order of the wells ([`PlanWells::of_voxel`]): the node's cell and `q`.
///
/// The side of the nodes holds per well the segments of its ball's rows with a link whose flow
/// runs into its node (`q < 0`), in the order of the box's voxels, and per segment those links
/// in the order of the voxels ([`PlanWells::of_well_in_segments`]): the voxel's cell and the flow
/// `-q`. A segment keeps its row and its place along x, so that a sum over a ball has the shape
/// of every ball sum ([`crate::wells::ball_sum`]).
///
/// Each flow is the `f64` the walk computes ([`PlanWells::q`]; its negation is exact), so a sum
/// over the table's links in their order has the bits of the sum over the walk's. A link takes
/// 12 bytes (its cell and its flow), a segment 16, a tissue cell and a well 8 each: the starts
/// grow with the links and are 64-bit, as every index that does (set 10000 trees at 100 um has
/// 6.7e9 links), a cell is a 32-bit index, as in the plan.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct WellTable {
    /// Where each tissue cell's links start in `cell_node` and `cell_q`, and their end.
    cell_offsets: Vec<u64>,
    /// The cell of the node of each link into a tissue cell.
    cell_node: Vec<u32>,
    /// The flow `q` from the node into the tissue cell of each such link in um^3/s, above 0.
    cell_q: Vec<f64>,
    /// Where each well's segments start in `segment_row` and `segment_x`, and their end.
    well_offsets: Vec<u64>,
    /// The row of each segment in its ball's box (below [`PlanWells::box_rows`]).
    segment_row: Vec<u32>,
    /// The place of each segment along x, the grid's x over [`crate::partition::ALIGN`].
    segment_x: Vec<u32>,
    /// Where each segment's links start in `ball_cell` and `ball_q`, and their end.
    segment_offsets: Vec<u64>,
    /// The cell of the voxel of each link into a node.
    ball_cell: Vec<u32>,
    /// The flow `-q` from the voxel into the node of each such link in um^3/s, above 0.
    ball_q: Vec<f64>,
}

/// A segment of a ball's row with a link flowing into the ball's node, as a [`WellTable`] holds
/// it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TableSegment<'a> {
    /// Its row in the ball's box.
    pub(crate) row: usize,
    /// Its place along x, the grid's x over [`crate::partition::ALIGN`].
    pub(crate) segment: usize,
    /// The cells of the voxels of its links flowing into the node, in the order of the voxels.
    pub(crate) cells: &'a [u32],
    /// The flows of those links from the voxel into the node, each above 0.
    pub(crate) flows: &'a [f64],
}

/// The offsets of compressed rows of the lengths `counts`: where each row starts, and the end.
fn offsets(counts: impl Iterator<Item = u64>) -> Vec<u64> {
    let mut end = 0;
    let starts = counts.map(|n| {
        end += n;
        end
    });
    std::iter::once(0).chain(starts).collect()
}

/// The links of a run of tissue cells flowing into them: per cell their number, then the links'
/// node cells and flows.
type CellLinks = (Vec<u32>, Vec<u32>, Vec<f64>);

/// The links of a well flowing into its node: per segment its row, its place along x and the
/// number of its links, then the links' voxel cells and flows.
#[derive(Default)]
struct BallLinks {
    /// The row of each segment.
    row: Vec<u32>,
    /// The place along x of each segment.
    x: Vec<u32>,
    /// The number of links of each segment.
    len: Vec<u32>,
    /// The cell of each link's voxel.
    cell: Vec<u32>,
    /// The flow of each link into the node.
    q: Vec<f64>,
}

impl WellTable {
    /// The table of the links of `wells` with the voxels' tissue fractions of `fractions` and
    /// the cell of each voxel `voxel_cell`: each side from the walk whose order it keeps, the
    /// tissue cells in runs of [`BLOCK`] and the wells one by one on the threads of the rayon
    /// pool, joined in their order, so the same on any number of threads. Without advection no
    /// link has a flow and no ball is walked.
    fn new(wells: &PlanWells, fractions: &Fractions, voxel_cell: &[u32]) -> WellTable {
        let n_wells = wells.wells.len();
        if !wells.advected {
            return WellTable {
                cell_offsets: vec![0; wells.tissue_cells + 1],
                well_offsets: vec![0; n_wells + 1],
                segment_offsets: vec![0],
                ..WellTable::default()
            };
        }
        let first_node = wells.tissue_cells as u32;
        let per_block: Vec<CellLinks> = (wells.voxel_of.par_chunks(BLOCK))
            .map(|voxels| {
                let mut counts = Vec::with_capacity(voxels.len());
                let (mut nodes, mut flows) = (Vec::new(), Vec::new());
                for &v in voxels {
                    let before = nodes.len();
                    wells.of_voxel(v as usize, fractions.tissue(v as usize), |link| {
                        if link.q > 0.0 {
                            nodes.push(first_node + link.node);
                            flows.push(link.q);
                        }
                    });
                    counts.push((nodes.len() - before) as u32);
                }
                (counts, nodes, flows)
            })
            .collect();
        let per_well: Vec<BallLinks> = (0..n_wells)
            .into_par_iter()
            .map(|w| {
                let mut ball = BallLinks::default();
                let mut open = None;
                wells.of_well_in_segments(w, fractions, |row, segment, link| {
                    // A flow of 0 or no number runs into no node.
                    if link.q >= 0.0 || link.q.is_nan() {
                        return;
                    }
                    if open != Some((row, segment)) {
                        open = Some((row, segment));
                        ball.row
                            .push(u32::try_from(row).expect("a row of a ball's box"));
                        ball.x.push(segment as u32);
                        ball.len.push(0);
                    }
                    *ball.len.last_mut().expect("the open segment") += 1;
                    ball.cell.push(voxel_cell[link.voxel as usize]);
                    ball.q.push(-link.q);
                });
                ball
            })
            .collect();

        let counts = per_block.iter().flat_map(|(counts, _, _)| counts);
        let cell_offsets = offsets(counts.map(|&n| u64::from(n)));
        let well_offsets = offsets(per_well.iter().map(|ball| ball.row.len() as u64));
        let lens = per_well.iter().flat_map(|ball| &ball.len);
        let segment_offsets = offsets(lens.map(|&n| u64::from(n)));

        let links = *cell_offsets.last().expect("an offset") as usize;
        let (mut cell_node, mut cell_q) = (Vec::with_capacity(links), Vec::with_capacity(links));
        for (_, nodes, flows) in per_block {
            cell_node.extend(nodes);
            cell_q.extend(flows);
        }
        let segments = *well_offsets.last().expect("an offset") as usize;
        let links = *segment_offsets.last().expect("an offset") as usize;
        let mut table = WellTable {
            cell_offsets,
            cell_node,
            cell_q,
            well_offsets,
            segment_row: Vec::with_capacity(segments),
            segment_x: Vec::with_capacity(segments),
            segment_offsets,
            ball_cell: Vec::with_capacity(links),
            ball_q: Vec::with_capacity(links),
        };
        for ball in per_well {
            table.segment_row.extend(ball.row);
            table.segment_x.extend(ball.x);
            table.ball_cell.extend(ball.cell);
            table.ball_q.extend(ball.q);
        }
        table
    }

    /// The links flowing into the tissue cell `c`, in the order of the wells: the cell of each
    /// one's node and its flow `q`.
    #[inline]
    pub(crate) fn links_into(&self, c: usize) -> (&[u32], &[f64]) {
        let links = self.cell_offsets[c] as usize..self.cell_offsets[c + 1] as usize;
        (&self.cell_node[links.clone()], &self.cell_q[links])
    }

    /// The segments of the well `w`'s ball with a link flowing into its node, in the order of
    /// the box's voxels.
    #[inline]
    pub(crate) fn segments_of(&self, w: usize) -> impl Iterator<Item = TableSegment<'_>> {
        let segments = self.well_offsets[w] as usize..self.well_offsets[w + 1] as usize;
        segments.map(|s| {
            let links = self.segment_offsets[s] as usize..self.segment_offsets[s + 1] as usize;
            TableSegment {
                row: self.segment_row[s] as usize,
                segment: self.segment_x[s] as usize,
                cells: &self.ball_cell[links.clone()],
                flows: &self.ball_q[links],
            }
        })
    }

    /// The links the table holds: those flowing into a tissue cell and those into a node.
    pub(crate) fn links(&self) -> u64 {
        self.cell_q.len() as u64 + self.ball_q.len() as u64
    }

    /// The bytes of the table's arrays.
    pub(crate) fn bytes(&self) -> u64 {
        let indices = self.cell_node.len()
            + self.segment_row.len()
            + self.segment_x.len()
            + self.ball_cell.len();
        let starts = self.cell_offsets.len() + self.well_offsets.len() + self.segment_offsets.len();
        4 * indices as u64 + 8 * (starts as u64 + self.links())
    }
}

/// The well links of a plan: the wells, the pressures their links' flows follow from, the voxel
/// of each tissue cell, the wells of each node and the table of the links with a flow.
#[derive(Debug, Clone)]
pub(crate) struct PlanWells {
    /// The wells.
    pub(crate) wells: Arc<Wells>,
    /// Whether the field is advected: the links carry their flows, else none.
    pub(crate) advected: bool,
    /// The pressure of each well's node in Pa (none without advection).
    pub(crate) node_pa: Vec<f64>,
    /// The pressure of each voxel in Pa, the perfusion's, shared with it (none without
    /// advection).
    pub(crate) tissue_pa: Arc<[f64]>,
    /// The number of tissue cells, the first cells: a node `n`'s cell is `tissue_cells + n`.
    pub(crate) tissue_cells: usize,
    /// The voxel of each tissue cell, its position in the whole grid.
    pub(crate) voxel_of: Vec<u64>,
    /// Where each node's wells start in `node_wells`, and their end.
    pub(crate) node_offsets: Vec<u32>,
    /// The wells of each node, in their order.
    pub(crate) node_wells: Vec<u32>,
    /// The links with a flow, as the steps of the CPU's sweep read them; `None` where the steps
    /// walk the balls for them ([`VoxelWellLinks::Bins`]), with the same bits.
    pub(crate) table: Option<WellTable>,
}

impl PlanWells {
    /// The well links of `wells` with the voxels' tissue fractions of `fractions`, the cell of
    /// each voxel `voxel_cell` (the tissue cells the first `tissue_cells`, in the order of the
    /// voxels), `nodes` nodes, and, where advected, the pressures of the nodes and of the voxels
    /// `pressures` (the perfusion's); with the table of the links with a flow ([`WellTable`])
    /// where `links` takes it, else without, the steps walking the balls.
    pub(crate) fn new(
        wells: Arc<Wells>,
        fractions: &Fractions,
        voxel_cell: &[u32],
        tissue_cells: usize,
        nodes: usize,
        pressures: Option<(&[f64], &Arc<[f64]>)>,
        links: VoxelWellLinks,
    ) -> PlanWells {
        let voxel_of: Vec<u64> = (voxel_cell.par_iter().enumerate())
            .filter(|&(_, &c)| c != NONE)
            .map(|(v, _)| v as u64)
            .collect();
        assert_eq!(voxel_of.len(), tissue_cells, "a voxel per tissue cell");
        let (node_offsets, node_wells) = wells.by_node(nodes);
        let (advected, node_pa, tissue_pa) = match pressures {
            Some((node_pa, tissue_pa)) => (
                true,
                (wells.wells().iter())
                    .map(|w| node_pa[w.node as usize])
                    .collect(),
                Arc::clone(tissue_pa),
            ),
            None => (false, Vec::new(), Arc::default()),
        };
        let mut plan = PlanWells {
            wells,
            advected,
            node_pa,
            tissue_pa,
            tissue_cells,
            voxel_of,
            node_offsets,
            node_wells,
            table: None,
        };
        if links == VoxelWellLinks::Table {
            plan.table = Some(WellTable::new(&plan, fractions, voxel_cell));
        }
        plan
    }

    /// The flow of the link of well `w` of the conductance `g` into voxel `v`, `g (p_node -
    /// p_voxel)`; 0 without advection.
    fn q(&self, w: usize, v: usize, g: f64) -> f64 {
        if self.advected {
            g * (self.node_pa[w] - self.tissue_pa[v])
        } else {
            0.0
        }
    }

    /// The flow from its node into the voxel `v` of the link of the well `w` in single precision
    /// ([`crate::wells::link_flow_single`]), its samples `inside` the ball and the tissue fraction
    /// `t` (above 0): as f64; 0 without advection.
    fn q_single(&self, w: usize, v: usize, inside: u32, t: f32) -> f64 {
        if !self.advected {
            return 0.0;
        }
        let pn = split_pressure(self.node_pa[w]);
        let pv = split_pressure(self.tissue_pa[v]);
        f64::from(link_flow_single(self.wells.gw_single(w), inside, t, pn, pv))
    }

    /// [`PlanWells::of_voxel`] with the flows of single precision ([`PlanWells::q_single`]).
    pub(crate) fn of_voxel_single(&self, v: usize, tissue: f32, mut f: impl FnMut(WellLink)) {
        let wells = self.wells.wells();
        self.wells.for_each_covering_inside(v, tissue, |w, inside| {
            f(WellLink {
                well: w as u32,
                voxel: v as u64,
                node: wells[w].node,
                q: self.q_single(w, v, inside, tissue),
            })
        });
    }

    /// [`PlanWells::of_well_in_segments`] with the flows of single precision
    /// ([`PlanWells::q_single`]).
    pub(crate) fn of_well_in_segments_single(
        &self,
        w: usize,
        fractions: &Fractions,
        mut f: impl FnMut(usize, usize, WellLink),
    ) {
        let node = self.wells.wells()[w].node;
        self.wells
            .for_each_inside_in_segments(w, fractions, |row, segment, v, inside, t| {
                if t > 0.0 {
                    let q = self.q_single(w, v, inside, t);
                    let link = WellLink {
                        well: w as u32,
                        voxel: v as u64,
                        node,
                        q,
                    };
                    f(row, segment, link);
                }
            });
    }

    /// Calls `f` with each link of the voxel `v` of the tissue fraction `tissue`, in the order of
    /// the wells.
    pub(crate) fn of_voxel(&self, v: usize, tissue: f32, mut f: impl FnMut(WellLink)) {
        let wells = self.wells.wells();
        self.wells.for_each_covering(v, tissue, |w, g| {
            f(WellLink {
                well: w as u32,
                voxel: v as u64,
                node: wells[w].node,
                q: self.q(w, v, g),
            })
        });
    }

    /// Calls `f` with each link of the well `w` with the voxels' tissue fractions of `fractions`,
    /// in the order of its voxels.
    pub(crate) fn of_well(&self, w: usize, fractions: &Fractions, mut f: impl FnMut(WellLink)) {
        let node = self.wells.wells()[w].node;
        self.wells.for_each_link(w, fractions, |v, g| {
            f(WellLink {
                well: w as u32,
                voxel: v as u64,
                node,
                q: self.q(w, v, g),
            })
        });
    }

    /// The number of rows along x of the box of the well `w`'s ball ([`Wells::box_rows`]).
    pub(crate) fn box_rows(&self, w: usize) -> usize {
        self.wells.box_rows(w)
    }

    /// [`PlanWells::of_well`], calling `f` with the row of each link's voxel in the box of the
    /// ball (below [`PlanWells::box_rows`]) and its segment besides
    /// ([`Wells::for_each_link_in_segments`]).
    pub(crate) fn of_well_in_segments(
        &self,
        w: usize,
        fractions: &Fractions,
        mut f: impl FnMut(usize, usize, WellLink),
    ) {
        let node = self.wells.wells()[w].node;
        self.wells
            .for_each_link_in_segments(w, fractions, |row, segment, v, g| {
                f(
                    row,
                    segment,
                    WellLink {
                        well: w as u32,
                        voxel: v as u64,
                        node,
                        q: self.q(w, v, g),
                    },
                )
            });
    }

    /// The wells of the node `n`, in their order.
    pub(crate) fn wells_of_node(&self, n: usize) -> &[u32] {
        &self.node_wells[self.node_offsets[n] as usize..self.node_offsets[n + 1] as usize]
    }

    /// Calls `f` with each link of the node `n`: its wells in their order, each well's voxels in
    /// theirs.
    pub(crate) fn of_node(&self, n: usize, fractions: &Fractions, mut f: impl FnMut(WellLink)) {
        for &w in self.wells_of_node(n) {
            self.of_well(w as usize, fractions, &mut f);
        }
    }

    /// [`PlanWells::of_cell`] with the flows of single precision ([`PlanWells::q_single`]).
    pub(crate) fn of_cell_single(
        &self,
        c: usize,
        fractions: &Fractions,
        mut f: impl FnMut(WellLink, bool),
    ) {
        if c < self.tissue_cells {
            let v = self.voxel_of[c] as usize;
            self.of_voxel_single(v, fractions.tissue(v), |link| f(link, false));
        } else {
            for &w in self.wells_of_node(c - self.tissue_cells) {
                self.of_well_in_segments_single(w as usize, fractions, |_, _, link| f(link, true));
            }
        }
    }

    /// Calls `f` with each well link of the cell `c` in the order of its row, and whether the
    /// cell is the link's node.
    pub(crate) fn of_cell(
        &self,
        c: usize,
        fractions: &Fractions,
        mut f: impl FnMut(WellLink, bool),
    ) {
        if c < self.tissue_cells {
            let v = self.voxel_of[c] as usize;
            self.of_voxel(v, fractions.tissue(v), |link| f(link, false));
        } else {
            self.of_node(c - self.tissue_cells, fractions, |link| f(link, true));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use contracts::Phase;
    use vessels::TreeId;

    use super::*;
    use crate::perfusion::PerfusionSolution;
    use crate::transport::PhasePlan;
    use crate::transport::sweep::{
        InFlowSegment, Rows, Span, Whole, ball_in_flow, in_flow_segments, link_in_flow,
    };
    use crate::wells::ball_sum;
    use crate::{Grid, Node, PerfusionProblem, Root, VesselGraph};

    /// A number of the hash of `i`: a sign, a mantissa and a binary exponent from -20 to 19, so
    /// that sums of such numbers in another order round otherwise.
    fn scattered(i: u64) -> f64 {
        let h = (i ^ 0x9e37_79b9).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let unit = (h >> 11) as f64 / (1u64 << 53) as f64 - 0.5;
        unit * 2f64.powi((h % 40) as i32 - 20)
    }

    /// A box of 40 x 30 x 30 voxels of 10 um, every 11th wholly lumen (no cell) and the others
    /// of 7 tissue fractions, without flows between the voxels, and three nodes without edges
    /// whose four balls of 60 um overlap and lie across the grid's x 16, so that their rows have
    /// two segments: node 0 above every voxel's pressure (its well feeds its ball), node 2 below
    /// every one (its two wells drain theirs), node 1 between them at the pressure of a fifth of
    /// the voxels (its links flow either way or not at all). No flow runs in a cycle: the voxels
    /// exchange with the nodes alone, and those feeding node 1 are not those it feeds.
    pub(crate) fn balls() -> (PerfusionProblem, PerfusionSolution) {
        let grid = Grid::new([[0.0; 3], [400.0, 300.0, 300.0]], 10.0).unwrap();
        let n = grid.len();
        let lumen = (0..n).map(|v| {
            if v % 11 == 0 {
                64
            } else {
                48 - 8 * (v % 7) as u8
            }
        });
        let fractions = Fractions::from_lumen_samples(lumen.collect()).unwrap();
        let node = |tree: TreeId| Node {
            segment: 0,
            tree,
            voxel: None,
            centre_um: [0.0; 3],
            start_um: [0.0; 3],
            end_um: [0.0; 3],
            length_um: 10.0,
            radius_um: 5.0,
            volume_um3: 1000.0,
        };
        let root = |tree: TreeId, node: u32| Root {
            tree,
            node,
            pressure_pa: Some(0.0),
            conductance: 1.0,
        };
        let graph = VesselGraph {
            nodes: vec![node(TreeId::A), node(TreeId::A), node(TreeId::V)],
            edges: Vec::new(),
            roots: vec![root(TreeId::A, 0), root(TreeId::V, 2)],
            terminals: Vec::new(),
        };
        let balls = [
            (0, [155.0, 150.0, 150.0], 3.0),
            (1, [185.0, 150.0, 150.0], 2.0),
            (2, [155.0, 170.0, 150.0], 5.0),
            (2, [215.0, 150.0, 170.0], 7.0),
        ];
        let wells = Wells::of_balls(&grid, &fractions, 60.0, &balls);
        let problem = PerfusionProblem {
            grid,
            face_g: std::array::from_fn(|_| vec![0.0; n]),
            held_tag: Vec::new(),
            held: Vec::new(),
            wall_faces: Vec::new(),
            wells: Arc::new(wells),
            graph,
            root_pa: vec![0.0; 2],
            fractions,
            phase: Phase::Blood,
            volume_source: None,
            bile: None,
        };
        // The voxels' pressures lie in (0, 1) Pa, a fifth of them at node 1's 0.5 Pa.
        let voxel_pa = |v: usize| match v % 5 {
            0 => 0.5,
            _ => 0.5 + 0.9 * scattered(v as u64).clamp(-0.5, 0.5),
        };
        let flow = PerfusionSolution {
            tissue_pa: (0..n).map(voxel_pa).collect(),
            node_pa: vec![2.0, 0.5, -1.0],
            face_flux: std::array::from_fn(|_| vec![0.0; n]),
            edge_flow: Vec::new(),
            held_flow: Vec::new(),
            root_flow: vec![1.0, -1.0],
            terminal_flow: vec![0.0; 4],
            iterations: 0,
            residual: 0.0,
            imbalance: 0.0,
            imbalance_tolerance: 0.0,
            volume_source: None,
            well_links: None,
        };
        (problem, flow)
    }

    /// The plan of [`balls`], advected, with the table of its well links.
    fn plan() -> PhasePlan {
        let (problem, flow) = balls();
        PhasePlan::new(&problem, &flow, true).unwrap()
    }

    /// The links of the well `w` of `plan` flowing into its node as the walk of its ball gives
    /// them: per segment its row, its place along x and its links' voxel cells and flows `-q`.
    fn walked_segments(plan: &PhasePlan, w: usize) -> Vec<(usize, usize, Vec<u32>, Vec<f64>)> {
        let wells = plan.wells.as_ref().unwrap();
        let mut segments: Vec<(usize, usize, Vec<u32>, Vec<f64>)> = Vec::new();
        wells.of_well_in_segments(w, &plan.fractions, |row, segment, link| {
            if link.q < 0.0 {
                if segments.last().map(|s| (s.0, s.1)) != Some((row, segment)) {
                    segments.push((row, segment, Vec::new(), Vec::new()));
                }
                let open = segments.last_mut().unwrap();
                open.2.push(plan.other_cell(&link, true));
                open.3.push(-link.q);
            }
        });
        segments
    }

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|x| x.to_bits()).collect()
    }

    #[test]
    fn the_table_holds_the_links_with_a_flow_as_the_walks_of_the_balls_give_them() {
        let plan = plan();
        let wells = plan.wells.as_ref().unwrap();
        let table = wells.table.as_ref().unwrap();
        // The side of the tissue: each cell's links from a node, in the order of the wells.
        let (mut into_cells, mut shared, mut still) = (0, 0, 0);
        for c in 0..plan.tissue_cells {
            let (mut nodes, mut flows) = (Vec::new(), Vec::new());
            plan.well_links_of(c, |link, at_node| {
                assert!(!at_node);
                still += usize::from(link.q == 0.0);
                if link.q > 0.0 {
                    nodes.push(plan.other_cell(&link, false));
                    flows.push(link.q);
                }
            });
            let (table_nodes, table_flows) = table.links_into(c);
            assert_eq!(table_nodes, nodes, "the nodes of cell {c}");
            assert_eq!(bits(table_flows), bits(&flows), "the flows of cell {c}");
            into_cells += nodes.len();
            shared += usize::from(nodes.len() > 1);
        }
        assert!(shared > 0, "no cell with links from two nodes");
        assert!(still > 0, "no link without a flow");
        // The side of the nodes: each well's segments with a link into its node and their links,
        // in the order of the box's voxels.
        let (mut into_nodes, mut segments, mut rows_of_two) = (0, 0, 0);
        for w in 0..wells.wells.len() {
            let walked = walked_segments(&plan, w);
            let held: Vec<_> = table.segments_of(w).collect();
            assert_eq!(held.len(), walked.len(), "the segments of well {w}");
            for (s, (row, segment, cells, flows)) in held.iter().zip(&walked) {
                assert_eq!((s.row, s.segment), (*row, *segment), "well {w}");
                assert_eq!(s.cells, cells, "the cells of well {w}, row {row}");
                assert_eq!(
                    bits(s.flows),
                    bits(flows),
                    "the flows of well {w}, row {row}"
                );
                assert!(s.flows.iter().all(|&q| q > 0.0));
                into_nodes += cells.len();
            }
            segments += walked.len();
            rows_of_two += walked.windows(2).filter(|s| s[0].0 == s[1].0).count();
            // Node 0 feeds every voxel of its ball, node 1 takes of some of its own.
            assert_eq!(walked.is_empty(), w == 0, "well {w}");
        }
        assert!(rows_of_two > 0, "no row of two segments");
        assert!(into_cells > 0 && into_nodes > 0);
        // Every link with a flow is on one side, and the table counts its arrays.
        let all = wells.wells.links_total(&plan.fractions) as usize;
        assert_eq!(into_cells + into_nodes + still, all);
        assert_eq!(table.links(), (into_cells + into_nodes) as u64);
        let starts = plan.tissue_cells + 1 + wells.wells.len() + 1 + segments + 1;
        let bytes = 8 * starts + 12 * (into_cells + into_nodes) + 8 * segments;
        assert_eq!(plan.well_table(), Some((bytes as u64, table.links())));
    }

    #[test]
    fn a_plan_without_advection_tables_no_link() {
        let plan = plan();
        let wells = plan.wells.as_ref().unwrap();
        let mut still = wells.clone();
        still.advected = false;
        let voxel_cell = &plan.voxel_cell;
        let table = WellTable::new(&still, &plan.fractions, voxel_cell);
        assert_eq!(table.links(), 0);
        for c in 0..plan.tissue_cells {
            assert!(table.links_into(c).0.is_empty());
        }
        for w in 0..wells.wells.len() {
            assert_eq!(table.segments_of(w).count(), 0);
        }
    }

    #[test]
    fn the_table_is_the_same_on_one_thread_and_on_four() {
        let plan = plan();
        let wells = plan.wells.as_ref().unwrap();
        let on = |threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| WellTable::new(wells, &plan.fractions, &plan.voxel_cell))
        };
        let one = on(1);
        assert_eq!(Some(&one), wells.table.as_ref());
        assert_eq!(on(4), one);
    }

    #[test]
    fn a_step_sums_the_tables_links_in_the_order_and_the_shape_of_the_walks() {
        // The new values of the cells, two lanes: numbers whose sums round by their order.
        let plan = plan();
        let wells = plan.wells.as_ref().unwrap();
        let ahead = |c: usize, j: usize| scattered((2 * c + j) as u64 + 77);
        let span = Span { first: 0, len: 2 };
        // A tissue cell's in-flows from its nodes: from 0 in the order of the wells.
        let mut cells = 0;
        for c in 0..plan.tissue_cells {
            let (mut q_in, mut adv) = (0.0, [0.0; 2]);
            plan.well_links_of(c, |link, _| {
                if link.q > 0.0 {
                    q_in += link.q;
                    let up = plan.other_cell(&link, false) as usize;
                    for (j, a) in adv.iter_mut().enumerate() {
                        *a += link.q * ahead(up, j);
                    }
                }
            });
            let mut got = [f64::NAN; 2];
            let q = link_in_flow(&plan, c, &ahead, &|x| x, &mut got);
            assert_eq!(q.to_bits(), q_in.to_bits(), "the in-flows of cell {c}");
            assert_eq!(bits(&got), bits(&adv), "the advected amounts of cell {c}");
            cells += usize::from(q_in > 0.0);
        }
        assert!(cells > 0, "no cell with an in-flow");
        // A node's in-flows from a ball: the ball sum of its rows' segments, each segment's
        // links from -0.0 in the order of the voxels; neither the serial sum of the links nor
        // the ball sum of the rows each summed whole.
        let mut rows = Rows::default();
        let (mut serial_differs, mut whole_differs) = (false, false);
        for w in 0..wells.wells.len() {
            let n = wells.box_rows(w);
            let mut q_rows = vec![Vec::new(); n];
            let mut adv_rows = [vec![Vec::new(); n], vec![Vec::new(); n]];
            let mut whole = vec![Vec::new(); n];
            let mut serial = -0.0;
            for (row, _, cells, flows) in walked_segments(&plan, w) {
                let (mut q, mut adv) = (-0.0, [-0.0; 2]);
                for (&up, &flow) in cells.iter().zip(&flows) {
                    q += flow;
                    for (j, a) in adv.iter_mut().enumerate() {
                        *a += flow * ahead(up as usize, j);
                    }
                    let term = flow * ahead(up as usize, 0);
                    serial += term;
                    let sums: &mut Vec<f64> = &mut whole[row];
                    sums.resize(1, -0.0);
                    sums[0] += term;
                }
                q_rows[row].push(q);
                for (rows, a) in adv_rows.iter_mut().zip(adv) {
                    rows[row].push(a);
                }
            }
            let mut got = [f64::NAN; 2];
            let q = ball_in_flow(&plan, w, span, &ahead, &|x| x, &mut rows, &Whole, &mut got);
            assert_eq!(q.to_bits(), ball_sum(&q_rows).to_bits(), "well {w}");
            let adv = [ball_sum(&adv_rows[0]), ball_sum(&adv_rows[1])];
            assert_eq!(bits(&got), bits(&adv), "the advected amounts of well {w}");
            serial_differs |= got[0].to_bits() != serial.to_bits();
            whole_differs |= got[0].to_bits() != ball_sum(&whole).to_bits();
        }
        assert!(
            serial_differs,
            "the terms do not tell the shape from a serial sum"
        );
        assert!(
            whole_differs,
            "the terms do not tell a row's segments from the row"
        );
    }

    #[test]
    fn a_plan_without_the_table_walks_the_balls_for_the_same_links_and_bits() {
        let (problem, flow) = balls();
        let table = PhasePlan::new(&problem, &flow, true).unwrap();
        let walk = PhasePlan::with_well_links(&problem, &flow, true, VoxelWellLinks::Bins).unwrap();
        assert_eq!(table.well_links(), Some(VoxelWellLinks::Table));
        assert_eq!(walk.well_links(), Some(VoxelWellLinks::Bins));
        assert!(walk.wells.as_ref().unwrap().table.is_none());
        assert_eq!(walk.well_table(), None);
        // The walks of the plan's build do not depend on the table.
        assert_eq!(walk.order.cells(), table.order.cells());
        assert_eq!(bits(&walk.continuity), bits(&table.continuity));

        let ahead = |c: usize, j: usize| scattered((2 * c + j) as u64 + 77);
        let span = Span { first: 0, len: 2 };
        let mut into_cells = 0;
        for c in 0..table.tissue_cells {
            let sums = |plan: &PhasePlan| {
                let mut adv = [f64::NAN; 2];
                let q = link_in_flow(plan, c, &ahead, &|x| x, &mut adv);
                (q.to_bits(), bits(&adv))
            };
            assert_eq!(sums(&walk), sums(&table), "the in-flows of cell {c}");
            into_cells += usize::from(sums(&table).0 != 0);
        }
        assert!(into_cells > 0, "no link flows into a tissue cell");
        // A ball's segments, each with its sums, and the ball's sums in their shape.
        let mut into_nodes = 0;
        for w in 0..table.wells.as_ref().unwrap().wells.len() {
            let segments = |plan: &PhasePlan| {
                let mut segments = Vec::new();
                let each = |s: InFlowSegment, adv: &[f64; 2]| {
                    let sums = s.sums.map(f64::to_bits);
                    segments.push((s.row, s.segment, s.voxel, s.k, sums, bits(adv)));
                };
                in_flow_segments(plan, w, |v| v % 3 != 0, |x| x, ahead, each);
                segments
            };
            assert_eq!(
                segments(&walk),
                segments(&table),
                "the segments of well {w}"
            );
            into_nodes += segments(&table).len();
            let sums = |plan: &PhasePlan| {
                let (mut rows, mut adv) = (Rows::default(), [f64::NAN; 2]);
                let q = ball_in_flow(plan, w, span, &ahead, &|x| x, &mut rows, &Whole, &mut adv);
                (q.to_bits(), bits(&adv))
            };
            assert_eq!(sums(&walk), sums(&table), "the in-flows of well {w}");
        }
        assert!(into_nodes > 0, "no link flows into a node");
    }
}
