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
//!    a free end onto the other, the better of the two. An edge which an earlier collapse of the
//!    pass removed, or lengthened to [`SHORT`] or more by moving an end, is left. A collapse
//!    which creates an edge longer than [`LONG`] (which the next round would split again) is not
//!    applied. The midpoint keeps the edges around both ends balanced, so that collapses go on
//!    until the mesh has the density of the size field, not only until its shortest edges reach
//!    [`SHORT`].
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
//! The passes give the meshes of passes which score every element, at less cost. After the
//! first round, the split, collapse and quality passes score only the elements with a vertex
//! touched since the pass last started (a vertex which moved, a neighbour of one, or a vertex of
//! a triangle which changed), and take the others from the list of their last run: an
//! untouched element has the score it had then. Every element of the list is then tried in its
//! turn, as a full pass would. The smoothing pass skips a vertex whose star (its triangles and
//! its neighbours) did not change since it last tried it, which would fail again. So the later
//! rounds, which change little, cost little.
//!
//! The vertices of the boundary, of the tagged edges and of the interfaces between area tags
//! (frozen) never move nor go, and their edges are never split nor flipped, so every area keeps
//! its polygons exactly (an operation retriangulates the star of a vertex or the quadrilateral of
//! an edge, which stays inside one area tag) and every tagged edge stays. A free edge between two
//! frozen vertices is split like any other. Every pass visits the edges and vertices in a total
//! order (by their indices, or by length and then indices), so the result is deterministic.

mod dirty;
mod ops;
mod score;
mod work;

use std::collections::BTreeSet;

use crate::{Size, TaggedMesh};
use work::Work;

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

impl Work<'_> {
    /// The split pass (see the module); returns whether it changed the mesh.
    fn split_pass(&mut self) -> bool {
        let since = self.start(0);
        // The edges longer than `LONG`: those of the touched vertices scored now, the others
        // as the last pass listed them (their ends have not moved since).
        let mut long: Vec<[u32; 2]> = self
            .edges_since(since)
            .into_iter()
            .filter(|&[a, b]| self.ratio(self.point(a), self.point(b)) > LONG)
            .collect();
        long.extend(
            std::mem::take(&mut self.long)
                .into_iter()
                .filter(|&[a, b]| self.clean(a, since) && self.clean(b, since)),
        );
        long.sort_unstable();
        let mut changed = false;
        for &[a, b] in &long {
            // A split moves no vertex: a listed edge which is still there is still long.
            if self.split(a, b) {
                changed = true;
            }
        }
        self.long = long;
        changed
    }

    /// The collapse pass (see the module); returns whether it changed the mesh.
    fn collapse_pass(&mut self) -> bool {
        let since = self.start(1);
        // The edges shorter than `SHORT` with a free end, shortest first, then by their ends:
        // those of the touched vertices scored now, the others as the last pass listed them.
        let mut short: Vec<(f64, [u32; 2])> = self
            .edges_since(since)
            .into_iter()
            .filter(|&[a, b]| !(self.frozen[a as usize] && self.frozen[b as usize]))
            .map(|[a, b]| (self.ratio(self.point(a), self.point(b)), [a, b]))
            .filter(|&(ratio, _)| ratio < SHORT)
            .collect();
        short.extend(
            std::mem::take(&mut self.short)
                .into_iter()
                .filter(|&(_, [a, b])| self.clean(a, since) && self.clean(b, since)),
        );
        short.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let mut changed = false;
        for &(_, [a, b]) in &short {
            // An earlier collapse of the pass may have removed an end or the edge, or moved an
            // end (to a midpoint), so that the edge is no longer short.
            if self.gone[a as usize] || self.gone[b as usize] || self.shared(a, b).is_empty() {
                continue;
            }
            if self.ratio(self.point(a), self.point(b)) >= SHORT {
                continue;
            }
            if self.collapse_short(a, b) {
                changed = true;
            }
        }
        self.short = short;
        changed
    }

    /// The smoothing pass (see the module); returns whether it changed the mesh.
    fn relax_pass(&mut self) -> bool {
        let full = dirty::full_passes();
        let mut changed = false;
        for v in 0..self.vertices.len() {
            if !(self.stale[v] || full) || self.gone[v] || self.frozen[v] {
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
        // The vertices of the elements below `GOOD`: those of the elements with a touched vertex
        // scored now, each once; of the others, a vertex the last pass started with which still
        // has an element below `GOOD` (an untouched element is as it was then).
        let mut triangles: Vec<usize> = if since == 0 {
            (0..self.triangles.len())
                .filter(|&t| self.alive[t])
                .collect()
        } else {
            (0..self.vertices.len())
                .filter(|&v| !self.gone[v] && self.touched[v] >= since)
                .flat_map(|v| self.of[v].iter().copied())
                .collect()
        };
        triangles.sort_unstable();
        triangles.dedup();
        let mut queue: BTreeSet<u32> = BTreeSet::new();
        for t in triangles {
            if self.score_of(self.triangles[t]) < GOOD {
                queue.extend(self.triangles[t]);
            }
        }
        for [a, b] in self.edges_since(since) {
            if self.edge_score(self.point(a), self.point(b)) < GOOD {
                queue.extend([a, b]);
            }
        }
        for v in std::mem::take(&mut self.poor) {
            if !self.gone[v as usize] && !queue.contains(&v) && self.vertex_score(v) < GOOD {
                queue.insert(v);
            }
        }
        self.poor = queue.iter().copied().collect();

        let mut changed = false;
        let mut budget = BUDGET * queue.len();
        while let Some(v) = queue.pop_first() {
            if budget == 0 {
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
pub(crate) fn improve(mesh: &mut TaggedMesh, size: &Size) {
    let mut work = Work::new(mesh, size);
    for _ in 0..ROUNDS {
        let split = work.split_pass();
        let collapsed = work.collapse_pass();
        let relaxed = work.relax_pass();
        let improved = work.quality_pass();
        if !(split || collapsed || relaxed || improved) {
            break;
        }
    }

    work.into_mesh(mesh);
}

#[cfg(test)]
mod tests;
