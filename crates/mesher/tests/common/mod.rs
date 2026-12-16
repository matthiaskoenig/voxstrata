//! What the test binaries of the 3D meshes share: the spec of the 3D lobules and the prism, the
//! cylinder domain, and the faces, tags and hash of a tetrahedral mesh.

#![allow(dead_code)]

use contracts::LobuleSpec;
#[allow(unused_imports)]
pub use lobules::testing::{dist3, spec3};
use mesher::{LevelSet, MeshTag, Surface, TetMesh, VolumeDomain, VolumeMesher};

type P3 = [f64; 3];

/// A slab of one lobule for the volume tests, of coarse sizes: R 100 um, `jitter` from `seed`,
/// H 20 um in one interval of the control heights (straight axes, tilted by the jitter), centre
/// 15 um, corner 12 um, wall 8 um, interior 16 um (the wall size 8 um at both kinds of vessel).
pub fn slab_spec(jitter: f64, seed: u64) -> LobuleSpec {
    let mut spec = spec3(100.0, 0, jitter, seed, 20.0, 300.0);
    spec.centre.radius_um = 15.0;
    spec.corner.radius_um = 12.0;
    spec.size.wall_um = 8.0;
    spec.size.interior_um = 16.0;
    spec
}

/// The straight lobule of the volume tests: [`slab_spec`] without jitter.
pub fn prism_spec() -> LobuleSpec {
    slab_spec(0.0, 0)
}

/// The mesh of [`prism_spec`] (the test `straight_lobule_is_a_prism`).
pub fn prism_mesh() -> mesher::TetMesh {
    let spec = prism_spec();
    let lobules = lobules::Lobules3d::new(&spec).unwrap();
    mesher::generate_volume(&mesher::lobule_volume_domain(&lobules, &spec), &mut |_| {})
        .unwrap()
        .0
}

pub fn tag(name: &str, dim: u8) -> MeshTag {
    MeshTag {
        name: name.to_string(),
        value: 1,
        dim,
    }
}

/// The index of the tag `name` of `mesh`.
pub fn tag_index(mesh: &TetMesh, name: &str) -> u16 {
    mesh.tags.iter().position(|t| t.name == name).unwrap() as u16
}

/// The faces of one tetrahedron of `mesh`, ascending, sorted.
pub fn boundary_faces(mesh: &TetMesh) -> Vec<[u32; 3]> {
    let mut faces: Vec<[u32; 3]> = Vec::new();
    for t in &mesh.tetrahedra {
        for skip in 0..4 {
            let mut f: Vec<u32> = (0..4).filter(|&i| i != skip).map(|i| t[i]).collect();
            f.sort_unstable();
            faces.push([f[0], f[1], f[2]]);
        }
    }
    faces.sort_unstable();
    let mut boundary = Vec::new();
    let mut i = 0;
    while i < faces.len() {
        let j = (i..faces.len())
            .find(|&j| faces[j] != faces[i])
            .unwrap_or(faces.len());
        if j - i == 1 {
            boundary.push(faces[i]);
        }
        i = j;
    }
    boundary
}

/// The faces of the tag `name`.
pub fn faces_of<'m>(mesh: &'m TetMesh, name: &str) -> impl Iterator<Item = [u32; 3]> + 'm {
    let t = tag_index(mesh, name);
    (mesh.faces.iter().zip(&mesh.face_tags))
        .filter(move |(_, tag)| **tag == t)
        .map(|(f, _)| *f)
}

/// FNV-1a over the mesh: coordinates (bits), tetrahedra, faces, tags (as `FIXTURE_HASH` of
/// `tests/mesher.rs`).
pub fn hash(mesh: &TetMesh) -> u64 {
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

/// The distance of `x` from the axis `x = y = 100`.
pub fn radius(x: P3) -> f64 {
    (x[0] - 100.0).hypot(x[1] - 100.0)
}

/// The height of the cylinder domain.
pub const CYLINDER_HEIGHT: f64 = 10.0;

/// The tissue between a tube of radius 30 um around the axis `x = y = 100` and the coaxial
/// cylinder of radius 90 um, in the box `[0, 200]^2 x [0, 10]`: the size 5 um up to 10 um from
/// the tube, linear to 20 um at 200 um; the level sets the outer cylinder, then the tube (its
/// surface left out unless `tube`), and the planes as the surfaces of the box.
pub fn cylinder(tube: bool) -> VolumeDomain<'static> {
    let height = CYLINDER_HEIGHT;
    let tubes = if tube {
        vec![Surface {
            tag: 1,
            distance: Box::new(|x| radius(x) - 30.0),
            tol: 25.0 / 120.0,
            crease_tol: 25.0 / 120.0,
            precedence: 0,

            near: None,
        }]
    } else {
        Vec::new()
    };
    VolumeDomain {
        tags: vec![tag("tissue", 3), tag("tube", 2), tag("outer", 2)],
        volume_tag: 0,
        bounds: [[0.0, 0.0, 0.0], [200.0, 200.0, height]],
        level_sets: vec![
            LevelSet {
                hausdorff_um: 25.0 / 240.0,
                value: Box::new(|x| 90.0 - radius(x)),
                surfaces: vec![Surface {
                    tag: 2,
                    distance: Box::new(|x| 90.0 - radius(x)),
                    tol: 20.0 * 20.0 / 360.0,
                    crease_tol: 20.0 * 20.0 / 360.0,
                    precedence: 0,

                    near: None,
                }],
            },
            LevelSet {
                hausdorff_um: 25.0 / 240.0,
                value: Box::new(|x| radius(x) - 30.0),
                surfaces: tubes,
            },
        ],
        size: Box::new(|x| {
            let d = (radius(x) - 30.0).max(0.0);
            if d <= 10.0 {
                5.0
            } else {
                5.0 + 15.0 * ((d - 10.0) / 190.0).min(1.0)
            }
        }),
        surfaces: vec![
            Surface {
                tag: 2,
                distance: Box::new(|x| x[2]),
                tol: 1e-6,
                crease_tol: 1e-6,
                precedence: 0,

                near: None,
            },
            Surface {
                tag: 2,
                distance: Box::new(move |x| x[2] - height),
                tol: 1e-6,
                crease_tol: 1e-6,
                precedence: 0,

                near: None,
            },
        ],
        background_um: 20.0,
        mesher: VolumeMesher::Mmg,
    }
}
