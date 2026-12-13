//! The 2-way Fiduccia-Mattheyses refinement of a split, on the subgraph the split's cells induce.
//!
//! The gain of a cell is the number of its edges a move would take out of the cut: its edges to
//! the other side less those to its own (edges inside the cell set alone). Each side keeps its
//! boundary cells (those with an edge to the other side) in an ordered set by (gain descending,
//! cell id ascending), so that the first entry is the side's best move and a tie goes to the
//! lowest cell id. A cell with no edge to the other side cannot lower the cut by its move and
//! stays out of the sets until a neighbor's move puts it on the boundary.

use std::collections::BTreeSet;

use crate::Csr;

/// The most passes of one refinement.
const MAX_PASSES: usize = 8;

/// The local index of a cell outside the current set.
const OUTSIDE: u32 = u32::MAX;

/// The sizes of the two sides of a split: index 0 the left side, 1 the right.
pub(crate) struct Side {
    /// The cells of each side after the split, before the refinement.
    pub target: [usize; 2],
    /// The most cells a side may hold.
    pub max: [usize; 2],
    /// The fewest cells a side may hold: its number of parts, so no part goes empty.
    pub min: [usize; 2],
}

/// The refinement, with the local index of each cell of the mesh (its position in the current
/// set, [`OUTSIDE`] for the other cells) kept between the splits.
pub(crate) struct Fm {
    local: Vec<u32>,
}

/// The entry of a boundary cell in its side's set: the gain negated (the highest gain first),
/// then the cell id.
type Key = (i64, u32);

impl Fm {
    /// The refinement of the splits of a mesh of `cells` cells.
    pub(crate) fn new(cells: usize) -> Fm {
        Fm {
            local: vec![OUTSIDE; cells],
        }
    }

    /// Refines the split of the ordered `set` whose first `sides.target[0]` cells are on the
    /// left. Returns per position of `set` whether the cell ends on the left, and the final
    /// number of cells of each side.
    pub(crate) fn refine(
        &mut self,
        adjacency: &Csr,
        set: &[u32],
        sides: &Side,
    ) -> (Vec<bool>, [usize; 2]) {
        let n = set.len();
        debug_assert_eq!(sides.target[0] + sides.target[1], n);
        for (i, &c) in set.iter().enumerate() {
            self.local[c as usize] = i as u32;
        }
        let mut pass = Pass {
            set,
            local: &self.local,
            adjacency,
            sides,
            side: (0..n).map(|i| u8::from(i >= sides.target[0])).collect(),
            size: sides.target,
            ext: vec![0; n],
            int: vec![0; n],
            locked: vec![false; n],
            buckets: [BTreeSet::new(), BTreeSet::new()],
            moves: Vec::new(),
        };
        for _ in 0..MAX_PASSES {
            if !pass.run() {
                break;
            }
        }
        let left = pass.side.iter().map(|&s| s == 0).collect();
        let size = pass.size;
        for &c in set {
            self.local[c as usize] = OUTSIDE;
        }
        (left, size)
    }
}

/// The state of the passes over one split, indexed by the local index of a cell.
struct Pass<'a> {
    set: &'a [u32],
    local: &'a [u32],
    adjacency: &'a Csr,
    sides: &'a Side,
    /// The side of each cell: 0 left, 1 right.
    side: Vec<u8>,
    /// The cells of each side.
    size: [usize; 2],
    /// The edges of each cell to the other side.
    ext: Vec<u32>,
    /// The edges of each cell to its own side.
    int: Vec<u32>,
    locked: Vec<bool>,
    /// The boundary cells of each side that are not locked.
    buckets: [BTreeSet<Key>; 2],
    /// The local indices of the cells moved in this pass, in order.
    moves: Vec<u32>,
}

/// The local indices of the neighbors of `cell` inside the current set.
fn inside<'a>(adjacency: &'a Csr, local: &'a [u32], cell: u32) -> impl Iterator<Item = usize> + 'a {
    adjacency
        .neighbors(cell as usize)
        .iter()
        .map(|&u| local[u as usize])
        .filter(|&j| j != OUTSIDE)
        .map(|j| j as usize)
}

impl Pass<'_> {
    /// The entry of the cell at `i` in its side's set.
    fn key(&self, i: usize) -> Key {
        (i64::from(self.int[i]) - i64::from(self.ext[i]), self.set[i])
    }

    /// One pass: moves the best cell the balance allows until none is left, then rolls back to
    /// the shortest prefix of the moves with the smallest cut. Whether the cut went down.
    fn run(&mut self) -> bool {
        let (set, local, adjacency) = (self.set, self.local, self.adjacency);
        let n = set.len();
        let mut cut = 0i64;
        for i in 0..n {
            let (mut ext, mut int) = (0, 0);
            for j in inside(adjacency, local, set[i]) {
                if self.side[j] == self.side[i] {
                    int += 1;
                } else {
                    ext += 1;
                }
            }
            self.ext[i] = ext;
            self.int[i] = int;
            cut += i64::from(ext);
        }
        let mut cut = cut / 2;
        self.locked.fill(false);
        self.moves.clear();
        for bucket in &mut self.buckets {
            bucket.clear();
        }
        for i in 0..n {
            if self.ext[i] > 0 {
                let key = self.key(i);
                self.buckets[usize::from(self.side[i])].insert(key);
            }
        }

        let initial = cut;
        let (mut best, mut best_len) = (cut, 0);
        while let Some(key) = self.pick() {
            let (negated_gain, cell) = key;
            let i = local[cell as usize] as usize;
            let from = usize::from(self.side[i]);
            let to = 1 - from;
            self.buckets[from].remove(&key);
            self.locked[i] = true;
            self.side[i] = to as u8;
            self.size[from] -= 1;
            self.size[to] += 1;
            std::mem::swap(&mut self.ext[i], &mut self.int[i]);
            cut += negated_gain;
            for j in inside(adjacency, local, cell) {
                let listed = !self.locked[j] && self.ext[j] > 0;
                if listed {
                    let old = self.key(j);
                    self.buckets[usize::from(self.side[j])].remove(&old);
                }
                if usize::from(self.side[j]) == from {
                    self.ext[j] += 1;
                    self.int[j] -= 1;
                } else {
                    self.ext[j] -= 1;
                    self.int[j] += 1;
                }
                if !self.locked[j] && self.ext[j] > 0 {
                    let new = self.key(j);
                    self.buckets[usize::from(self.side[j])].insert(new);
                }
            }
            self.moves.push(i as u32);
            if cut < best {
                best = cut;
                best_len = self.moves.len();
            }
        }

        for &i in self.moves[best_len..].iter().rev() {
            let i = i as usize;
            let from = usize::from(self.side[i]);
            self.side[i] = (1 - from) as u8;
            self.size[from] -= 1;
            self.size[1 - from] += 1;
        }
        best < initial
    }

    /// The best move the balance allows: the first entry of a side's set whose move leaves that
    /// side at least its fewest cells and the other side at most its most. Between the two
    /// sides, the higher gain, then the lower cell id.
    fn pick(&self) -> Option<Key> {
        let mut pick: Option<Key> = None;
        for from in 0..2 {
            let to = 1 - from;
            if self.size[from] <= self.sides.min[from] || self.size[to] >= self.sides.max[to] {
                continue;
            }
            if let Some(&key) = self.buckets[from].first()
                && pick.is_none_or(|p| key < p)
            {
                pick = Some(key);
            }
        }
        pick
    }
}
