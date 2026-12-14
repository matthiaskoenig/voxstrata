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

use super::{BOX, P3, Work};
use crate::MesherError;

/// The peak memory of [`stuff_volume`](super::stuff_volume) per lattice point (bytes), measured
/// on hu-gpu on a box the domain fills (h 1 um) and on the lobule; the first pass's lattice, its
/// labels and its output are the largest part.
///
/// - Natively (release build, `VmHWM`, the slope between two lattices): 860 on the box (1.0e6
///   and 3.1e6 points, 816 and 2519 MiB) and 859 on the lobule (1.0e6 and 3.1e6 points, 840 and
///   2568 MiB).
/// - In wasm32 (release build under Node, `memory.size` at the end, which is the peak since a
///   linear memory never shrinks and keeps every reserved capacity): 1064 at 3.59e6 points
///   (3641 MiB), 1092 at 3.00e6 (3126 MiB), 1101 at 2.85e6 (2989 MiB), 1088 at 1.0e6
///   (1043 MiB); 1150, the largest with a margin of 4 %.
#[cfg(target_pointer_width = "64")]
pub(super) const BYTES_PER_POINT: f64 = 860.0;
#[cfg(not(target_pointer_width = "64"))]
pub(super) const BYTES_PER_POINT: f64 = 1150.0;

/// The peak memory a lattice may take (bytes): 8.6 GB natively; in the browser build (wasm32, at
/// most 4 GiB of memory for everything) 3 GiB, so that a finer lattice is refused rather than
/// ending the module out of memory. The wasm32 figures come from a standalone wasip1 command
/// module which does nothing but stuff; the remaining 1 GiB is assumed to cover what the browser
/// build holds besides (the scene, PETSc, the thread stacks) until its integration sets a cap
/// for the whole pipeline. The cap covers the stuffing alone: the DMPlex of the mesh and the
/// solver after it need memory of their own, so a lattice near the cap can still run the browser
/// build out of memory later in the run (`docs/methods/meshing.md`).
#[cfg(target_pointer_width = "64")]
const PEAK_BYTES: f64 = 8.6e9;
#[cfg(not(target_pointer_width = "64"))]
const PEAK_BYTES: f64 = 3.0 * 1024.0 * 1024.0 * 1024.0;

/// The most points of a lattice, `PEAK_BYTES / BYTES_PER_POINT`: 1e7 natively, 2.8e6 in the
/// browser build. A finer lattice is an error of [`Lattice::new`]
/// ([`MesherError::InvalidDomain`]), and
/// [`StuffOptions::for_domain`](super::StuffOptions::for_domain) takes the finest spacing within
/// it. Temporary: the sparse, block-wise lattice of phase 5 of our own mesher holds only the
/// cells near the domain and replaces this cap.
pub(super) const MAX_LATTICE_POINTS: f64 = PEAK_BYTES / BYTES_PER_POINT;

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

/// The points of the lattice of the spacing `h` (from [`spacing`]) with `layers` layers over the
/// box `bounds`.
pub(super) fn count(bounds: [P3; 2], h: f64, layers: f64) -> f64 {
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

/// Whether the lattice of one layer more than the one of the spacing `h` over `bounds` (whose
/// height `h` divides) would have more than [`MAX_LATTICE_POINTS`] points: whether the cap holds
/// the spacing back.
pub(super) fn at_cap(bounds: [P3; 2], h: f64) -> bool {
    let height = bounds[1][2] - bounds[0][2];
    let finer = (height / h).round() + 1.0;
    count(bounds, height / finer, finer) > MAX_LATTICE_POINTS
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
                "a stuffing lattice of spacing {h} um over the bounds {bounds:?} has {points:.3e} \
                 points, more than {MAX_LATTICE_POINTS:.3e}"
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
        let labels = (tets.iter())
            .map(|t| {
                let c = t.map(|v| coords[v as usize]);
                std::array::from_fn(|i| {
                    let mut others = (0..4).filter(|&j| j != i).map(|j| c[j]);
                    let f = [0; 3].map(|_| others.next().unwrap());
                    if self.on_boundary(f) { BOX } else { 0 }
                })
            })
            .collect();
        Work {
            x: coords.iter().map(|&c| self.position(c)).collect(),
            lattice: coords.into_iter().map(Some).collect(),
            tets,
            labels,
        }
    }

    /// Whether the face of a tetrahedron with the vertices `f` (doubled coordinates) belongs to
    /// no other tetrahedron of the lattice. A face of two centres and a corner lies between two
    /// of the four tetrahedra around the black edge of the centres, always both there. A face of
    /// a centre `c` and two corners, the ends of a cube edge, belongs to the two tetrahedra around
    /// the black edges from `c` to its neighbours across the two faces of its cube through that
    /// edge: the face is on the boundary if one of those centres is outside the lattice.
    fn on_boundary(&self, f: [[i64; 3]; 3]) -> bool {
        let centre = |q: &[i64; 3]| q[0] & 1 == 1;
        if f.iter().filter(|q| centre(q)).count() != 1 {
            return false;
        }
        let c = *f.iter().find(|q| centre(q)).unwrap();
        let mut corners = f.iter().filter(|q| !centre(q));
        let (k1, k2) = (*corners.next().unwrap(), *corners.next().unwrap());
        (0..3).filter(|&a| k1[a] == k2[a]).any(|a| {
            let mut neighbour = c;
            neighbour[a] += 2 * (k1[a] - c[a]);
            self.id(neighbour).is_none()
        })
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
