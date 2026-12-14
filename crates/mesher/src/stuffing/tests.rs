//! Tests of the parts of the stuffing: the cut points of the Illinois method against bisection's,
//! cuts through lattice vertices and along lattice edges, and the source's freedom from the
//! platform's transcendental functions.

use std::path::Path;

use contracts::{LobuleSpec, MeshSource, Scene};
use lobules::Lobules3d;

use super::cut::{CutCounts, CutFunction, CutMethod};
use super::lattice::Lattice;
use super::{P3, StuffOptions, dist, orient, pass, stuff_volume};
use crate::{LevelSet, MeshTag, Surface, TetMesh, VolumeDomain, lobule_volume_domain};

/// The lobule of the scene `lobule` of the 3D studies (rings 0, R 300 um, height 600 um).
fn lobule_spec() -> LobuleSpec {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/studies/lobules3d/lobule.scene.json");
    match Scene::load(path).unwrap().mesh {
        MeshSource::Lobules(spec) => spec,
        other => panic!("not a lobule scene: {other:?}"),
    }
}

/// FNV-1a over the mesh: the bits of the coordinates, the tetrahedra, the faces and the tags.
fn hash(mesh: &TetMesh) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut eat = |x: u64| {
        for b in x.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    mesh.vertices
        .iter()
        .flatten()
        .for_each(|c| eat(c.to_bits()));
    mesh.tetrahedra
        .iter()
        .flatten()
        .for_each(|&v| eat(v.into()));
    for (f, &t) in mesh.faces.iter().zip(&mesh.face_tags) {
        f.iter().for_each(|&v| eat(v.into()));
        eat(t.into());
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
    let (edges, _, _) = pass::edges(work.x.len(), &work.tets);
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
    assert_eq!(illinois.fallbacks, 0, "{illinois:?}");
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

#[test]
fn cut_through_a_lattice_vertex() {
    // A plane on a layer of lattice corners (x = 50 at h = 10 from x = -10), the domain the
    // part of a vertical cylinder of radius 35 beyond it, the plane cut first.
    let bounds = [[0.0, 0.0, 0.0], [100.0, 100.0, 20.0]];
    let lattice = Lattice::new(bounds, 10.0).unwrap();
    assert_eq!(lattice.h, 10.0);
    assert_eq!(lattice.position([12, 3, 4])[0], 50.0);
    let r = |x: P3| norm([x[0] - 50.0, x[1] - 50.0, 0.0]);
    let half = VolumeDomain {
        tags: vec![
            tag("tissue", 3),
            tag("cut", 2),
            tag("wall", 2),
            tag("outer", 2),
        ],
        volume_tag: 0,
        bounds,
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
    };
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
        };
        let touch = [centre[0], 50.0, 50.0];
        assert_eq!((ball.level_sets[0].value)(touch), 0.0);
        let (mesh, quality, _) =
            stuff_volume(&ball, &StuffOptions::new(10.0), &mut |_| {}).unwrap();
        check(&ball, &mesh, &["sphere"]);
        assert!(quality.wall_deviation.unwrap() <= 1.0, "{quality:?}");
    }
}

#[test]
fn uses_no_platform_transcendental() {
    // The platform's libm (glibc natively, wasi-libc in the browser build) rounds these
    // differently; the stuffing takes the `libm` crate's or none. This file is left out: its
    // test geometry decides nothing of a mesh.
    let names = ["sin", "cos", "atan2", "tan", "exp", "ln", "powf", "hypot"];
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/stuffing");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .filter(|p| p.file_name().is_some_and(|n| n != "tests.rs"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 6, "{files:?}");
    let mut found = Vec::new();
    for file in &files {
        let source = std::fs::read_to_string(file).unwrap();
        for (i, line) in source.lines().enumerate() {
            for name in names {
                if line.contains(&format!(".{name}(")) || line.contains(&format!("f64::{name}(")) {
                    found.push(format!("{}:{}: {}", file.display(), i + 1, line.trim()));
                }
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}
