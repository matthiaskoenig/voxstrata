//! Creases: the surfaces a vertex and an edge lie on, and what becomes of a vertex which may not
//! warp onto the cut point that violates it.
//!
//! The paper warps a vertex onto any cut point closer than its threshold (Labelle and Shewchuk
//! 2007, section 3). With one pass per surface that would pull a vertex off the surfaces of the
//! earlier passes and chamfer the crease where two surfaces meet, so a vertex on earlier
//! surfaces (by the label bits of the boundary faces around it, [`Labels`]) warps only along an
//! edge which lies on all of them: a plane vertex stays on the plane, a crease vertex on the
//! crease. A vertex that only such a constraint holds back ("pinned") is, in this order:
//!
//! 1. moved to the crease, the nearest point on its surfaces and the surface of this pass (by
//!    alternating projections along the numerical gradients), if that point is within
//!    [`CREASE_REACH`] of the spacing and every tetrahedron around the vertex stays positively
//!    oriented (exact `orient3d`) with no dihedral angle below [`CREASE_FLOOR_DEG`];
//! 2. else, if the violating cut point lies closer than [`ABSORB`] of its edge, put on the
//!    surface of this pass where it is: its value becomes zero and the cut points on its edges
//!    go, which a cut point that close would otherwise leave as a sliver;
//! 3. else left where it is (counted as pinned).
//!
//! The constants are those the isosurface stuffing spike (2026-12-13) measured its lobule meshes
//! with: the floor keeps a move to the crease from making a sliver of its own, and an absorbed
//! cut point is one which would otherwise leave a tetrahedron of less than a tenth of its edge.

use lobules::vector::dot;

use super::cut::CutFunction;
use super::{Label, P3, dist, face_key, min_dihedral, orient};

/// A pinned vertex moves to the crease only if no dihedral angle around it falls below this
/// (degrees).
pub(super) const CREASE_FLOOR_DEG: f64 = 5.0;

/// A pinned vertex moves to the crease only if it lies within this fraction of the spacing.
pub(super) const CREASE_REACH: f64 = 0.5;

/// A pinned vertex whose violating cut point lies closer than this fraction of the edge absorbs
/// it.
pub(super) const ABSORB: f64 = 0.1;

/// The rounds of alternating projections onto the surfaces of a crease.
const PROJECTION_ROUNDS: usize = 200;

/// The projections stop when every surface's value is below this fraction of the spacing.
const PROJECTION_TOL: f64 = 1e-9;

/// The step of the central differences of the gradients, a fraction of the spacing.
const GRADIENT_STEP: f64 = 1e-5;

/// A squared gradient below this has no direction to project along.
const FLAT_GRADIENT: f64 = 1e-12;

/// The label bits of the boundary faces gathered at their vertices and edges: the surfaces of
/// the earlier passes each lies on.
pub(super) struct Labels {
    vertex: Vec<Label>,
    /// The edges of the boundary faces, ascending, with their label bits.
    edge: Vec<((u32, u32), Label)>,
}

impl Labels {
    /// The labels of the mesh of `count` vertices with the tetrahedra `tets` and their face
    /// labels; none (no constraint) unless `constrain`.
    pub(super) fn new(
        count: usize,
        tets: &[[u32; 4]],
        labels: &[[Label; 4]],
        constrain: bool,
    ) -> Labels {
        let mut vertex: Vec<Label> = vec![0; count];
        let mut edge: Vec<((u32, u32), Label)> = Vec::new();
        if !constrain {
            return Labels { vertex, edge };
        }
        for (t, l) in tets.iter().zip(labels) {
            for (i, &bits) in l.iter().enumerate() {
                if bits == 0 {
                    continue;
                }
                let f = face_key(*t, i);
                for k in 0..3 {
                    vertex[f[k] as usize] |= bits;
                    let (a, b) = (f[k], f[(k + 1) % 3]);
                    edge.push(((a.min(b), a.max(b)), bits));
                }
            }
        }
        edge.sort_unstable();
        let mut merged: Vec<((u32, u32), Label)> = Vec::with_capacity(edge.len());
        for (e, l) in edge {
            match merged.last_mut() {
                Some((last, bits)) if *last == e => *bits |= l,
                _ => merged.push((e, l)),
            }
        }
        Labels {
            vertex,
            edge: merged,
        }
    }

    /// The label bits of the vertex `q`.
    pub(super) fn of(&self, q: u32) -> Label {
        self.vertex[q as usize]
    }

    /// Whether the vertex `q` may warp along the edge `key`: the edge lies on every surface `q`
    /// lies on.
    pub(super) fn allows(&self, q: u32, key: (u32, u32)) -> bool {
        let need = self.vertex[q as usize];
        if need == 0 {
            return true;
        }
        let has = (self.edge.binary_search_by_key(&key, |&(e, _)| e)).map_or(0, |i| self.edge[i].1);
        has & need == need
    }
}

/// The tetrahedra around each vertex: those of vertex `v` are `list[start[v]..start[v + 1]]`,
/// in index order.
pub(super) fn adjacency(count: usize, tets: &[[u32; 4]]) -> (Vec<usize>, Vec<u32>) {
    let mut start = vec![0usize; count + 1];
    for t in tets {
        for &v in t {
            start[v as usize + 1] += 1;
        }
    }
    for i in 0..count {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut list = vec![0u32; start[count]];
    for (i, t) in tets.iter().enumerate() {
        for &v in t {
            list[fill[v as usize]] = i as u32;
            fill[v as usize] += 1;
        }
    }
    (start, list)
}

/// What becomes of a pinned vertex (see the module).
pub(super) enum Pinned {
    /// Moved to this point on the crease.
    ToCrease(P3),
    /// Put on the surface where it is.
    Absorbed,
    /// Left as it is.
    Held,
}

/// What becomes of the pinned vertex `q` at `x`, on the surfaces `on` (the earlier ones it lies
/// on, then this pass's), with the tetrahedra `star` around it (indices into `tets`, the
/// vertices at `position`), `absorbable` if its violating cut point lies closer than [`ABSORB`]
/// of the edge; `h` the spacing.
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve(
    q: u32,
    x: P3,
    on: &[&CutFunction],
    star: &[u32],
    tets: &[[u32; 4]],
    position: &[P3],
    absorbable: bool,
    h: f64,
) -> Pinned {
    if let Some(y) = project(on, x, h)
        && dist(x, y) <= CREASE_REACH * h
    {
        let floor = CREASE_FLOOR_DEG.to_radians();
        let fits = star.iter().all(|&i| {
            let p = tets[i as usize].map(|w| if w == q { y } else { position[w as usize] });
            orient(p) < 0.0 && min_dihedral(p) > floor
        });
        if fits {
            return Pinned::ToCrease(y);
        }
    }
    if absorbable {
        Pinned::Absorbed
    } else {
        Pinned::Held
    }
}

/// The point near `x` where every function of `on` is zero, by alternating projections along
/// their numerical gradients; `None` if they do not converge or a gradient vanishes.
fn project(on: &[&CutFunction], x: P3, h: f64) -> Option<P3> {
    let mut y = x;
    let e = GRADIENT_STEP * h;
    for _ in 0..PROJECTION_ROUNDS {
        let mut worst: f64 = 0.0;
        for f in on {
            let v = f.value(y);
            worst = worst.max(v.abs());
            let g = [0, 1, 2].map(|k| {
                let (mut a, mut b) = (y, y);
                a[k] += e;
                b[k] -= e;
                (f.value(a) - f.value(b)) / (2.0 * e)
            });
            let gg = dot(g, g);
            if gg < FLAT_GRADIENT {
                return None;
            }
            y = [0, 1, 2].map(|k| y[k] - v * g[k] / gg);
        }
        if worst < PROJECTION_TOL * h {
            return Some(y);
        }
    }
    None
}
