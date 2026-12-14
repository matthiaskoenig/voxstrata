//! The deterministic mesh partitioner: it assigns each cell of a mesh to one of `parts` parts,
//! from the centroids of the cells and their dual graph (two cells are neighbors where they share
//! a facet). The same input gives the same partition bit for bit on every target: no hash-map
//! order, no randomness, every sort total ([`f64::total_cmp`]) with the id breaking ties, and
//! only basic IEEE operations on the centroids.
//!
//! **Recursive bisection.** A range `[lo, hi)` of `k = hi - lo` parts over a cell set `S` splits
//! into `kl = k / 2` parts on the left and `kr = k - kl` on the right. The left side's target is
//! `|S| * kl / k` cells (the integer floor), the right side's the rest. Each side holds at most
//! `ceil(target * eps_level)` cells, with `eps_level = 1 + (balance - 1) / levels` (basic IEEE
//! operations only, so the same on every target) and `levels = ceil(log2(parts))`, and at most
//! `kx * ceil(balance * cells / parts)` cells for a side of `kx` parts: the rounding up of `ceil`
//! at each level alone could pass the final bound (at a balance of 1.03, 50 cells in 3 parts
//! reach 19 cells against 18), and this cap keeps every part within it by induction. A side
//! never holds fewer cells than parts, so none goes empty. Both sides recurse; a range of one
//! part assigns `lo` to its cells. The bisection of `S` is multilevel: coarsening, an initial
//! bisection of the coarsest graph, and the refinement back to the cells, tried four times
//! (below, "Tries").
//!
//! **Coarsening.** The graph of `S` (the cells in ascending id, each of weight 1, the edges
//! inside `S`, each of weight 1) coarsens level by level by heavy-edge matching. A matching
//! visits the vertices in ascending `mix(id ^ seed)`, where `mix` is the murmur3 32-bit finalizer
//! (`x ^= x >> 16; x *= 0x85eb_ca6b; x ^= x >> 13; x *= 0xc2b2_ae35; x ^= x >> 16`, wrapping
//! integer operations, a bijection of `u32`, so the order is total) and `seed` the try. An
//! unmatched vertex matches its unmatched neighbor of the heaviest edge, the lowest id on a tie,
//! skipping a neighbor if the two together would weigh more than
//! `max(1, |S| / (20 * min(kl, kr)))` cells (the integer floor), so that the balance stays
//! reachable. Then a two-hop pass visits the vertices still unmatched in the same order: each
//! matches the first other unmatched vertex it reaches through one shared neighbor (the
//! neighbors in ascending id, then their neighbors in ascending id) within the same weight cap;
//! with none it stays single. A coarse vertex weighs the cells of its two (or one) fine vertices,
//! its centroid is their mean weighted by their cells, and its edge to another coarse vertex sums
//! the weights of the fine edges between them (two vertices joined through a shared neighbor
//! share no edge). The coarse ids follow the lowest fine id of each coarse vertex. The
//! coarsening stops at a graph of at most
//! `max(64, 8 * k)` vertices, or before a level which would shrink the graph by less than 10 %
//! (more than 9/10 of its vertices left; that level is dropped). All sizes below count cells,
//! the weights of the vertices; the cut is the weight of the edges between the two sides.
//!
//! **The weighted 2-way refinement.** A Fiduccia-Mattheyses (FM) refinement of a bisection of a
//! graph of the coarsening. First the balance moves: while a side holds more cells than its most,
//! or the other side fewer than its fewest, a vertex moves out of it: its boundary vertex of the
//! highest gain (the weight of the cut edges the move removes), the lowest id on a tie, whose
//! cells fit the side's room (what the side may lose and the other side may take), else its
//! vertex of the lowest id which fits; the moves stop where none fits (on the cells, where every
//! vertex weighs 1, one always fits). Then the passes: a pass takes the move of the highest gain
//! among those within the side bounds, the lowest id on a tie (the boundary vertices only),
//! locks the moved vertex, and at its end rolls back to the prefix of its moves with the
//! smallest cut (the shortest such prefix). Passes run until one improves nothing, at most 8.
//!
//! **Initial bisection.** On the coarsest graph, five candidates at most, in this order, each
//! followed by the weighted 2-way refinement:
//! - the geometric split: the vertices ordered by their coordinate on the axis of the largest
//!   extent of their centroids (the lowest axis index on a tie; `total_cmp`), then by their id;
//!   one by one they go to the left side while each brings it strictly closer to its target
//!   (`2 * left + weight < 2 * target`);
//! - the greedy graph growing from each of 4 seeds: the vertex 0, then each time the vertex
//!   farthest in edges from the seeds so far (an unreachable vertex the farthest; the lowest id on
//!   a tie), fewer seeds if every vertex is one. The left side starts with the seed, then takes
//!   the vertex of the highest gain (the weight of its edges to the left side less that of its
//!   other edges; the lowest id on a tie), with the same rule of the target as the geometric
//!   split.
//!
//! The bisection is the candidate with the fewest cells outside the side bounds (0 within them),
//! then the smallest cut; the earlier candidate on a tie.
//!
//! **Uncoarsening.** The bisection projects level by level to the finer graph (a fine vertex
//! takes the side of its coarse vertex), and the weighted 2-way refinement follows at each level,
//! down to the cells of `S`.
//!
//! **Tries.** Each bisection runs the coarsening, the initial bisection and the uncoarsening for
//! the seeds 0, 1, 2 and 3, and keeps the result with the fewest cells outside the side bounds,
//! then the smallest cut; the lower seed on a tie.
//!
//! **K-way refinement.** After all bisections, a boundary FM over all parts on the dual graph of
//! the cells: in ascending cell id, a cell with a neighbor in another part moves to the
//! neighboring part of the largest positive gain (its neighbors there less those in its own
//! part), the lowest part id on a tie, among the parts which stay within
//! `ceil(balance * cells / parts)` cells with it, if its own part keeps at least one cell.
//! Passes repeat until one moves nothing, at most 8.

mod bisect;
mod coarsen;
mod fm;
mod kway;

use std::fmt;

/// The default balance bound, an imbalance of 1 %: no part holds more than
/// `ceil(1.01 * cells / parts)` cells (the bound of the graph partitioner PETSc used before,
/// `docs/results/2026-12-13-own-partitioner.md`).
pub const DEFAULT_BALANCE: f64 = 1.01;

/// The partitioner's name, recorded as the run summary's `partition.partitioner`.
pub const NAME: &str = "voxstrata-multilevel";

/// An input the partitioner refuses.
#[derive(Debug, Clone, PartialEq)]
pub enum PartitionError {
    /// `parts` is zero.
    NoParts,
    /// More parts than cells: a part would be empty.
    TooManyParts { parts: usize, cells: usize },
    /// The number of centroids differs from the number of cells of the graph.
    LengthMismatch { centroids: usize, cells: usize },
    /// The balance bound is not finite or is below 1.
    Balance(f64),
    /// An edge of the dual graph is a self-loop or names a cell `>= cells`.
    Edge { from: u32, to: u32, cells: usize },
    /// More cells than the `u32` cell ids number: at most `u32::MAX`.
    TooManyCells { cells: usize },
}

impl fmt::Display for PartitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PartitionError::NoParts => write!(f, "no parts: a partition needs at least one"),
            PartitionError::TooManyParts { parts, cells } => {
                write!(
                    f,
                    "{} too few for {}: a part would be empty",
                    count(*cells, "cell is", "cells are"),
                    count(*parts, "part", "parts")
                )
            }
            PartitionError::LengthMismatch { centroids, cells } => {
                write!(f, "{centroids} centroids for a graph of {cells} cells")
            }
            PartitionError::Balance(balance) => {
                write!(f, "the balance bound {balance} is not finite or is below 1")
            }
            PartitionError::Edge { from, to, cells } if from == to => {
                write!(
                    f,
                    "the edge ({from}, {to}) is a self-loop (graph of {cells} cells)"
                )
            }
            PartitionError::Edge { from, to, cells } => {
                write!(
                    f,
                    "the edge ({from}, {to}) names a cell past the {cells} cells"
                )
            }
            PartitionError::TooManyCells { cells } => {
                write!(
                    f,
                    "{cells} cells: the cell ids are u32, at most {}",
                    u32::MAX
                )
            }
        }
    }
}

impl std::error::Error for PartitionError {}

/// `n` followed by `one` if `n` is 1, else by `many`: "1 cell is", "0 cells are".
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The dual graph of the cells in compressed sparse rows: the neighbors of cell `i` are
/// `neighbors[offsets[i]..offsets[i + 1]]`, sorted and unique, and the graph is symmetric.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Csr {
    offsets: Vec<usize>,
    neighbors: Vec<u32>,
}

impl Csr {
    /// The graph of `cells` cells with the undirected `edges`: each edge joins its two cells
    /// both ways, and a repeated edge counts once. Refuses more than `u32::MAX` cells
    /// ([`PartitionError::TooManyCells`]; the cell ids are `u32`, and `u32::MAX` itself marks
    /// no cell inside the partitioner) and a self-loop or an id `>= cells`
    /// ([`PartitionError::Edge`]).
    pub fn from_edges(cells: usize, edges: &[(u32, u32)]) -> Result<Csr, PartitionError> {
        if cells > u32::MAX as usize {
            return Err(PartitionError::TooManyCells { cells });
        }
        for &(from, to) in edges {
            if from == to || from as usize >= cells || to as usize >= cells {
                return Err(PartitionError::Edge { from, to, cells });
            }
        }
        // Both directions of each edge, bucketed by their first cell.
        let mut offsets = vec![0usize; cells + 1];
        for &(from, to) in edges {
            offsets[from as usize + 1] += 1;
            offsets[to as usize + 1] += 1;
        }
        for i in 0..cells {
            offsets[i + 1] += offsets[i];
        }
        let mut fill = offsets[..cells].to_vec();
        let mut all = vec![0u32; offsets[cells]];
        for &(from, to) in edges {
            all[fill[from as usize]] = to;
            fill[from as usize] += 1;
            all[fill[to as usize]] = from;
            fill[to as usize] += 1;
        }
        // Each row sorted and without its repeats, compacted.
        let mut neighbors = Vec::with_capacity(all.len());
        let mut compact = Vec::with_capacity(cells + 1);
        compact.push(0);
        for i in 0..cells {
            let row = &mut all[offsets[i]..offsets[i + 1]];
            row.sort_unstable();
            let start = neighbors.len();
            for &n in row.iter() {
                if neighbors.len() == start || neighbors.last() != Some(&n) {
                    neighbors.push(n);
                }
            }
            compact.push(neighbors.len());
        }
        Ok(Csr {
            offsets: compact,
            neighbors,
        })
    }

    /// The number of cells.
    pub fn cells(&self) -> usize {
        self.offsets.len() - 1
    }

    /// The neighbors of `cell`, sorted and unique.
    pub fn neighbors(&self, cell: usize) -> &[u32] {
        &self.neighbors[self.offsets[cell]..self.offsets[cell + 1]]
    }
}

/// The part in `0..parts` of each cell, from the cell centroids and the dual graph, with no part
/// past `ceil(balance * cells / parts)` cells and none empty (see the crate docs for the
/// algorithm). [`DEFAULT_BALANCE`] is the usual bound.
///
/// Refuses `parts == 0` ([`PartitionError::NoParts`]), a centroid count other than the graph's
/// cell count ([`PartitionError::LengthMismatch`]), a balance not finite or below 1
/// ([`PartitionError::Balance`]) and more parts than cells ([`PartitionError::TooManyParts`]).
pub fn partition<const D: usize>(
    centroids: &[[f64; D]],
    adjacency: &Csr,
    parts: usize,
    balance: f64,
) -> Result<Vec<u32>, PartitionError> {
    let cells = adjacency.cells();
    if parts == 0 {
        return Err(PartitionError::NoParts);
    }
    if centroids.len() != cells {
        return Err(PartitionError::LengthMismatch {
            centroids: centroids.len(),
            cells,
        });
    }
    if !balance.is_finite() || balance < 1.0 {
        return Err(PartitionError::Balance(balance));
    }
    if parts > cells {
        return Err(PartitionError::TooManyParts { parts, cells });
    }
    // One part holds every cell: no bisection and no refinement.
    if parts == 1 {
        return Ok(vec![0; cells]);
    }
    // ceil(log2(parts)), at least 1 so that the division stays finite.
    let levels = parts.next_power_of_two().trailing_zeros().max(1);
    let limits = bisect::Limits {
        eps_level: 1.0 + (balance - 1.0) / f64::from(levels),
        // At most `cells`: a huge balance (1e300) gives no bound beyond that.
        part_cap: ((balance * cells as f64 / parts as f64).ceil() as usize).min(cells),
    };
    let mut part = bisect::bisect(centroids, adjacency, parts, &limits);
    kway::refine(adjacency, &mut part, parts, limits.part_cap);
    Ok(part)
}
