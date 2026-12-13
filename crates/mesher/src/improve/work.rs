//! The state of the mesh being improved: its vertices and triangles, the triangles of every
//! vertex, the frozen parts, and a cache of the size field.

use std::cell::RefCell;
use std::collections::HashMap;

use super::CACHED;
use super::score::{ratio_score, triangle_score, triangle_sicn};
use crate::tagged::canonical_triangle;
use crate::{Size, TaggedMesh};

/// Inserts `t` into the sorted `of`.
pub(super) fn insert(of: &mut Vec<usize>, t: usize) {
    if let Err(i) = of.binary_search(&t) {
        of.insert(i, t);
    }
}

/// The mesh being improved: triangles which may die, vertices which may go, the triangles of
/// every vertex; splits append vertices and triangles.
pub(super) struct Work<'a> {
    pub(super) size: &'a Size,
    /// The size at the points where it was evaluated, by the bits of their coordinates: the
    /// passes measure the same edges again and again, and an evaluation of the size field (its
    /// walls, its gap caps) costs far more than a lookup. Emptied when it holds more than
    /// [`CACHED`] points per live vertex (the positions a smoothing or a collapse tries and
    /// rejects add points too), so its memory stays proportional to the mesh. Only looked up,
    /// never iterated, so the mesh does not depend on it.
    pub(super) sizes: RefCell<HashMap<[u64; 2], f64>>,
    pub(super) vertices: Vec<[f64; 2]>,
    pub(super) triangles: Vec<[u32; 3]>,
    /// The area tag of every triangle.
    pub(super) tags: Vec<u16>,
    pub(super) alive: Vec<bool>,
    pub(super) gone: Vec<bool>,
    /// The vertices which have not gone.
    pub(super) live: usize,
    /// The vertices whose star changed (a vertex of it moved, or a triangle of it changed) since
    /// the smoothing pass last tried them: the vertices the next smoothing pass tries.
    pub(super) stale: Vec<bool>,
    /// The number of the pass running (counted from 1, every pass of every round).
    pub(super) clock: u64,
    /// The number of the pass in which the star of each vertex last changed.
    pub(super) touched: Vec<u64>,
    /// The number of the pass of each kind (split, collapse, quality) when it last started: the
    /// elements whose vertices are touched since are those it scores again.
    pub(super) since: [u64; 3],
    /// The edges the last split pass listed (longer than `LONG`).
    pub(super) long: Vec<[u32; 2]>,
    /// The edges the last collapse pass listed (shorter than `SHORT`, with a free end), with
    /// their lengths over the size.
    pub(super) short: Vec<(f64, [u32; 2])>,
    /// The vertices the last quality pass started with (of the elements below `GOOD`).
    pub(super) poor: Vec<u32>,
    /// The live triangles of every vertex, sorted.
    pub(super) of: Vec<Vec<usize>>,
    pub(super) frozen: Vec<bool>,
    /// The boundary edges, the tagged edges and the interfaces, sorted.
    pub(super) frozen_edges: Vec<[u32; 2]>,
}

impl<'a> Work<'a> {
    /// The work state of `mesh`: the boundary edges, the interfaces between area tags and the
    /// tagged edges are frozen, and so are their ends.
    pub(super) fn new(mesh: &TaggedMesh, size: &'a Size) -> Work<'a> {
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
        Work {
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
            long: Vec::new(),
            short: Vec::new(),
            poor: Vec::new(),
            of,
            frozen,
            frozen_edges,
        }
    }

    /// Writes the live triangles and the remaining vertices to `mesh`, renumbered in their order.
    pub(super) fn into_mesh(self, mesh: &mut TaggedMesh) {
        let n = self.vertices.len();
        let mut index = vec![u32::MAX; n];
        let mut vertices = Vec::with_capacity(n);
        for v in 0..n {
            if !self.gone[v] {
                index[v] = vertices.len() as u32;
                vertices.push(self.vertices[v]);
            }
        }
        let (triangles, triangle_tags) = (0..self.triangles.len())
            .filter(|&t| self.alive[t])
            .map(|t| {
                (
                    canonical_triangle(self.triangles[t].map(|v| index[v as usize])),
                    self.tags[t],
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
}

impl Work<'_> {
    pub(super) fn point(&self, v: u32) -> [f64; 2] {
        self.vertices[v as usize]
    }

    /// The length of the edge `a`, `b` over the size at its midpoint.
    pub(super) fn ratio(&self, a: [f64; 2], b: [f64; 2]) -> f64 {
        let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let mut sizes = self.sizes.borrow_mut();
        if sizes.len() > CACHED * self.live {
            sizes.clear();
        }
        let h = *sizes
            .entry(mid.map(f64::to_bits))
            .or_insert_with(|| self.size.at(mid));
        let d = [b[0] - a[0], b[1] - a[1]];
        (d[0] * d[0] + d[1] * d[1]).sqrt() / h
    }

    pub(super) fn edge_score(&self, a: [f64; 2], b: [f64; 2]) -> f64 {
        ratio_score(self.ratio(a, b))
    }

    pub(super) fn score_of(&self, t: [u32; 3]) -> f64 {
        triangle_score(t.map(|v| self.point(v))).unwrap_or(f64::NEG_INFINITY)
    }

    pub(super) fn edge_frozen(&self, a: u32, b: u32) -> bool {
        self.frozen_edges
            .binary_search(&[a.min(b), a.max(b)])
            .is_ok()
    }

    /// The neighbours of `v`, sorted.
    pub(super) fn neighbours(&self, v: u32) -> Vec<u32> {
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
    pub(super) fn vertex_score(&self, v: u32) -> f64 {
        self.star_score(v, &self.neighbours(v))
    }

    /// [`Work::vertex_score`] of `v`, whose neighbours are `neighbours`.
    pub(super) fn star_score(&self, v: u32, neighbours: &[u32]) -> f64 {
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
    pub(super) fn shared(&self, a: u32, b: u32) -> Vec<usize> {
        self.of[a as usize]
            .iter()
            .copied()
            .filter(|&t| self.triangles[t].contains(&b))
            .collect()
    }

    /// The two triangles of the edge `a`, `b`, the first with `a -> b` counterclockwise, and
    /// their third vertices (left of `a -> b`, then right of it); `None` unless the edge has two
    /// triangles.
    pub(super) fn quad(&self, a: u32, b: u32) -> Option<([usize; 2], [u32; 2])> {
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
    pub(super) fn edges(&self) -> Vec<[u32; 2]> {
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
    pub(super) fn push_triangle(&mut self, p: [u32; 3], tag: u16) -> usize {
        let t = self.triangles.len();
        self.triangles.push(p);
        self.tags.push(tag);
        self.alive.push(true);
        for v in p {
            insert(&mut self.of[v as usize], t);
        }
        t
    }

    /// The centroid of the vertices `of`.
    pub(super) fn centroid(&self, of: &[u32]) -> [f64; 2] {
        let k = of.len() as f64;
        of.iter().fold([0.0, 0.0], |c, &w| {
            let p = self.point(w);
            [c[0] + p[0] / k, c[1] + p[1] / k]
        })
    }

    /// The worst score and the mean SICN of the triangles of `v` with `v` at `y`.
    pub(super) fn triangles_at(&self, v: u32, y: [f64; 2]) -> (f64, f64) {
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
}
