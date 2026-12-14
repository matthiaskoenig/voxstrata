//! The body-centred cubic (BCC) lattice the stuffing starts from (Labelle and Shewchuk 2007,
//! section 3): the corners of a uniform grid of cubes of edge `h` and the centres of the cubes.
//! Its tetrahedra are the four around each edge between two neighbouring centres, with the
//! corners of the square face between those centres: every tetrahedron has two "black" edges
//! (axis aligned, length `h`, between two corners or two centres) and four "red" ones (from a
//! centre to a corner, `sqrt(3) h / 2`).
//!
//! The lattice covers the box of the domain and one cell beyond it on every side. Its spacing is
//! the target spacing made to divide the height `H` of the box, `H / ceil(H / h_target)`, so that
//! two corner layers lie exactly on the planes `z = lo` and `z = hi` (their z is set to the
//! plane's, not computed): the planes are cut exactly, at the corners of those layers and at the
//! middles of the black edges between the centres on either side.
//!
//! The points are numbered in doubled integer coordinates, corners all even and centres all
//! odd: the corners first, x fastest, then the centres.

use super::{BOX, P3, Work, face_key};
use crate::MesherError;

/// The most points of a lattice: with its six tetrahedra per point and their labels about
/// 3 GB, as many as the Mmg path allows its background grid. A finer lattice is an error of
/// [`Lattice::new`], and [`StuffOptions::for_domain`](super::StuffOptions::for_domain) takes
/// the finest spacing within it.
pub(super) const MAX_LATTICE_POINTS: f64 = 1e7;

/// The BCC lattice over a box.
pub(super) struct Lattice {
    /// The cubes along x, y and z.
    n: [i64; 3],
    /// The lowest corner.
    lo: P3,
    /// The spacing (um).
    pub(super) h: f64,
    /// The doubled z coordinate of the two corner layers on the planes, with the planes' z.
    planes: [(i64, f64); 2],
}

/// The spacing of the lattice of the target spacing `h_target` over a box of height `height`:
/// the largest at most `h_target` which divides the height, and the number of layers.
pub(super) fn spacing(height: f64, h_target: f64) -> (f64, f64) {
    let layers = (height / h_target).ceil().max(1.0);
    (height / layers, layers)
}

/// The points of the lattice of the spacing `h` (from [`spacing`]) over the box `bounds`.
fn count(bounds: [P3; 2], h: f64, layers: f64) -> f64 {
    let [lo, hi] = bounds;
    let cells = |a: usize| ((hi[a] - lo[a]) / h).ceil() + 2.0;
    let n = [cells(0), cells(1), layers + 2.0];
    (n[0] + 1.0) * (n[1] + 1.0) * (n[2] + 1.0) + n[0] * n[1] * n[2]
}

/// The number of points of the lattice of the target spacing `h_target` over `bounds`.
pub(super) fn points(bounds: [P3; 2], h_target: f64) -> f64 {
    let [lo, hi] = bounds;
    let (h, layers) = spacing(hi[2] - lo[2], h_target);
    count(bounds, h, layers)
}

impl Lattice {
    /// The lattice of the target spacing `h_target` over the box `bounds`, one cell beyond it on
    /// every side. Errors ([`MesherError::InvalidDomain`]) for a spacing which is not finite and
    /// positive, and for a lattice of more than [`MAX_LATTICE_POINTS`] points.
    pub(super) fn new(bounds: [P3; 2], h_target: f64) -> Result<Lattice, MesherError> {
        if !(h_target.is_finite() && h_target > 0.0) {
            return Err(MesherError::InvalidDomain(format!(
                "the lattice spacing must be finite and > 0, got {h_target}"
            )));
        }
        let [lo, hi] = bounds;
        let (h, layers) = spacing(hi[2] - lo[2], h_target);
        let points = count(bounds, h, layers);
        if points > MAX_LATTICE_POINTS {
            return Err(MesherError::InvalidDomain(format!(
                "a stuffing lattice of spacing {h} um over the bounds {bounds:?} has {points:e} \
                 points, more than {MAX_LATTICE_POINTS:e}"
            )));
        }
        let cells = |a: usize| ((hi[a] - lo[a]) / h).ceil() as i64 + 2;
        let n = [cells(0), cells(1), layers as i64 + 2];
        Ok(Lattice {
            n,
            lo: [lo[0] - h, lo[1] - h, lo[2] - h],
            h,
            planes: [(2, lo[2]), (2 * (n[2] - 1), hi[2])],
        })
    }

    fn corners(&self) -> usize {
        ((self.n[0] + 1) * (self.n[1] + 1) * (self.n[2] + 1)) as usize
    }

    /// The number of points.
    pub(super) fn len(&self) -> usize {
        self.corners() + (self.n[0] * self.n[1] * self.n[2]) as usize
    }

    /// The index of the point of the doubled coordinates `c`, if it is one.
    pub(super) fn id(&self, c: [i64; 3]) -> Option<u32> {
        let even = c[0] & 1 == 0;
        if (0..3).any(|a| (c[a] & 1 == 0) != even || c[a] < 0 || c[a] > 2 * self.n[a]) {
            return None;
        }
        if even {
            let [i, j, k] = c.map(|v| v / 2);
            Some((i + (self.n[0] + 1) * (j + (self.n[1] + 1) * k)) as u32)
        } else {
            let [i, j, k] = c.map(|v| (v - 1) / 2);
            if (0..3).any(|a| [i, j, k][a] >= self.n[a]) {
                return None;
            }
            Some((self.corners() as i64 + i + self.n[0] * (j + self.n[1] * k)) as u32)
        }
    }

    /// The doubled coordinates of the point `id`.
    pub(super) fn coords(&self, id: u32) -> [i64; 3] {
        let id = i64::from(id);
        let nc = self.corners() as i64;
        if id < nc {
            let (nx, ny) = (self.n[0] + 1, self.n[1] + 1);
            [2 * (id % nx), 2 * ((id / nx) % ny), 2 * (id / (nx * ny))]
        } else {
            let id = id - nc;
            let (nx, ny) = (self.n[0], self.n[1]);
            [
                2 * (id % nx) + 1,
                2 * ((id / nx) % ny) + 1,
                2 * (id / (nx * ny)) + 1,
            ]
        }
    }

    /// The position of the point of the doubled coordinates `c` (um), on a plane exactly.
    pub(super) fn position(&self, c: [i64; 3]) -> P3 {
        let z = match self.planes.iter().find(|p| p.0 == c[2]) {
            Some(&(_, z)) => z,
            None => self.lo[2] + c[2] as f64 * 0.5 * self.h,
        };
        [
            self.lo[0] + c[0] as f64 * 0.5 * self.h,
            self.lo[1] + c[1] as f64 * 0.5 * self.h,
            z,
        ]
    }

    /// Whether the point of the doubled coordinates `c` lies on one of the four sides of the
    /// lattice in x and y.
    pub(super) fn on_side(&self, c: [i64; 3]) -> bool {
        c[0] == 0 || c[0] == 2 * self.n[0] || c[1] == 0 || c[1] == 2 * self.n[1]
    }

    /// The tetrahedra, positively oriented: around each black edge between two centres, in the
    /// order of the lower centre and the axis, the four with the edges of the face between them.
    fn tetrahedra(&self) -> Vec<[u32; 4]> {
        let mut out = Vec::with_capacity(12 * (self.len() - self.corners()));
        for centre in self.corners() as u32..self.len() as u32 {
            let c1 = self.coords(centre);
            for a in 0..3 {
                let mut c2 = c1;
                c2[a] += 2;
                let Some(second) = self.id(c2) else { continue };
                let (u, w) = ((a + 1) % 3, (a + 2) % 3);
                let ring = [(-1, -1), (1, -1), (1, 1), (-1, 1)].map(|(du, dw)| {
                    let mut q = c1;
                    q[a] += 1;
                    q[u] += du;
                    q[w] += dw;
                    self.id(q)
                        .expect("the corners of the face between two centres")
                });
                for m in 0..4 {
                    let mut t = [centre, second, ring[m], ring[(m + 1) % 4]];
                    if orientation(t.map(|v| self.coords(v))) < 0 {
                        t.swap(2, 3);
                    }
                    out.push(t);
                }
            }
        }
        out
    }

    /// The lattice as the mesh of the first pass: every point unmoved, the faces on the sides of
    /// the lattice (those of one tetrahedron) labelled [`BOX`].
    pub(super) fn work(&self) -> Work {
        let coords: Vec<[i64; 3]> = (0..self.len() as u32).map(|id| self.coords(id)).collect();
        let tets = self.tetrahedra();
        let mut faces: Vec<([u32; 3], usize, usize)> = Vec::with_capacity(4 * tets.len());
        for (k, t) in tets.iter().enumerate() {
            for i in 0..4 {
                faces.push((face_key(*t, i), k, i));
            }
        }
        faces.sort_unstable();
        let mut labels = vec![[0u32; 4]; tets.len()];
        for (j, f) in faces.iter().enumerate() {
            let alone = (j == 0 || faces[j - 1].0 != f.0)
                && (j + 1 == faces.len() || faces[j + 1].0 != f.0);
            if alone {
                labels[f.1][f.2] = BOX;
            }
        }
        Work {
            x: coords.iter().map(|&c| self.position(c)).collect(),
            lattice: coords.into_iter().map(Some).collect(),
            tets,
            labels,
        }
    }
}

/// The sign of the orientation of four lattice points (doubled coordinates), exactly: positive
/// for a positively oriented tetrahedron.
fn orientation(p: [[i64; 3]; 4]) -> i64 {
    let d = |i: usize| [0, 1, 2].map(|k| p[i][k] - p[0][k]);
    let (a, b, c) = (d(1), d(2), d(3));
    a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0])
}

/// Whether the lattice edge `a b` (doubled coordinates) is black (axis aligned).
pub(super) fn black(a: [i64; 3], b: [i64; 3]) -> bool {
    (0..3).any(|k| (a[k] - b[k]).abs() == 2)
}
