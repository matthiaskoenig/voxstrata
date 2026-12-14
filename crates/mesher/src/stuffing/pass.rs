//! One stuffing pass: a tetrahedral mesh cut by one function, the part on its positive side
//! kept (Labelle and Shewchuk 2007, section 3, on a mesh which after the first pass is no
//! longer the lattice).
//!
//! 1. The values of the function at the vertices, and the cut points on the edges whose ends
//!    have opposite signs (in the order of the edges; see `cut`).
//! 2. Warping, in vertex order: a vertex violated by a cut point on one of its edges (the cut
//!    point closer to it than [`ALPHA_LONG`] of the edge on a black lattice edge or any edge off
//!    the lattice, [`ALPHA_SHORT`] on a red lattice edge) moves onto the nearest such cut point
//!    which the constraint of the earlier surfaces allows and which inverts no tetrahedron
//!    around it that the pass keeps (exact `orient3d`; on the lattice the paper's thresholds
//!    never do, on the mesh of an earlier pass they can); its value becomes zero and the cut
//!    points on its edges go. A vertex the constraint or the orientation holds goes to
//!    `crease::resolve`.
//! 3. The stencils, tetrahedron by tetrahedron: one with no negative vertex is kept whole (one
//!    with every vertex on the surface only if its centroid is positive, and dropped if it is
//!    flat), one with a positive and a negative vertex is filled by `stencil`.
//! 4. The vertices used, in the order of their ids (the mesh's, the cut points', the Steiner
//!    points'), renumbered.
//!
//! The thresholds are the paper's parameters for the best guaranteed smallest dihedral angle
//! ("min dihedral, safe": 9.3 to 161.6 degrees on the lattice for a smooth surface the lattice
//! resolves), which the spike used throughout.

use super::crease::{self, Labels, Pinned};
use super::cut::{Cut, CutCounts, CutFunction, CutMethod};
use super::lattice::black;
use super::stencil::{Labelled, Points, stencil};
use super::{P3, StuffReport, Work, dist, orient};
use crate::MesherError;
use crate::tetra::centroid;

/// The violation threshold of a black lattice edge and of every edge off the lattice, a fraction
/// of the edge (the paper's `alpha_long`, just below its bound of 1/4).
const ALPHA_LONG: f64 = 0.24999;

/// The violation threshold of a red lattice edge (the paper's `alpha_short`).
const ALPHA_SHORT: f64 = 0.41189;

/// The parameters of one pass.
pub(super) struct Pass<'a> {
    /// The function to cut.
    pub(super) g: &'a CutFunction<'a>,
    /// The label bit of the faces this pass makes.
    pub(super) label: u32,
    /// The functions of the earlier passes with their label bits. With none (the first pass) the
    /// vertices are not constrained.
    pub(super) previous: &'a [(u32, &'a CutFunction<'a>)],
    /// The z of the planes of the box, onto which cut points very near them are put.
    pub(super) planes: [f64; 2],
    /// The spacing of the lattice.
    pub(super) h: f64,
    pub(super) method: CutMethod,
}

/// The edges of `tets` (vertices ascending), sorted, and the edges of each vertex: those of `v`
/// are `incident[start[v]..start[v + 1]]` (indices into the edges).
pub(super) fn edges(count: usize, tets: &[[u32; 4]]) -> (Vec<(u32, u32)>, Vec<usize>, Vec<u32>) {
    let mut edges: Vec<(u32, u32)> = Vec::with_capacity(6 * tets.len());
    for t in tets {
        for a in 0..4 {
            for b in a + 1..4 {
                edges.push((t[a].min(t[b]), t[a].max(t[b])));
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();
    let mut start = vec![0usize; count + 1];
    for &(a, b) in &edges {
        start[a as usize + 1] += 1;
        start[b as usize + 1] += 1;
    }
    for i in 0..count {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut incident = vec![0u32; start[count]];
    for (e, &(a, b)) in edges.iter().enumerate() {
        for v in [a, b] {
            incident[fill[v as usize]] = e as u32;
            fill[v as usize] += 1;
        }
    }
    (edges, start, incident)
}

/// Whether the vertex `q` at `y` (its value then zero) leaves every tetrahedron of `star`
/// which the pass keeps (one with a positive vertex, or with every vertex on the surface)
/// positively oriented, exactly.
fn keeps_star(
    q: u32,
    y: P3,
    star: &[u32],
    tets: &[[u32; 4]],
    position: &[P3],
    value: &[f64],
) -> bool {
    star.iter().all(|&i| {
        let t = tets[i as usize];
        let v = t.map(|w| if w == q { 0.0 } else { value[w as usize] });
        let dropped = v.iter().any(|&x| x < 0.0) && !v.iter().any(|&x| x > 0.0);
        dropped || orient(t.map(|w| if w == q { y } else { position[w as usize] })) < 0.0
    })
}

/// One stuffing pass of `work` (see the module).
pub(super) fn stuff_pass(
    work: Work,
    pass: &Pass,
    report: &mut StuffReport,
) -> Result<Work, MesherError> {
    let Work {
        x: mut position,
        lattice: mut pristine,
        tets,
        labels,
    } = work;
    let count = position.len();
    let mut used = vec![false; count];
    for t in &tets {
        for &v in t {
            used[v as usize] = true;
        }
    }
    let g = pass.g;
    let mut value: Vec<f64> = (0..count)
        .map(|v| {
            if used[v] {
                g.value(position[v])
            } else {
                f64::NAN
            }
        })
        .collect();
    if let Some(bad) = (0..count).find(|&v| used[v] && !value[v].is_finite()) {
        let x = position[bad];
        return Err(MesherError::InvalidMesh(format!(
            "a level set is not finite at ({}, {}, {}) um",
            x[0], x[1], x[2]
        )));
    }
    let (edges, start, incident) = edges(count, &tets);
    let incident_of = |q: u32| &incident[start[q as usize]..start[q as usize + 1]];
    let (tet_start, tets_of) = crease::adjacency(count, &tets);
    let labels_at = Labels::new(count, &tets, &labels, !pass.previous.is_empty());

    // The cut points, in edge order.
    let mut counts = CutCounts::default();
    let opposite = |a: f64, b: f64| (a > 0.0 && b < 0.0) || (a < 0.0 && b > 0.0);
    let mut cuts: Vec<Cut> = Vec::new();
    for &(a, b) in &edges {
        let (va, vb) = (value[a as usize], value[b as usize]);
        if !opposite(va, vb) {
            continue;
        }
        let ends = [position[a as usize], position[b as usize]];
        let (t, x) = g.cut(
            ends,
            [va, vb],
            pass.method,
            pass.planes,
            pass.h,
            &mut counts,
        );
        cuts.push(Cut {
            key: (a, b),
            x,
            t,
            alive: true,
        });
    }
    report.cut_points += cuts.len();
    report.level_set_evaluations += counts.evaluations;
    report.bisection_fallbacks += counts.fallbacks;
    let find = |cuts: &[Cut], key: (u32, u32)| cuts.binary_search_by_key(&key, |c| c.key).ok();

    // Warping, in vertex order.
    for q in 0..count as u32 {
        if !used[q as usize] || value[q as usize] == 0.0 {
            continue;
        }
        let star = &tets_of[tet_start[q as usize]..tet_start[q as usize + 1]];
        // The violating cut points it may warp to, with their distances and (for the order of
        // equal distances) their edges' order.
        let mut candidates: Vec<(f64, usize, usize)> = Vec::new();
        let (mut pinned, mut absorbable) = (false, false);
        for (order, &e) in incident_of(q).iter().enumerate() {
            let key = edges[e as usize];
            let Some(i) = find(&cuts, key) else { continue };
            if !cuts[i].alive {
                continue;
            }
            let (a, b) = key;
            let t = if a == q { cuts[i].t } else { 1.0 - cuts[i].t };
            let alpha = match (pristine[a as usize], pristine[b as usize]) {
                (Some(ca), Some(cb)) if !black(ca, cb) => ALPHA_SHORT,
                _ => ALPHA_LONG,
            };
            if t >= alpha {
                continue;
            }
            if !labels_at.allows(q, key) {
                pinned = true;
                absorbable |= t < crease::ABSORB;
                continue;
            }
            let d = t * dist(position[a as usize], position[b as usize]);
            candidates.push((d, order, i));
            absorbable |= t < crease::ABSORB;
        }
        candidates.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        // The nearest which inverts no tetrahedron around it that the pass keeps.
        let best = candidates
            .iter()
            .find(|&&(_, _, i)| keeps_star(q, cuts[i].x, star, &tets, &position, &value));
        if best.is_none() && !candidates.is_empty() {
            report.refused += 1;
            pinned = true;
        }
        match best {
            Some(&(_, _, i)) => {
                position[q as usize] = cuts[i].x;
                report.warped += 1;
            }
            None if pinned => {
                let mut on: Vec<&CutFunction> = vec![g];
                for &(bit, f) in pass.previous {
                    if labels_at.of(q) & bit != 0 {
                        on.push(f);
                    }
                }
                let x = position[q as usize];
                match crease::resolve(q, x, &on, star, &tets, &position, absorbable, pass.h) {
                    Pinned::ToCrease(y) => {
                        position[q as usize] = y;
                        report.to_crease += 1;
                    }
                    Pinned::Absorbed => report.absorbed += 1,
                    Pinned::Held => {
                        report.pinned += 1;
                        continue;
                    }
                }
            }
            None => continue,
        }
        // On the surface now: the cut points on its edges go.
        pristine[q as usize] = None;
        value[q as usize] = 0.0;
        for &e in incident_of(q) {
            if let Some(j) = find(&cuts, edges[e as usize]) {
                cuts[j].alive = false;
            }
        }
    }

    // The stencils.
    let mut points = Points {
        x: &position,
        cuts: &cuts,
        steiner: Vec::new(),
    };
    let sign = |v: u32| -> i8 {
        let x = value[v as usize];
        if x > 0.0 {
            1
        } else if x < 0.0 {
            -1
        } else {
            0
        }
    };
    let mut out: Vec<Labelled> = Vec::new();
    for (&t, &l) in tets.iter().zip(&labels) {
        let s = t.map(sign);
        if s.contains(&-1) && !s.contains(&1) {
            continue;
        }
        let p = t.map(|v| position[v as usize]);
        let o = orient(p);
        if o == 0.0 && !s.contains(&1) {
            // Flat on the surface: nothing of it is inside.
            report.flat += 1;
            continue;
        }
        if o >= 0.0 {
            let c = centroid(p);
            return Err(MesherError::InvalidMesh(format!(
                "stuffing: warping inverted the tetrahedron at ({}, {}, {}) um (orient3d {o:e})",
                c[0], c[1], c[2]
            )));
        }
        if !s.contains(&-1) {
            if s.contains(&1) || g.value(centroid(p)) > 0.0 {
                out.push((t, l));
            }
            continue;
        }
        stencil(
            t,
            s,
            l,
            pass.label,
            &pristine,
            &mut points,
            &mut out,
            &mut report.steiner,
        )?;
    }
    let steiner = points.steiner;

    // Compact: the used points in id order.
    let total = count + cuts.len() + steiner.len();
    let mut index = vec![u32::MAX; total];
    for (t, _) in &out {
        for &v in t {
            index[v as usize] = 0;
        }
    }
    let mut x: Vec<P3> = Vec::new();
    let mut lattice: Vec<Option<[i64; 3]>> = Vec::new();
    for (id, slot) in index.iter_mut().enumerate() {
        if *slot == 0 {
            *slot = x.len() as u32;
            if id < count {
                x.push(position[id]);
                lattice.push(pristine[id]);
            } else if id < count + cuts.len() {
                x.push(cuts[id - count].x);
                lattice.push(None);
            } else {
                x.push(steiner[id - count - cuts.len()]);
                lattice.push(None);
            }
        }
    }
    Ok(Work {
        x,
        lattice,
        tets: out
            .iter()
            .map(|(t, _)| t.map(|v| index[v as usize]))
            .collect(),
        labels: out.iter().map(|&(_, l)| l).collect(),
    })
}
