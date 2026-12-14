//! Isosurface stuffing (Labelle and Shewchuk, "Isosurface stuffing: fast tetrahedral meshes with
//! good dihedral angles", SIGGRAPH 2007) of a [`VolumeDomain`]: our own volume mesher beside the
//! Mmg path of [`generate_volume`](crate::generate_volume), the same domain in and the same
//! tagged [`TetMesh`] out.
//!
//! [`stuff_volume`] starts from a uniform body-centred cubic lattice of spacing `h` over the box
//! (`lattice`), whose corner layers lie exactly on the planes `z = lo` and `z = hi`, and cuts it
//! with one pass per surface in the order of `generate_volume`: the planes, then each level set
//! (`pass`). A pass
//!
//! 1. finds the cut points of its function on the edges whose ends have opposite signs (`cut`):
//!    in closed form for the planes, by the Illinois method for a level set;
//! 2. warps the vertices too near a cut point onto it, by the paper's thresholds; a vertex on
//!    the surfaces of the earlier passes moves only along an edge on all of them, so that it
//!    stays on them, and one held that way moves to the crease of its surfaces and this one, or
//!    absorbs the cut point where it is (`crease`);
//! 3. fills each tetrahedron the surface cuts with the part on its positive side (`stencil`):
//!    the paper's stencils, rebuilt from the clipped faces, a Steiner point the last resort.
//!
//! Each face carries the label bit of the pass which made it, so a later pass knows which
//! surfaces a vertex and an edge lie on. Cutting one surface after the other keeps the crease
//! where two surfaces meet sharp, as Mmg's sequential cuts do; one pass of their minimum (the
//! paper's algorithm) chamfers every crease by O(h) and leaves faces on no surface, which the
//! strict tagging refuses. The result is tagged by the same `tag_faces` as Mmg's, with the same
//! tolerances, and refused in more than one piece as there.
//!
//! The lattice is uniform: [`StuffOptions::for_domain`] takes the spacing meant to meet the
//! domain's surface accuracy at its smallest size (by an estimate, which
//! [`StuffReport::accuracy_met`] checks on the mesh), so the interior is as fine as the walls.
//! Grading (phase 4 of our own mesher) replaces it.
//!
//! Determinism: no hash map or set and no randomness; the edges, cut points and faces are sorted
//! vectors, every loop runs in index order, and the decisions use exact `robust::orient3d` and
//! the `libm` crate, never the platform's transcendental functions. The same domain gives the
//! same mesh bit for bit on one target, and in the native and the browser build alike.

mod crease;
mod cut;
mod lattice;
mod pass;
mod stencil;
#[cfg(test)]
mod tests;

use std::time::Instant;

use crate::tetra::{canonical_tetrahedron, centroid, dihedral_angles, volume6};
use crate::volume::{refuse_pieces, tag_faces};
use crate::{MesherError, TetMesh, TetQuality, VolumeDomain};
use cut::{CutFunction, CutMethod};
use lattice::Lattice;
use pass::{Pass, stuff_pass};

type P3 = [f64; 3];

/// An estimate of the face error of the stuffing over the chord error `h^2 / (8 r)` of the
/// lattice spacing `h` on a surface of radius `r`, from the lobule meshes of the isosurface
/// stuffing spike (2026-12-13): the largest `|f|` at the centroid and the edge midpoints of every
/// boundary face, `f` the domain's smallest level set and plane distance, against
/// `hausdorff_um = s^2 / (8 r)` at the wall size `s` (the lobule domain sets it so with `r` the
/// larger vessel radius). The spike measured 1.28 on the scene `tiny` at `h = 10` (`s = 16`),
/// 1.78 and 1.99 on `lobule` at `h = 15.8` and 20 (`s = 20`), 2.25 and 2.26 on `lobules7` at the
/// same spacings, and 2.5 to 2.6 at `h = 25`. It is not a bound: on `lobules7` at the spacing
/// 13.04 um which [`StuffOptions::for_domain`] takes from it, the factor is 2.9 (a face error of
/// 2.08 um against the `hausdorff_um` of 1.67 um; `docs/results/2026-12-14-own-mesher-3d-core.md`),
/// while on `lobule` at the same spacing the face error of 1.43 um meets it.
/// [`StuffReport::accuracy_met`] says for each mesh whether the estimate held.
const FACE_ERROR_OVER_CHORD: f64 = 2.3;

/// The label bits of a face: one per surface it was cut by (see [`Work::labels`]).
type Label = u64;

/// The label bit of the faces on the planes; level set `k` has `PLANES << (k + 1)`.
const PLANES: Label = 1;

/// The label bit of the faces on the sides of the lattice.
const BOX: Label = 1 << (Label::BITS - 1);

/// The most level sets: one label bit each, between [`PLANES`] and [`BOX`] in the bits of a
/// [`Label`].
const MAX_LEVEL_SETS: usize = Label::BITS as usize - 2;

/// The parameters of [`stuff_volume`].
#[derive(Clone, Debug, PartialEq)]
pub struct StuffOptions {
    /// The target spacing of the lattice, the edge of its cubes (um). The lattice takes the
    /// largest spacing at most this which divides the height of the box.
    pub h_um: f64,
    /// How the cut points of a level set are found: the Illinois method, or bisection alone for
    /// the test which compares them.
    pub(crate) level_set_cuts: CutMethod,
}

impl StuffOptions {
    /// The lattice of the target spacing `h_um`.
    pub fn new(h_um: f64) -> StuffOptions {
        StuffOptions {
            h_um,
            level_set_cuts: CutMethod::Illinois,
        }
    }

    /// The spacing meant to meet the surface accuracy of `domain`, a face error at most its
    /// `hausdorff_um` (the bound of Mmg's cut), by an estimate which does not always hold.
    ///
    /// The stuffing's boundary vertices lie on the zero set, so its face error is the chord
    /// error of its boundary faces, estimated at 2.3 times `h^2 / (8 r)` for the spacing `h` on a
    /// surface of radius `r` ([`FACE_ERROR_OVER_CHORD`], from the spike's lobule meshes). A
    /// domain sets `hausdorff_um` as Mmg's chord bound `s^2 / (8 r)` at the size `s` of its walls
    /// (the lobule and the vessel domains both do). By the estimate the face error is at most
    /// that for `h <= s / sqrt(2.3)`, about `0.66 s`, whatever `r` is: the spacing is the
    /// smallest size of the size field over the lattice divided by `sqrt(2.3)`. Where the factor
    /// is larger the accuracy is not met (on `lobules7` it is 2.9);
    /// [`StuffReport::accuracy_met`] says so, from the face error measured on the mesh. Meeting
    /// it everywhere is grading's work (phase 4).
    ///
    /// The smallest size is the minimum of `domain.size` at the corners of the lattice inside
    /// the box, at the spacing being chosen: starting from one cell over the box, the spacing
    /// follows the smallest size the lattice sees until it no longer shrinks, so a trough of the
    /// size field narrower than the lattice resolves is not seen. Sizes which are not finite and
    /// positive are left out. Where that spacing would give a lattice of more than the most
    /// points `stuff_volume` takes, it is the finest within them, and the accuracy may not be
    /// met either.
    ///
    /// Phase 4 of our own mesher replaces this with grading.
    ///
    /// Errors: [`MesherError::InvalidDomain`] for a domain whose parameters do not fit (as
    /// [`stuff_volume`] checks them), its box among them, or a box too small to hold a lattice.
    pub fn for_domain(domain: &VolumeDomain) -> Result<StuffOptions, MesherError> {
        domain.check()?;
        let [lo, hi] = domain.bounds;
        let largest = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max);
        // The finest spacing within the most points: from the cube root of the volume per point
        // (two per cube), widened until the lattice with its margins fits.
        let volume: f64 = (0..3).map(|a| hi[a] - lo[a]).product();
        let mut finest = libm::cbrt(2.0 * volume / lattice::MAX_LATTICE_POINTS);
        if !(finest.is_finite() && finest > 0.0) {
            return Err(MesherError::InvalidDomain(format!(
                "the box {:?} holds no stuffing lattice: its volume {volume:e} um^3 gives the \
                 spacing {finest:e} um",
                domain.bounds
            )));
        }
        while lattice::points(domain.bounds, finest) > lattice::MAX_LATTICE_POINTS {
            finest *= 1.01;
        }
        let mut h = largest;
        loop {
            let next = (smallest_size(domain, h) / FACE_ERROR_OVER_CHORD.sqrt()).max(finest);
            if next.is_nan() || next >= h {
                break;
            }
            h = next;
        }
        Ok(StuffOptions::new(h))
    }
}

/// The smallest finite positive size of `domain` at the corners of the lattice of the target
/// spacing `h_target` inside its box (infinity if none).
fn smallest_size(domain: &VolumeDomain, h_target: f64) -> f64 {
    let [lo, hi] = domain.bounds;
    let (h, _) = lattice::spacing(hi[2] - lo[2], h_target);
    let steps = |a: usize| ((hi[a] - lo[a]) / h).floor() as u64;
    let mut smallest = f64::INFINITY;
    for k in 0..=steps(2) {
        for j in 0..=steps(1) {
            for i in 0..=steps(0) {
                let x = [i, j, k].map(|n| n as f64 * h);
                let s = (domain.size)([lo[0] + x[0], lo[1] + x[1], lo[2] + x[2]]);
                if s.is_finite() && s > 0.0 && s < smallest {
                    smallest = s;
                }
            }
        }
    }
    smallest
}

/// What [`stuff_volume`] did: the counts of each part of the algorithm and the seconds of each
/// step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StuffReport {
    /// The spacing of the lattice (um).
    pub h_um: f64,
    /// The points of the lattice: the corners and the centres of its cubes, over the box of the
    /// domain and one cell beyond it on every side.
    pub lattice_points: usize,
    /// The cut points of all passes.
    pub cut_points: usize,
    /// The evaluations of the level sets for the cut points.
    pub level_set_evaluations: usize,
    /// The cut points of a level set whose zero the Illinois method had not bracketed to `2^-35`
    /// of the edge when the most evaluations of a cut point (60) ran out; their bisection, from
    /// the wider bracket, still gives bisection's cut point bit for bit.
    pub unbracketed_cuts: usize,
    /// The vertices moved onto a cut point.
    pub warped: usize,
    /// The vertices violated by a cut point which they may not move to (off the surfaces they
    /// lie on), left where they are.
    pub pinned: usize,
    /// Such vertices put on the surface where they are, the cut point near them absorbed.
    pub absorbed: usize,
    /// Such vertices moved to the crease of their surfaces and the one being cut.
    pub to_crease: usize,
    /// The vertices whose every warp would have inverted a tetrahedron the pass keeps; they are
    /// then treated as pinned.
    pub refused: usize,
    /// The Steiner points of the stencils.
    pub steiner: usize,
    /// The tetrahedra flat on a surface, dropped.
    pub flat: usize,
    /// The face error of the mesh (um): the largest `|f|` at the centroid and the edge midpoints
    /// of every boundary face, `f` the smallest of the level sets and the distances to the
    /// planes (as the isosurface stuffing spike measured it), the error Mmg's Hausdorff distance
    /// bounds.
    pub face_error_um: f64,
    /// The bound the face error is meant to meet: the smallest `hausdorff_um` of the level sets.
    pub hausdorff_um: f64,
    /// Whether the face error is at most `hausdorff_um`. It is not where the lattice is coarser
    /// than [`StuffOptions::for_domain`] would take, or where that spacing is held at the most
    /// points of a lattice; the log of the tagging says so too.
    pub accuracy_met: bool,
    /// Each step with its seconds.
    pub steps: Vec<(String, f64)>,
}

/// A tetrahedral mesh being stuffed: the vertices, the lattice coordinates of those which are
/// unmoved lattice points, the positively oriented tetrahedra and the labels of their faces.
struct Work {
    x: Vec<P3>,
    lattice: Vec<Option<[i64; 3]>>,
    tets: Vec<[u32; 4]>,
    /// Per tetrahedron, the label bits of the face opposite each vertex: the bit of the pass
    /// which cut it, [`BOX`] on the sides of the lattice, 0 inside the mesh.
    labels: Vec<[Label; 4]>,
}

/// The vertices of the face of `t` opposite its vertex `i`, ascending.
fn face_key(t: [u32; 4], i: usize) -> [u32; 3] {
    let mut f = [0u32; 3];
    let mut k = 0;
    for (j, &v) in t.iter().enumerate() {
        if j != i {
            f[k] = v;
            k += 1;
        }
    }
    f.sort_unstable();
    f
}

fn lerp(a: P3, b: P3, t: f64) -> P3 {
    [0, 1, 2].map(|i| a[i] + t * (b[i] - a[i]))
}

/// The distance of `a` and `b`, by a correctly rounded square root.
fn dist(a: P3, b: P3) -> f64 {
    let d = [0, 1, 2].map(|i| a[i] - b[i]);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// `robust::orient3d` of the tetrahedron `p`, exactly: negative for a positive volume.
fn orient(p: [P3; 4]) -> f64 {
    let c = |q: P3| robust::Coord3D {
        x: q[0],
        y: q[1],
        z: q[2],
    };
    robust::orient3d(c(p[0]), c(p[1]), c(p[2]), c(p[3]))
}

/// The smallest dihedral angle of the tetrahedron `p` (radians).
fn min_dihedral(p: [P3; 4]) -> f64 {
    dihedral_angles(p).into_iter().fold(f64::INFINITY, f64::min)
}

/// The face error of the boundary faces `faces` (see [`StuffReport::face_error_um`]).
fn face_error(domain: &VolumeDomain, vertices: &[P3], faces: &[[u32; 3]]) -> f64 {
    let [lo, hi] = domain.bounds;
    let f = |x: P3| {
        (domain.level_sets.iter())
            .fold((x[2] - lo[2]).min(hi[2] - x[2]), |v, l| v.min((l.value)(x)))
    };
    let mut worst: f64 = 0.0;
    for face in faces {
        let p = face.map(|v| vertices[v as usize]);
        let middle = |a: P3, b: P3| [0, 1, 2].map(|i| 0.5 * (a[i] + b[i]));
        for x in [
            centroid(p),
            middle(p[0], p[1]),
            middle(p[1], p[2]),
            middle(p[2], p[0]),
        ] {
            worst = worst.max(f(x).abs());
        }
    }
    worst
}

/// [`MesherError::InvalidDomain`] unless a level set is negative at each corner of the sides of
/// the lattice in x and y, so that the domain does not reach them (as `generate_volume` checks
/// its background grid). It looks at the corners only: two level sets which alternate in sign
/// along a side can leave both positive between them, which shows later as a face on no
/// surface ([`MesherError::UntaggedFace`]).
fn check_sides(domain: &VolumeDomain, lattice: &Lattice) -> Result<(), MesherError> {
    for id in 0..lattice.len() as u32 {
        let c = lattice.coords(id);
        if !lattice.on_side(c) {
            continue;
        }
        let x = lattice.position(c);
        if !(domain.level_sets.iter()).any(|l| (l.value)(x) < 0.0) {
            return Err(MesherError::InvalidDomain(format!(
                "no level set is negative at ({}, {}, {}) um on a side of the stuffing lattice: \
                 the bounds {:?} do not contain the domain",
                x[0], x[1], x[2], domain.bounds
            )));
        }
    }
    Ok(())
}

/// The tetrahedral mesh of `domain` by isosurface stuffing at the lattice spacing of `options`,
/// its quality, and what the stuffing did. `log` gets one line after each step (the lattice, the
/// planes, each level set, the tagging, the quality) with its counts and the seconds since the
/// start, as [`generate_volume`](crate::generate_volume)'s.
///
/// The mesh has the tags of `domain`, its tetrahedra the volume tag, its boundary faces the tags
/// of the surfaces they lie on, by the same rules and tolerances as `generate_volume`'s. Its
/// boundary vertices lie on the zero sets (to the cut points' `1e-13` of an edge), the planes
/// exactly. Its quality is measured, not enforced: the creases leave a few slivers which the 3D
/// improvement (phase 3 of our own mesher) is to remove.
///
/// Errors: [`MesherError::InvalidDomain`] for parameters which do not fit (see [`VolumeDomain`]), a
/// spacing which is not finite and positive, a lattice of more than the most points (1e7 natively,
/// 2.8e6 in the browser build), more than 62 level sets, a level set which is not negative on the
/// sides of the lattice, or a domain the stuffing leaves nothing of; [`MesherError::InvalidMesh`]
/// for a level set which is not finite at a vertex, or a tetrahedron which the stuffing inverts or
/// cannot fill; [`MesherError::UntaggedFace`] for a boundary face which no surface claims;
/// [`MesherError::Pieces`] for a mesh of more than one piece; [`MesherError::InvalidTag`] for a tag
/// which cannot become a DMPlex label.
pub fn stuff_volume(
    domain: &VolumeDomain,
    options: &StuffOptions,
    log: &mut dyn FnMut(&str),
) -> Result<(TetMesh, TetQuality, StuffReport), MesherError> {
    let started = Instant::now();
    let mut last = 0.0;
    let mut steps: Vec<(String, f64)> = Vec::new();
    let mut step = |what: &str, counts: String| {
        let now = started.elapsed().as_secs_f64();
        steps.push((what.to_string(), now - last));
        last = now;
        log(&format!("meshing: {what}: {counts} ({now:.1} s)"));
    };
    domain.check()?;
    if domain.level_sets.len() > MAX_LEVEL_SETS {
        return Err(MesherError::InvalidDomain(format!(
            "the stuffing takes at most {MAX_LEVEL_SETS} level sets, got {}",
            domain.level_sets.len()
        )));
    }
    let lattice = Lattice::new(domain.bounds, options.h_um)?;
    check_sides(domain, &lattice)?;
    let h = lattice.h;
    let mut report = StuffReport {
        h_um: h,
        lattice_points: lattice.len(),
        ..StuffReport::default()
    };
    let mut work = lattice.work();
    step(
        "lattice",
        format!(
            "{} points, {} tetrahedra, spacing {h:.3} um",
            report.lattice_points,
            work.tets.len()
        ),
    );

    let counts = |work: &Work, report: &StuffReport| {
        format!(
            "{} vertices, {} tetrahedra; {} cut points, {} warped, {} refused, {} to creases, \
             {} absorbed, {} pinned, {} Steiner points",
            work.x.len(),
            work.tets.len(),
            report.cut_points,
            report.warped,
            report.refused,
            report.to_crease,
            report.absorbed,
            report.pinned,
            report.steiner
        )
    };
    let [lo, hi] = domain.bounds;
    let planes = CutFunction::Planes {
        lo: lo[2],
        hi: hi[2],
    };
    let level_sets: Vec<CutFunction> = (domain.level_sets.iter())
        .map(|l| CutFunction::LevelSet(&*l.value))
        .collect();
    let mut previous: Vec<(Label, &CutFunction)> = Vec::with_capacity(level_sets.len() + 1);
    for (k, g) in std::iter::once(&planes).chain(&level_sets).enumerate() {
        let label = PLANES << k;
        let pass = Pass {
            g,
            label,
            previous: &previous,
            planes: [lo[2], hi[2]],
            h,
            method: options.level_set_cuts,
        };
        work = stuff_pass(work, &pass, &mut report)?;
        let what = if k == 0 {
            "planes".to_string()
        } else {
            format!("cut {k} of {}", level_sets.len())
        };
        step(&what, counts(&work, &report));
        previous.push((label, g));
    }

    let Work {
        x: vertices, tets, ..
    } = work;
    if tets.is_empty() {
        return Err(MesherError::InvalidDomain(
            "the stuffing leaves nothing of the domain".to_string(),
        ));
    }
    let mut tetrahedra = Vec::with_capacity(tets.len());
    for t in tets {
        let t = canonical_tetrahedron(t);
        let p = t.map(|v| vertices[v as usize]);
        let v = volume6(p);
        if orient(p) >= 0.0 || v.is_nan() || v <= 0.0 {
            let c = centroid(p);
            return Err(MesherError::InvalidMesh(format!(
                "stuffing: the tetrahedron at ({}, {}, {}) um is not positively oriented \
                 (volume6 {v:e})",
                c[0], c[1], c[2]
            )));
        }
        tetrahedra.push(t);
    }
    let (faces, face_tags) = tag_faces(domain, &vertices, &tetrahedra)?;
    report.face_error_um = face_error(domain, &vertices, &faces);
    report.hausdorff_um = (domain.level_sets.iter())
        .map(|l| l.hausdorff_um)
        .fold(f64::INFINITY, f64::min);
    report.accuracy_met = report.face_error_um <= report.hausdorff_um;
    // Whether a spacing a step finer (by a layer of the height) would exceed the most points.
    let at_cap = lattice::at_cap(domain.bounds, h);
    step(
        "tagged",
        format!(
            "{} boundary faces on {} surfaces; face error {:.3} um against the hausdorff_um \
             {:.3} um{}",
            faces.len(),
            domain.all_surfaces().count(),
            report.face_error_um,
            report.hausdorff_um,
            if report.accuracy_met {
                ""
            } else if at_cap {
                " (not met: the lattice is at the most points, and a finer one is refused)"
            } else {
                " (not met at this spacing; the error falls with its square, and \
                 StuffOptions::for_domain picks the spacing for the domain's sizes)"
            }
        ),
    );
    let mesh = TetMesh {
        tags: domain.tags.clone(),
        vertices,
        tetrahedron_tags: vec![domain.volume_tag; tetrahedra.len()],
        tetrahedra,
        faces,
        face_tags,
        cell_fields: Vec::new(),
    };
    let quality = mesh.quality(Some(domain))?;
    step(
        "quality",
        format!(
            "{} tetrahedra measured, dihedral {:.2} to {:.2} deg",
            quality.tetrahedra, quality.min_dihedral_deg, quality.max_dihedral_deg
        ),
    );
    refuse_pieces(&mesh, &quality)?;
    report.steps = steps;
    Ok((mesh, quality, report))
}
