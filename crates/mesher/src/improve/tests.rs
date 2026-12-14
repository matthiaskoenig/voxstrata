//! The tests of the improvement.

use super::dirty::FULL_PASSES;
use super::score::{ratio_score, triangle_score, triangle_sicn};
use super::*;
use crate::{Domain, MeshTag, triangulate};
use contracts::{AreaPolygon, EdgeChain, Polygons, SizeField};
use contracts::{HoleSpec, LobuleSize, LobuleSpec, ZonationSpec};

/// The uniform size 1 um: the field of a square of 100 um without walls, whose caps by the
/// gap and segment lengths (40 um and more) never reach below it, wherever it is evaluated.
fn unit_size() -> Size {
    let square = vec![
        [0.0, 0.0],
        [100.0, 0.0],
        [100.0, 100.0],
        [0.0, 100.0],
        [0.0, 0.0],
    ];
    let tag = |name: &str, dim| MeshTag {
        name: name.to_string(),
        value: 1,
        dim,
    };
    let domain = Domain {
        tags: vec![tag("a", 2), tag("cut", 1)],
        areas: vec![(0, vec![square.clone()])],
        edges: vec![(1, square)],
    };
    let spec = SizeField {
        min_um: 1.0,
        max_um: 1.0,
        dist_min_um: 0.0,
        dist_max_um: 1.0,
        walls: vec![],
    };
    Size::new(&spec, &domain).unwrap()
}

/// A mesh with the area tags `a` (0) and `b` (1) and the edge tag `cut` (2): `triangle_tags`
/// of the triangles, and the tagged edges along the closed `ring` (by vertex) and `inner`.
fn mesh_of(
    vertices: Vec<[f64; 2]>,
    triangles: Vec<[u32; 3]>,
    triangle_tags: Vec<u16>,
    ring: &[u32],
    inner: &[[u32; 2]],
) -> TaggedMesh {
    let tag = |name: &str, dim| MeshTag {
        name: name.to_string(),
        value: 1,
        dim,
    };
    let edges: Vec<[u32; 2]> = (0..ring.len())
        .map(|i| [ring[i], ring[(i + 1) % ring.len()]])
        .chain(inner.iter().copied())
        .map(|[a, b]| [a.min(b), a.max(b)])
        .collect();
    let mesh = TaggedMesh {
        tags: vec![tag("a", 2), tag("b", 2), tag("cut", 1)],
        vertices,
        triangles,
        triangle_tags,
        edge_tags: vec![2; edges.len()],
        edges,
    };
    mesh.validate().unwrap();
    mesh
}

/// A mesh of the area `a` whose boundary `ring` (by vertex) is one tagged edge.
fn tagged_mesh(vertices: Vec<[f64; 2]>, triangles: Vec<[u32; 3]>, ring: &[u32]) -> TaggedMesh {
    let tags = vec![0; triangles.len()];
    mesh_of(vertices, triangles, tags, ring, &[])
}

/// Every edge of the triangles of `mesh`, sorted.
fn edges(mesh: &TaggedMesh) -> Vec<[u32; 2]> {
    let mut out: Vec<[u32; 2]> = mesh
        .triangles
        .iter()
        .flat_map(|t| (0..3).map(move |k| [t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3])]))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The edges of `mesh` which are not tagged (all its boundary edges are), with their
/// lengths over the size.
fn free_edges(mesh: &TaggedMesh, size: &Size) -> Vec<([u32; 2], f64)> {
    let mut tagged: Vec<[u32; 2]> = mesh
        .edges
        .iter()
        .map(|e| [e[0].min(e[1]), e[0].max(e[1])])
        .collect();
    tagged.sort_unstable();
    edges(mesh)
        .into_iter()
        .filter(|e| tagged.binary_search(e).is_err())
        .map(|e| (e, ratio(mesh, size, e)))
        .collect()
}

fn ratio(mesh: &TaggedMesh, size: &Size, [a, b]: [u32; 2]) -> f64 {
    let (p, q) = (mesh.vertices[a as usize], mesh.vertices[b as usize]);
    let mid = [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5];
    (q[0] - p[0]).hypot(q[1] - p[1]) / size.at(mid)
}

/// The worst score of the triangles and edges of `mesh`.
fn worst(mesh: &TaggedMesh, size: &Size) -> f64 {
    let triangles = mesh
        .triangles
        .iter()
        .map(|t| triangle_score(t.map(|v| mesh.vertices[v as usize])).unwrap_or(f64::NEG_INFINITY));
    let edges = edges(mesh)
        .into_iter()
        .map(|e| ratio_score(ratio(mesh, size, e)));
    triangles.chain(edges).fold(f64::INFINITY, f64::min)
}

/// Whether `mesh` has the boundary edges of `before`: the same tagged edges between the same
/// points, each an edge of a triangle.
fn same_boundary(before: &TaggedMesh, after: &TaggedMesh) -> bool {
    let points = |m: &TaggedMesh| -> Vec<[[f64; 2]; 2]> {
        m.edges
            .iter()
            .map(|e| e.map(|v| m.vertices[v as usize]))
            .collect()
    };
    let all = edges(after);
    points(before) == points(after)
        && after.edge_tags == before.edge_tags
        && after
            .edges
            .iter()
            .all(|e| all.binary_search(&[e[0].min(e[1]), e[0].max(e[1])]).is_ok())
}

/// The mean SICN of the triangles of `mesh`.
fn mean_sicn(mesh: &TaggedMesh) -> f64 {
    let sum: f64 = mesh
        .triangles
        .iter()
        .map(|t| triangle_sicn(t.map(|v| mesh.vertices[v as usize])))
        .sum();
    sum / mesh.triangles.len() as f64
}

#[test]
fn short_edge_collapses_to_its_midpoint() {
    // A diamond of frozen corners (-1.2, 0), (0, -0.75), (1.2, 0), (0, 0.75) around the free
    // edge of 0.6 um from (-0.3, 0) to (0.3, 0). A collapse onto either end would make an
    // edge of 1.5 um to the far corner, over `LONG`; both ends to the midpoint make none.
    let vertices = vec![
        [-1.2, 0.0],
        [0.0, -0.75],
        [1.2, 0.0],
        [0.0, 0.75],
        [-0.3, 0.0],
        [0.3, 0.0],
    ];
    let triangles = vec![
        [0, 4, 3],
        [0, 1, 4],
        [4, 1, 5],
        [4, 5, 3],
        [5, 1, 2],
        [5, 2, 3],
    ];
    let mesh = tagged_mesh(vertices, triangles, &[0, 1, 2, 3]);
    let size = unit_size();
    let mut after = mesh.clone();
    improve(&mut after, &size);
    assert_eq!(after.vertices.len(), 5, "{after:?}");
    assert!(same_boundary(&mesh, &after));
    let free = after.vertices[4];
    assert!(free[0].hypot(free[1]) < 1e-9, "free vertex at {free:?}");
    let short: Vec<_> = free_edges(&after, &size)
        .into_iter()
        .filter(|&(_, r)| r < SHORT)
        .collect();
    assert!(short.is_empty(), "free edges shorter than SHORT: {short:?}");
}

#[test]
fn free_vertices_are_smoothed() {
    // A regular hexagon of side 1 um, frozen, around one free vertex off its centre: every
    // element is well within the bounds, so the quality pass leaves it; the smoothing pass
    // moves it towards the centre, which raises the mean SICN.
    let mut vertices: Vec<[f64; 2]> = (0..6)
        .map(|k| {
            let a = f64::from(k) * std::f64::consts::PI / 3.0;
            [a.cos(), a.sin()]
        })
        .collect();
    vertices.push([0.2, 0.1]);
    let triangles: Vec<[u32; 3]> = (0..6).map(|k| [k, (k + 1) % 6, 6]).collect();
    let mesh = tagged_mesh(vertices, triangles, &[0, 1, 2, 3, 4, 5]);
    let size = unit_size();
    let mut after = mesh.clone();
    improve(&mut after, &size);
    assert_eq!(after.vertices.len(), 7);
    assert!(same_boundary(&mesh, &after));
    let free = after.vertices[6];
    assert!(free[0].hypot(free[1]) < 0.05, "free vertex at {free:?}");
    assert!(
        mean_sicn(&after) > mean_sicn(&mesh) + GAIN,
        "mean SICN {} after, {} before",
        mean_sicn(&after),
        mean_sicn(&mesh)
    );
    let again = {
        let mut m = mesh.clone();
        improve(&mut m, &size);
        m
    };
    assert!(again == after, "two runs differ");
}

#[test]
fn long_free_edge_is_split() {
    // A strip of 3 um by 1.3 um with its boundary at 0.75 um, two triangles sharing the free
    // diagonal of 3 um between its tips (frozen) and fans above and below it.
    let vertices = vec![
        [0.0, 0.0],
        [3.0, 0.0],
        [0.375, 0.65],
        [1.125, 0.65],
        [1.875, 0.65],
        [2.625, 0.65],
        [0.375, -0.65],
        [1.125, -0.65],
        [1.875, -0.65],
        [2.625, -0.65],
    ];
    let triangles = vec![
        [0, 1, 3],
        [0, 3, 2],
        [1, 4, 3],
        [1, 5, 4],
        [1, 0, 7],
        [0, 6, 7],
        [1, 7, 8],
        [1, 8, 9],
    ];
    let before = tagged_mesh(vertices, triangles, &[0, 6, 7, 8, 9, 1, 5, 4, 3, 2]);
    let size = unit_size();
    assert!(free_edges(&before, &size).iter().any(|&(_, r)| r == 3.0));
    let mut mesh = before.clone();
    improve(&mut mesh, &size);
    mesh.validate().unwrap();
    let long: Vec<_> = free_edges(&mesh, &size)
        .into_iter()
        .filter(|&(_, r)| r > LONG)
        .collect();
    assert!(long.is_empty(), "free edges longer than LONG: {long:?}");
    assert!(same_boundary(&before, &mesh));
}

#[test]
fn short_free_edge_is_collapsed() {
    // A regular pentagon of side 0.85 um (its diagonals 1.375 um) with a free vertex 0.1 um
    // from its lowest corner towards the centre. Smoothing alone moves the vertex to the
    // centre, where all its elements are well within the bounds; the collapse removes it.
    let r = 0.85 / (2.0 * 36f64.to_radians().sin());
    let mut vertices: Vec<[f64; 2]> = (0..5)
        .map(|k| {
            let a = f64::from(72 * k - 90).to_radians();
            [r * a.cos(), r * a.sin()]
        })
        .collect();
    vertices.push([0.0, 0.1 - r]);
    let triangles = vec![[5, 0, 1], [5, 1, 2], [5, 2, 3], [5, 3, 4], [5, 4, 0]];
    let before = tagged_mesh(vertices, triangles, &[0, 1, 2, 3, 4]);
    let size = unit_size();
    let mut mesh = before.clone();
    improve(&mut mesh, &size);
    mesh.validate().unwrap();
    assert!(
        mesh.vertices.len() < before.vertices.len(),
        "{} vertices",
        mesh.vertices.len()
    );
    let frozen = |v: u32| mesh.edges.iter().any(|e| e.contains(&v));
    let short: Vec<_> = free_edges(&mesh, &size)
        .into_iter()
        .filter(|&([a, b], r)| r < SHORT && !(frozen(a) && frozen(b)))
        .collect();
    assert!(short.is_empty(), "free edges shorter than SHORT: {short:?}");
    assert!(same_boundary(&before, &mesh));
}

#[test]
fn frozen_edges_are_never_split() {
    // A rhombus with the inner edge of 3 um from (0, 0) to (3, 0) between its two triangles:
    // first a tagged edge inside one area, then the interface between two areas. Were the
    // edge free, its split would be accepted (its four triangles score 1.06).
    let vertices = vec![[0.0, 0.0], [3.0, 0.0], [1.5, 1.2], [1.5, -1.2]];
    let triangles = vec![[0, 1, 2], [1, 0, 3]];
    let ring = [0, 3, 1, 2];
    let size = unit_size();
    for before in [
        mesh_of(
            vertices.clone(),
            triangles.clone(),
            vec![0, 0],
            &ring,
            &[[0, 1]],
        ),
        mesh_of(vertices.clone(), triangles.clone(), vec![0, 1], &ring, &[]),
    ] {
        let mut mesh = before.clone();
        improve(&mut mesh, &size);
        mesh.validate().unwrap();
        assert!(same_boundary(&before, &mesh));
        assert_eq!(mesh.vertices, before.vertices);
        assert!(edges(&mesh).contains(&[0, 1]));
    }
}

/// The fixture of `tests/mesher.rs`: a square of 100 um split at x = 50 into two areas, a
/// hole of radius 20 um at (25, 50), sizes of 2 um at the hole to 10 um.
fn fixture() -> (Domain, Size) {
    let ring = |points: &[[f64; 2]]| points.to_vec();
    let n = (2.0 * std::f64::consts::PI * 20.0 / 2.0).ceil() as usize;
    let mut hole: Vec<[f64; 2]> = (0..n)
        .map(|k| {
            let a = 2.0 * std::f64::consts::PI * k as f64 / n as f64;
            [25.0 + 20.0 * a.cos(), 50.0 + 20.0 * a.sin()]
        })
        .collect();
    hole.push(hole[0]);
    let left = ring(&[[0., 0.], [50., 0.], [50., 100.], [0., 100.], [0., 0.]]);
    let right = ring(&[[50., 0.], [100., 0.], [100., 100.], [50., 100.], [50., 0.]]);
    let cut = ring(&[
        [50., 0.],
        [100., 0.],
        [100., 100.],
        [50., 100.],
        [0., 100.],
        [0., 0.],
        [50., 0.],
    ]);
    let area = |tag: &str, rings| AreaPolygon {
        tag: tag.to_string(),
        value: 1,
        rings,
    };
    let edge = |tag: &str, points| EdgeChain {
        tag: tag.to_string(),
        value: 1,
        points,
    };
    let polygons = Polygons {
        areas: vec![
            area("left", vec![left, hole.clone()]),
            area("right", vec![right]),
        ],
        edges: vec![
            edge("border", vec![[50., 0.], [50., 100.]]),
            edge("cut", cut),
            edge("wall", hole),
        ],
    };
    let domain = Domain::from_polygons(&polygons).unwrap();
    let spec = SizeField {
        min_um: 2.0,
        max_um: 10.0,
        dist_min_um: 4.0,
        dist_max_um: 40.0,
        walls: vec!["wall".to_string()],
    };
    let size = Size::new(&spec, &domain).unwrap();
    (domain, size)
}

#[test]
fn improve_settles() {
    let (domain, size) = fixture();
    let input = triangulate(&domain, &size).unwrap();
    let (mut first, mut second) = (input.clone(), input.clone());
    improve(&mut first, &size);
    improve(&mut second, &size);
    first.validate().unwrap();
    let bits = |m: &TaggedMesh| -> Vec<[u64; 2]> {
        m.vertices.iter().map(|v| v.map(f64::to_bits)).collect()
    };
    assert_eq!(bits(&first), bits(&second));
    assert_eq!(first.triangles, second.triangles);
    assert_eq!(first.triangle_tags, second.triangle_tags);
    assert_eq!(first.edges, second.edges);
    assert!(same_boundary(&input, &first));
    // The acceptance rule lets no element drop below the bounds or below where the worst
    // started.
    let (before, after) = (worst(&input, &size), worst(&first, &size));
    assert!(
        after >= before.min(1.0),
        "worst score {before} before, {after} after"
    );
}

/// `mesh` improved with or without the lists of the last runs of the passes.
fn improved(mesh: &TaggedMesh, size: &Size, full: bool) -> TaggedMesh {
    FULL_PASSES.with(|f| f.set(full));
    let mut out = mesh.clone();
    improve(&mut out, size);
    FULL_PASSES.with(|f| f.set(false));
    out
}

/// Whether two meshes are the same bit for bit.
fn same_bits(a: &TaggedMesh, b: &TaggedMesh) -> bool {
    let bits = |m: &TaggedMesh| -> Vec<[u64; 2]> {
        m.vertices.iter().map(|v| v.map(f64::to_bits)).collect()
    };
    bits(a) == bits(b) && a.triangles == b.triangles && a.triangle_tags == b.triangle_tags
}

#[test]
fn incremental_passes_equal_full_passes() {
    // The passes after the first round score only what changed and take the rest from their
    // last runs: the meshes are those of passes which score everything.
    let (domain, size) = fixture();
    let input = triangulate(&domain, &size).unwrap();
    let (incremental, full) = (
        improved(&input, &size, false),
        improved(&input, &size, true),
    );
    assert!(same_bits(&incremental, &full), "the fixture differs");

    let spec = LobuleSpec {
        lobule_radius_um: 300.0,
        rings: 0,
        jitter: 0.0,
        seed: 0,
        centre: HoleSpec {
            radius_um: 30.0,
            tag: "centre".to_string(),
        },
        corner: HoleSpec {
            radius_um: 25.0,
            tag: "corner".to_string(),
        },
        outer_tag: "outer".to_string(),
        area_tag: "area".to_string(),
        size: LobuleSize {
            wall_um: 5.0,
            interior_um: 20.0,
        },
        zonation: ZonationSpec {
            map: "zonation".to_string(),
        },
        axial: None,
        mesher: None,
    };
    let lobules = lobules::Lobules::new(&spec).unwrap();
    let (domain, size) = (crate::lobule_domain(&lobules), crate::lobule_size(&lobules));
    let input = triangulate(&domain, &size).unwrap();
    let (incremental, full) = (
        improved(&input, &size, false),
        improved(&input, &size, true),
    );
    assert!(same_bits(&incremental, &full), "the lobule differs");
}

/// A frozen ring of eight vertices around three free vertices on the x axis at `x` (from the
/// left), triangulated by hand, with the indices `labels` (a permutation of 8, 9 and 10); the
/// size is 1 um. The edges between the free vertices are the only ones shorter than `SHORT`.
fn chain(x: [f64; 3], labels: [u32; 3]) -> TaggedMesh {
    let mut vertices = vec![
        [-0.85, -0.45],
        [0.1, -0.75],
        [0.8, -0.75],
        [1.65, -0.4],
        [1.65, 0.4],
        [0.8, 0.75],
        [0.1, 0.75],
        [-0.85, 0.45],
        [0.0; 2],
        [0.0; 2],
        [0.0; 2],
    ];
    for (k, &l) in labels.iter().enumerate() {
        vertices[l as usize] = [x[k], 0.0];
    }
    let [p, q, r] = labels;
    let triangles = vec![
        [7, 0, p],
        [0, 1, p],
        [p, 1, q],
        [1, 2, q],
        [q, 2, r],
        [2, 3, r],
        [r, 3, 4],
        [r, 4, 5],
        [q, r, 5],
        [q, 5, 6],
        [p, q, 6],
        [p, 6, 7],
    ];
    tagged_mesh(vertices, triangles, &[0, 1, 2, 3, 4, 5, 6, 7])
}

#[test]
fn a_collapse_skips_an_edge_which_an_earlier_one_lengthened() {
    // The pass lists the free edges of 0.5 um (8, 9) and 0.68 um (9, 10). The first goes to its
    // midpoint, which moves 9 to the origin: (9, 10) is 0.93 um then, no longer short, and is
    // not collapsed, though a collapse of it to its midpoint would be accepted.
    let mesh = chain([-0.25, 0.25, 0.93], [8, 9, 10]);
    let size = unit_size();
    let mut work = Work::new(&mesh, &size);
    assert!(work.collapse_pass());
    assert!(work.gone[8] && !work.gone[9] && !work.gone[10]);
    assert_eq!(work.vertices[9], [0.0, 0.0]);
    assert_eq!(work.vertices[10], [0.93, 0.0]);
}

#[test]
fn collapses_take_the_shortest_edge_first() {
    // The free edges (9, 10) of 0.5 um and (8, 9) of 0.68 um share 9: the shorter one goes first
    // (both ends to its midpoint, onto 10), which removes 9, so that (8, 9) goes with it. In the
    // order of the vertices, (8, 9) would go first.
    let mesh = chain([-0.25, 0.25, 0.93], [10, 9, 8]);
    let size = unit_size();
    let mut work = Work::new(&mesh, &size);
    assert!(work.collapse_pass());
    assert!(!work.gone[8] && work.gone[9] && !work.gone[10]);
    assert_eq!(work.vertices[8], [0.93, 0.0]);
    assert_eq!(work.vertices[10], [0.0, 0.0]);
}
