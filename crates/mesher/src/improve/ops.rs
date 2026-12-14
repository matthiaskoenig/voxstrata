//! The operations on the mesh: splits, collapses, flips and the moves of free vertices.

use super::score::{accepted, ratio_score, triangle_score};
use super::work::{Work, insert};
use super::{GAIN, LONG, STEPS};

impl Work<'_> {
    /// Moves the free vertex `v` towards the centroid of its neighbours if that improves it.
    pub(super) fn smooth(&mut self, v: u32) -> bool {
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
    pub(super) fn relax(&mut self, v: u32) -> bool {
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

    /// The worst score of the triangles which the collapse of the free vertex `v` onto its
    /// neighbour `w` creates (with `y`, of both onto the point `y`), if the collapse is valid:
    /// the edge needs two triangles (so it is inside the one area tag of the triangles of the
    /// free `v`), its ends may share no other neighbours than its two opposite vertices (else the
    /// collapse folds the mesh), and no triangle may turn over. `around` are the neighbours of
    /// `v` and of `w`.
    fn collapse_triangles(
        &self,
        [v, w]: [u32; 2],
        [around_v, around_w]: [&[u32]; 2],
        y: Option<[f64; 2]>,
    ) -> Option<f64> {
        let shared = self.shared(v, w);
        let common = around_v
            .iter()
            .filter(|u| around_w.binary_search(u).is_ok())
            .count();
        if shared.len() != 2 || common != 2 {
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
        Some(worst)
    }

    /// The worst score of the edges which the collapse of [`Work::collapse_triangles`] creates,
    /// and the longest of them over the size: those of `v` to its other neighbours, and with `y`
    /// those of `w` too (without `y` the edges which `w` has already stay). `None` at the first
    /// one longer than `limit` times the size.
    fn collapse_edges(
        &self,
        [v, w]: [u32; 2],
        [around_v, around_w]: [&[u32]; 2],
        y: Option<[f64; 2]>,
        limit: f64,
    ) -> Option<(f64, f64)> {
        let x = y.unwrap_or(self.point(w));
        let moved: &[u32] = if y.is_some() { around_w } else { &[] };
        let mut worst = f64::INFINITY;
        let mut longest: f64 = 0.0;
        for &u in around_v.iter().chain(moved) {
            if u == v || u == w || (y.is_none() && around_w.binary_search(&u).is_ok()) {
                continue;
            }
            let ratio = self.ratio(x, self.point(u));
            if ratio > limit {
                return None;
            }
            worst = worst.min(ratio_score(ratio));
            longest = longest.max(ratio);
        }
        Some((worst, longest))
    }

    /// The collapse of the free vertex `v` (whose neighbours are `neighbours`) onto its neighbour
    /// `w`: the worst score of the triangles and edges it creates, and the longest of the edges
    /// it creates over the size; `None` if it is invalid ([`Work::collapse_triangles`]).
    pub(super) fn collapse_score(&self, v: u32, w: u32, neighbours: &[u32]) -> Option<(f64, f64)> {
        let around_w = self.neighbours(w);
        let around = [neighbours, around_w.as_slice()];
        let triangles = self.collapse_triangles([v, w], around, None)?;
        let (edges, longest) = self.collapse_edges([v, w], around, None, f64::INFINITY)?;
        Some((triangles.min(edges), longest))
    }

    /// The length collapse of the edge of the free vertex `v` and of `w`: `v` onto `w` where `w`
    /// is, or with `y` both onto the point `y` (`w` free too). The worst score of the triangles
    /// and edges it creates, if it is valid ([`Work::collapse_triangles`]), it is accepted
    /// against the score `before_of` gives (evaluated only if needed) and it creates no edge
    /// longer than [`LONG`]; else `None`. The triangles are scored first, so that a collapse they
    /// reject costs no evaluation of the size field. `around` are the neighbours of `v` and of
    /// `w`.
    pub(super) fn length_collapse(
        &self,
        vw: [u32; 2],
        around: [&[u32]; 2],
        y: Option<[f64; 2]>,
        before_of: impl Fn() -> f64,
    ) -> Option<f64> {
        // `before` matters only for a collapse whose elements fall outside the bounds.
        let cached = std::cell::OnceCell::new();
        let before = || *cached.get_or_init(&before_of);
        let triangles = self.collapse_triangles(vw, around, y)?;
        if triangles < 1.0 && !accepted(before(), triangles) {
            return None;
        }
        let (edges, _) = self.collapse_edges(vw, around, y, LONG)?;
        let worst = triangles.min(edges);
        (worst >= 1.0 || accepted(before(), worst)).then_some(worst)
    }

    /// Collapses the free vertex `v` onto its neighbour `w`: the two triangles of their edge
    /// die, `w` takes the other triangles of `v`, and `v` goes.
    pub(super) fn collapse_onto(&mut self, v: u32, w: u32) {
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

    /// Collapses the free vertex `v` onto the neighbour which gives the best elements, if they
    /// are better than the elements of `v`. Returns the neighbour.
    pub(super) fn collapse(&mut self, v: u32) -> Option<u32> {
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
    pub(super) fn collapse_short(&mut self, a: u32, b: u32) -> bool {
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
    pub(super) fn split(&mut self, a: u32, b: u32) -> bool {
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
    pub(super) fn flip(&mut self, a: u32, b: u32) -> Option<[u32; 2]> {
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
}
