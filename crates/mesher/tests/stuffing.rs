//! Tests of the volume mesher by isosurface stuffing (`stuff_volume`): its tags and pieces on the
//! lobule and on the cylinder of `tests/volume.rs`, the refusal of a domain of two pieces, its
//! determinism, and `generate_volume` running it where the domain names it.

mod common;

use std::f64::consts::PI;
use std::path::Path;

use common::{CYLINDER_HEIGHT, boundary_faces, cylinder, faces_of, hash, radius, tag};
use contracts::{LobuleSpec, MeshSource, MesherKind, Scene};
use lobules::Lobules3d;
use mesher::{
    LevelSet, MesherError, StuffOptions, Surface, TetMesh, VolumeDomain, VolumeMesher,
    generate_volume, lobule_volume_domain, stuff_volume, tetrahedron_volume,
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

/// `generate_volume` runs the mesher the domain names. The lobule domain takes it from the
/// spec's `mesher`: Mmg where it names none or `mmg`, our stuffing for `own`; with the stuffing
/// the mesh and its quality are those of `stuff_volume` at the spacing of
/// `StuffOptions::for_domain`, bit for bit (the scene `tiny` of the 3D studies).
#[test]
fn generate_volume_runs_the_mesher_the_domain_names() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/studies/lobules3d/tiny.scene.json");
    let MeshSource::Lobules(mut spec) = Scene::load(path).unwrap().mesh else {
        panic!("not a lobule scene");
    };
    let lobules = Lobules3d::new(&spec).unwrap();
    for (mesher, expected) in [
        (None, VolumeMesher::Mmg),
        (Some(MesherKind::Mmg), VolumeMesher::Mmg),
        (Some(MesherKind::Own), VolumeMesher::Stuffing),
    ] {
        spec.mesher = mesher;
        assert_eq!(lobule_volume_domain(&lobules, &spec).mesher, expected);
    }
    let domain = lobule_volume_domain(&lobules, &spec);
    let mut lines = Vec::new();
    let generated = generate_volume(&domain, &mut |line| lines.push(line.to_string())).unwrap();
    let (mesh, quality, _) =
        stuff_volume(&domain, &StuffOptions::for_domain(&domain), &mut |_| {}).unwrap();
    assert!(generated.0 == mesh);
    assert_eq!(generated.1, quality);
    // The stuffing's own log: the lattice first.
    assert!(lines[0].starts_with("meshing: lattice: "), "{lines:?}");
}

fn total_volume(mesh: &TetMesh) -> f64 {
    (mesh.tetrahedra.iter())
        .map(|t| tetrahedron_volume(t.map(|v| mesh.vertices[v as usize])))
        .sum()
}

/// Every boundary face tagged once, every tetrahedron of the volume tag, one piece.
fn check_tags(domain: &VolumeDomain, mesh: &TetMesh) {
    assert_eq!(mesh.tags, domain.tags);
    let mut faces = mesh.faces.clone();
    faces.sort_unstable();
    assert_eq!(faces, boundary_faces(mesh));
    assert!(!mesh.tetrahedra.is_empty());
    assert!(
        mesh.tetrahedron_tags
            .iter()
            .all(|&t| t == domain.volume_tag)
    );
}

#[test]
fn stuffing_tags_the_lobule() {
    let spec = lobule_spec();
    assert_eq!(spec.rings, 0);
    let lobules = Lobules3d::new(&spec).unwrap();
    let domain = lobule_volume_domain(&lobules, &spec);
    let options = StuffOptions::for_domain(&domain);
    let (mesh, quality, report) = stuff_volume(&domain, &options, &mut |_| {}).unwrap();
    check_tags(&domain, &mesh);
    for name in [&spec.centre.tag, &spec.corner.tag, &spec.outer_tag] {
        assert!(faces_of(&mesh, name).count() > 0, "{name}");
    }
    assert_eq!(quality.components, 1);
    assert!(quality.wall_deviation.unwrap() <= 1.0, "{quality:?}");
    // The spacing of the surface accuracy: below the wall size, and the face error within the
    // domain's Hausdorff distance.
    assert!(report.h_um < spec.size.wall_um, "{report:?}");
    assert!(
        report.accuracy_met && report.face_error_um <= report.hausdorff_um,
        "{report:?}"
    );
    assert_eq!(report.unbracketed_cuts, 0, "{report:?}");

    let (mesh, quality, report) = stuff_volume(
        &cylinder(true),
        &StuffOptions::for_domain(&cylinder(true)),
        &mut |_| {},
    )
    .unwrap();
    check_tags(&cylinder(true), &mesh);
    assert!(report.accuracy_met, "{report:?}");
    assert_eq!(quality.components, 1);
    assert!(quality.wall_deviation.unwrap() <= 1.0, "{quality:?}");
    for f in faces_of(&mesh, "tube") {
        for v in f {
            let x = mesh.vertices[v as usize];
            assert!((radius(x) - 30.0).abs() <= 25.0 / 120.0, "{x:?}");
        }
    }
    assert!(faces_of(&mesh, "outer").count() > 0);
    let exact = PI * (90.0 * 90.0 - 30.0 * 30.0) * CYLINDER_HEIGHT;
    let v = total_volume(&mesh);
    assert!(((v - exact) / exact).abs() <= 5e-3, "volume {v} vs {exact}");
}

#[test]
fn stuffing_refuses_a_domain_of_two_pieces() {
    // Two vertical cylinders of radius 20 um, 50 um apart, the level set positive inside either.
    let r =
        |x: [f64; 3], cx: f64| ((x[0] - cx) * (x[0] - cx) + (x[1] - 25.0) * (x[1] - 25.0)).sqrt();
    let surface = |distance: Box<dyn Fn([f64; 3]) -> f64>, tol: f64| Surface {
        tag: 1,
        distance,
        tol,
        crease_tol: tol,
        precedence: 0,
        near: None,
    };
    let domain = VolumeDomain {
        tags: vec![tag("inside", 3), tag("wall", 2)],
        volume_tag: 0,
        bounds: [[0.0, 0.0, 0.0], [100.0, 50.0, 10.0]],
        level_sets: vec![LevelSet {
            hausdorff_um: 0.15,
            value: Box::new(move |x| (20.0 - r(x, 25.0)).max(20.0 - r(x, 75.0))),
            surfaces: vec![
                surface(Box::new(move |x| r(x, 25.0) - 20.0), 0.5),
                surface(Box::new(move |x| r(x, 75.0) - 20.0), 0.5),
            ],
        }],
        size: Box::new(|_| 5.0),
        surfaces: vec![
            surface(Box::new(|x| x[2]), 1e-6),
            surface(Box::new(|x| x[2] - 10.0), 1e-6),
        ],
        background_um: 10.0,
        mesher: VolumeMesher::Stuffing,
    };
    let e = stuff_volume(&domain, &StuffOptions::for_domain(&domain), &mut |_| {}).unwrap_err();
    let MesherError::Pieces { count, at } = e else {
        panic!("{e:?}")
    };
    assert_eq!(count, 2);
    assert!(r(at, 25.0).min(r(at, 75.0)) <= 20.0, "{at:?}");
}

#[test]
fn stuffing_is_deterministic() {
    let spec = lobule_spec();
    let lobules = Lobules3d::new(&spec).unwrap();
    let domain = lobule_volume_domain(&lobules, &spec);
    let options = StuffOptions::new(20.0);
    let (a, _, first) = stuff_volume(&domain, &options, &mut |_| {}).unwrap();
    let (b, _, second) = stuff_volume(&domain, &options, &mut |_| {}).unwrap();
    assert_eq!(hash(&a), hash(&b));
    assert_eq!(a, b);
    assert_eq!(first.steps.len(), second.steps.len());
    let (mut first, mut second) = (first, second);
    first.steps.clear();
    second.steps.clear();
    // Every count, the refused warps and the unbracketed cut points among them.
    assert_eq!(first, second);
}
