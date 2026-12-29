//! What a step of the CPU's sweep reads of its cells, in the order it sweeps them
//! ([`FrontTable`]): flat arrays by the position of a cell in its wavefronts, built once from a
//! plan and an order of its cells.
//!
//! The plan holds its faces for every reader: a row of face indices per cell, each face a record
//! of both its cells, its flow, its diffusive weight and its kind, shared by the two cells it
//! joins. A sweep reads of them, step after step, only the flows into each cell and the cells
//! they come from, and it reads them in the order of its wavefronts, not of the cells. The table
//! holds just that, in that order: a step runs along its arrays from their start to their end and
//! follows no index but the one to the upwind cell's value.
//!
//! Nothing in it depends on the step or on a lane: a cell's in-flows and its out-flows `q_out`
//! are the plan's, and the storage of a tissue cell follows from its tissue fraction and the
//! lane's porosity at the step ([`CellStorage::of`]). Each value is the `f64` the walk through
//! the plan's faces computes at that place ([`super::sweep::sums_in`]), the out-flows by that very
//! walk, so a step over the table has the bits of a step over the faces.

use std::ops::Range;

use rayon::prelude::*;

use super::plan::{CellStorage, NONE, PhasePlan};
use super::sweep::{CELLS_PER_TASK, Rows, Span, Whole, sums_in};
use crate::perfusion::BLOCK;

/// How a [`FrontTable`] names the upwind cell of a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Upwind {
    /// By the cell: for a sweep of some of the plan's cells, whose upwind cells may be none of
    /// its own (a part's, across a cut).
    Cell,
    /// By the cell's position in the table: for a sweep of cells that hold all their upwind
    /// cells, which keeps its new values in the order of its positions.
    Position,
}

/// The cells of a sweep in the order of its wavefronts and, by the position of each in that
/// order, what its step reads of the plan: the faces with a flow into it (compressed rows, the
/// upwind cell and the flow of each, in the order of the cell's row), its boundary faces with a
/// flow into it (the boundary and the flow), what its storage follows from and its out-flows.
///
/// A position takes 32 bytes and a face or boundary face with a flow into its cell 12: about 68
/// bytes per tissue cell of a grid, whose cells have three such faces on average. The starts of
/// the faces grow with them and are 64-bit, as every index that does; a cell and a boundary face
/// are 32-bit indices, as in the plan.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FrontTable {
    /// The cells, wavefront after wavefront.
    cells: Vec<u32>,
    /// Where each wavefront starts in `cells`, and the end of the last.
    fronts: Vec<usize>,
    /// The blocks of the wavefronts before each wavefront, and those of all: a wavefront's cells
    /// in runs of [`CELLS_PER_TASK`], the last one what is left ([`FrontTable::blocks`]).
    blocks: Vec<usize>,
    /// Where each position's faces start in `face_up` and `face_q`, and their end.
    face_offsets: Vec<u64>,
    /// The upwind cell of each face with a flow into the cell of its position, by the cell or
    /// by its position ([`Upwind`]).
    face_up: Vec<u32>,
    /// The flow of each such face in um^3/s, above 0.
    face_q: Vec<f64>,
    /// Where each position's boundary faces start in `bound_of` and `bound_q`, and their end.
    bound_offsets: Vec<u32>,
    /// The boundary of each boundary face with a flow into the cell of its position.
    bound_of: Vec<u32>,
    /// The flow of each such boundary face in um^3/s, above 0.
    bound_q: Vec<f64>,
    /// What the storage of each position's cell follows from: a tissue cell's tissue fraction, a
    /// node's lumen in um^3 ([`FrontTable::storage`]).
    storage: Vec<f64>,
    /// The out-flows `q_out` of each position's cell in um^3/s: its in-flows over its well
    /// links, its faces and its boundary faces and its volume source, summed in the order of its
    /// row ([`sums_in`]).
    q_out: Vec<f64>,
    /// The number of tissue cells of the plan, the first cells.
    tissue_cells: usize,
    /// The volume of a voxel in um^3.
    volume: f64,
}

/// A wavefront of a [`FrontTable`] in its blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Front {
    /// Its first block.
    pub(crate) first: usize,
    /// Its positions.
    pub(crate) positions: Range<usize>,
}

impl Front {
    /// The positions of its block `block`.
    #[inline]
    pub(crate) fn block(&self, block: usize) -> Range<usize> {
        let from = self.positions.start + (block - self.first) * CELLS_PER_TASK;
        from..(from + CELLS_PER_TASK).min(self.positions.end)
    }
}

/// What a run of positions adds to a [`FrontTable`]: per position the numbers of its faces and
/// of its boundary faces, its storage and its out-flows, then the faces and the boundary faces.
#[derive(Default)]
struct Run {
    /// The number of faces of each position.
    faces: Vec<u32>,
    /// The upwind cell of each face.
    face_up: Vec<u32>,
    /// The flow of each face.
    face_q: Vec<f64>,
    /// The number of boundary faces of each position.
    bounds: Vec<u32>,
    /// The boundary of each boundary face.
    bound_of: Vec<u32>,
    /// The flow of each boundary face.
    bound_q: Vec<f64>,
    /// What the storage of each position follows from.
    storage: Vec<f64>,
    /// The out-flows of each position.
    q_out: Vec<f64>,
}

impl FrontTable {
    /// The table of the cells `cells` of `plan`, wavefront after wavefront, the wavefront `d`
    /// `cells[fronts[d]..fronts[d + 1]]`: each cell's row walked once, in runs of [`BLOCK`]
    /// positions on the threads of the rayon pool, joined in their order, so the same on any
    /// number of threads.
    ///
    /// # Panics
    ///
    /// With `upwind` by the position where a face flows into one of the cells from a cell that
    /// is none of them.
    pub(crate) fn new(
        plan: &PhasePlan,
        cells: Vec<u32>,
        fronts: Vec<usize>,
        upwind: Upwind,
    ) -> FrontTable {
        assert_eq!(fronts.first(), Some(&0), "the first wavefront starts at 0");
        assert_eq!(fronts.last(), Some(&cells.len()), "the wavefronts' end");
        let n_faces = plan.faces.len();
        // The position of each cell, where the faces name their upwind cells by it.
        let position = match upwind {
            Upwind::Cell => Vec::new(),
            Upwind::Position => {
                let mut position = vec![NONE; plan.cells()];
                for (p, &c) in cells.iter().enumerate() {
                    position[c as usize] = p as u32;
                }
                position
            }
        };
        let name = |up: u32| match upwind {
            Upwind::Cell => up,
            Upwind::Position => {
                let p = position[up as usize];
                assert_ne!(p, NONE, "the upwind cell {up} is a cell of the sweep");
                p
            }
        };
        let runs: Vec<Run> = (cells.par_chunks(BLOCK))
            .map_init(Rows::default, |rows, cells| {
                let mut run = Run::default();
                for &cell in cells {
                    let c = cell as usize;
                    let (faces, bounds) = plan.row(c);
                    let before = run.face_up.len();
                    for &f in faces {
                        let face = &plan.faces[f as usize];
                        if face.down == cell && face.flow > 0.0 {
                            run.face_up.push(name(face.up));
                            run.face_q.push(face.flow);
                        }
                    }
                    run.faces.push((run.face_up.len() - before) as u32);
                    let before = run.bound_of.len();
                    for &f in bounds {
                        let face = &plan.boundary_faces[f as usize - n_faces];
                        if face.flow > 0.0 {
                            run.bound_of.push(face.boundary);
                            run.bound_q.push(face.flow);
                        }
                    }
                    run.bounds.push((run.bound_of.len() - before) as u32);
                    run.storage.push(match plan.cell_storage(c) {
                        CellStorage::Tissue { tissue, .. } => tissue,
                        CellStorage::Node(lumen) => lumen,
                    });
                    // The out-flows as the walk through the cell's row sums them, whatever the
                    // values upwind: one lane of zeros.
                    let span = Span { first: 0, len: 1 };
                    let (zero, id) = (|_, _| 0.0, |x| x);
                    let mut adv = [0.0];
                    run.q_out.push(sums_in(
                        plan, c, span, zero, id, zero, rows, &Whole, &mut adv,
                    ));
                }
                run
            })
            .collect();

        let n = cells.len();
        let (mut face_offsets, mut bound_offsets) =
            (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
        let (mut faces, mut bounds) = (0u64, 0u32);
        face_offsets.push(faces);
        bound_offsets.push(bounds);
        for run in &runs {
            for (&f, &b) in run.faces.iter().zip(&run.bounds) {
                faces += u64::from(f);
                bounds += b;
                face_offsets.push(faces);
                bound_offsets.push(bounds);
            }
        }
        let (faces, bounds) = (faces as usize, bounds as usize);
        let mut blocks = Vec::with_capacity(fronts.len());
        blocks.push(0);
        for front in fronts.windows(2) {
            let before = blocks[blocks.len() - 1];
            blocks.push(before + (front[1] - front[0]).div_ceil(CELLS_PER_TASK));
        }
        let mut table = FrontTable {
            cells,
            fronts,
            blocks,
            face_offsets,
            face_up: Vec::with_capacity(faces),
            face_q: Vec::with_capacity(faces),
            bound_offsets,
            bound_of: Vec::with_capacity(bounds),
            bound_q: Vec::with_capacity(bounds),
            storage: Vec::with_capacity(n),
            q_out: Vec::with_capacity(n),
            tissue_cells: plan.tissue_cells,
            volume: plan.grid.voxel_volume_um3(),
        };
        for run in runs {
            table.face_up.extend(run.face_up);
            table.face_q.extend(run.face_q);
            table.bound_of.extend(run.bound_of);
            table.bound_q.extend(run.bound_q);
            table.storage.extend(run.storage);
            table.q_out.extend(run.q_out);
        }
        table
    }

    /// The table of the wavefronts `fronts` of cells of `plan`, an empty one left out.
    pub(crate) fn of_fronts<I: Iterator<Item = u32>>(
        plan: &PhasePlan,
        fronts: impl Iterator<Item = I>,
        upwind: Upwind,
    ) -> FrontTable {
        let (mut cells, mut offsets) = (Vec::new(), vec![0]);
        for front in fronts {
            cells.extend(front);
            if cells.len() > offsets[offsets.len() - 1] {
                offsets.push(cells.len());
            }
        }
        FrontTable::new(plan, cells, offsets, upwind)
    }

    /// The wavefronts.
    pub(crate) fn depth(&self) -> usize {
        self.fronts.len() - 1
    }

    /// The positions of the wavefronts `fronts`, one after the other.
    pub(crate) fn positions(&self, fronts: Range<usize>) -> Range<usize> {
        self.fronts[fronts.start]..self.fronts[fronts.end]
    }

    /// The blocks of the wavefronts `fronts`, one after the other: each wavefront's cells in
    /// runs of [`CELLS_PER_TASK`], which the threads of a sweep take ([`FrontTable::front_of`]).
    pub(crate) fn blocks(&self, fronts: Range<usize>) -> Range<usize> {
        self.blocks[fronts.start]..self.blocks[fronts.end]
    }

    /// The wavefront of the block `block`.
    #[inline]
    pub(crate) fn front_of(&self, block: usize) -> Front {
        let d = self.blocks.partition_point(|&first| first <= block) - 1;
        Front {
            first: self.blocks[d],
            positions: self.fronts[d]..self.fronts[d + 1],
        }
    }

    /// The cells of the positions `positions`.
    #[inline]
    pub(crate) fn cells(&self, positions: Range<usize>) -> &[u32] {
        &self.cells[positions]
    }

    /// The faces with a flow into the cell of the position `p`, in the order of its row: the
    /// upwind cell and the flow of each.
    #[inline]
    pub(crate) fn faces(&self, p: usize) -> (&[u32], &[f64]) {
        let faces = self.face_offsets[p] as usize..self.face_offsets[p + 1] as usize;
        (&self.face_up[faces.clone()], &self.face_q[faces])
    }

    /// The boundary faces with a flow into the cell of the position `p`, in the order of its
    /// row: the boundary and the flow of each.
    #[inline]
    pub(crate) fn bounds(&self, p: usize) -> (&[u32], &[f64]) {
        let bounds = self.bound_offsets[p] as usize..self.bound_offsets[p + 1] as usize;
        (&self.bound_of[bounds.clone()], &self.bound_q[bounds])
    }

    /// What the storage of the cell `c` of the position `p` follows from, as the plan gives it
    /// ([`PhasePlan::cell_storage`]).
    #[inline]
    pub(crate) fn storage(&self, p: usize, c: usize) -> CellStorage {
        if c < self.tissue_cells {
            CellStorage::Tissue {
                tissue: self.storage[p],
                volume: self.volume,
            }
        } else {
            CellStorage::Node(self.storage[p])
        }
    }

    /// The out-flows `q_out` of the cell of the position `p` in um^3/s.
    #[inline]
    pub(crate) fn q_out(&self, p: usize) -> f64 {
        self.q_out[p]
    }

    /// The bytes of the table's arrays.
    pub(crate) fn bytes(&self) -> u64 {
        let narrow = self.cells.len() + self.face_up.len() + self.bound_offsets.len();
        let wide = self.fronts.len()
            + self.face_offsets.len()
            + self.face_q.len()
            + self.bound_q.len()
            + self.storage.len()
            + self.q_out.len();
        4 * (narrow + self.bound_of.len()) as u64 + 8 * wide as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::plan::tests::{block, plan as tree_line};
    use crate::transport::sweep::tests::slanted_box;

    /// The table of `plan`'s one chain, its upwind cells named the way `upwind`.
    fn chain(plan: &PhasePlan, upwind: Upwind) -> FrontTable {
        let order = &plan.order;
        FrontTable::new(
            plan,
            order.cells().to_vec(),
            order.offsets().to_vec(),
            upwind,
        )
    }

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|x| x.to_bits()).collect()
    }

    #[test]
    fn the_table_holds_each_cells_in_flows_as_the_walk_through_its_row_gives_them() {
        let (blocked, flow) = block();
        let plans = [
            PhasePlan::new(&blocked, &flow, true).unwrap(),
            tree_line(1.0, 1000.0),
            tree_line(-1.0, 1000.0),
        ];
        let (mut faces, mut bounds) = (0, 0);
        for plan in &plans {
            let by_cell = chain(plan, Upwind::Cell);
            let by_position = chain(plan, Upwind::Position);
            let n_faces = plan.faces.len();
            let all = by_cell.positions(0..by_cell.depth());
            assert_eq!(by_cell.cells(all.clone()), plan.order.cells());
            let mut rows = Rows::default();
            for p in all.clone() {
                let cell = by_cell.cells(all.clone())[p];
                let c = cell as usize;
                // The faces and the boundary faces with a flow into the cell, in its row's order.
                let (row, bound_row) = plan.row(c);
                let into = (row.iter().map(|&f| &plan.faces[f as usize]))
                    .filter(|face| face.down == cell && face.flow > 0.0);
                let (ups, flows): (Vec<u32>, Vec<f64>) =
                    into.map(|face| (face.up, face.flow)).unzip();
                assert_eq!(by_cell.faces(p).0, ups, "the upwind cells of cell {c}");
                assert_eq!(bits(by_cell.faces(p).1), bits(&flows), "cell {c}");
                // By the position, the same faces: each upwind cell at its position, before.
                let named = by_position.faces(p).0;
                let cells: Vec<u32> = (named.iter())
                    .map(|&up| plan.order.cells()[up as usize])
                    .collect();
                assert_eq!(cells, ups, "the upwind positions of cell {c}");
                assert!(named.iter().all(|&up| (up as usize) < p));
                assert_eq!(bits(by_position.faces(p).1), bits(&flows), "cell {c}");
                let into = (bound_row.iter())
                    .map(|&f| &plan.boundary_faces[f as usize - n_faces])
                    .filter(|face| face.flow > 0.0);
                let (of, flows): (Vec<u32>, Vec<f64>) =
                    into.map(|face| (face.boundary, face.flow)).unzip();
                assert_eq!(by_cell.bounds(p).0, of, "the boundaries of cell {c}");
                assert_eq!(bits(by_cell.bounds(p).1), bits(&flows), "cell {c}");
                faces += ups.len();
                bounds += of.len();
                // Its storage and its out-flows, as the walk sums them.
                assert_eq!(by_cell.storage(p, c), plan.cell_storage(c), "cell {c}");
                let span = Span { first: 0, len: 1 };
                let (zero, mut adv) = (|_, _| 0.0, [0.0]);
                let q_out = sums_in(
                    plan,
                    c,
                    span,
                    zero,
                    |x| x,
                    zero,
                    &mut rows,
                    &Whole,
                    &mut adv,
                );
                assert_eq!(by_cell.q_out(p).to_bits(), q_out.to_bits(), "cell {c}");
                assert_eq!(by_position.q_out(p).to_bits(), q_out.to_bits(), "cell {c}");
            }
        }
        assert!(
            faces > 0 && bounds > 0,
            "{faces} faces, {bounds} boundary faces"
        );
    }

    #[test]
    fn the_blocks_cut_each_wavefront_into_runs_of_its_cells() {
        let (problem, flow) = slanted_box([20, 16, 9]);
        let plan = PhasePlan::new(&problem, &flow, true).unwrap();
        let table = plan.front_table(false);
        let order = &plan.order;
        assert_eq!(table.depth(), order.depth());
        let mut block = 0;
        for d in 0..order.depth() {
            let positions = table.positions(d..d + 1);
            assert_eq!(table.cells(positions.clone()), order.wavefront(d));
            let blocks = table.blocks(d..d + 1);
            assert_eq!(blocks.start, block);
            assert_eq!(blocks.len(), positions.len().div_ceil(CELLS_PER_TASK));
            // The blocks of the wavefront follow one another through its positions.
            let mut at = positions.start;
            for b in blocks {
                let front = table.front_of(b);
                assert_eq!((front.first, &front.positions), (block, &positions));
                let run = front.block(b);
                assert_eq!(run.start, at);
                assert!(!run.is_empty() && run.len() <= CELLS_PER_TASK);
                at = run.end;
            }
            assert_eq!(at, positions.end);
            block += positions.len().div_ceil(CELLS_PER_TASK);
        }
        assert_eq!(table.blocks(0..table.depth()), 0..block);
        // Some wavefront has more than one block, and a last block that is not full.
        assert!(block > order.depth());
    }

    #[test]
    fn wavefronts_without_cells_are_left_out_of_a_table_of_some_cells() {
        let plan = tree_line(1.0, 1000.0);
        let order = &plan.order;
        let nodes = |d: usize| {
            let cells = order.wavefront(d).iter().copied();
            cells.filter(|&c| c as usize >= plan.tissue_cells)
        };
        let table = FrontTable::of_fronts(&plan, (0..order.depth()).map(nodes), Upwind::Cell);
        let kept: Vec<Vec<u32>> = (0..order.depth())
            .map(|d| nodes(d).collect())
            .filter(|front: &Vec<u32>| !front.is_empty())
            .collect();
        assert!(kept.len() < order.depth(), "every wavefront holds a node");
        assert_eq!(table.depth(), kept.len());
        for (d, front) in kept.iter().enumerate() {
            assert_eq!(table.cells(table.positions(d..d + 1)), front);
        }
    }
}
