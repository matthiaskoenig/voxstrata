//! The stencils: the tetrahedra which fill the part of a cut tetrahedron on the positive side of
//! the surface.
//!
//! The paper tabulates them, 12 stencils up to symmetry for the BCC lattice (Labelle and
//! Shewchuk 2007, section 3 and figure 4). Here the part on the positive side, a polytope of at
//! most six vertices, is built from its faces instead, which also covers the meshes of the later
//! passes, no longer a lattice:
//!
//! - each face of the tetrahedron is clipped to its positive side, a triangle or a
//!   quadrilateral. A quadrilateral is split by the paper's two rules where its three corners
//!   are unmoved lattice points: the diagonal at the cut point of the truncated black edge, else
//!   (the whole edge black) the Parity Rule; on any other face, the diagonal through the whole
//!   edge's end of the smaller index, which the neighbour across the face picks the same way;
//! - the surface polygon (a triangle or a quadrilateral, either diagonal) closes the polytope;
//! - the polytope is the cone from one of its vertices over the faces not through it: of the
//!   vertices which every such face sees from inside (exact `orient3d`), the one of the largest
//!   smallest dihedral angle. On the lattice this gives the paper's stencils, each of them such
//!   a cone. A polytope with no such vertex gets a Steiner point at the centroid of its vertices
//!   (counted), the last resort.
//!
//! Every tetrahedron gets the label bits of the polytope's faces among its own: the clipped
//! faces keep the labels of the faces they came from, the surface polygon gets the pass's.

use super::cut::Cut;
use super::lattice::black;
use super::{Label, P3, face_key, min_dihedral, orient};
use crate::MesherError;
use crate::tetra::centroid;

/// The vertices of a pass's output: those of its mesh, then the cut points (`count + index`),
/// then the Steiner points.
pub(super) struct Points<'a> {
    pub(super) x: &'a [P3],
    pub(super) cuts: &'a [Cut],
    pub(super) steiner: Vec<P3>,
}

impl Points<'_> {
    pub(super) fn at(&self, id: u32) -> P3 {
        let id = id as usize;
        let (nl, nc) = (self.x.len(), self.cuts.len());
        if id < nl {
            self.x[id]
        } else if id < nl + nc {
            self.cuts[id - nl].x
        } else {
            self.steiner[id - nl - nc]
        }
    }
}

/// Whether the triangle `a b c`, wound counterclockwise from outside, sees `d` from inside,
/// exactly.
fn inner(points: &Points, [a, b, c]: [u32; 3], d: P3) -> bool {
    orient([points.at(a), points.at(b), points.at(c), d]) > 0.0
}

/// The tetrahedra of a pass's output with the label bits of their faces, apart, so that the
/// tetrahedra can be renumbered in place.
#[derive(Default)]
pub(super) struct Output {
    pub(super) tets: Vec<[u32; 4]>,
    pub(super) labels: Vec<[Label; 4]>,
}

impl Output {
    pub(super) fn with_capacity(n: usize) -> Output {
        Output {
            tets: Vec::with_capacity(n),
            labels: Vec::with_capacity(n),
        }
    }

    pub(super) fn push(&mut self, t: [u32; 4], l: [Label; 4]) {
        self.tets.push(t);
        self.labels.push(l);
    }
}

/// Fills the tetrahedron `t` (positively oriented, with the signs `s`, a positive and a negative
/// vertex at least, the labels `l`) with the stencil of its positive part (see the module), the
/// surface faces labelled `label`; `pristine` the lattice coordinates of the unmoved lattice
/// points.
#[allow(clippy::too_many_arguments)]
pub(super) fn stencil(
    t: [u32; 4],
    s: [i8; 4],
    l: [Label; 4],
    label: Label,
    pristine: &[Option<[i64; 3]>],
    points: &mut Points,
    out: &mut Output,
    steiner: &mut usize,
) -> Result<(), MesherError> {
    let nl = points.x.len() as u32;
    let cuts = points.cuts;
    // The labels of the faces, in the order of `faces` below (opposite t3, t2, t1, t0).
    let face_labels = [l[3], l[2], l[1], l[0]];
    let mut labelled: Vec<([u32; 3], Label)> = Vec::new();
    let sign_of = |v: u32| s[t.iter().position(|&x| x == v).unwrap()];
    let cut = |a: u32, b: u32| -> u32 {
        let key = (a.min(b), a.max(b));
        let i = (cuts.binary_search_by_key(&key, |c| c.key))
            .expect("a cut point on an edge of opposite signs");
        debug_assert!(cuts[i].alive);
        nl + i as u32
    };
    // The faces wound counterclockwise from outside.
    let faces = [
        [t[0], t[2], t[1]],
        [t[0], t[1], t[3]],
        [t[0], t[3], t[2]],
        [t[1], t[2], t[3]],
    ];
    // Each clipped face: its polygon and its triangles.
    let mut polygons: Vec<Vec<u32>> = Vec::new();
    let mut triangles: Vec<Vec<[u32; 3]>> = Vec::new();
    for (&face, &face_label) in faces.iter().zip(&face_labels) {
        let mut polygon: Vec<u32> = Vec::new();
        for k in 0..3 {
            let (u, w) = (face[k], face[(k + 1) % 3]);
            let (su, sw) = (sign_of(u), sign_of(w));
            if su >= 0 {
                polygon.push(u);
            }
            if su * sw < 0 {
                polygon.push(cut(u, w));
            }
        }
        if polygon.len() < 3 {
            continue;
        }
        let tris = if polygon.len() == 3 {
            vec![[polygon[0], polygon[1], polygon[2]]]
        } else {
            // A quadrilateral: two positive vertices a, b (the whole edge) and a negative x.
            let x = *face.iter().find(|&&v| sign_of(v) < 0).unwrap();
            let (a, b) = {
                let mut ab = face.iter().filter(|&&v| sign_of(v) > 0).copied();
                (ab.next().unwrap(), ab.next().unwrap())
            };
            let (c, d) = (cut(b, x), cut(a, x));
            // The diagonal: a-c or b-d.
            let ac = match (
                pristine[a as usize],
                pristine[b as usize],
                pristine[x as usize],
            ) {
                (Some(ca), Some(cb), Some(cx)) => {
                    if black(ca, cb) {
                        // The Parity Rule.
                        let count = (0..3)
                            .filter(|&i| {
                                if ca[i] == cb[i] {
                                    cx[i] < cb[i]
                                } else {
                                    ca[i] > cb[i]
                                }
                            })
                            .count();
                        let corner = ca[0] & 1 == 0;
                        (count % 2 == 1) == corner
                    } else {
                        // The black edge is a-x or b-x: the diagonal at its cut point.
                        black(cb, cx)
                    }
                }
                _ => a < b,
            };
            let (p, q) = if ac { (a, c) } else { (b, d) };
            let i = polygon.iter().position(|&v| v == p).unwrap();
            let rot: Vec<u32> = (0..4).map(|k| polygon[(i + k) % 4]).collect();
            debug_assert_eq!(rot[2], q);
            vec![[rot[0], rot[1], rot[2]], [rot[0], rot[2], rot[3]]]
        };
        for tri in &tris {
            let mut k = *tri;
            k.sort_unstable();
            labelled.push((k, face_label));
        }
        polygons.push(polygon);
        triangles.push(tris);
    }
    // The surface polygon: the reverses of the polygon edges without a partner.
    let mut edges: Vec<(u32, u32)> = Vec::new();
    for p in &polygons {
        for k in 0..p.len() {
            edges.push((p[k], p[(k + 1) % p.len()]));
        }
    }
    let mut surface_edges: Vec<(u32, u32)> = (edges.iter())
        .filter(|&&(a, b)| !edges.contains(&(b, a)))
        .map(|&(a, b)| (b, a))
        .collect();
    surface_edges.sort_unstable();
    let mut surface: Vec<u32> = Vec::new();
    if let Some(&(first, _)) = surface_edges.first() {
        let mut at = first;
        loop {
            surface.push(at);
            let Some(&(_, next)) = surface_edges.iter().find(|e| e.0 == at) else {
                break;
            };
            at = next;
            if at == first || surface.len() > 8 {
                break;
            }
        }
    }
    if surface.len() != surface_edges.len() || !(3..=4).contains(&surface.len()) {
        let c = centroid(t.map(|v| points.at(v)));
        return Err(MesherError::InvalidMesh(format!(
            "stuffing: the surface through the tetrahedron at ({}, {}, {}) um is a polygon of {} \
             vertices from {} edges (signs {s:?})",
            c[0],
            c[1],
            c[2],
            surface.len(),
            surface_edges.len()
        )));
    }
    let surface_options: Vec<Vec<[u32; 3]>> = if surface.len() == 3 {
        vec![vec![[surface[0], surface[1], surface[2]]]]
    } else {
        let q = &surface;
        vec![
            vec![[q[0], q[1], q[2]], [q[0], q[2], q[3]]],
            vec![[q[1], q[2], q[3]], [q[1], q[3], q[0]]],
        ]
    };
    let mut vertices: Vec<u32> = polygons.iter().flatten().copied().collect();
    vertices.sort_unstable();
    vertices.dedup();

    // The cone of the best vertex: of the largest smallest dihedral angle, of equal ones the
    // first (in vertex order, then surface option).
    let mut best: Option<(f64, Vec<[u32; 4]>, usize)> = None;
    for &v in &vertices {
        let pv = points.at(v);
        for (o, option) in surface_options.iter().enumerate() {
            let all = (polygons.iter().zip(&triangles))
                .map(|(p, t)| (p.as_slice(), t.as_slice()))
                .chain(std::iter::once((surface.as_slice(), option.as_slice())));
            let mut cone: Vec<[u32; 4]> = Vec::new();
            let mut valid = true;
            'faces: for (polygon, tris) in all {
                let on = polygon.contains(&v);
                for tri in tris {
                    if tri.contains(&v) {
                        continue;
                    }
                    if on || !inner(points, *tri, pv) {
                        valid = false;
                        break 'faces;
                    }
                    cone.push([tri[0], tri[2], tri[1], v]);
                }
            }
            if !valid {
                continue;
            }
            let score = (cone.iter())
                .map(|c| min_dihedral(c.map(|x| points.at(x))))
                .fold(f64::INFINITY, f64::min);
            if best.as_ref().is_none_or(|(b, _, _)| score > *b) {
                best = Some((score, cone, o));
            }
        }
    }
    // The labels of a new tetrahedron: those of the polytope's faces among its faces.
    let label_of = |t: [u32; 4], labelled: &[([u32; 3], Label)]| {
        [0, 1, 2, 3].map(|i| {
            let f = face_key(t, i);
            (labelled.iter())
                .find(|(k, _)| *k == f)
                .map_or(0, |&(_, l)| l)
        })
    };
    let surface_triangles = |option: &[[u32; 3]]| -> Vec<([u32; 3], Label)> {
        (option.iter())
            .map(|tri| {
                let mut k = *tri;
                k.sort_unstable();
                (k, label)
            })
            .collect()
    };
    match best {
        Some((_, cone, option)) => {
            labelled.extend(surface_triangles(&surface_options[option]));
            for c in cone {
                out.push(c, label_of(c, &labelled));
            }
        }
        None => {
            // A Steiner point at the centroid of the vertices.
            let mut c = [0.0; 3];
            for &v in &vertices {
                let p = points.at(v);
                (0..3).for_each(|i| c[i] += p[i] / vertices.len() as f64);
            }
            let id = nl + cuts.len() as u32 + points.steiner.len() as u32;
            points.steiner.push(c);
            *steiner += 1;
            labelled.extend(surface_triangles(&surface_options[0]));
            let all = (triangles.iter().flatten()).chain(surface_options[0].iter());
            for tri in all {
                if !inner(points, *tri, c) {
                    return Err(MesherError::InvalidMesh(format!(
                        "stuffing: no cone fills the tetrahedron at ({}, {}, {}) um, not even \
                         from its centroid (signs {s:?})",
                        c[0], c[1], c[2]
                    )));
                }
                let t = [tri[0], tri[2], tri[1], id];
                out.push(t, label_of(t, &labelled));
            }
        }
    }
    Ok(())
}
