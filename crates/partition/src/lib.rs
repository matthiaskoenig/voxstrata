//! The deterministic mesh partitioner: it assigns each cell of a mesh to one of `parts` parts,
//! from the centroids of the cells and their dual graph (two cells are neighbors where they share
//! a facet). The same input gives the same partition bit for bit on every target: no hash-map
//! order, no randomness, every sort total ([`f64::total_cmp`]) with the cell id breaking ties.
//!
//! **Recursive bisection.** A range `[lo, hi)` of `k = hi - lo` parts over a cell set `S` splits
//! into `kl = k / 2` parts on the left and `kr = k - kl` on the right. The left side's target is
//! `|S| * kl / k` cells (the integer floor), the right side's the rest.
//!
//! **The split.** The axis is that of the largest extent of the centroids of `S`, the lowest
//! axis index on a tie. `S` is ordered by the coordinate on that axis (`total_cmp`), then by the
//! cell id, and the first target cells go left.
//!
//! **The refinement.** A 2-way Fiduccia-Mattheyses (FM) pass on the subgraph induced by `S`
//! follows each split; only the edges inside `S` count. A move keeps each side within
//! `ceil(target * eps_level)` cells, with `eps_level = 1 + (balance - 1) / levels` (basic IEEE
//! operations only, so the same on every target) and `levels = ceil(log2(parts))`, and
//! within `kx * ceil(balance * cells / parts)` cells for a side of `kx` parts: the rounding up
//! of `ceil` at each level alone could pass the final bound (50 cells in 3 parts reach 19 cells
//! against 18), and this cap keeps every part within it by induction. A move never leaves a
//! side with fewer cells than parts, so it never empties a side. The pass takes the
//! move of the highest gain (the cut edges it removes), the lowest cell id on a tie, locks the
//! moved cell, and at its end rolls back to the prefix of its moves with the smallest cut (the
//! shortest such prefix). Passes run until one improves nothing, at most 8.
//!
//! **Recursion.** Both sides recurse; a range of one part assigns `lo` to its cells.

mod fm;
mod rcb;

use std::fmt;

/// The default balance bound: no part holds more than `ceil(1.03 * cells / parts)` cells.
pub const DEFAULT_BALANCE: f64 = 1.03;

/// The partitioner's name, recorded as the run summary's `partition.partitioner`.
pub const NAME: &str = "voxstrata-rcb-fm";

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
                write!(f, "{parts} parts for {cells} cells: a part would be empty")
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
    // ceil(log2(parts)), at least 1 so that the division stays finite.
    let levels = parts.next_power_of_two().trailing_zeros().max(1);
    let limits = rcb::Limits {
        eps_level: 1.0 + (balance - 1.0) / f64::from(levels),
        // At most `cells`: a huge balance (1e300) gives no bound beyond that.
        part_cap: ((balance * cells as f64 / parts as f64).ceil() as usize).min(cells),
    };
    Ok(rcb::bisect(centroids, adjacency, parts, limits))
}
