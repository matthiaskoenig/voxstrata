//! The weighted 2-way Fiduccia-Mattheyses refinement of a bisection, on one graph of its
//! coarsening.
//!
//! The gain of a vertex is the weight of the cut edges its move would remove: the weight of its
//! edges to the other side less that of its edges to its own. Each side keeps its boundary
//! vertices (those with an edge to the other side) in ordered sets by (gain descending,
//! id ascending), so that the first entries are the side's best moves and a tie goes to the
//! lowest id. A vertex with no edge to the other side cannot lower the cut by its move and stays
//! out of the sets until a neighbor's move puts it on the boundary.
//!
//! A side's boundary vertices are split by weight class, `floor(log2(weight))`, one set per
//! class. The first vertex of the side whose weight fits a room is the least of the first entries
//! of the classes which fit whole and of the first fitting entry of the class of the room: a
//! search passes over too heavy vertices of that one class only, not over those of the whole side
//! (on a coarse level, near a side's bound, the room is often one cell). The vertex found, and so
//! the refinement, is the same as with one set per side.

use std::collections::BTreeSet;

use crate::coarsen::Graph;

/// The most passes of one refinement.
const MAX_PASSES: usize = 8;

/// The sizes of the two sides of a bisection, in cells: index 0 the left side, 1 the right.
pub(crate) struct Sides {
    /// The cells each side should hold.
    pub target: [usize; 2],
    /// The most cells a side may hold.
    pub max: [usize; 2],
    /// The fewest cells a side may hold: its number of parts, so no part goes empty.
    pub min: [usize; 2],
}

impl Sides {
    /// How far the sides of `size` cells are outside their bounds, in cells; 0 within them.
    pub(crate) fn excess(&self, size: [usize; 2]) -> usize {
        (0..2)
            .map(|s| size[s].saturating_sub(self.max[s]) + self.min[s].saturating_sub(size[s]))
            .sum()
    }
}

/// The outcome of a refinement.
pub(crate) struct Refined {
    /// The weight of the cut edges.
    pub cut: i64,
    /// The cells of each side.
    pub size: [usize; 2],
}

/// The buffers of the refinement, indexed by vertex, kept between the refinements.
pub(crate) struct Fm {
    /// The weight of the edges of each vertex to the other side.
    ext: Vec<i64>,
    /// The weight of the edges of each vertex to its own side.
    int: Vec<i64>,
    locked: Vec<bool>,
    /// The boundary vertices of each side that are not locked, by weight class: class `c` holds
    /// the weights `2^c..2^(c + 1)`.
    buckets: [Vec<BTreeSet<Key>>; 2],
    /// The vertices moved in this pass, in order.
    moves: Vec<u32>,
    /// Of each pass so far, the vertices of its graph, its moves after its best cut, and whether
    /// no move was left at its end.
    #[cfg(test)]
    pub(crate) tails: Vec<(usize, usize, bool)>,
}

/// The entry of a boundary vertex in its side's set: the gain negated (the highest gain first),
/// then the vertex id.
type Key = (i64, u32);

/// The weight class of a vertex of weight `weight` (at least 1): `floor(log2(weight))`.
fn class(weight: u32) -> usize {
    weight.ilog2() as usize
}

impl Fm {
    pub(crate) fn new() -> Fm {
        Fm {
            ext: Vec::new(),
            int: Vec::new(),
            locked: Vec::new(),
            buckets: [Vec::new(), Vec::new()],
            moves: Vec::new(),
            #[cfg(test)]
            tails: Vec::new(),
        }
    }

    /// Refines the bisection `side` of `graph` (per vertex, 0 left and 1 right) in place: first
    /// the balance moves, then the passes. Returns the cut and the sizes of the sides.
    pub(crate) fn refine<const D: usize>(
        &mut self,
        graph: &Graph<D>,
        side: &mut [u8],
        sides: &Sides,
    ) -> Refined {
        let n = graph.len();
        debug_assert_eq!(side.len(), n);
        self.ext.resize(n, 0);
        self.int.resize(n, 0);
        self.locked.resize(n, false);
        let heaviest = graph.weight.iter().copied().max().unwrap_or(1);
        for bucket in &mut self.buckets {
            bucket.resize_with(class(heaviest) + 1, BTreeSet::new);
        }
        let mut size = [0usize; 2];
        for (v, &s) in side.iter().enumerate() {
            size[usize::from(s)] += graph.weight[v] as usize;
        }
        let mut pass = Pass {
            graph,
            sides,
            side,
            size,
            fm: self,
        };
        pass.balance();
        let mut cut = 0;
        for _ in 0..MAX_PASSES {
            let (improved, best) = pass.run();
            cut = best;
            if !improved {
                break;
            }
        }
        Refined {
            cut,
            size: pass.size,
        }
    }
}

/// The state of the refinement of one bisection.
struct Pass<'a, const D: usize> {
    graph: &'a Graph<D>,
    sides: &'a Sides,
    side: &'a mut [u8],
    /// The cells of each side.
    size: [usize; 2],
    fm: &'a mut Fm,
}

impl<const D: usize> Pass<'_, D> {
    /// The entry of `v` in its side's set.
    fn key(&self, v: usize) -> Key {
        (self.fm.int[v] - self.fm.ext[v], v as u32)
    }

    /// The set of `v` on side `side`.
    fn bucket(&mut self, side: usize, v: usize) -> &mut BTreeSet<Key> {
        &mut self.fm.buckets[side][class(self.graph.weight[v])]
    }

    /// The first entry of side `from` whose weight fits `room`, by (gain descending, id
    /// ascending): the least of the first entries of the classes whose weights all fit and of the
    /// first fitting entry of the class of `room`.
    fn first_fit(&self, from: usize, room: usize) -> Option<Key> {
        let weight = &self.graph.weight;
        let mut first: Option<Key> = None;
        for (c, bucket) in self.fm.buckets[from].iter().enumerate() {
            // The weights of class c: 2^c to 2^(c + 1) - 1.
            if room < 1 << c {
                break;
            }
            let entry = if room >= (2 << c) - 1 {
                bucket.first()
            } else {
                bucket
                    .iter()
                    .find(|&&(_, v)| weight[v as usize] as usize <= room)
            };
            if let Some(&key) = entry
                && first.is_none_or(|f| key < f)
            {
                first = Some(key);
            }
        }
        first
    }

    /// Whether `v` is in its side's set: on the boundary and not locked.
    fn listed(&self, v: usize) -> bool {
        !self.fm.locked[v] && self.fm.ext[v] > 0
    }

    /// The most cells a move from side `from` may take: it leaves that side at least its fewest
    /// cells and the other side at most its most.
    fn room(&self, from: usize) -> usize {
        let to = 1 - from;
        let leave = self.size[from].saturating_sub(self.sides.min[from]);
        leave.min(self.sides.max[to].saturating_sub(self.size[to]))
    }

    /// Computes the edge weights of each vertex to both sides, unlocks every vertex, fills the
    /// sets and returns the cut.
    fn reset(&mut self) -> i64 {
        let graph = self.graph;
        let fm = &mut *self.fm;
        let mut cut = 0i64;
        for v in 0..graph.len() {
            let (mut ext, mut int) = (0i64, 0i64);
            for (u, w) in graph.edges(v) {
                if self.side[u] == self.side[v] {
                    int += i64::from(w);
                } else {
                    ext += i64::from(w);
                }
            }
            fm.ext[v] = ext;
            fm.int[v] = int;
            cut += ext;
        }
        fm.locked.fill(false);
        fm.moves.clear();
        for bucket in fm.buckets.iter_mut().flatten() {
            bucket.clear();
        }
        for v in 0..graph.len() {
            if self.fm.ext[v] > 0 {
                let key = self.key(v);
                self.bucket(usize::from(self.side[v]), v).insert(key);
            }
        }
        cut / 2
    }

    /// Moves `v` to the other side, locking it if `lock`, and updates its neighbors. Returns the
    /// change of the cut.
    fn apply(&mut self, v: usize, lock: bool) -> i64 {
        let graph = self.graph;
        let from = usize::from(self.side[v]);
        let to = 1 - from;
        if self.listed(v) {
            let key = self.key(v);
            self.bucket(from, v).remove(&key);
        }
        let delta = self.fm.int[v] - self.fm.ext[v];
        self.fm.locked[v] |= lock;
        self.side[v] = to as u8;
        let w = graph.weight[v] as usize;
        self.size[from] -= w;
        self.size[to] += w;
        let fm = &mut *self.fm;
        std::mem::swap(&mut fm.ext[v], &mut fm.int[v]);
        if self.listed(v) {
            let key = self.key(v);
            self.bucket(to, v).insert(key);
        }
        for (u, w) in graph.edges(v) {
            let listed = self.listed(u);
            if listed {
                let old = self.key(u);
                self.bucket(usize::from(self.side[u]), u).remove(&old);
            }
            let w = i64::from(w);
            if usize::from(self.side[u]) == from {
                self.fm.ext[u] += w;
                self.fm.int[u] -= w;
            } else {
                self.fm.ext[u] -= w;
                self.fm.int[u] += w;
            }
            if self.listed(u) {
                let new = self.key(u);
                self.bucket(usize::from(self.side[u]), u).insert(new);
            }
        }
        delta
    }

    /// The balance moves: while a side holds more cells than its most, or the other side fewer
    /// than its fewest, moves a vertex out of it. The vertex is the first of the side's entries
    /// whose weight fits the side's room, else the lowest id of the side whose weight fits; the
    /// moves stop where none fits. On the cells of a split (every weight 1) one always fits.
    fn balance(&mut self) {
        self.reset();
        // No vertex below the cursor fits: the room only shrinks and the side loses vertices.
        let mut cursor = 0;
        loop {
            let over = (0..2).find(|&s| {
                self.size[s] > self.sides.max[s] || self.size[1 - s] < self.sides.min[1 - s]
            });
            let Some(from) = over else {
                return;
            };
            let room = self.room(from);
            let graph = self.graph;
            let weight = &graph.weight;
            let first = self.first_fit(from, room).map(|(_, v)| v as usize);
            let v = first.or_else(|| {
                while cursor < graph.len() {
                    let v = cursor;
                    if usize::from(self.side[v]) == from && weight[v] as usize <= room {
                        return Some(v);
                    }
                    cursor += 1;
                }
                None
            });
            let Some(v) = v else {
                return;
            };
            self.apply(v, false);
        }
    }

    /// One pass: moves the best vertex the balance allows until none is left, then rolls back
    /// to the shortest prefix of the moves with the smallest cut. Whether the cut went down, and
    /// the cut at its end.
    fn run(&mut self) -> (bool, i64) {
        let mut cut = self.reset();
        let initial = cut;
        let (mut best, mut best_len) = (cut, 0);
        while let Some((_, v)) = self.pick() {
            cut += self.apply(v as usize, true);
            self.fm.moves.push(v);
            if cut < best {
                best = cut;
                best_len = self.fm.moves.len();
            }
        }
        #[cfg(test)]
        {
            let ended = self.pick().is_none();
            let past = self.fm.moves.len() - best_len;
            self.fm.tails.push((self.graph.len(), past, ended));
        }
        for k in (best_len..self.fm.moves.len()).rev() {
            let v = self.fm.moves[k] as usize;
            let from = usize::from(self.side[v]);
            let w = self.graph.weight[v] as usize;
            self.side[v] = (1 - from) as u8;
            self.size[from] -= w;
            self.size[1 - from] += w;
        }
        (best < initial, best)
    }

    /// The best move the balance allows: on each side, its first entry whose weight fits the
    /// side's room. Between the two sides, the higher gain, then the lower id.
    fn pick(&self) -> Option<Key> {
        let mut pick: Option<Key> = None;
        for from in 0..2 {
            if let Some(key) = self.first_fit(from, self.room(from))
                && pick.is_none_or(|p| key < p)
            {
                pick = Some(key);
            }
        }
        pick
    }
}
