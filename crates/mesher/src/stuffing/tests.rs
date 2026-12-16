//! Tests of the parts of the stuffing: the cut points of the Illinois method against bisection's,
//! cuts through lattice vertices and along lattice edges, and the source's freedom from the
//! platform's transcendental functions.

use std::path::Path;

use contracts::{LobuleSpec, MeshSource, Scene};
use lobules::Lobules3d;

use super::cut::{Bracket, CutCounts, CutFunction, CutMethod, bisection, guided_evaluations};
use super::lattice::{self, Lattice};
use super::{P3, StuffOptions, dist, orient, pass, stuff_volume};
use crate::{
    LevelSet, MeshTag, Surface, TetMesh, VolumeDomain, VolumeMesher, lobule_volume_domain,
};

/// The lobule of the scene `lobule` of the 3D studies (rings 0, R 300 um, height 600 um).
fn lobule_spec() -> LobuleSpec {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/studies/lobules3d/lobule.scene.json");
    match Scene::load(path).unwrap().mesh {
        MeshSource::Lobules(spec) => spec,
        other => panic!("not a lobule scene: {other:?}"),
    }
}

/// FNV-1a over the mesh: coordinates (bits), tetrahedra, faces, tags; the same as `hash` of
/// `tests/common/mod.rs`, which a unit test cannot reach.
fn hash(mesh: &TetMesh) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut eat = |x: u64| {
        for b in x.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    for v in &mesh.vertices {
        v.iter().for_each(|c| eat(c.to_bits()));
    }
    for (t, &a) in mesh.tetrahedra.iter().zip(&mesh.tetrahedron_tags) {
        t.iter().for_each(|&v| eat(v.into()));
        eat(a.into());
    }
    for (f, &a) in mesh.faces.iter().zip(&mesh.face_tags) {
        f.iter().for_each(|&v| eat(v.into()));
        eat(a.into());
    }
    for t in &mesh.tags {
        t.name.bytes().for_each(|b| eat(b.into()));
        eat(t.value as u64);
        eat(t.dim.into());
    }
    h
}

#[test]
fn illinois_matches_bisection() {
    let spec = lobule_spec();
    let lobules = Lobules3d::new(&spec).unwrap();
    let domain = lobule_volume_domain(&lobules, &spec);
    let [lo, hi] = domain.bounds;

    // Every edge of the lattice at h = 20 which a level set cuts.
    let lattice = Lattice::new(domain.bounds, 20.0).unwrap();
    let h = lattice.h;
    let work = lattice.work();
    let (star_start, stars) = super::crease::adjacency(work.x.len(), &work.tets);
    let (edges, _, _) = pass::edges(&work.tets, &star_start, &stars);
    let (mut illinois, mut bisection) = (CutCounts::default(), CutCounts::default());
    let (mut cut, mut same) = (0, 0);
    for level_set in &domain.level_sets {
        let g = CutFunction::LevelSet(&*level_set.value);
        let value: Vec<f64> = work.x.iter().map(|&x| g.value(x)).collect();
        for &(a, b) in &edges {
            let (va, vb) = (value[a as usize], value[b as usize]);
            if !((va > 0.0 && vb < 0.0) || (va < 0.0 && vb > 0.0)) {
                continue;
            }
            let ends = [work.x[a as usize], work.x[b as usize]];
            let planes = [lo[2], hi[2]];
            let (_, x) = g.cut(
                ends,
                [va, vb],
                CutMethod::Illinois,
                planes,
                h,
                &mut illinois,
            );
            let (_, y) = g.cut(
                ends,
                [va, vb],
                CutMethod::Bisection,
                planes,
                h,
                &mut bisection,
            );
            let length = dist(ends[0], ends[1]);
            assert!(
                dist(x, y) <= 1e-13 * length,
                "the edge {ends:?}: Illinois {x:?}, bisection {y:?}"
            );
            cut += 1;
            same += usize::from(x.map(f64::to_bits) == y.map(f64::to_bits));
        }
    }
    assert!(cut > 10_000, "{cut} cut edges");
    // Bisection's points, bit for bit, with a fraction of its evaluations.
    assert_eq!(same, cut, "of {cut} cut points");
    assert_eq!(illinois.unbracketed, 0, "{illinois:?}");
    assert!(
        2 * illinois.evaluations <= bisection.evaluations,
        "Illinois {illinois:?}, bisection {bisection:?}"
    );

    // The meshes, every pass's cut points included.
    let mut options = StuffOptions::new(20.0);
    let (a, _, by_illinois) = stuff_volume(&domain, &options, &mut |_| {}).unwrap();
    options.level_set_cuts = CutMethod::Bisection;
    let (b, _, by_bisection) = stuff_volume(&domain, &options, &mut |_| {}).unwrap();
    assert_eq!(hash(&a), hash(&b));
    assert_eq!(a, b);
    assert_eq!(by_illinois.cut_points, by_bisection.cut_points);
    assert!(2 * by_illinois.level_set_evaluations <= by_bisection.level_set_evaluations);
}

fn tag(name: &str, dim: u8) -> MeshTag {
    MeshTag {
        name: name.to_string(),
        value: 1,
        dim,
    }
}

/// A surface of the tag `tag` at the signed distance `distance`, its tolerance `tol`.
fn surface<'a>(
    tag: u16,
    tol: f64,
    precedence: u8,
    distance: impl Fn(P3) -> f64 + 'a,
) -> Surface<'a> {
    Surface {
        tag,
        distance: Box::new(distance),
        tol,
        crease_tol: tol,
        precedence,
        near: None,
    }
}

/// The planes `z = 0` and `z = height`, the surfaces of the tag `tag`.
fn planes<'a>(tag: u16, height: f64) -> Vec<Surface<'a>> {
    vec![
        surface(tag, 1e-6, 0, |x| x[2]),
        surface(tag, 1e-6, 0, move |x| x[2] - height),
    ]
}

fn norm(x: P3) -> f64 {
    (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt()
}

/// The checks of a stuffed mesh: every tetrahedron positively oriented (exact `orient3d`), every
/// boundary face tagged once, each tagged face's vertices within the tolerance of a surface of
/// its tag, one piece, and the face tags `expected` present.
fn check(domain: &VolumeDomain, mesh: &TetMesh, expected: &[&str]) {
    for t in &mesh.tetrahedra {
        let p = t.map(|v| mesh.vertices[v as usize]);
        assert!(orient(p) < 0.0, "{p:?}");
    }
    let mut all: Vec<[u32; 3]> = (mesh.tetrahedra.iter())
        .flat_map(|&t| crate::tetra::tetrahedron_faces(t))
        .collect();
    all.sort_unstable();
    let mut boundary: Vec<[u32; 3]> = Vec::new();
    for (i, f) in all.iter().enumerate() {
        let shared = (i > 0 && all[i - 1] == *f) || all.get(i + 1) == Some(f);
        if !shared {
            boundary.push(*f);
        }
    }
    let mut faces = mesh.faces.clone();
    faces.sort_unstable();
    assert_eq!(faces, boundary);
    let surfaces: Vec<&Surface> = domain.all_surfaces().collect();
    for (f, &t) in mesh.faces.iter().zip(&mesh.face_tags) {
        let on = (surfaces.iter()).any(|s| {
            s.tag == t
                && f.iter()
                    .all(|&v| (s.distance)(mesh.vertices[v as usize]).abs() <= s.tol)
        });
        assert!(on, "the face {f:?} of tag {t} lies on no surface of it");
    }
    assert_eq!(mesh.pieces().iter().filter(|&&p| p != 0).count(), 0);
    for name in expected {
        let t = mesh.tags.iter().position(|t| t.name == *name).unwrap() as u16;
        assert!(mesh.face_tags.contains(&t), "no face of {name}");
    }
}

/// The part of a vertical cylinder of radius 35 um around `x = y = 50` beyond the plane
/// `x = 50`, 20 um high, the plane cut first: tagged `cut`, `wall` and `outer` (the planes).
fn half_cylinder() -> VolumeDomain<'static> {
    let r = |x: P3| norm([x[0] - 50.0, x[1] - 50.0, 0.0]);
    VolumeDomain {
        tags: vec![
            tag("tissue", 3),
            tag("cut", 2),
            tag("wall", 2),
            tag("outer", 2),
        ],
        volume_tag: 0,
        bounds: [[0.0, 0.0, 0.0], [100.0, 100.0, 20.0]],
        level_sets: vec![
            LevelSet {
                value: Box::new(|x| x[0] - 50.0),
                surfaces: vec![surface(1, 1e-6, 0, |x| x[0] - 50.0)],
                hausdorff_um: 1.0,
            },
            LevelSet {
                value: Box::new(move |x| 35.0 - r(x)),
                surfaces: vec![surface(2, 1.5, 1, move |x| r(x) - 35.0)],
                hausdorff_um: 1.0,
            },
        ],
        size: Box::new(|_| 10.0),
        surfaces: planes(3, 20.0),
        background_um: 10.0,
        mesher: VolumeMesher::Stuffing,
    }
}

#[test]
fn cut_through_a_lattice_vertex() {
    // A plane on a layer of lattice corners (x = 50 at h = 10 from x = -10).
    let lattice = Lattice::new(half_cylinder().bounds, 10.0).unwrap();
    assert_eq!(lattice.h, 10.0);
    assert_eq!(lattice.position([12, 3, 4])[0], 50.0);
    let half = half_cylinder();
    let (mesh, quality, _) = stuff_volume(&half, &StuffOptions::new(10.0), &mut |_| {}).unwrap();
    check(&half, &mesh, &["cut", "wall", "outer"]);
    assert!(quality.wall_deviation.unwrap() <= 1.0, "{quality:?}");
    let volume: f64 = (mesh.tetrahedra.iter())
        .map(|t| crate::tetrahedron_volume(t.map(|v| mesh.vertices[v as usize])))
        .sum();
    let exact = 0.5 * std::f64::consts::PI * 35.0 * 35.0 * 20.0;
    assert!(
        ((volume - exact) / exact).abs() <= 0.03,
        "{volume} against {exact}"
    );

    // A sphere of radius 30 through the lattice corner (50, 50, 50), tangent there to the lattice
    // edges along x and z; and one tangent to the edge from (40, 50, 50) to (50, 50, 50) at its
    // middle.
    let bounds = [[0.0, 0.0, 0.0], [100.0, 120.0, 100.0]];
    let lattice = Lattice::new(bounds, 10.0).unwrap();
    assert_eq!(lattice.position([12, 12, 12]), [50.0, 50.0, 50.0]);
    for centre in [[50.0, 80.0, 50.0], [45.0, 80.0, 50.0]] {
        let d = move |x: P3| norm([x[0] - centre[0], x[1] - centre[1], x[2] - centre[2]]);
        let ball = VolumeDomain {
            tags: vec![tag("ball", 3), tag("sphere", 2), tag("outer", 2)],
            volume_tag: 0,
            bounds,
            level_sets: vec![LevelSet {
                value: Box::new(move |x| 30.0 - d(x)),
                surfaces: vec![surface(1, 1.5, 1, move |x| d(x) - 30.0)],
                hausdorff_um: 1.0,
            }],
            size: Box::new(|_| 10.0),
            surfaces: planes(2, 100.0),
            background_um: 10.0,
            mesher: VolumeMesher::Stuffing,
        };
        let touch = [centre[0], 50.0, 50.0];
        assert_eq!((ball.level_sets[0].value)(touch), 0.0);
        let (mesh, quality, _) =
            stuff_volume(&ball, &StuffOptions::new(10.0), &mut |_| {}).unwrap();
        check(&ball, &mesh, &["sphere"]);
        assert!(quality.wall_deviation.unwrap() <= 1.0, "{quality:?}");
    }
}

/// The `.rs` files under `dir`, recursively, sorted.
fn sources(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(sources(&path));
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// The uses of the floating-point function `name` in `line`: a method call `.name(` or a path
/// `f64::name` / `f32::name` (called or passed), `name` a whole word.
fn uses(line: &str, name: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    line.match_indices(name).any(|(at, _)| {
        let before = &line[..at];
        let after = line[at + name.len()..].trim_start();
        let ends = !after.starts_with(word);
        let method = before.ends_with('.') && after.starts_with('(');
        let path = before.ends_with("f64::") || before.ends_with("f32::");
        ends && (method || path)
    })
}

#[test]
fn uses_no_platform_transcendental() {
    // The platform's libm (glibc natively, wasi-libc in the browser build) rounds these
    // differently; the stuffing takes the `libm` crate's or none. Scanned: every file of the
    // module but this one, whose test geometry decides nothing of a mesh, and `tetra.rs` up to
    // its tests, for the dihedral angles the stuffing decides on.
    let names = [
        "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "sinh", "cosh", "tanh", "asinh",
        "acosh", "atanh", "sin_cos", "exp", "exp2", "exp_m1", "ln", "ln_1p", "log", "log2",
        "log10", "powf", "powi", "cbrt", "hypot",
    ];
    assert!(uses("let a = x.asin();", "asin") && !uses("let a = x.asin();", "sin"));
    assert!(uses("v.iter().map(f64::sin)", "sin") && uses("y.sin ()", "sin"));
    assert!(!uses("libm::atan2(y, x)", "atan2") && !uses("log(&line)", "log"));
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<(std::path::PathBuf, String)> = sources(&src.join("stuffing"))
        .into_iter()
        .filter(|p| p.file_name().is_some_and(|n| n != "tests.rs"))
        .map(|p| {
            let source = std::fs::read_to_string(&p).unwrap();
            (p, source)
        })
        .collect();
    assert!(files.len() >= 6, "{files:?}");
    let tetra = std::fs::read_to_string(src.join("tetra.rs")).unwrap();
    let before_tests = tetra.split("#[cfg(test)]").next().unwrap().to_string();
    assert!(before_tests.contains("fn dihedral_angles"));
    files.push((src.join("tetra.rs"), before_tests));
    let mut found = Vec::new();
    for (file, source) in &files {
        for (i, line) in source.lines().enumerate() {
            for name in names.iter().filter(|&&name| uses(line, name)) {
                found.push(format!(
                    "{}:{}: {name}: {}",
                    file.display(),
                    i + 1,
                    line.trim()
                ));
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn a_slow_cut_is_left_unbracketed_within_the_evaluations() {
    // A level set which steps from 1 to -1e-12 along the edge: the secant lands next to the end
    // of the tiny value each time, and the halvings of the other end take many steps to move
    // it, so the Illinois method does not bracket the zero within the evaluations.
    let step = |x: P3| if x[0] < 0.3 { 1.0 } else { -1e-12 };
    let g = CutFunction::LevelSet(&step);
    let ends = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
    let mut counts = CutCounts::default();
    let (t, _) = g.cut(
        ends,
        [1.0, -1e-12],
        CutMethod::Illinois,
        [-1.0, 1.0],
        1.0,
        &mut counts,
    );
    assert_eq!(counts.unbracketed, 1, "{counts:?}");
    assert!(counts.evaluations <= 60, "{counts:?}");
    let mut alone = CutCounts::default();
    let (u, _) = g.cut(
        ends,
        [1.0, -1e-12],
        CutMethod::Bisection,
        [-1.0, 1.0],
        1.0,
        &mut alone,
    );
    assert_eq!(t.to_bits(), u.to_bits());
    assert!((t - 0.3).abs() < 1e-13);
}

#[test]
fn box_labels_are_the_faces_of_one_tetrahedron() {
    // The labels from the lattice coordinates against the faces found once in a sort of all.
    let lattice = Lattice::new([[0.0, 0.0, 0.0], [30.0, 20.0, 20.0]], 10.0).unwrap();
    let work = lattice.work();
    let mut faces: Vec<([u32; 3], usize, usize)> = Vec::new();
    for (k, &t) in work.tets.iter().enumerate() {
        for i in 0..4 {
            faces.push((super::face_key(t, i), k, i));
        }
    }
    faces.sort_unstable();
    let mut on_box = 0;
    for (j, f) in faces.iter().enumerate() {
        let alone =
            (j == 0 || faces[j - 1].0 != f.0) && (j + 1 == faces.len() || faces[j + 1].0 != f.0);
        assert_eq!(work.labels[f.1][f.2] == super::BOX, alone, "{f:?}");
        on_box += usize::from(alone);
    }
    assert!(on_box > 0);
}

#[test]
fn a_lattice_over_the_most_points_is_refused() {
    let domain = half_cylinder();
    let e = stuff_volume(&domain, &StuffOptions::new(0.05), &mut |_| {}).unwrap_err();
    let crate::MesherError::InvalidDomain(m) = &e else {
        panic!("{e:?}")
    };
    assert!(
        m.contains("stuffing lattice") && m.contains("more than"),
        "{m}"
    );
}

#[test]
fn a_tetrahedron_is_kept_before_its_orientation_is_asked() {
    use pass::{Fill, fill};
    let never =
        || -> bool { panic!("the centroid of a tetrahedron with a vertex off the surface") };
    // On the surface, inverted by an earlier move but outside: dropped, not an error.
    assert_eq!(fill([0; 4], 1.0, || false), Fill::Outside);
    assert_eq!(fill([0; 4], 1.0, || true), Fill::Inverted);
    assert_eq!(fill([0; 4], -1.0, || true), Fill::Whole);
    assert_eq!(fill([0; 4], 0.0, never), Fill::Flat);
    assert_eq!(fill([-1, 0, 0, 0], 1.0, never), Fill::Outside);
    assert_eq!(fill([1, 0, 0, 0], -1.0, never), Fill::Whole);
    assert_eq!(fill([1, -1, 0, 0], -1.0, never), Fill::Cut);
    assert_eq!(fill([1, -1, 0, 0], 0.0, never), Fill::Inverted);
}

#[test]
fn the_guided_bisection_stays_within_its_bound() {
    // Zeros spread over the edge, windows of several widths around them: bisection evaluates no
    // more midpoints inside a window than `guided_evaluations` allows.
    assert_eq!(guided_evaluations(1.0), 44);
    assert_eq!(guided_evaluations(1.0 / (1u64 << 34) as f64), 12);
    for i in 1..2000 {
        let r = (i as f64 * 0.618_033_988_749_894_9).fract();
        for shift in [2, 10, 20, 34, 40] {
            let w = 1.0 / (1u64 << shift) as f64;
            let (lo, hi) = (r - 0.3 * w, r + 0.7 * w);
            let mut counts = CutCounts::default();
            let side = |t: f64| if t < r { 1.0 } else { -1.0 };
            let known = |t: f64| {
                if t < lo {
                    Some(true)
                } else if t > hi {
                    Some(false)
                } else {
                    None
                }
            };
            let t = bisection(&side, true, known, &mut counts);
            assert!((t - r).abs() < 1e-13);
            assert!(
                counts.evaluations <= guided_evaluations(w),
                "{r} {w}: {counts:?}"
            );
        }
    }
}

#[test]
fn a_step_whose_points_round_onto_the_bracket_still_moves_it() {
    // The state the review found: an estimate settled inside a bracket still wider than
    // 2 BRACKET, the points BRACKET either side of it rounding (ties to even) onto the two ends,
    // so that a step of those two alone would evaluate nothing and come back to the same state.
    let two = |k: u32| 1.0 / (1u64 << k) as f64;
    let bracket_width = two(36);
    let t1 = 0.5 + two(52);
    let t0 = t1 - two(35) - two(54);
    let t = t1 - two(36) - two(54);
    assert_eq!((t - bracket_width, t + bracket_width), (t0, t1));
    assert!(t1 - t0 > 2.0 * bracket_width);
    let f = |s: f64| t - s;
    let mut state = Bracket::new(f(0.0), f(1.0));
    (state.t0, state.f0, state.t1, state.f1, state.last) = (t0, f(t0), t1, f(t1), t);
    assert!(state.step(&f, t));
    assert_eq!(state.evaluations, 1);
    assert!(state.t1 - state.t0 < t1 - t0);
    // From there the method ends, with bisection's cut point.
    let mut counts = CutCounts::default();
    let x = state.finish(&f, &mut counts);
    let y = bisection(&f, true, |_| None, &mut CutCounts::default());
    assert_eq!(x.to_bits(), y.to_bits());
    assert!(counts.evaluations <= 60, "{counts:?}");
}

#[test]
fn the_cap_is_seen_one_layer_before_it() {
    // A cube, its spacings height / layers: the finest which the cap allows is at the cap, one
    // layer coarser is not, and the lattice of that finest spacing is built.
    let bounds = [[0.0; 3], [100.0; 3]];
    let fits =
        |layers: f64| lattice::count(bounds, 100.0 / layers, layers) <= lattice::MAX_LATTICE_POINTS;
    let mut layers = 1.0;
    while fits(layers + 1.0) {
        layers += 1.0;
    }
    assert!(lattice::at_cap(bounds, 100.0 / layers));
    assert!(!lattice::at_cap(bounds, 100.0 / (layers - 1.0)));
    let built = Lattice::new(bounds, 100.0 / layers).unwrap();
    assert_eq!(built.h, 100.0 / layers);
}

/// A vertical cylinder of radius 35 um around `x = y = 50`, 20 um high, cut first, then the
/// plane `x = 27` (the part with `x <= 27` kept), which lies off every layer of the lattice at
/// `h = 10` (from `x = -10`): tagged `wall` (at the tolerance `wall_tol`), `cut` and `outer`
/// (the planes, at 1e-6 um).
fn cylinder_then_plane(wall_tol: f64) -> VolumeDomain<'static> {
    let r = |x: P3| norm([x[0] - 50.0, x[1] - 50.0, 0.0]);
    VolumeDomain {
        tags: vec![
            tag("tissue", 3),
            tag("wall", 2),
            tag("cut", 2),
            tag("outer", 2),
        ],
        volume_tag: 0,
        bounds: [[0.0, 0.0, 0.0], [100.0, 100.0, 20.0]],
        level_sets: vec![
            LevelSet {
                value: Box::new(move |x| 35.0 - r(x)),
                surfaces: vec![surface(1, wall_tol, 0, move |x| r(x) - 35.0)],
                hausdorff_um: 1.0,
            },
            LevelSet {
                value: Box::new(|x| 27.0 - x[0]),
                surfaces: vec![surface(2, 1e-6, 1, |x| x[0] - 27.0)],
                hausdorff_um: 1.0,
            },
        ],
        size: Box::new(|_| 10.0),
        surfaces: planes(3, 20.0),
        background_um: 10.0,
        mesher: VolumeMesher::Stuffing,
    }
}

/// A face which a pass leaves on its surface carries the pass's label bit, whether the stencil
/// of a cut tetrahedron made it or the warping put a whole tetrahedron's face there, so that a
/// later pass knows its vertices lie on the surface (`crease::Labels`) and keeps them there.
#[test]
fn a_face_warped_onto_the_surface_carries_the_pass_label() {
    // The cylinder at the lobule's tolerance of a vessel wall, h^2 / (4 r).
    let domain = cylinder_then_plane(10.0 * 10.0 / (4.0 * 35.0));
    let lattice = Lattice::new(domain.bounds, 10.0).unwrap();
    let h = lattice.h;
    let [lo, hi] = domain.bounds;
    let planes = CutFunction::Planes {
        lo: lo[2],
        hi: hi[2],
    };
    let cylinder = CutFunction::LevelSet(&*domain.level_sets[0].value);
    let mut report = super::StuffReport::default();
    let pass = |g, label, previous| pass::Pass {
        g,
        label,
        previous,
        planes: [lo[2], hi[2]],
        h,
        method: CutMethod::Illinois,
    };
    let work = lattice.work();
    let work = pass::stuff_pass(work, &pass(&planes, super::PLANES, &[]), &mut report).unwrap();
    let bit = super::PLANES << 1;
    let previous = [(super::PLANES, &planes)];
    let work = pass::stuff_pass(work, &pass(&cylinder, bit, &previous), &mut report).unwrap();
    assert!(report.warped > 0, "{report:?}");
    // The boundary faces, each with its tetrahedron and its place there.
    let mut faces: Vec<([u32; 3], usize, usize)> = Vec::new();
    for (k, &t) in work.tets.iter().enumerate() {
        for i in 0..4 {
            faces.push((super::face_key(t, i), k, i));
        }
    }
    faces.sort_unstable();
    let on_cylinder = |v: u32| (domain.level_sets[0].value)(work.x[v as usize]).abs() <= 1e-9;
    let (mut checked, mut missing, mut inside) = (0, Vec::new(), 0);
    for (j, f) in faces.iter().enumerate() {
        let alone =
            (j == 0 || faces[j - 1].0 != f.0) && (j + 1 == faces.len() || faces[j + 1].0 != f.0);
        if !f.0.iter().all(|&v| on_cylinder(v)) {
            continue;
        }
        if !alone {
            // A face inside the mesh, a chord across it, is on no surface: no bit (the labels
            // are those of the boundary faces).
            assert_eq!(
                work.labels[f.1][f.2] & bit,
                0,
                "{:?}",
                f.0.map(|v| work.x[v as usize])
            );
            inside += 1;
            continue;
        }
        checked += 1;
        if work.labels[f.1][f.2] & bit == 0 {
            missing.push(f.0.map(|v| work.x[v as usize]));
        }
    }
    assert!(checked > 0);
    eprintln!(
        "{checked} boundary faces and {inside} inner faces with every vertex on the cylinder"
    );
    assert!(
        missing.is_empty(),
        "{} of {checked} boundary faces on the cylinder have no label bit of its pass, the \
         first at {:?}",
        missing.len(),
        missing.first()
    );

    // So the plane's pass keeps them on the cylinder, and every face is tagged at a strict
    // tolerance. Without the bit, a vertex warped onto the cylinder by the faces of whole
    // tetrahedra warped in the plane's pass along an edge off the cylinder, 1.18 um off it
    // against the tolerance of 0.714 um: an untagged face (planes at x = 26.4 to 27.5 and 72.5 to
    // 73.6 all failed so).
    let (mesh, _, _) = stuff_volume(&domain, &StuffOptions::new(10.0), &mut |_| {}).unwrap();
    check(&domain, &mesh, &["wall", "cut", "outer"]);
}

/// `StuffOptions::for_domain` checks the domain before it searches for a spacing: a box of no
/// height is an error (it would search for a lattice of spacing 0 forever), and so is a box whose
/// volume rounds to zero.
#[test]
fn for_domain_refuses_a_box_with_no_lattice() {
    let mut flat = half_cylinder();
    flat.bounds[1][2] = flat.bounds[0][2];
    let e = StuffOptions::for_domain(&flat).unwrap_err();
    assert!(
        matches!(&e, crate::MesherError::InvalidDomain(m) if m.contains("are no box")),
        "{e}"
    );
    // And through generate_volume, which takes the spacing from it.
    let e = crate::generate_volume(&flat, &mut |_| {}).unwrap_err();
    assert!(matches!(e, crate::MesherError::InvalidDomain(_)), "{e}");

    let mut speck = half_cylinder();
    speck.bounds = [[0.0; 3], [1e-110; 3]];
    let e = StuffOptions::for_domain(&speck).unwrap_err();
    assert!(
        matches!(&e, crate::MesherError::InvalidDomain(m) if m.contains("holds no stuffing lattice")),
        "{e}"
    );
}
