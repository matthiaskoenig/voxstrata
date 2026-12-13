//! The multilevel recursive bisection: each part range coarsens the graph of its cells, bisects
//! the coarsest graph, refines the bisection level by level back to the cells, keeps the best of
//! four such tries (one for a small set), and both sides recurse.

use std::collections::{BTreeSet, VecDeque};

use crate::Csr;
use crate::coarsen::{self, Graph, NONE, Scratch};
use crate::fm::{Fm, Sides};

/// The seeds of the greedy graph growing on the coarsest graph.
const SEEDS: usize = 4;

/// The tries of each bisection of a large set, one per seed of the matching order.
const TRIES: u32 = 4;

/// A set takes [`TRIES`] tries if it has more than `max(TRY_FLOOR, cells / TRY_SHARE)` cells,
/// `cells` those of the mesh, else one.
const TRY_FLOOR: usize = 2000;
const TRY_SHARE: usize = 64;

/// The size bounds of the sides of every bisection.
pub(crate) struct Limits {
    /// The slack of a side over its target per level: a side holds at most
    /// `ceil(target * eps_level)` cells.
    pub eps_level: f64,
    /// The most cells of a part, `ceil(balance * cells / parts)`: a side of `kx` parts holds at
    /// most `kx * part_cap` cells, which keeps the rounding up of the levels from passing the
    /// final bound.
    pub part_cap: usize,
}

/// The part of each cell: the cells `0..centroids.len()` over the parts `0..parts`.
pub(crate) fn bisect<const D: usize>(
    centroids: &[[f64; D]],
    adjacency: &Csr,
    parts: usize,
    limits: &Limits,
) -> Vec<u32> {
    let cells = centroids.len();
    let mut bisection = Bisection::new(centroids, adjacency, limits);
    bisection.split((0..cells as u32).collect(), 0, parts);
    debug_assert!(bisection.part.iter().all(|&p| (p as usize) < parts));
    bisection.part
}

/// The bisection of one mesh: its input, the buffers kept between the bisections and the part
/// of each cell.
struct Bisection<'a, const D: usize> {
    centroids: &'a [[f64; D]],
    adjacency: &'a Csr,
    limits: &'a Limits,
    /// The local index of each cell while a split's graph is built, else [`NONE`].
    local: Vec<u32>,
    /// The levels of the coarsening, the cells of the split first; the buffers of the deepest
    /// coarsening so far, of which a split uses the first.
    graphs: Vec<Graph<D>>,
    /// The vertex of `graphs[j + 1]` of each vertex of `graphs[j]`.
    maps: Vec<Vec<u32>>,
    scratch: Scratch,
    fm: Fm,
    /// The side of each vertex of the current level, and of the next finer one.
    side: Vec<u8>,
    finer: Vec<u8>,
    /// The side of each cell in the best try so far.
    best: Vec<u8>,
    part: Vec<u32>,
}

impl<'a, const D: usize> Bisection<'a, D> {
    fn new(centroids: &'a [[f64; D]], adjacency: &'a Csr, limits: &'a Limits) -> Self {
        let cells = centroids.len();
        Bisection {
            centroids,
            adjacency,
            limits,
            local: vec![NONE; cells],
            graphs: vec![Graph::new()],
            maps: Vec::new(),
            scratch: Scratch::new(),
            fm: Fm::new(),
            side: Vec::new(),
            finer: Vec::new(),
            best: Vec::new(),
            part: vec![NONE; cells],
        }
    }

    /// Splits the ascending cells `set` over the parts `[lo, hi)`, writing the parts of its
    /// leaves.
    fn split(&mut self, set: Vec<u32>, lo: usize, hi: usize) {
        let k = hi - lo;
        debug_assert!(set.len() >= k);
        if k == 1 {
            for &c in &set {
                self.part[c as usize] = lo as u32;
            }
            return;
        }
        let kl = k / 2;
        let kr = k - kl;
        let n = set.len();
        // In u64: `n * kl` may pass a 32-bit usize.
        let target_left = (n as u64 * kl as u64 / k as u64) as usize;
        let target_right = n - target_left;
        let sides = Sides {
            target: [target_left, target_right],
            max: [self.max(target_left, kl), self.max(target_right, kr)],
            min: [kl, kr],
        };

        self.graphs[0].induce(self.centroids, self.adjacency, &set, &mut self.local);
        // (cells outside the bounds, cut) of `self.best`.
        let mut best: Option<(usize, i64)> = None;
        for seed in 0..tries(n, self.centroids.len()) {
            let score = self.multilevel(k, kl.min(kr), seed, &sides);
            if best.is_none_or(|b| score < b) {
                best = Some(score);
                std::mem::swap(&mut self.best, &mut self.side);
            }
        }

        let mut left_cells = Vec::new();
        let mut right_cells = Vec::new();
        for (&c, &s) in set.iter().zip(&self.best) {
            if s == 0 {
                left_cells.push(c);
            } else {
                right_cells.push(c);
            }
        }
        drop(set);
        self.split(left_cells, lo, lo + kl);
        self.split(right_cells, lo + kl, hi);
    }

    /// One try of the bisection of the graph of the cells of a range of `k` parts (`graphs[0]`),
    /// whose smaller side has `kx` parts: coarsening with the matching order of `seed`, the
    /// initial bisection and the refinement back to the cells, which leaves the side of each
    /// cell in `self.side`. Returns its cells outside the side bounds and its cut.
    fn multilevel(&mut self, k: usize, kx: usize, seed: u32, sides: &Sides) -> (usize, i64) {
        let depth = self.coarsen(k, kx, seed);
        let mut score = initial(&self.graphs[depth], sides, &mut self.fm, &mut self.side);
        for level in (0..depth).rev() {
            self.finer.clear();
            self.finer
                .extend(self.maps[level].iter().map(|&c| self.side[c as usize]));
            std::mem::swap(&mut self.side, &mut self.finer);
            let refined = self.fm.refine(&self.graphs[level], &mut self.side, sides);
            score = (sides.excess(refined.size), refined.cut);
        }
        score
    }

    /// The most cells of a side of target `target` and `parts` parts:
    /// `ceil(target * eps_level)`, and at most `parts * part_cap`.
    fn max(&self, target: usize, parts: usize) -> usize {
        let slack = (target as f64 * self.limits.eps_level).ceil() as usize;
        slack.min(parts.saturating_mul(self.limits.part_cap))
    }

    /// Coarsens the graph of the cells of a range of `k` parts (`graphs[0]`), whose smaller side
    /// has `kx` parts, with the matching order of `seed`: matches within
    /// `max(1, cells / (20 * kx))` cells, until a level has at most `max(64, 8 * k)` vertices or
    /// would shrink by less than 10 % (that level is dropped). Returns the index of the coarsest
    /// graph.
    fn coarsen(&mut self, k: usize, kx: usize, seed: u32) -> usize {
        let cells = self.graphs[0].len() as u64;
        let cap = (cells / (20 * kx as u64)).max(1);
        let stop = (8usize.saturating_mul(k)).max(64);
        let mut depth = 0;
        while self.graphs[depth].len() > stop {
            if self.graphs.len() == depth + 1 {
                self.graphs.push(Graph::new());
            }
            if self.maps.len() == depth {
                self.maps.push(Vec::new());
            }
            let (finer, coarser) = self.graphs.split_at_mut(depth + 1);
            let (fine, coarse) = (&finer[depth], &mut coarser[0]);
            coarsen::coarsen(
                fine,
                cap,
                seed,
                &mut self.maps[depth],
                coarse,
                &mut self.scratch,
            );
            if coarse.len() as u64 * 10 > fine.len() as u64 * 9 {
                break;
            }
            depth += 1;
        }
        depth
    }
}

/// The tries of the bisection of a set of `set` cells of a mesh of `cells` cells: [`TRIES`] for
/// more than `max(TRY_FLOOR, cells / TRY_SHARE)` cells, else the seed 0 alone.
fn tries(set: usize, cells: usize) -> u32 {
    if set > (cells / TRY_SHARE).max(TRY_FLOOR) {
        TRIES
    } else {
        1
    }
}

/// The initial bisection of the coarsest graph into `side`: the geometric split, then the greedy
/// graph growing from each seed, each refined by the FM; the first of the fewest cells outside
/// the side bounds, then of the smallest cut.
fn initial<const D: usize>(
    graph: &Graph<D>,
    sides: &Sides,
    fm: &mut Fm,
    side: &mut Vec<u8>,
) -> (usize, i64) {
    let mut candidate = Vec::new();
    // (cells outside the bounds, cut) of `side`.
    let mut best: Option<(usize, i64)> = None;
    let seeds = seeds(graph);
    for c in 0..=seeds.len() {
        if c == 0 {
            geometric(graph, sides.target[0], &mut candidate);
        } else {
            grow(graph, seeds[c - 1], sides.target[0], &mut candidate);
        }
        let refined = fm.refine(graph, &mut candidate, sides);
        let score = (sides.excess(refined.size), refined.cut);
        if best.is_none_or(|b| score < b) {
            best = Some(score);
            std::mem::swap(side, &mut candidate);
        }
    }
    best.expect("the geometric split is a candidate")
}

/// Whether the vertex of `weight` joins a left side of `left` cells growing toward `target`:
/// if it brings the side strictly closer, `2 * left + weight < 2 * target`.
fn closer(left: u64, weight: u32, target: usize) -> bool {
    2 * left + u64::from(weight) < 2 * target as u64
}

/// The geometric split: the vertices in order along the axis of the largest extent of their
/// centroids, the first to the left while each brings the left side closer to `target`.
fn geometric<const D: usize>(graph: &Graph<D>, target: usize, side: &mut Vec<u8>) {
    let mut order: Vec<u32> = (0..graph.len() as u32).collect();
    if let Some(axis) = axis(&graph.centroids) {
        order.sort_unstable_by(|&a, &b| {
            graph.centroids[a as usize][axis]
                .total_cmp(&graph.centroids[b as usize][axis])
                .then(a.cmp(&b))
        });
    }
    side.clear();
    side.resize(graph.len(), 1);
    let mut left = 0u64;
    for &v in &order {
        let w = graph.weight[v as usize];
        if !closer(left, w, target) {
            break;
        }
        side[v as usize] = 0;
        left += u64::from(w);
    }
}

/// The greedy graph growing from `seed`: the left side starts empty and takes the seed, then
/// each time the vertex outside it of the highest gain (the weight of its edges to the left side
/// less that to the rest), the lowest id on a tie, while each brings it closer to `target`.
fn grow<const D: usize>(graph: &Graph<D>, seed: usize, target: usize, side: &mut Vec<u8>) {
    let n = graph.len();
    side.clear();
    side.resize(n, 1);
    // The weight of the edges of each vertex to the left side, and of all its edges.
    let mut to_left = vec![0i64; n];
    let degree: Vec<i64> = (0..n)
        .map(|v| graph.edges(v).map(|(_, w)| i64::from(w)).sum())
        .collect();
    let key = |v: usize, to_left: &[i64]| (degree[v] - 2 * to_left[v], v as u32);
    let mut outside: BTreeSet<(i64, u32)> = (0..n).map(|v| key(v, &to_left)).collect();
    let mut left = 0u64;
    let mut next = Some(seed);
    loop {
        let v = match next.take() {
            Some(v) => v,
            None => match outside.first() {
                Some(&(_, v)) => v as usize,
                None => return,
            },
        };
        let w = graph.weight[v];
        if !closer(left, w, target) {
            return;
        }
        outside.remove(&key(v, &to_left));
        side[v] = 0;
        left += u64::from(w);
        for (u, w) in graph.edges(v) {
            if side[u] == 1 {
                outside.remove(&key(u, &to_left));
                to_left[u] += i64::from(w);
                outside.insert(key(u, &to_left));
            }
        }
    }
}

/// The seeds of the greedy graph growing, at most [`SEEDS`]: the vertex 0, then each time the
/// vertex farthest in edges from the seeds so far (an unreachable one the farthest), the lowest
/// id on a tie, until every vertex is a seed.
fn seeds<const D: usize>(graph: &Graph<D>) -> Vec<usize> {
    let n = graph.len();
    let mut seeds = Vec::with_capacity(SEEDS);
    let mut hops = vec![u32::MAX; n];
    let mut queue = VecDeque::new();
    let mut seed = 0;
    loop {
        seeds.push(seed);
        hops[seed] = 0;
        queue.push_back(seed);
        while let Some(v) = queue.pop_front() {
            for (u, _) in graph.edges(v) {
                if hops[v] + 1 < hops[u] {
                    hops[u] = hops[v] + 1;
                    queue.push_back(u);
                }
            }
        }
        if seeds.len() == SEEDS {
            return seeds;
        }
        // The first of the most hops: `max_by_key` would take the last.
        let far = (0..n).fold(0, |far, v| if hops[v] > hops[far] { v } else { far });
        if hops[far] == 0 {
            return seeds;
        }
        seed = far;
    }
}

/// The axis of the largest extent of `centroids`, the lowest on a tie; `None` with no axis
/// (`D == 0`). A NaN coordinate takes no part in an extent. The extents compare with a plain
/// `>`, so a zero extent ties whatever its sign (`f64::min` and `f64::max` may return either
/// zero of a pair `-0.0`, `0.0`).
fn axis<const D: usize>(centroids: &[[f64; D]]) -> Option<usize> {
    let mut low = [f64::INFINITY; D];
    let mut high = [f64::NEG_INFINITY; D];
    for p in centroids {
        for d in 0..D {
            low[d] = low[d].min(p[d]);
            high[d] = high[d].max(p[d]);
        }
    }
    let mut best: Option<(usize, f64)> = None;
    for d in 0..D {
        let extent = high[d] - low[d];
        // Infinite coordinates (inf - inf) give no extent.
        let extent = if extent.is_nan() {
            f64::NEG_INFINITY
        } else {
            extent
        };
        if best.is_none_or(|(_, e)| extent > e) {
            best = Some((d, extent));
        }
    }
    best.map(|(d, _)| d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vertices of the coarsest graph of the first bisection of `parts` parts, the most over
    /// the tries.
    fn coarsest(centroids: &[[f64; 3]], adjacency: &Csr, parts: usize) -> usize {
        let cells = centroids.len();
        let limits = Limits {
            eps_level: 1.0,
            part_cap: cells,
        };
        let mut bisection = Bisection::new(centroids, adjacency, &limits);
        let set: Vec<u32> = (0..cells as u32).collect();
        bisection.graphs[0].induce(centroids, adjacency, &set, &mut bisection.local);
        let kl = parts / 2;
        (0..TRIES)
            .map(|seed| {
                let depth = bisection.coarsen(parts, kl.min(parts - kl), seed);
                bisection.graphs[depth].len()
            })
            .max()
            .unwrap()
    }

    /// The hexahedra of an `n` by `n` by `n` grid and their 6-neighbors, numbered out of order
    /// as a mesher numbers its cells: the cell at `(x, y, z)` is `(z n^2 + y n + x) * 7919 mod n^3`
    /// (a bijection: 7919 is a prime which divides no `n^3` here).
    fn grid_3d(n: usize) -> (Vec<[f64; 3]>, Csr) {
        let cells = n * n * n;
        let id = |x: usize, y: usize, z: usize| (((z * n + y) * n + x) * 7919 % cells) as u32;
        let mut centroids = vec![[0.0; 3]; cells];
        let mut edges = Vec::new();
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    centroids[id(x, y, z) as usize] =
                        [x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5];
                    if x + 1 < n {
                        edges.push((id(x, y, z), id(x + 1, y, z)));
                    }
                    if y + 1 < n {
                        edges.push((id(x, y, z), id(x, y + 1, z)));
                    }
                    if z + 1 < n {
                        edges.push((id(x, y, z), id(x, y, z + 1)));
                    }
                }
            }
        }
        (centroids, Csr::from_edges(cells, &edges).unwrap())
    }

    /// The coarsening of the 40 x 40 x 40 grid, numbered out of order, does not stall: the
    /// coarsest graph of its first bisection (2 parts) has at most twice the floor
    /// `max(64, 8 * k)` of vertices.
    #[test]
    fn coarsening_reaches_the_floor() {
        let (centroids, csr) = grid_3d(40);
        let n = coarsest(&centroids, &csr, 2);
        println!("2 parts: coarsest {n} vertices");
        assert!(n <= 2 * 64, "{n} vertices, floor 64");
    }

    /// A pass of the 2-way refinement ends after `max(25, n / 100)` moves past its best cut, `n`
    /// the vertices of its graph: no pass of the first bisection of the 40 x 40 x 40 grid (every
    /// level of every try) makes more.
    #[test]
    fn fm_pass_ends_early() {
        let (centroids, csr) = grid_3d(40);
        let cells = centroids.len();
        let limits = Limits {
            eps_level: 1.01,
            part_cap: (1.01 * cells as f64 / 2.0).ceil() as usize,
        };
        let mut bisection = Bisection::new(&centroids, &csr, &limits);
        bisection.split((0..cells as u32).collect(), 0, 2);
        let tails = &bisection.fm.tails;
        let longest = tails.iter().max_by_key(|&&(_, past)| past).unwrap();
        let over: Vec<_> = tails
            .iter()
            .filter(|&&(n, past)| past > (n / 100).max(25))
            .collect();
        println!(
            "{} passes, the longest tail {longest:?}, {} over the bound",
            tails.len(),
            over.len()
        );
        assert!(over.is_empty(), "(vertices, moves past the best): {over:?}");
    }

    /// The four tries run on a set of more than `max(2000, cells / 64)` cells; a smaller set
    /// takes the seed 0 alone.
    #[test]
    fn small_sets_take_one_try() {
        assert_eq!(tries(2000, 1000), 1);
        assert_eq!(tries(2001, 2001), TRIES);
        assert_eq!(tries(2001, 128_000), TRIES);
        assert_eq!(tries(2001, 128_064), 1);
        assert_eq!(tries(10_000, 640_000), 1);
        assert_eq!(tries(10_001, 640_000), TRIES);
    }
}
