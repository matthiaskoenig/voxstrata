//! The local improvement of a triangulation against the size field and the quality bounds: edge
//! splits and collapses driven by the edge lengths, the smoothing of every free vertex, then
//! smoothing, collapses and flips around the elements near the bounds.
//!
//! `triangulate` refines the areas to the size, so most of its edges are shorter than the size,
//! and it leaves the triangles whose split point would encroach a constraint as they are: beside
//! the boundary they stay up to about 1.5 times the size. [`improve`] works on such a
//! triangulation in rounds of four passes, until a round changes nothing, for at most
//! [`ROUNDS`] rounds:
//!
//! 1. Splits. The free edges longer than [`LONG`] times the size at their midpoints, in
//!    ascending order of their vertices as they stand at the start of the pass, are split at
//!    their midpoints: the two triangles of the edge become four around a new free vertex. The
//!    edges a split creates wait for the next round.
//! 2. Collapses. The edges shorter than [`SHORT`] times the size with a free end, as they stand
//!    at the start of the pass, shortest first (then in ascending order of their vertices), are
//!    collapsed: both ends to the midpoint if both are free, else (or if that is not accepted)
//!    a free end onto the other, the better of the two. A collapse which creates an edge longer
//!    than [`LONG`] (which the next round would split again) is not applied. The midpoint keeps
//!    the edges around both ends balanced, so that collapses go on until the mesh has the
//!    density of the size field, not only until its shortest edges reach [`SHORT`].
//! 3. Smoothing. Every free vertex whose star changed since the pass last tried it, in the
//!    order of their indices, moves towards the centroid of its neighbours if that raises the
//!    mean SICN of its triangles by more than [`GAIN`], is accepted, and creates no edge longer
//!    than [`LONG`] (or than its longest edge, if that is longer).
//! 4. Quality. The vertices of the elements which score below [`GOOD`] are visited in the order
//!    of their indices. A free vertex is moved towards the centroid of its neighbours, or else
//!    collapsed onto a neighbour if its elements still score below [`GOOD`]; otherwise the free
//!    edges of its triangles are flipped.
//!
//! The score of an element is its smallest angle, SICN and edge ratio against the size field
//! (measured as [`Quality`](crate::Quality) measures them), scaled by the bounds: an angle of
//! 20 degrees, a SICN of 0.4 and edge ratios within [0.4, 2.0] score 1. A split, a length
//! collapse or a smoothing move is applied if the worst score of the elements it creates is at
//! least that of the elements it replaces, or at least 1 (within the bounds). An operation of the
//! quality pass must improve that score strictly, so that the pass ends ([`BUDGET`] bounds it
//! too). The worst score of the mesh so never drops below the smaller of 1 and its score at the
//! start. Nothing guarantees that every element ends within the bounds (a vertex may have no
//! improving operation, and the rounds and the budget bound the work): the quality bounds of
//! `generate` rest on this step reaching them, which the quality sweeps of the tests check.
//!
//! After the first round, the split, collapse and quality passes look only at the elements with
//! a vertex whose star changed since the pass last started, and the smoothing pass only at the
//! vertices whose star changed since it last tried them: an element nothing touched meets the
//! same refusal again. So the later rounds, which change little, cost little.
//!
//! The vertices of the boundary, of the tagged edges and of the interfaces between area tags
//! (frozen) never move nor go, and their edges are never split nor flipped, so every area keeps
//! its polygons exactly (an operation retriangulates the star of a vertex or the quadrilateral of
//! an edge, which stays inside one area tag) and every tagged edge stays. A free edge between two
//! frozen vertices is split like any other. Every pass visits the edges and vertices in a total
//! order (by their indices, or by length and then indices), so the result is deterministic.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use crate::tagged::{canonical_triangle, twice_area};
use crate::{Size, TaggedMesh};

/// The score below which the elements of a vertex are worked on: an angle of 23 degrees, a SICN
/// of 0.46, edge ratios within [0.46, 1.74]; a margin above the bounds, so that the mesh changes
/// near its worst elements only.
const GOOD: f64 = 1.15;

/// The steps tried towards the centroid of the neighbours, as fractions of the way.
const STEPS: [f64; 3] = [1.0, 0.5, 0.25];

/// The most operations of a quality pass per vertex visited at its start: a bound on the work
/// which the strict improvements make unreachable in practice.
const BUDGET: usize = 20;

/// The length of a free edge over the size at its midpoint above which it is split.
const LONG: f64 = std::f64::consts::SQRT_2;

/// The length of a free edge over the size at its midpoint below which it is collapsed.
const SHORT: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// The least gain of the mean SICN of the triangles of a vertex for which the smoothing pass
/// moves it: smaller gains are not worth the evaluations of the size field, and the pass settles.
const GAIN: f64 = 1e-2;

/// The most rounds of the passes.
const ROUNDS: usize = 8;

/// The most points per vertex whose size [`Work::ratio`] keeps (about 3 edges per vertex, and
/// the points tried and rejected).
const CACHED: usize = 8;

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// Inserts `t` into the sorted `of`.
fn insert(of: &mut Vec<usize>, t: usize) {
    if let Err(i) = of.binary_search(&t) {
        of.insert(i, t);
    }
}

/// Whether a split or a length collapse is applied: if the worst score `after` of the elements
/// it creates is no worse than the worst score `before` of those it replaces, or within the
/// bounds.
fn accepted(before: f64, after: f64) -> bool {
    after >= before || after >= 1.0
}

/// The score of a triangle by its smallest angle and its SICN against the bounds; `None` unless
/// it is counterclockwise.
fn triangle_score(p: [[f64; 2]; 3]) -> Option<f64> {
    let area = twice_area(p[0], p[1], p[2]);
    if area.is_nan() || area <= 0.0 {
        return None;
    }
    // The angle at a corner is `atan2(area, dot)`, which falls as the dot product of its two
    // sides grows: the smallest angle is that of the largest dot product.
    let mut largest = f64::NEG_INFINITY;
    let mut squares = 0.0;
    for i in 0..3 {
        let (a, b, c) = (p[i], p[(i + 1) % 3], p[(i + 2) % 3]);
        let (u, v) = (sub(b, a), sub(c, a));
        largest = largest.max(dot(u, v));
        squares += dot(u, u);
    }
    let min_angle = area.atan2(largest).to_degrees();
    let sicn = 2.0 * 3f64.sqrt() * area / squares;
    Some((min_angle / 20.0).min(sicn / 0.4))
}

/// The SICN of a triangle (negative if clockwise), as [`Quality`](crate::Quality) measures it.
fn triangle_sicn(p: [[f64; 2]; 3]) -> f64 {
    let squares: f64 = (0..3)
        .map(|i| {
            let u = sub(p[(i + 1) % 3], p[i]);
            dot(u, u)
        })
        .sum();
    2.0 * 3f64.sqrt() * twice_area(p[0], p[1], p[2]) / squares
}

/// The score of an edge whose length over the size is `ratio`.
fn ratio_score(ratio: f64) -> f64 {
    (ratio / 0.4).min(2.0 / ratio)
}

/// The mesh being improved: triangles which may die, vertices which may go, the triangles of
/// every vertex; splits append vertices and triangles.
struct Work<'a> {
    size: &'a Size,
    /// The size at the points where it was evaluated, by the bits of their coordinates: the
    /// passes measure the same edges again and again, and an evaluation of the size field (its
    /// walls, its gap caps) costs far more than a lookup. Emptied when it holds more than
    /// [`CACHED`] points per live vertex (the positions a smoothing or a collapse tries and
    /// rejects add points too), so its memory stays proportional to the mesh. Only looked up,
    /// never iterated, so the mesh does not depend on it.
    sizes: RefCell<HashMap<[u64; 2], f64>>,
    vertices: Vec<[f64; 2]>,
    triangles: Vec<[u32; 3]>,
    /// The area tag of every triangle.
    tags: Vec<u16>,
    alive: Vec<bool>,
    gone: Vec<bool>,
    /// The vertices which have not gone.
    live: usize,
    /// The vertices whose star changed (a vertex of it moved, or a triangle of it changed) since
    /// the smoothing pass last tried them: the vertices the next smoothing pass tries.
    stale: Vec<bool>,
    /// The number of the pass running (counted from 1, every pass of every round).
    clock: u64,
    /// The number of the pass in which the star of each vertex last changed.
    touched: Vec<u64>,
    /// The number of the pass of each kind (split, collapse, quality) when it last started: the
    /// elements whose vertices are touched since are those it looks at again.
    since: [u64; 3],
    /// The live triangles of every vertex, sorted.
    of: Vec<Vec<usize>>,
    frozen: Vec<bool>,
    /// The boundary edges, the tagged edges and the interfaces, sorted.
    frozen_edges: Vec<[u32; 2]>,
}

impl Work<'_> {
    fn point(&self, v: u32) -> [f64; 2] {
        self.vertices[v as usize]
    }

    /// The length of the edge `a`, `b` over the size at its midpoint.
    fn ratio(&self, a: [f64; 2], b: [f64; 2]) -> f64 {
        let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let mut sizes = self.sizes.borrow_mut();
        if sizes.len() > CACHED * self.live {
            sizes.clear();
        }
        let h = *sizes
            .entry(mid.map(f64::to_bits))
            .or_insert_with(|| self.size.at(mid));
        (b[0] - a[0]).hypot(b[1] - a[1]) / h
    }

    fn edge_score(&self, a: [f64; 2], b: [f64; 2]) -> f64 {
        ratio_score(self.ratio(a, b))
    }

    fn score_of(&self, t: [u32; 3]) -> f64 {
        triangle_score(t.map(|v| self.point(v))).unwrap_or(f64::NEG_INFINITY)
    }

    fn edge_frozen(&self, a: u32, b: u32) -> bool {
        self.frozen_edges
            .binary_search(&[a.min(b), a.max(b)])
            .is_ok()
    }

    /// The neighbours of `v`, sorted.
    fn neighbours(&self, v: u32) -> Vec<u32> {
        let mut w: Vec<u32> = self.of[v as usize]
            .iter()
            .flat_map(|&t| self.triangles[t])
            .filter(|&w| w != v)
            .collect();
        w.sort_unstable();
        w.dedup();
        w
    }

    /// The worst score of the triangles and edges of `v`.
    fn vertex_score(&self, v: u32) -> f64 {
        self.star_score(v, &self.neighbours(v))
    }

    /// [`Work::vertex_score`] of `v`, whose neighbours are `neighbours`.
    fn star_score(&self, v: u32, neighbours: &[u32]) -> f64 {
        let x = self.point(v);
        let triangles = self.of[v as usize]
            .iter()
            .map(|&t| self.score_of(self.triangles[t]));
        let edges = neighbours
            .iter()
            .map(|&w| self.edge_score(x, self.point(w)));
        triangles.chain(edges).fold(f64::INFINITY, f64::min)
    }

    /// The live triangles of the edge `a`, `b`, sorted.
    fn shared(&self, a: u32, b: u32) -> Vec<usize> {
        self.of[a as usize]
            .iter()
            .copied()
            .filter(|&t| self.triangles[t].contains(&b))
            .collect()
    }

    /// The two triangles of the edge `a`, `b`, the first with `a -> b` counterclockwise, and
    /// their third vertices (left of `a -> b`, then right of it); `None` unless the edge has two
    /// triangles.
    fn quad(&self, a: u32, b: u32) -> Option<([usize; 2], [u32; 2])> {
        let &[s, t] = self.shared(a, b).as_slice() else {
            return None;
        };
        let k = (0..3).find(|&k| self.triangles[s][k] == a).unwrap();
        let (s, t) = if self.triangles[s][(k + 1) % 3] == b {
            (s, t)
        } else {
            (t, s)
        };
        let third = |t: usize| {
            *self.triangles[t]
                .iter()
                .find(|&&u| u != a && u != b)
                .unwrap()
        };
        Some(([s, t], [third(s), third(t)]))
    }

    /// Every edge of the live triangles, sorted.
    fn edges(&self) -> Vec<[u32; 2]> {
        let mut edges: Vec<[u32; 2]> = (0..self.triangles.len())
            .filter(|&t| self.alive[t])
            .flat_map(|t| {
                let p = self.triangles[t];
                (0..3).map(move |k| {
                    let (a, b) = (p[k], p[(k + 1) % 3]);
                    [a.min(b), a.max(b)]
                })
            })
            .collect();
        edges.sort_unstable();
        edges.dedup();
        edges
    }

    /// Appends the triangle `p` with the area tag `tag`; returns its index.
    fn push_triangle(&mut self, p: [u32; 3], tag: u16) -> usize {
        let t = self.triangles.len();
        self.triangles.push(p);
        self.tags.push(tag);
        self.alive.push(true);
        for v in p {
            insert(&mut self.of[v as usize], t);
        }
        t
    }

    /// Moves the free vertex `v` towards the centroid of its neighbours if that improves it.
    fn smooth(&mut self, v: u32) -> bool {
        let neighbours = self.neighbours(v);
        let x = self.point(v);
        let worst = |y: [f64; 2]| {
            neighbours
                .iter()
                .map(|&w| self.edge_score(y, self.point(w)))
                .fold(self.triangles_at(v, y).0, f64::min)
        };
        let before = worst(x);
        let centroid = self.centroid(&neighbours);
        for step in STEPS {
            let y = [
                x[0] + step * (centroid[0] - x[0]),
                x[1] + step * (centroid[1] - x[1]),
            ];
            if worst(y) > before {
                self.vertices[v as usize] = y;
                self.mark(v);
                return true;
            }
        }
        false
    }

    /// Moves the free vertex `v` towards the centroid of its neighbours if the move is accepted
    /// and raises the mean SICN of its triangles by more than [`GAIN`]: the smoothing of every
    /// free vertex.
    fn relax(&mut self, v: u32) -> bool {
        let neighbours = self.neighbours(v);
        let x = self.point(v);
        let triangles = |y: [f64; 2]| self.triangles_at(v, y);
        let (before_worst, before_sicn) = triangles(x);
        // The worst score of the edges, and the longest edge over the size.
        let edges = |y: [f64; 2]| {
            neighbours
                .iter()
                .map(|&w| self.ratio(y, self.point(w)))
                .fold((f64::INFINITY, 0.0f64), |(s, l), r| {
                    (s.min(ratio_score(r)), l.max(r))
                })
        };
        let (edges_before, longest_before) = edges(x);
        let before = before_worst.min(edges_before);
        let centroid = self.centroid(&neighbours);
        for step in STEPS {
            let y = [
                x[0] + step * (centroid[0] - x[0]),
                x[1] + step * (centroid[1] - x[1]),
            ];
            // The triangles first: they need no evaluation of the size field.
            let (worst, sicn) = triangles(y);
            if sicn <= before_sicn + GAIN || !accepted(before, worst) {
                continue;
            }
            // An edge longer than `LONG` would be split again: the move may not create one.
            let limit = LONG.max(longest_before);
            let mut after = worst;
            let fits = neighbours.iter().all(|&w| {
                let ratio = self.ratio(y, self.point(w));
                after = after.min(ratio_score(ratio));
                ratio <= limit
            });
            if fits && accepted(before, after) {
                self.vertices[v as usize] = y;
                self.mark(v);
                return true;
            }
        }
        false
    }

    /// The centroid of the vertices `of`.
    fn centroid(&self, of: &[u32]) -> [f64; 2] {
        let k = of.len() as f64;
        of.iter().fold([0.0, 0.0], |c, &w| {
            let p = self.point(w);
            [c[0] + p[0] / k, c[1] + p[1] / k]
        })
    }

    /// The worst score and the mean SICN of the triangles of `v` with `v` at `y`.
    fn triangles_at(&self, v: u32, y: [f64; 2]) -> (f64, f64) {
        let at = |w: u32| if w == v { y } else { self.point(w) };
        let mut worst = f64::INFINITY;
        let mut sicn = 0.0;
        for &t in &self.of[v as usize] {
            let p = self.triangles[t].map(at);
            worst = worst.min(triangle_score(p).unwrap_or(f64::NEG_INFINITY));
            sicn += triangle_sicn(p);
        }
        (worst, sicn / self.of[v as usize].len() as f64)
    }

    /// The collapse of the free vertex `v` (whose neighbours are `neighbours`) onto its neighbour
    /// `w`: the worst score of the triangles and edges it creates, and the longest of the edges
    /// it creates over the size. `None` if it is invalid: the edge needs two triangles (so it is
    /// inside the one area tag of the triangles of the free `v`), its ends may share no other
    /// neighbours than its two opposite vertices (else the collapse folds the mesh), and no
    /// triangle may turn over.
    fn collapse_score(&self, v: u32, w: u32, neighbours: &[u32]) -> Option<(f64, f64)> {
        let shared = self.shared(v, w);
        let around_w = self.neighbours(w);
        let common = neighbours
            .iter()
            .filter(|u| around_w.binary_search(u).is_ok())
            .count();
        if shared.len() != 2 || common != 2 {
            return None;
        }
        let mut worst = f64::INFINITY;
        for &t in &self.of[v as usize] {
            if !shared.contains(&t) {
                let p = self.triangles[t].map(|u| self.point(if u == v { w } else { u }));
                worst = worst.min(triangle_score(p)?);
            }
        }
        let p = self.point(w);
        let mut longest: f64 = 0.0;
        for &u in neighbours {
            if u != w && around_w.binary_search(&u).is_err() {
                let ratio = self.ratio(p, self.point(u));
                worst = worst.min(ratio_score(ratio));
                longest = longest.max(ratio);
            }
        }
        Some((worst, longest))
    }

    /// The length collapse of the edge of the free vertex `v` and of `w`: `v` onto `w` where `w`
    /// is, or with `y` both onto the point `y` (`w` free too). The worst score of the triangles
    /// and edges it creates, if it is valid (as for [`Work::collapse_score`]), it is accepted
    /// against the score `before_of` gives (evaluated only if needed) and it creates no edge
    /// longer than [`LONG`]; else `None`. The triangles are scored first, so that a collapse they
    /// reject costs no evaluation of the size field. `around` are the neighbours of `v` and of
    /// `w`.
    fn length_collapse(
        &self,
        [v, w]: [u32; 2],
        [around_v, around_w]: [&[u32]; 2],
        y: Option<[f64; 2]>,
        before_of: impl Fn() -> f64,
    ) -> Option<f64> {
        // `before` matters only for a collapse whose elements fall outside the bounds.
        let cached = std::cell::OnceCell::new();
        let before = || *cached.get_or_init(&before_of);
        let shared = self.shared(v, w);
        if shared.len() != 2 {
            return None;
        }
        let common = around_v
            .iter()
            .filter(|u| around_w.binary_search(u).is_ok())
            .count();
        if common != 2 {
            return None;
        }
        let x = y.unwrap_or(self.point(w));
        let at = |u: u32| if u == v || u == w { x } else { self.point(u) };
        let moved: &[usize] = if y.is_some() {
            &self.of[w as usize]
        } else {
            &[]
        };
        let mut worst = f64::INFINITY;
        for &t in self.of[v as usize].iter().chain(moved) {
            if !shared.contains(&t) {
                worst = worst.min(triangle_score(self.triangles[t].map(at))?);
            }
        }
        if worst < 1.0 && !accepted(before(), worst) {
            return None;
        }
        // The edges it creates: those of `v` to its other neighbours, and with `y` those of `w`
        // too; without `y` the edges which `w` has already stay.
        let moved: &[u32] = if y.is_some() { around_w } else { &[] };
        for &u in around_v.iter().chain(moved) {
            if u == v || u == w || (y.is_none() && around_w.binary_search(&u).is_ok()) {
                continue;
            }
            let ratio = self.ratio(x, self.point(u));
            if ratio > LONG {
                return None;
            }
            worst = worst.min(ratio_score(ratio));
        }
        (worst >= 1.0 || accepted(before(), worst)).then_some(worst)
    }

    /// Collapses the free vertex `v` onto its neighbour `w`: the two triangles of their edge
    /// die, `w` takes the other triangles of `v`, and `v` goes.
    fn collapse_onto(&mut self, v: u32, w: u32) {
        for t in std::mem::take(&mut self.of[v as usize]) {
            if self.triangles[t].contains(&w) {
                self.alive[t] = false;
                for u in self.triangles[t] {
                    self.of[u as usize].retain(|&s| s != t);
                }
            } else {
                self.triangles[t] = self.triangles[t].map(|u| if u == v { w } else { u });
                insert(&mut self.of[w as usize], t);
            }
        }
        self.gone[v as usize] = true;
        self.live -= 1;
        self.mark(w);
    }

    /// Marks the vertex `v` and its neighbours: their stars changed.
    fn mark(&mut self, v: u32) {
        self.touch(v);
        for k in 0..self.of[v as usize].len() {
            let t = self.of[v as usize][k];
            for u in self.triangles[t] {
                self.touch(u);
            }
        }
    }

    /// Marks the vertex `v`: its star changed.
    fn touch(&mut self, v: u32) {
        self.stale[v as usize] = true;
        self.touched[v as usize] = self.clock;
    }

    /// Starts a pass of the kind `kind` (0 split, 1 collapse, 2 quality): returns the number of
    /// its last start, since which the touched vertices are those it looks at.
    fn start(&mut self, kind: usize) -> u64 {
        self.clock += 1;
        std::mem::replace(&mut self.since[kind], self.clock)
    }

    /// The edges of the live triangles of the vertices touched in or after the pass `since`,
    /// sorted: every edge, at `since` 0.
    fn edges_since(&self, since: u64) -> Vec<[u32; 2]> {
        if since == 0 {
            return self.edges();
        }
        let mut edges: Vec<[u32; 2]> = (0..self.vertices.len())
            .filter(|&v| !self.gone[v] && self.touched[v] >= since)
            .flat_map(|v| &self.of[v])
            .flat_map(|&t| {
                let p = self.triangles[t];
                (0..3).map(move |k| {
                    let (a, b) = (p[k], p[(k + 1) % 3]);
                    [a.min(b), a.max(b)]
                })
            })
            .collect();
        edges.sort_unstable();
        edges.dedup();
        edges
    }

    /// Collapses the free vertex `v` onto the neighbour which gives the best elements, if they
    /// are better than the elements of `v`. Returns the neighbour.
    fn collapse(&mut self, v: u32) -> Option<u32> {
        let neighbours = self.neighbours(v);
        let before = self.vertex_score(v);
        let mut best: Option<(f64, u32)> = None;
        for &w in &neighbours {
            let Some((after, _)) = self.collapse_score(v, w, &neighbours) else {
                continue;
            };
            if after > before && best.is_none_or(|(b, _)| after > b) {
                best = Some((after, w));
            }
        }
        let (_, w) = best?;
        self.collapse_onto(v, w);
        Some(w)
    }

    /// Collapses the edge `a`, `b`, of one free end at least: both ends to its midpoint if both
    /// are free and that collapse is accepted and creates no edge longer than [`LONG`]; else a
    /// free end onto the other on the same terms, of the two the one whose elements score better
    /// (`a` onto `b` on a tie).
    fn collapse_short(&mut self, a: u32, b: u32) -> bool {
        let (free_a, free_b) = (!self.frozen[a as usize], !self.frozen[b as usize]);
        let (around_a, around_b) = (self.neighbours(a), self.neighbours(b));
        let score_a = || self.star_score(a, &around_a);
        let score_b = || self.star_score(b, &around_b);
        // Both to the midpoint first: it changes the elements of both ends the least.
        if free_a && free_b {
            let (p, q) = (self.point(a), self.point(b));
            let y = [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5];
            let before = || score_a().min(score_b());
            let around = [around_a.as_slice(), around_b.as_slice()];
            if self
                .length_collapse([a, b], around, Some(y), before)
                .is_some()
            {
                self.vertices[b as usize] = y;
                self.collapse_onto(a, b);
                return true;
            }
        }
        // Else a free end onto the other, the better of the two (`a` onto `b` on a tie).
        let mut best: Option<(f64, u32, u32)> = None;
        for (v, w, free) in [(a, b, free_a), (b, a, free_b)] {
            if !free {
                continue;
            }
            let around = if v == a {
                [around_a.as_slice(), around_b.as_slice()]
            } else {
                [around_b.as_slice(), around_a.as_slice()]
            };
            let before = || self.star_score(v, around[0]);
            let Some(after) = self.length_collapse([v, w], around, None, before) else {
                continue;
            };
            if best.is_none_or(|(s, _, _)| after > s) {
                best = Some((after, v, w));
            }
        }
        let Some((_, v, w)) = best else {
            return false;
        };
        self.collapse_onto(v, w);
        true
    }

    /// Splits the free edge `a`, `b` at its midpoint if the split is accepted: its two triangles
    /// become four around a new free vertex.
    fn split(&mut self, a: u32, b: u32) -> bool {
        if self.edge_frozen(a, b) {
            return false;
        }
        let Some(([s, t], [c, d])) = self.quad(a, b) else {
            return false;
        };
        let (p, q) = (self.point(a), self.point(b));
        let x = [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5];
        let m = self.vertices.len() as u32;
        let new = [[a, m, c], [m, b, c], [b, m, d], [m, a, d]];
        let at = |u: u32| if u == m { x } else { self.point(u) };
        let mut after = f64::INFINITY;
        for n in new {
            // A triangle which turns over (rounding at a sliver) rejects the split.
            let Some(score) = triangle_score(n.map(at)) else {
                return false;
            };
            after = after.min(score);
        }
        for u in [a, b, c, d] {
            after = after.min(self.edge_score(x, self.point(u)));
        }
        let before = self
            .score_of(self.triangles[s])
            .min(self.score_of(self.triangles[t]))
            .min(self.edge_score(p, q));
        if !accepted(before, after) {
            return false;
        }
        self.vertices.push(x);
        self.gone.push(false);
        self.live += 1;
        self.stale.push(true);
        self.touched.push(self.clock);
        self.frozen.push(false);
        self.of.push(Vec::new());
        insert(&mut self.of[m as usize], s);
        insert(&mut self.of[m as usize], t);
        // An edge between two area tags is an interface, frozen, so both triangles have one tag.
        debug_assert_eq!(self.tags[s], self.tags[t]);
        let tag = self.tags[s];
        self.triangles[s] = new[0];
        self.triangles[t] = new[2];
        self.of[a as usize].retain(|&u| u != t);
        self.of[b as usize].retain(|&u| u != s);
        self.push_triangle(new[1], tag);
        self.push_triangle(new[3], tag);
        self.mark(m);
        true
    }

    /// Flips the free edge `a`, `b` if both its triangles and the edge improve. Returns the
    /// opposite vertices.
    fn flip(&mut self, a: u32, b: u32) -> Option<[u32; 2]> {
        if self.edge_frozen(a, b) {
            return None;
        }
        // `s` with `a -> b` counterclockwise, `c` left of it; `d` the third vertex of `t`.
        let ([s, t], [c, d]) = self.quad(a, b)?;
        if self.neighbours(c).binary_search(&d).is_ok() {
            return None;
        }
        let (n1, n2) = ([c, a, d], [c, d, b]);
        let before = self
            .score_of(self.triangles[s])
            .min(self.score_of(self.triangles[t]))
            .min(self.edge_score(self.point(a), self.point(b)));
        let after = self
            .score_of(n1)
            .min(self.score_of(n2))
            .min(self.edge_score(self.point(c), self.point(d)));
        if after <= before {
            return None;
        }
        self.triangles[s] = n1;
        self.triangles[t] = n2;
        self.of[a as usize].retain(|&x| x != t);
        self.of[b as usize].retain(|&x| x != s);
        insert(&mut self.of[c as usize], t);
        insert(&mut self.of[d as usize], s);
        for u in [a, b, c, d] {
            self.touch(u);
        }
        Some([c, d])
    }

    /// The split pass (see the module); returns whether it changed the mesh.
    fn split_pass(&mut self) -> bool {
        let since = self.start(0);
        let mut changed = false;
        for [a, b] in self.edges_since(since) {
            if self.ratio(self.point(a), self.point(b)) > LONG && self.split(a, b) {
                changed = true;
            }
        }
        changed
    }

    /// The collapse pass (see the module); returns whether it changed the mesh.
    fn collapse_pass(&mut self) -> bool {
        let since = self.start(1);
        // The edges shorter than `SHORT` with a free end, shortest first, then by their ends.
        let mut short: Vec<(f64, [u32; 2])> = self
            .edges_since(since)
            .into_iter()
            .filter(|&[a, b]| !(self.frozen[a as usize] && self.frozen[b as usize]))
            .map(|[a, b]| (self.ratio(self.point(a), self.point(b)), [a, b]))
            .filter(|&(ratio, _)| ratio < SHORT)
            .collect();
        short.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let mut changed = false;
        for (_, [a, b]) in short {
            // An earlier collapse of the pass may have removed an end or the edge; it moves no
            // vertex, so an edge which is still there keeps its length.
            if self.gone[a as usize] || self.gone[b as usize] || self.shared(a, b).is_empty() {
                continue;
            }
            if self.collapse_short(a, b) {
                changed = true;
            }
        }
        changed
    }

    /// The smoothing pass (see the module); returns whether it changed the mesh.
    fn relax_pass(&mut self) -> bool {
        let mut changed = false;
        for v in 0..self.vertices.len() {
            if !self.stale[v] || self.gone[v] || self.frozen[v] {
                continue;
            }
            self.stale[v] = false;
            if self.relax(v as u32) {
                changed = true;
            }
        }
        changed
    }

    /// The quality pass (see the module); returns whether it changed the mesh.
    fn quality_pass(&mut self) -> bool {
        let since = self.start(2);
        // The vertices of the elements below `GOOD`, of those touched since the last pass.
        let mut queue: BTreeSet<u32> = BTreeSet::new();
        for v in 0..self.vertices.len() {
            if self.gone[v] || self.touched[v] < since {
                continue;
            }
            for &t in &self.of[v] {
                if self.score_of(self.triangles[t]) < GOOD {
                    queue.extend(self.triangles[t]);
                }
            }
        }
        for [a, b] in self.edges_since(since) {
            if self.edge_score(self.point(a), self.point(b)) < GOOD {
                queue.extend([a, b]);
            }
        }

        let mut changed = false;
        let mut budget = BUDGET * queue.len();
        while let Some(v) = queue.pop_first() {
            if budget == 0 {
                // The vertices left in the queue were not tried: the next pass looks again at
                // everything touched since this one's start.
                self.since[2] = since;
                break;
            }
            if self.gone[v as usize] || self.vertex_score(v) >= GOOD {
                continue;
            }
            let free = !self.frozen[v as usize];
            let mut touched: Vec<u32> = Vec::new();
            if free && self.smooth(v) {
                touched = self.neighbours(v);
                touched.push(v);
            } else if free
                && self.vertex_score(v) < GOOD
                && let Some(w) = self.collapse(v)
            {
                touched = self.neighbours(w);
                touched.push(w);
            }
            if touched.is_empty() {
                // The edges of the triangles of `v`.
                let triangles = self.of[v as usize].clone();
                'flips: for t in triangles {
                    if !self.alive[t] {
                        continue;
                    }
                    for k in 0..3 {
                        let (a, b) = (self.triangles[t][k], self.triangles[t][(k + 1) % 3]);
                        if let Some([c, d]) = self.flip(a, b) {
                            touched = vec![a, b, c, d];
                            break 'flips;
                        }
                    }
                }
            }
            if !touched.is_empty() {
                changed = true;
                budget -= 1;
                queue.extend(touched);
            }
        }
        changed
    }
}

/// Improves `mesh` towards `size` and the quality bounds, in place: rounds of splits of the free
/// edges longer than `sqrt(2)` times the size, collapses of those shorter than `1 / sqrt(2)` times
/// it (shortest first, to their midpoints where both ends are free), a smoothing of every free
/// vertex, and smoothing, collapses and flips around the elements near the bounds (an angle of 20
/// degrees, a SICN of 0.4, edge ratios within [0.4, 2.0]), until a round changes nothing or for
/// at most 8 rounds. An operation is applied only if the worst of the elements it changes gets no
/// worse or stays within the bounds. The vertices and edges of the boundary, of the tagged edges
/// and of the interfaces between area tags stay as they are, so every area keeps its polygons
/// and every tagged edge its sub-edges. Deterministic: every pass visits the edges and vertices
/// in a total order. `mesh` should be valid ([`TaggedMesh::validate`]), as the result of
/// [`triangulate`](crate::triangulate) is.
pub fn improve(mesh: &mut TaggedMesh, size: &Size) {
    let n = mesh.vertices.len();
    // The edges with their triangles, sorted: boundary edges, interfaces and tagged edges are
    // frozen, and so are their ends.
    let mut sides: Vec<([u32; 2], usize)> = Vec::with_capacity(3 * mesh.triangles.len());
    for (i, t) in mesh.triangles.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            sides.push(([a.min(b), a.max(b)], i));
        }
    }
    sides.sort_unstable();
    let mut frozen_edges: Vec<[u32; 2]> = mesh.edges.clone();
    let mut i = 0;
    while i < sides.len() {
        let e = sides[i].0;
        let j = (i..sides.len())
            .find(|&j| sides[j].0 != e)
            .unwrap_or(sides.len());
        if j - i != 2 || mesh.triangle_tags[sides[i].1] != mesh.triangle_tags[sides[i + 1].1] {
            frozen_edges.push(e);
        }
        i = j;
    }
    frozen_edges.sort_unstable();
    frozen_edges.dedup();
    let mut frozen = vec![false; n];
    for e in &frozen_edges {
        e.iter().for_each(|&v| frozen[v as usize] = true);
    }
    let mut of: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, t) in mesh.triangles.iter().enumerate() {
        t.iter().for_each(|&v| of[v as usize].push(i));
    }
    let mut work = Work {
        size,
        sizes: RefCell::new(HashMap::new()),
        vertices: mesh.vertices.clone(),
        triangles: mesh.triangles.clone(),
        tags: mesh.triangle_tags.clone(),
        alive: vec![true; mesh.triangles.len()],
        gone: vec![false; n],
        live: n,
        stale: vec![true; n],
        clock: 0,
        touched: vec![0; n],
        since: [0; 3],
        of,
        frozen,
        frozen_edges,
    };

    for _ in 0..ROUNDS {
        let split = work.split_pass();
        let collapsed = work.collapse_pass();
        let relaxed = work.relax_pass();
        let improved = work.quality_pass();
        if !(split || collapsed || relaxed || improved) {
            break;
        }
    }

    // The live triangles and the remaining vertices, renumbered in their order.
    let n = work.vertices.len();
    let mut index = vec![u32::MAX; n];
    let mut vertices = Vec::with_capacity(n);
    for v in 0..n {
        if !work.gone[v] {
            index[v] = vertices.len() as u32;
            vertices.push(work.vertices[v]);
        }
    }
    let (triangles, triangle_tags) = (0..work.triangles.len())
        .filter(|&t| work.alive[t])
        .map(|t| {
            (
                canonical_triangle(work.triangles[t].map(|v| index[v as usize])),
                work.tags[t],
            )
        })
        .unzip();
    mesh.vertices = vertices;
    mesh.triangles = triangles;
    mesh.triangle_tags = triangle_tags;
    for e in &mut mesh.edges {
        *e = e.map(|v| index[v as usize]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Domain, MeshTag, triangulate};
    use contracts::{AreaPolygon, EdgeChain, Polygons, SizeField};

    /// The uniform size 1 um: the field of a square of 100 um without walls, whose caps by the
    /// gap and segment lengths (40 um and more) never reach below it, wherever it is evaluated.
    fn unit_size() -> Size {
        let square = vec![
            [0.0, 0.0],
            [100.0, 0.0],
            [100.0, 100.0],
            [0.0, 100.0],
            [0.0, 0.0],
        ];
        let tag = |name: &str, dim| MeshTag {
            name: name.to_string(),
            value: 1,
            dim,
        };
        let domain = Domain {
            tags: vec![tag("a", 2), tag("cut", 1)],
            areas: vec![(0, vec![square.clone()])],
            edges: vec![(1, square)],
        };
        let spec = SizeField {
            min_um: 1.0,
            max_um: 1.0,
            dist_min_um: 0.0,
            dist_max_um: 1.0,
            walls: vec![],
        };
        Size::new(&spec, &domain).unwrap()
    }

    /// A mesh with the area tags `a` (0) and `b` (1) and the edge tag `cut` (2): `triangle_tags`
    /// of the triangles, and the tagged edges along the closed `ring` (by vertex) and `inner`.
    fn mesh_of(
        vertices: Vec<[f64; 2]>,
        triangles: Vec<[u32; 3]>,
        triangle_tags: Vec<u16>,
        ring: &[u32],
        inner: &[[u32; 2]],
    ) -> TaggedMesh {
        let tag = |name: &str, dim| MeshTag {
            name: name.to_string(),
            value: 1,
            dim,
        };
        let edges: Vec<[u32; 2]> = (0..ring.len())
            .map(|i| [ring[i], ring[(i + 1) % ring.len()]])
            .chain(inner.iter().copied())
            .map(|[a, b]| [a.min(b), a.max(b)])
            .collect();
        let mesh = TaggedMesh {
            tags: vec![tag("a", 2), tag("b", 2), tag("cut", 1)],
            vertices,
            triangles,
            triangle_tags,
            edge_tags: vec![2; edges.len()],
            edges,
        };
        mesh.validate().unwrap();
        mesh
    }

    /// A mesh of the area `a` whose boundary `ring` (by vertex) is one tagged edge.
    fn tagged_mesh(vertices: Vec<[f64; 2]>, triangles: Vec<[u32; 3]>, ring: &[u32]) -> TaggedMesh {
        let tags = vec![0; triangles.len()];
        mesh_of(vertices, triangles, tags, ring, &[])
    }

    /// Every edge of the triangles of `mesh`, sorted.
    fn edges(mesh: &TaggedMesh) -> Vec<[u32; 2]> {
        let mut out: Vec<[u32; 2]> = mesh
            .triangles
            .iter()
            .flat_map(|t| (0..3).map(move |k| [t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3])]))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The edges of `mesh` which are not tagged (all its boundary edges are), with their
    /// lengths over the size.
    fn free_edges(mesh: &TaggedMesh, size: &Size) -> Vec<([u32; 2], f64)> {
        let mut tagged: Vec<[u32; 2]> = mesh
            .edges
            .iter()
            .map(|e| [e[0].min(e[1]), e[0].max(e[1])])
            .collect();
        tagged.sort_unstable();
        edges(mesh)
            .into_iter()
            .filter(|e| tagged.binary_search(e).is_err())
            .map(|e| (e, ratio(mesh, size, e)))
            .collect()
    }

    fn ratio(mesh: &TaggedMesh, size: &Size, [a, b]: [u32; 2]) -> f64 {
        let (p, q) = (mesh.vertices[a as usize], mesh.vertices[b as usize]);
        let mid = [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5];
        (q[0] - p[0]).hypot(q[1] - p[1]) / size.at(mid)
    }

    /// The worst score of the triangles and edges of `mesh`.
    fn worst(mesh: &TaggedMesh, size: &Size) -> f64 {
        let triangles = mesh.triangles.iter().map(|t| {
            triangle_score(t.map(|v| mesh.vertices[v as usize])).unwrap_or(f64::NEG_INFINITY)
        });
        let edges = edges(mesh)
            .into_iter()
            .map(|e| ratio_score(ratio(mesh, size, e)));
        triangles.chain(edges).fold(f64::INFINITY, f64::min)
    }

    /// Whether `mesh` has the boundary edges of `before`: the same tagged edges between the same
    /// points, each an edge of a triangle.
    fn same_boundary(before: &TaggedMesh, after: &TaggedMesh) -> bool {
        let points = |m: &TaggedMesh| -> Vec<[[f64; 2]; 2]> {
            m.edges
                .iter()
                .map(|e| e.map(|v| m.vertices[v as usize]))
                .collect()
        };
        let all = edges(after);
        points(before) == points(after)
            && after.edge_tags == before.edge_tags
            && after
                .edges
                .iter()
                .all(|e| all.binary_search(&[e[0].min(e[1]), e[0].max(e[1])]).is_ok())
    }

    /// The mean SICN of the triangles of `mesh`.
    fn mean_sicn(mesh: &TaggedMesh) -> f64 {
        let sum: f64 = mesh
            .triangles
            .iter()
            .map(|t| triangle_sicn(t.map(|v| mesh.vertices[v as usize])))
            .sum();
        sum / mesh.triangles.len() as f64
    }

    #[test]
    fn short_edge_collapses_to_its_midpoint() {
        // A diamond of frozen corners (-1.2, 0), (0, -0.75), (1.2, 0), (0, 0.75) around the free
        // edge of 0.6 um from (-0.3, 0) to (0.3, 0). A collapse onto either end would make an
        // edge of 1.5 um to the far corner, over `LONG`; both ends to the midpoint make none.
        let vertices = vec![
            [-1.2, 0.0],
            [0.0, -0.75],
            [1.2, 0.0],
            [0.0, 0.75],
            [-0.3, 0.0],
            [0.3, 0.0],
        ];
        let triangles = vec![
            [0, 4, 3],
            [0, 1, 4],
            [4, 1, 5],
            [4, 5, 3],
            [5, 1, 2],
            [5, 2, 3],
        ];
        let mesh = tagged_mesh(vertices, triangles, &[0, 1, 2, 3]);
        let size = unit_size();
        let mut after = mesh.clone();
        improve(&mut after, &size);
        assert_eq!(after.vertices.len(), 5, "{after:?}");
        assert!(same_boundary(&mesh, &after));
        let free = after.vertices[4];
        assert!(free[0].hypot(free[1]) < 1e-9, "free vertex at {free:?}");
        let short: Vec<_> = free_edges(&after, &size)
            .into_iter()
            .filter(|&(_, r)| r < SHORT)
            .collect();
        assert!(short.is_empty(), "free edges shorter than SHORT: {short:?}");
    }

    #[test]
    fn free_vertices_are_smoothed() {
        // A regular hexagon of side 1 um, frozen, around one free vertex off its centre: every
        // element is well within the bounds, so the quality pass leaves it; the smoothing pass
        // moves it towards the centre, which raises the mean SICN.
        let mut vertices: Vec<[f64; 2]> = (0..6)
            .map(|k| {
                let a = f64::from(k) * std::f64::consts::PI / 3.0;
                [a.cos(), a.sin()]
            })
            .collect();
        vertices.push([0.2, 0.1]);
        let triangles: Vec<[u32; 3]> = (0..6).map(|k| [k, (k + 1) % 6, 6]).collect();
        let mesh = tagged_mesh(vertices, triangles, &[0, 1, 2, 3, 4, 5]);
        let size = unit_size();
        let mut after = mesh.clone();
        improve(&mut after, &size);
        assert_eq!(after.vertices.len(), 7);
        assert!(same_boundary(&mesh, &after));
        let free = after.vertices[6];
        assert!(free[0].hypot(free[1]) < 0.05, "free vertex at {free:?}");
        assert!(
            mean_sicn(&after) > mean_sicn(&mesh) + GAIN,
            "mean SICN {} after, {} before",
            mean_sicn(&after),
            mean_sicn(&mesh)
        );
        let again = {
            let mut m = mesh.clone();
            improve(&mut m, &size);
            m
        };
        assert!(again == after, "two runs differ");
    }

    #[test]
    fn long_free_edge_is_split() {
        // A strip of 3 um by 1.3 um with its boundary at 0.75 um, two triangles sharing the free
        // diagonal of 3 um between its tips (frozen) and fans above and below it.
        let vertices = vec![
            [0.0, 0.0],
            [3.0, 0.0],
            [0.375, 0.65],
            [1.125, 0.65],
            [1.875, 0.65],
            [2.625, 0.65],
            [0.375, -0.65],
            [1.125, -0.65],
            [1.875, -0.65],
            [2.625, -0.65],
        ];
        let triangles = vec![
            [0, 1, 3],
            [0, 3, 2],
            [1, 4, 3],
            [1, 5, 4],
            [1, 0, 7],
            [0, 6, 7],
            [1, 7, 8],
            [1, 8, 9],
        ];
        let before = tagged_mesh(vertices, triangles, &[0, 6, 7, 8, 9, 1, 5, 4, 3, 2]);
        let size = unit_size();
        assert!(free_edges(&before, &size).iter().any(|&(_, r)| r == 3.0));
        let mut mesh = before.clone();
        improve(&mut mesh, &size);
        mesh.validate().unwrap();
        let long: Vec<_> = free_edges(&mesh, &size)
            .into_iter()
            .filter(|&(_, r)| r > LONG)
            .collect();
        assert!(long.is_empty(), "free edges longer than LONG: {long:?}");
        assert!(same_boundary(&before, &mesh));
    }

    #[test]
    fn short_free_edge_is_collapsed() {
        // A regular pentagon of side 0.85 um (its diagonals 1.375 um) with a free vertex 0.1 um
        // from its lowest corner towards the centre. Smoothing alone moves the vertex to the
        // centre, where all its elements are well within the bounds; the collapse removes it.
        let r = 0.85 / (2.0 * 36f64.to_radians().sin());
        let mut vertices: Vec<[f64; 2]> = (0..5)
            .map(|k| {
                let a = f64::from(72 * k - 90).to_radians();
                [r * a.cos(), r * a.sin()]
            })
            .collect();
        vertices.push([0.0, 0.1 - r]);
        let triangles = vec![[5, 0, 1], [5, 1, 2], [5, 2, 3], [5, 3, 4], [5, 4, 0]];
        let before = tagged_mesh(vertices, triangles, &[0, 1, 2, 3, 4]);
        let size = unit_size();
        let mut mesh = before.clone();
        improve(&mut mesh, &size);
        mesh.validate().unwrap();
        assert!(
            mesh.vertices.len() < before.vertices.len(),
            "{} vertices",
            mesh.vertices.len()
        );
        let frozen = |v: u32| mesh.edges.iter().any(|e| e.contains(&v));
        let short: Vec<_> = free_edges(&mesh, &size)
            .into_iter()
            .filter(|&([a, b], r)| r < SHORT && !(frozen(a) && frozen(b)))
            .collect();
        assert!(short.is_empty(), "free edges shorter than SHORT: {short:?}");
        assert!(same_boundary(&before, &mesh));
    }

    #[test]
    fn frozen_edges_are_never_split() {
        // A rhombus with the inner edge of 3 um from (0, 0) to (3, 0) between its two triangles:
        // first a tagged edge inside one area, then the interface between two areas. Were the
        // edge free, its split would be accepted (its four triangles score 1.06).
        let vertices = vec![[0.0, 0.0], [3.0, 0.0], [1.5, 1.2], [1.5, -1.2]];
        let triangles = vec![[0, 1, 2], [1, 0, 3]];
        let ring = [0, 3, 1, 2];
        let size = unit_size();
        for before in [
            mesh_of(
                vertices.clone(),
                triangles.clone(),
                vec![0, 0],
                &ring,
                &[[0, 1]],
            ),
            mesh_of(vertices.clone(), triangles.clone(), vec![0, 1], &ring, &[]),
        ] {
            let mut mesh = before.clone();
            improve(&mut mesh, &size);
            mesh.validate().unwrap();
            assert!(same_boundary(&before, &mesh));
            assert_eq!(mesh.vertices, before.vertices);
            assert!(edges(&mesh).contains(&[0, 1]));
        }
    }

    #[test]
    fn improve_settles() {
        // The fixture of `tests/mesher.rs`: a square of 100 um split at x = 50 into two areas, a
        // hole of radius 20 um at (25, 50), sizes of 2 um at the hole to 10 um.
        let ring = |points: &[[f64; 2]]| points.to_vec();
        let n = (2.0 * std::f64::consts::PI * 20.0 / 2.0).ceil() as usize;
        let mut hole: Vec<[f64; 2]> = (0..n)
            .map(|k| {
                let a = 2.0 * std::f64::consts::PI * k as f64 / n as f64;
                [25.0 + 20.0 * a.cos(), 50.0 + 20.0 * a.sin()]
            })
            .collect();
        hole.push(hole[0]);
        let left = ring(&[[0., 0.], [50., 0.], [50., 100.], [0., 100.], [0., 0.]]);
        let right = ring(&[[50., 0.], [100., 0.], [100., 100.], [50., 100.], [50., 0.]]);
        let cut = ring(&[
            [50., 0.],
            [100., 0.],
            [100., 100.],
            [50., 100.],
            [0., 100.],
            [0., 0.],
            [50., 0.],
        ]);
        let area = |tag: &str, rings| AreaPolygon {
            tag: tag.to_string(),
            value: 1,
            rings,
        };
        let edge = |tag: &str, points| EdgeChain {
            tag: tag.to_string(),
            value: 1,
            points,
        };
        let polygons = Polygons {
            areas: vec![
                area("left", vec![left, hole.clone()]),
                area("right", vec![right]),
            ],
            edges: vec![
                edge("border", vec![[50., 0.], [50., 100.]]),
                edge("cut", cut),
                edge("wall", hole),
            ],
        };
        let domain = Domain::from_polygons(&polygons).unwrap();
        let spec = SizeField {
            min_um: 2.0,
            max_um: 10.0,
            dist_min_um: 4.0,
            dist_max_um: 40.0,
            walls: vec!["wall".to_string()],
        };
        let size = Size::new(&spec, &domain).unwrap();
        let input = triangulate(&domain, &size).unwrap();
        let (mut first, mut second) = (input.clone(), input.clone());
        improve(&mut first, &size);
        improve(&mut second, &size);
        first.validate().unwrap();
        let bits = |m: &TaggedMesh| -> Vec<[u64; 2]> {
            m.vertices.iter().map(|v| v.map(f64::to_bits)).collect()
        };
        assert_eq!(bits(&first), bits(&second));
        assert_eq!(first.triangles, second.triangles);
        assert_eq!(first.triangle_tags, second.triangle_tags);
        assert_eq!(first.edges, second.edges);
        assert!(same_boundary(&input, &first));
        // The acceptance rule lets no element drop below the bounds or below where the worst
        // started.
        let (before, after) = (worst(&input, &size), worst(&first, &size));
        assert!(
            after >= before.min(1.0),
            "worst score {before} before, {after} after"
        );
    }
}
