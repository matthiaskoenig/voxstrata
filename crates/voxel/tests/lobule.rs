//! The ideal lobules on the voxel engine: the voxelized lobule ([`LobuleVoxels`]), its veins held
//! at their walls, its perfusion, and its run end to end ([`run`]) in 2D and 3D.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use contracts::{
    LobuleSpec, MeshSource, PERFUSION_RTOL, Precision, Scene, Study, VoxelSummary,
    lobule_voxel_study,
};
use lobules::{Lobules, Lobules3d, Vessel};
use serde_json::{Value, json};
use voxel::lobule::LobuleVoxels;
use voxel::perfusion::solve;
use voxel::problem::WallFace;
use voxel::run::{DeviceChoice, RunOptions, run};
use voxel::store::RESULT_STORE;
use voxel::{Device, PerfusionProblem, VoxelError};
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;

mod common;

use common::lobule::{lobule_study, lobules_dir, slab_h75, spt_lobule, voxelize};
use common::studies;

/// The 2D lobule's tissue in um^2: the hexagon of circumradius 300 less the central disc of
/// radius 30 and six thirds of the portal discs of radius 25 at its corners.
const TISSUE_UM2: f64 = 227_072.43;

/// The lobule spec and the dimension of the scene file `path`.
fn scene(path: &Path) -> (LobuleSpec, u8) {
    let scene = Scene::load(path).unwrap();
    let MeshSource::Lobules(spec) = scene.mesh else {
        panic!("{} is no lobules scene", path.display());
    };
    (spec, scene.dimension)
}

/// The 2D lobule of rings 0 (`lobules/scene.json`).
fn flat() -> LobuleSpec {
    scene(&lobules_dir().join("scene.json")).0
}

/// The 3D slab of 75 um (`lobules3d/slab_h75.scene.json`).
fn slab() -> LobuleSpec {
    let (spec, dimension) = scene(&lobules_dir().join("../lobules3d/slab_h75.scene.json"));
    assert_eq!(dimension, 3);
    spec
}

/// The centre of voxel `v` of `voxels` in um.
fn centre(voxels: &LobuleVoxels, v: usize) -> [f64; 3] {
    voxels.grid.centre_um(voxels.grid.ijk(v))
}

/// Whether voxel `v` is free: some tissue and held by no vein.
fn free(voxels: &LobuleVoxels, v: usize) -> bool {
    voxels.held_tag[v] == 0 && voxels.fractions.tissue(v) > 0.0
}

#[test]
fn packed_lobules_fill_the_fcc_primitive_volumes() {
    let mut spec = flat();
    let radius = 200.0;
    let pitch = std::f64::consts::SQRT_2 * radius;
    spec.rings = 1;
    spec.lobule_radius_um = radius;
    spec.axial = Some(contracts::AxialSpec {
        layers: Some(3),
        height_um: 3.5 * pitch,
        ..Default::default()
    });
    let edge = 25.0;
    let voxels = voxelize(&spec, 3, edge).unwrap();
    assert_eq!(voxels.grid.dims, [49, 48, 40]);
    // The primitive volume is the triangular lattice area times the axial pitch.
    // Count both tissue and lumen, including shared portal segments exactly once.
    let expected = 21.0 * 1.5 * 3.0_f64.sqrt() * radius.powi(2) * pitch;
    let volume: f64 = (0..voxels.grid.len())
        .map(|v| f64::from(voxels.fractions.tissue(v) + voxels.lumen[v]) * edge.powi(3))
        .sum();
    assert!(
        (volume / expected - 1.0).abs() < 0.005,
        "{volume} vs {expected}"
    );
    assert!(voxels.zonation.iter().all(|z| (0.0..=1.0).contains(z)));
    assert!(voxels.held_tag.contains(&voxel::lobule::PORTAL_VEIN));
    assert!(voxels.held_tag.contains(&voxel::lobule::CENTRAL_VEIN));
    assert!(voxelize(&spec, 2, edge).is_err());
    spec.axial.as_mut().unwrap().layers = Some(9);
    assert!(voxelize(&spec, 3, edge).is_err());
}

#[test]
fn displaced_stack_is_reproducible_across_threads() {
    let mut spec = flat();
    spec.rings = 1;
    spec.jitter = 0.25;
    spec.seed = 42;
    spec.lobule_radius_um = 200.0;
    spec.axial = Some(contracts::AxialSpec {
        layers: Some(3),
        height_um: 3.5 * std::f64::consts::SQRT_2 * spec.lobule_radius_um,
        ..Default::default()
    });
    let single = voxelize(&spec, 3, 25.0).unwrap();
    let parallel = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap()
        .install(|| LobuleVoxels::new(&spec, 3, 25.0).unwrap());
    assert_eq!(single.grid.dims, [61, 60, 52]);
    assert_eq!(single.held_tag, parallel.held_tag);
    assert_eq!(single.zonation, parallel.zonation);
    assert_eq!(single.lumen, parallel.lumen);
    assert!(single.zonation.iter().all(|z| (0.0..=1.0).contains(z)));
    let layer = single.grid.dims[0] * single.grid.dims[1];
    let last = single.grid.len() - layer;
    assert!(
        (0..layer)
            .all(|v| single.fractions.tissue(v) == 0.0 && single.fractions.tissue(v + last) == 0.0)
    );
}

#[test]
fn the_2d_lobule_s_tissue_is_its_area_within_half_a_percent() {
    let voxels = voxelize(&flat(), 2, 5.0).unwrap();
    let h = voxels.grid.voxel_um;
    let area: f64 = (0..voxels.grid.len())
        .map(|v| f64::from(voxels.fractions.tissue(v)) * h.powi(3) / h)
        .sum();
    assert!(
        (area / TISSUE_UM2 - 1.0).abs() < 0.005,
        "tissue {area} um^2 against {TISSUE_UM2} um^2"
    );
}

#[test]
fn a_2d_lobule_is_one_voxel_thick() {
    let spec = flat();
    let voxels = voxelize(&spec, 2, 5.0).unwrap();
    let [lo, hi] = Lobules::new(&spec).unwrap().bounds();
    let grid = voxels.grid;
    assert_eq!(grid.min_um, [lo[0], lo[1], 0.0]);
    assert_eq!(grid.voxel_um, 5.0);
    assert_eq!(
        grid.dims,
        [
            ((hi[0] - lo[0]) / 5.0).ceil() as usize,
            ((hi[1] - lo[1]) / 5.0).ceil() as usize,
            1
        ]
    );
    for array in [voxels.held_tag.len(), voxels.zonation.len()] {
        assert_eq!(array, grid.len());
    }
    assert_eq!(voxels.fractions.len(), grid.len());
}

#[test]
fn the_slab_s_top_voxels_are_partial() {
    let voxels = voxelize(&slab(), 3, 10.0).unwrap();
    let grid = voxels.grid;
    assert_eq!(grid.dims[2], 8, "75 um in layers of 10 um");
    assert_eq!(grid.min_um[2], 0.0);
    let voxels = &voxels;
    let layer = |k: usize| {
        (0..grid.len())
            .filter(|&v| grid.ijk(v)[2] == k && free(voxels, v))
            .map(|v| voxels.fractions.tissue(v))
            .collect::<Vec<f32>>()
    };
    let top = layer(7);
    assert!(!top.is_empty());
    assert!(
        top.iter().all(|&t| t <= 0.5),
        "a top voxel above half tissue"
    );
    let halves = top.iter().filter(|&&t| t == 0.5).count();
    assert!(
        halves * 10 > top.len() * 9,
        "{halves} of {} top voxels at tissue 0.5",
        top.len()
    );
    assert!(layer(6).contains(&1.0), "no whole voxel below the top");
}

#[test]
fn a_slab_s_lumen_is_its_veins_within_the_border_and_under_its_height() {
    // A slab of 72 um at 10 um, its top layer's centres at 75 um, above H: each voxel's lumen is
    // the share of its 64 samples in a vein, within the outer border (`Lobules3d::border_distance`
    // above 0) and at or below H. A vein's voxel of the top layer, held as its column is, counts
    // its samples below H (a quarter: those at 71.25 um), so it is a lumen as seen from above; a
    // vein's voxel past the border has none; the lumen and the tissue add up to at most 1.
    let mut spec = slab();
    let height = 72.0;
    spec.axial.as_mut().unwrap().height_um = height;
    let lobules = Lobules3d::new(&spec).unwrap();
    let voxels = voxelize(&spec, 3, 10.0).unwrap();
    let grid = voxels.grid;
    let h = grid.voxel_um;
    // the samples of a voxel, stratified 4 x 4 x 4, as the tissue's
    let samples = |v: usize| -> Vec<[f64; 3]> {
        let [i, j, k] = grid.ijk(v);
        let at = |axis: usize, index: usize, s: usize| {
            grid.min_um[axis] + (index as f64 + (s as f64 + 0.5) / 4.0) * h
        };
        (0..64)
            .map(|s| [at(0, i, s % 4), at(1, j, s / 4 % 4), at(2, k, s / 16)])
            .collect()
    };
    let (mut top_veins, mut beyond) = (0, 0);
    for v in 0..grid.len() {
        let c = centre(&voxels, v);
        let lumen = voxels.lumen[v];
        assert!(
            lumen + voxels.fractions.tissue(v) <= 1.0 + 1e-6,
            "voxel {v} at {c:?}"
        );
        // where the veins are near, the share checked sample by sample
        if voxels.held_tag[v] != 0 || lumen > 0.0 {
            let inside = samples(v)
                .iter()
                .filter(|p| {
                    p[2] <= height
                        && lobules.border_distance(**p) > 0.0
                        && lobules
                            .vessel_distance([p[0], p[1], p[2].clamp(0.0, height)])
                            .0
                            < 0.0
                })
                .count();
            assert_eq!(lumen, inside as f32 / 64.0, "voxel {v} at {c:?}");
        }
        if voxels.held_tag[v] != 0
            && grid.ijk(v)[2] == 7
            && lobules.border_distance([c[0], c[1], height]) > h
        {
            assert!(
                lumen > 0.0 && lumen <= 0.25,
                "a top vein voxel {v} at {c:?}: {lumen}"
            );
            top_veins += 1;
        }
        if voxels.held_tag[v] != 0 && lobules.border_distance(c) < -h {
            assert_eq!(lumen, 0.0, "a vein voxel {v} past the border at {c:?}");
            beyond += 1;
        }
    }
    assert!(top_veins > 0, "no vein voxel in the top layer");
    assert!(beyond > 0, "no vein voxel past the border");
}

#[test]
fn the_slab_s_outer_cut_takes_its_bottom_and_top() {
    // The 75 um slab at 10 um: every free voxel of its bottom and top layers is on the outer cut
    // (the faces along z count in 3D), and one between them only beside the outside along x or
    // y; no held voxel and no voxel without tissue is.
    let voxels = voxelize(&slab(), 3, 10.0).unwrap();
    let grid = voxels.grid;
    let [nx, ny, nz] = grid.dims;
    let outside = |v: usize| voxels.held_tag[v] == 0 && voxels.fractions.tissue(v) == 0.0;
    let mut layers = [0usize; 2];
    for v in 0..grid.len() {
        let [i, j, k] = grid.ijk(v);
        if !free(&voxels, v) {
            assert!(!voxels.outer_cut[v], "voxel {:?}", grid.ijk(v));
            continue;
        }
        let lateral = (i == 0 || j == 0 || i + 1 == nx || j + 1 == ny)
            || [v - 1, v + 1, v - nx, v + nx].into_iter().any(outside);
        let end = k == 0 || k + 1 == nz;
        assert_eq!(
            voxels.outer_cut[v],
            end || lateral,
            "voxel {:?}",
            grid.ijk(v)
        );
        if end {
            layers[usize::from(k > 0)] += 1;
        }
    }
    assert!(
        layers.iter().all(|&n| n > 1000),
        "{layers:?} free voxels at the bottom and top"
    );
}

/// Checks the outer cut of `voxels` against the lobules' border on its own, not by the faces the
/// engine looks at: `border` is the signed distance to the outer border at a point (positive in
/// the tissue, zero on the border; [`Lobules::border_distance`] is a lower bound of the distance
/// but exact in its zero), `vessel` the signed distance to the nearest vessel wall, `height` the
/// slab's height in 3D (`None` in 2D).
///
/// - Every voxel on the cut lies by the border: a point of the border within 1.5 voxel edges of
///   its centre in its own plane of `z` (a free voxel beside one of no tissue past the border
///   has the border between a sample of its own and one of its neighbour's, 1.43 edges at most
///   apart from its centre), or, in 3D, in the bottom or the top layer.
/// - The cut follows the border without a gap: at each of 720 points of the border, on rays
///   from the grid's centre in the plane of each layer's centre, at least two voxel edges from
///   every vein, a voxel within one voxel of the point's own (its 3 x 3 neighbours in the layer)
///   is on the cut.
fn check_outer_cut_against_the_border(
    voxels: &LobuleVoxels,
    border: impl Fn([f64; 3]) -> f64,
    vessel: impl Fn([f64; 3]) -> f64,
    height: Option<f64>,
) {
    let grid = voxels.grid;
    let h = grid.voxel_um;
    let [nx, ny, nz] = grid.dims;
    let ring = |c: [f64; 3], r: f64| {
        (0..64).map(move |n| {
            let a = std::f64::consts::TAU * f64::from(n) / 64.0;
            [c[0] + r * a.cos(), c[1] + r * a.sin(), c[2]]
        })
    };
    let mut on_cut = 0;
    for v in (0..grid.len()).filter(|&v| voxels.outer_cut[v]) {
        on_cut += 1;
        let c = centre(voxels, v);
        // In 3D the slab's bottom and top, cuts of the tissue too.
        let end = height.is_some_and(|top| c[2] <= h || c[2] >= top - h);
        let by_the_border = ring(c, 1.5 * h).any(|p| border(p) <= 0.0);
        assert!(
            end || by_the_border,
            "voxel {:?} on the cut lies farther than 1.5 edges from the border",
            grid.ijk(v)
        );
    }
    assert!(on_cut > 0);
    let lo = grid.min_um;
    let hi: [f64; 3] = std::array::from_fn(|a| lo[a] + h * grid.dims[a] as f64);
    let reach = (hi[0] - lo[0]).hypot(hi[1] - lo[1]);
    let mut points = 0;
    for k in 0..nz {
        let z = grid.centre_um([0, 0, k])[2];
        let o = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, z];
        for n in 0..720 {
            let a = std::f64::consts::TAU * f64::from(n) / 720.0;
            let at = |r: f64| [o[0] + r * a.cos(), o[1] + r * a.sin(), z];
            let (mut inside, mut outside) = (0.0, reach);
            assert!(border(at(inside)) > 0.0 && border(at(outside)) < 0.0);
            while outside - inside > 1e-6 * h {
                let mid = (inside + outside) / 2.0;
                if border(at(mid)) > 0.0 {
                    inside = mid;
                } else {
                    outside = mid;
                }
            }
            let p = at(inside);
            if vessel(p) < 2.0 * h {
                continue;
            }
            points += 1;
            let i = ((p[0] - lo[0]) / h).floor() as usize;
            let j = ((p[1] - lo[1]) / h).floor() as usize;
            let near = (i.saturating_sub(1)..(i + 2).min(nx))
                .flat_map(|i| (j.saturating_sub(1)..(j + 2).min(ny)).map(move |j| (i, j)))
                .any(|(i, j)| voxels.outer_cut[grid.index([i, j, k])]);
            assert!(near, "no voxel of the cut by the border at {p:?}");
        }
    }
    assert!(points > 400, "{points} points of the border checked");
}

#[test]
fn the_outer_cut_follows_the_lobules_border() {
    // The 2D lobule at 10 um and the 75 um slab at 10 um, their cuts checked against the
    // lobules' signed distances, by `check_outer_cut_against_the_border`.
    let spec = flat();
    let lobules = Lobules::new(&spec).unwrap();
    check_outer_cut_against_the_border(
        &voxelize(&spec, 2, 10.0).unwrap(),
        |p| lobules.border_distance([p[0], p[1]]),
        |p| lobules.vessel_distance([p[0], p[1]]).0,
        None,
    );
    let spec = slab();
    let lobules = Lobules3d::new(&spec).unwrap();
    let height = spec.axial.unwrap().height_um;
    check_outer_cut_against_the_border(
        &voxelize(&spec, 3, 10.0).unwrap(),
        |p| lobules.border_distance(p),
        |p| lobules.vessel_distance(p).0,
        Some(height),
    );
}

#[test]
fn a_top_layer_under_half_tissue_is_held_and_zoned_at_the_slab_s_height() {
    // A slab of 72 um at 10 um: 8 layers, the top one's centres at 75 um, above the tissue's
    // top (its samples at 71.25 um alone below it: a quarter of tissue). The top layer's
    // centres are taken at the slab's height: each voxel is held as the veins at (x, y, H) hold
    // it, so a vein holds its column to the top and no rounded cap above H thins it, and its
    // zonation is the position at (x, y, H).
    let mut spec = slab();
    let height = 72.0;
    spec.axial.as_mut().unwrap().height_um = height;
    let lobules = Lobules3d::new(&spec).unwrap();
    let voxels = voxelize(&spec, 3, 10.0).unwrap();
    let grid = voxels.grid;
    assert_eq!(grid.dims[2], 8);
    let top: Vec<usize> = (0..grid.len()).filter(|&v| grid.ijk(v)[2] == 7).collect();
    let mut tags = [0usize; 3];
    for &v in &top {
        let c = centre(&voxels, v);
        assert_eq!(c[2], 75.0);
        let at = [c[0], c[1], height];
        let (d, vessel) = lobules.vessel_distance(at);
        let expected = match vessel {
            _ if d >= 0.0 => 0,
            Vessel::Portal(_) => 1,
            Vessel::Central(_) => 2,
        };
        assert_eq!(voxels.held_tag[v], expected, "voxel {v} at {c:?}");
        tags[usize::from(expected)] += 1;
        assert_eq!(
            voxels.zonation[v].to_bits(),
            (lobules.position(at) as f32).to_bits(),
            "voxel {v} at {c:?}"
        );
        if free(&voxels, v) {
            assert!(voxels.fractions.tissue(v) <= 0.25, "voxel {v} at {c:?}");
        }
    }
    assert!(
        tags[1] > 0 && tags[2] > 0,
        "the top layer's held voxels: {tags:?}"
    );
    let quarters = top
        .iter()
        .filter(|&&v| free(&voxels, v) && voxels.fractions.tissue(v) == 0.25)
        .count();
    assert!(quarters > 0, "no top voxel at a quarter of tissue");
}

#[test]
fn every_vein_holds_voxels_of_its_tag() {
    let spec = flat();
    let lobules = Lobules::new(&spec).unwrap();
    let voxels = voxelize(&spec, 2, 5.0).unwrap();
    assert_eq!(lobules.veins().len(), 1);
    assert_eq!(lobules.corners().len(), 6);
    let holds = |at: [f64; 2], r: f64, tag: u8| {
        (0..voxels.grid.len()).any(|v| {
            let c = centre(&voxels, v);
            voxels.held_tag[v] == tag && (c[0] - at[0]).hypot(c[1] - at[1]) < r
        })
    };
    for &vein in lobules.veins() {
        assert!(
            holds(vein, spec.centre.radius_um, 2),
            "central vein {vein:?}"
        );
    }
    for &corner in lobules.corners() {
        assert!(
            holds(corner, spec.corner.radius_um, 1),
            "portal vein {corner:?}"
        );
    }
    // Each held voxel's centre lies in a vein of its tag, each other voxel's in none.
    for v in 0..voxels.grid.len() {
        let c = centre(&voxels, v);
        let (d, vessel) = lobules.vessel_distance([c[0], c[1]]);
        let tag = match vessel {
            _ if d >= 0.0 => 0,
            Vessel::Portal(_) => 1,
            Vessel::Central(_) => 2,
        };
        assert_eq!(voxels.held_tag[v], tag, "voxel {v} at {c:?}");
    }
}

#[test]
fn the_shipped_lobules_of_seven_reach_every_vein_at_a_coarse_edge() {
    // The scenes the command line maps beyond the one lobule: rings 1 in 2D (seven lobules, the
    // outer border cutting the outer corners' veins, jittered) at 10 and 5 um, and the curved
    // tubes of rings 1 in 3D at 10 um. Each voxelizes: `LobuleVoxels::new` refuses a vein that
    // holds no voxel beside the tissue, naming it, so every vein holds one; both walls held.
    let lobules3d = lobules_dir().join("../lobules3d");
    for (path, voxel_um) in [
        (lobules_dir().join("ring1.scene.json"), 10.0),
        (lobules_dir().join("ring1.scene.json"), 5.0),
        (lobules3d.join("lobules7_h150.scene.json"), 10.0),
    ] {
        let (spec, dimension) = scene(&path);
        let voxels = voxelize(&spec, dimension, voxel_um)
            .unwrap_or_else(|e| panic!("{} at {voxel_um} um: {e}", path.display()));
        for tag in [1, 2] {
            assert!(
                voxels.held_tag.contains(&tag),
                "{} at {voxel_um} um: no voxel of tag {tag}",
                path.display()
            );
        }
        assert_eq!(
            voxels.grid.dims[2] == 1,
            dimension == 2,
            "{}",
            path.display()
        );
    }
}

#[test]
fn a_vein_without_a_voxel_centre_is_refused_naming_it() {
    let spec = flat();
    let lobules = Lobules::new(&spec).unwrap();
    let error = voxelize(&spec, 2, 60.0).unwrap_err();
    let message = error.to_string();
    assert!(matches!(error, VoxelError::Contract(_)), "{message}");
    assert!(message.contains("portal"), "{message}");
    assert!(message.contains("voxel_um 60"), "{message}");
    let named = (lobules.corners().iter())
        .any(|c| message.contains(&format!("({:.1}, {:.1})", c[0], c[1])));
    assert!(named, "no portal vein's centre in: {message}");
}

#[test]
fn a_wall_face_carries_the_distance_to_the_wall() {
    // The central vein's radius set so that its wall crosses the row of voxel centres nearest
    // the vein's centre 2 um to the -x side of a voxel's centre: the voxel is free, its -x
    // neighbour held.
    let mut spec = flat();
    let h = 5.0;
    let grid = voxelize(&spec, 2, h).unwrap().grid;
    let vein = Lobules::new(&spec).unwrap().veins()[0];
    let j = ((vein[1] - grid.min_um[1]) / h).floor() as usize;
    let dy = grid.centre_um([0, j, 0])[1] - vein[1];
    let i = ((vein[0] + 35.0 - grid.min_um[0]) / h).ceil() as usize;
    let x = grid.centre_um([i, j, 0])[0] - vein[0];
    spec.centre.radius_um = (x - 2.0).hypot(dy);

    let voxels = voxelize(&spec, 2, h).unwrap();
    let v = voxels.grid.index([i, j, 0]);
    assert!(free(&voxels, v));
    assert_eq!(voxels.held_tag[v - 1], 2);
    // The direction -x is 2 in the order of a row (-z, -y, -x, +x, +y, +z).
    let key = 6 * v as u64 + 2;
    let face = (voxels.wall_faces.iter()).find(|f| f.key == key).unwrap();
    assert!((face.theta - 0.4).abs() < 1e-6, "theta {}", face.theta);
    // Sorted by key, each once, every one between a free voxel and a held one, theta in
    // [1/8, 1].
    assert!(voxels.wall_faces.windows(2).all(|w| w[0].key < w[1].key));
    let dims = voxels.grid.dims;
    let stride = [1, dims[0], dims[0] * dims[1]];
    for face in &voxels.wall_faces {
        let (v, k) = ((face.key / 6) as usize, (face.key % 6) as usize);
        let w = if k < 3 {
            v - stride[2 - k]
        } else {
            v + stride[k - 3]
        };
        assert!(free(&voxels, v) && voxels.held_tag[w] != 0, "{face:?}");
        assert!((0.125..=1.0).contains(&face.theta), "{face:?}");
    }
}

#[test]
fn the_zonation_of_a_voxel_is_the_position_at_its_centre() {
    let spec = flat();
    let lobules = Lobules::new(&spec).unwrap();
    let voxels = voxelize(&spec, 2, 5.0).unwrap();
    for v in 0..voxels.grid.len() {
        let c = centre(&voxels, v);
        assert_eq!(
            voxels.zonation[v].to_bits(),
            (lobules.position([c[0], c[1]]) as f32).to_bits(),
            "voxel {v}"
        );
    }
    let spec = slab();
    let lobules = Lobules3d::new(&spec).unwrap();
    let voxels = voxelize(&spec, 3, 10.0).unwrap();
    for v in (0..voxels.grid.len()).step_by(37) {
        let c = centre(&voxels, v);
        assert_eq!(
            voxels.zonation[v].to_bits(),
            (lobules.position(c) as f32).to_bits(),
            "voxel {v}"
        );
    }
}

/// A change of a lobule's voxels.
type Change = Box<dyn Fn(&mut LobuleVoxels)>;

#[test]
fn assemble_lobule_refuses_unsorted_or_malformed_wall_faces() {
    // The perfusion reads a wall face's `theta` by a binary search over the sorted keys
    // (`PerfusionProblem::wall_face`, the device's `held_weight`), and finds the face from its
    // key: faces out of order, of a voxel outside the grid or towards no neighbour, from a voxel
    // that is not free or to one that is not held, or of a `theta` outside [1/8, 1] are refused
    // before they are read.
    let (spec, voxels, _, study) = spt_lobule(5.0);
    let perfusion = study.perfusion.as_ref().unwrap();
    let grid = voxels.grid;
    let n = grid.len() as u64;
    let first = voxels.wall_faces[0];
    let interior = (0..grid.len())
        .find(|&v| {
            let [i, j, _] = grid.ijk(v);
            i > 0
                && j > 0
                && (i + 1, j + 1) < (grid.dims[0], grid.dims[1])
                && [v - 1, v + 1, v - grid.dims[0], v + grid.dims[0], v]
                    .iter()
                    .all(|&w| free(&voxels, w))
        })
        .unwrap() as u64;
    let held = (0..grid.len()).find(|&v| voxels.held_tag[v] != 0).unwrap() as u64;
    let cases: Vec<(&str, Change)> = vec![
        ("not sorted", Box::new(|v| v.wall_faces.swap(0, 1))),
        ("not sorted", Box::new(move |v| v.wall_faces.push(first))),
        (
            "outside the grid",
            Box::new(move |v| {
                v.wall_faces.push(WallFace {
                    key: 6 * n,
                    ..first
                })
            }),
        ),
        // Towards -z of a grid one voxel thick: no neighbour.
        (
            "outside the grid",
            Box::new(move |v| {
                v.wall_faces = vec![WallFace {
                    key: 6 * interior,
                    ..first
                }]
            }),
        ),
        (
            "not free",
            Box::new(move |v| {
                v.wall_faces = vec![WallFace {
                    key: 6 * held + 3,
                    ..first
                }]
            }),
        ),
        (
            "not held",
            Box::new(move |v| {
                v.wall_faces = vec![WallFace {
                    key: 6 * interior + 3,
                    ..first
                }]
            }),
        ),
        ("theta", Box::new(|v| v.wall_faces[0].theta = f32::NAN)),
        ("theta", Box::new(|v| v.wall_faces[0].theta = 0.0)),
        ("theta", Box::new(|v| v.wall_faces[0].theta = 1.5)),
    ];
    for (expected, change) in cases {
        let mut broken = voxels.clone();
        change(&mut broken);
        let Err(error) = PerfusionProblem::assemble_lobule(&broken, &spec, perfusion) else {
            panic!("accepted, expected {expected:?}");
        };
        let message = error.to_string();
        assert!(matches!(error, VoxelError::Contract(_)), "{message}");
        assert!(
            message.contains(expected),
            "expected {expected:?} in: {message}"
        );
    }
    let mut untagged = voxels.clone();
    untagged.held_tag[held as usize] = 3;
    let Err(error) = PerfusionProblem::assemble_lobule(&untagged, &spec, perfusion) else {
        panic!("a held tag 3 accepted");
    };
    let message = error.to_string();
    assert!(message.contains("held tag 3"), "{message}");
}

/// Every value of the lobules' voxels and of their perfusion problem as bits, in a fixed order.
fn lobule_bits(voxels: &LobuleVoxels, problem: &PerfusionProblem) -> Vec<u64> {
    let grid = voxels.grid;
    let mut bits: Vec<u64> = (grid.min_um.iter().map(|x| x.to_bits()))
        .chain(grid.dims.iter().map(|&n| n as u64))
        .collect();
    for v in 0..grid.len() {
        bits.push(u64::from(voxels.fractions.tissue(v).to_bits()));
        bits.push(u64::from(voxels.held_tag[v]));
        bits.push(u64::from(voxels.zonation[v].to_bits()));
    }
    for face in &voxels.wall_faces {
        bits.extend([face.key, u64::from(face.theta.to_bits())]);
    }
    for axis in &problem.face_g {
        bits.extend(axis.iter().map(|g| g.to_bits()));
    }
    bits
}

#[test]
fn the_lobules_voxels_and_problem_are_the_same_on_one_and_four_threads() {
    // The voxels run a layer at a time and the faces of the problem on the threads of the pool:
    // the 2D lobule at 5 um and the slab at 10 um give the same bits on one thread and on four.
    let (_, _, _, study) = spt_lobule(5.0);
    let perfusion = study.perfusion.as_ref().unwrap();
    for (name, spec, dimension, h) in [("2D", flat(), 2, 5.0), ("slab", slab(), 3, 10.0)] {
        let on = |threads: usize| {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            pool.install(|| {
                let voxels = LobuleVoxels::new(&spec, dimension, h).unwrap();
                let problem = PerfusionProblem::assemble_lobule(&voxels, &spec, perfusion).unwrap();
                lobule_bits(&voxels, &problem)
            })
        };
        let one = on(1);
        assert!(
            one == on(4),
            "{name}: the bits differ on one thread and on four"
        );
    }
}

#[test]
fn the_lobule_perfusion_conserves_its_flow() {
    let (_, _, problem, _) = spt_lobule(5.0);
    assert_eq!(problem.held.len(), 2);
    assert_eq!(
        (problem.held[0].tag.as_str(), problem.held[0].inflow),
        ("portal_wall", true)
    );
    assert_eq!(
        (problem.held[1].tag.as_str(), problem.held[1].inflow),
        ("central_wall", false)
    );
    let solution = solve(
        &problem,
        &Device::Cpu { threads: 1 },
        Precision::Double,
        PERFUSION_RTOL,
    )
    .unwrap();
    let [portal, central] = solution.held_flow[..] else {
        panic!("{:?}", solution.held_flow);
    };
    assert!(portal > 0.0 && central < 0.0, "{portal} {central}");
    assert!(
        (portal + central).abs() <= 1e-9 * portal,
        "portal {portal} um^3/s, central {central} um^3/s"
    );
}

/// The totals of the store in `out` by their names.
fn totals(out: &Path) -> BTreeMap<String, Vec<f64>> {
    let store = out.join(RESULT_STORE);
    let storage = Arc::new(FilesystemStore::new(&store).unwrap());
    (std::fs::read_dir(store.join("totals")).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap().to_string();
            let array = Array::open(storage.clone(), &format!("/totals/{name}")).unwrap();
            let values: Vec<f64> = array.retrieve_array_subset(&array.subset_all()).unwrap();
            (name, values)
        })
        .collect()
}

/// The JSON of the file `path`.
fn json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The SPT lobule study over `end` s, its output times 0, `end / 2` and `end`, written into `dir`
/// with its scene that of `scene` where given ([`common::lobule::lobule_study`]).
fn spt_over(dir: &Path, end: f64, scene: Option<&Path>) -> PathBuf {
    lobule_study(dir, "spt_batched.study.json", |study| {
        study["time"]["end"] = Value::from(end);
        study["time"]["outputs"] = json!([0.0, end / 2.0, end]);
        if let Some(scene) = scene {
            study["scene"] = Value::from(scene.display().to_string());
        }
    })
}

/// The run of the lobule study `study` mapped to the voxel engine at 10 um on the CPU on one
/// thread into `out`, as `voxstrata run --engine voxel --voxel-um 10` runs it; asserts that every
/// balance closes to rounding, that S enters at the portal walls and P leaves at the central
/// walls by the end, and the parts of a lobule's store and summary. Returns the summary and the
/// totals.
fn run_mapped_lobule(study: &Path, out: &Path) -> (VoxelSummary, BTreeMap<String, Vec<f64>>) {
    let options = RunOptions {
        voxel_um: Some(10.0),
        ..RunOptions::new(DeviceChoice::Cpu, Some(1))
    };
    let summary = run(study, out, &options).unwrap();
    // The mapping the run ran, kept in the summary beside the results.
    let mapping = summary.mapping.as_ref().expect("a mapped run");
    assert_eq!(mapping.voxel_um, 10.0);
    assert!(mapping.differences.iter().any(|d| d.key == "mesh"));
    let totals = totals(out);
    let residuals: Vec<(&String, f64)> = (totals.iter())
        .filter(|(name, _)| name.ends_with(".residual"))
        .map(|(name, values)| (name, values.iter().fold(0.0f64, |m, r| m.max(r.abs()))))
        .collect();
    let last = |name: &str| *totals[name].last().unwrap();
    eprintln!(
        "{:?}: residuals {residuals:?}; S in {:.6e}, P out {:.6e} mM um^3",
        summary.grid.dims,
        last("S.inflow.portal_wall"),
        last("P.outflow.central_wall")
    );
    assert_eq!(residuals.len(), 1, "S's law closes S and P: {residuals:?}");
    assert!(residuals.iter().all(|&(_, r)| r <= 1e-12), "{residuals:?}");
    assert!(last("S.inflow.portal_wall") > 0.0);
    assert!(last("P.outflow.central_wall") > 0.0);
    for tag in ["portal_wall", "central_wall"] {
        for (field, way) in [("S", "inflow"), ("S", "outflow"), ("P", "inflow")] {
            assert!(totals.contains_key(&format!("{field}.{way}.{tag}")));
        }
    }
    // The lobule's perfusion: no terminals, the blood held at its two walls, in at the portal
    // walls and out at the central ones.
    let perfusion = &summary.perfusion;
    assert_eq!(perfusion.terminals, None);
    let held: Vec<&str> = perfusion.held.iter().map(|h| h.tag.as_str()).collect();
    assert_eq!(held, ["portal_wall", "central_wall"]);
    let (portal, central) = (
        perfusion.held[0].flow_um3_per_s,
        perfusion.held[1].flow_um3_per_s,
    );
    assert!(portal > 0.0 && central < 0.0, "{portal} {central}");
    // The store: the zonation and the veins beside the properties of every run, no vessels.
    let store = out.join(RESULT_STORE);
    let root = json(&store.join("zarr.json"));
    let meta = &root["attributes"]["voxstrata"];
    assert_eq!(
        meta["properties"],
        json!([
            "pressure",
            "lumen_fraction",
            "tissue_fraction",
            "zonation",
            "velocity_x",
            "velocity_y",
            "velocity_z"
        ])
    );
    assert!(store.join("properties/zonation/0/zarr.json").is_file());
    assert_eq!(
        meta["tags"],
        json!(["portal_wall", "central_wall", "field_cut"])
    );
    assert!(store.join("tags/0/zarr.json").is_file());
    assert!(!store.join("properties/held_tag").exists());
    assert!(!store.join("vessels").exists());
    // The record: the study's file as given, the mapped study resolved, no vessel set.
    let record = &meta["provenance"];
    assert!(record["simulation"]["vessels"].is_null(), "{record}");
    assert_eq!(
        record["simulation"]["study"]["name"],
        study.file_name().unwrap().to_str().unwrap()
    );
    assert_eq!(record["settings"]["voxel"]["voxel_um"], 10.0);
    assert!(record["settings"]["perfusion"].get("k_along").is_none());
    (summary, totals)
}

#[test]
fn a_2d_spt_lobule_runs_and_balances() {
    // The SPT study of the 2D lobule mapped to the voxel engine at 10 um, over 600 s on the CPU:
    // S held at 5 mM at the portal walls enters there, the cells make P, which leaves at the
    // central walls; the law of S and P closes to rounding at every curve time; the store has the
    // zonation and the veins and no vessels.
    let dir = studies::scratch("lobule", "spt-2d");
    let study = spt_over(&dir, 600.0, None);
    let (summary, totals) = run_mapped_lobule(&study, &dir.join("out"));
    assert_eq!(summary.grid.dims[2], 1, "one voxel thick");
    assert_eq!(*totals["time"].last().unwrap(), 600.0);
    let cells = summary.cells.as_ref().unwrap();
    // The split steps of 120 s, the output time 300 s splitting the third in two: six.
    assert_eq!(cells.split_steps, 6, "{cells:?}");
    // The zonation stored where the voxel holds tissue, from 0 to 1.
    let (_, zonation) = zarr_level(&dir.join("out"), "properties/zonation/0");
    let (low, high) = (zonation.iter())
        .filter(|z| !z.is_nan())
        .fold((1.0f32, 0.0f32), |(lo, hi), &z| (lo.min(z), hi.max(z)));
    assert!(low < 0.1 && high > 0.9, "{low} {high}");
}

#[test]
fn a_mapped_lobule_study_without_cells_steps_at_its_dt() {
    // The SPT study's fields without its cells, in steps of 10 s over 40 s, mapped at 10 um: four
    // steps, not the forty of a curve time a second, the engine's default without cells.
    let dir = studies::scratch("lobule", "no-cells");
    let study = lobule_study(&dir, "spt_batched.study.json", |study| {
        study.as_object_mut().unwrap().remove("cells");
        study["time"]["end"] = Value::from(40.0);
        study["time"]["dt"] = Value::from(10.0);
        study["time"]["outputs"] = json!([0.0, 20.0, 40.0]);
    });
    let options = RunOptions {
        voxel_um: Some(10.0),
        ..RunOptions::new(DeviceChoice::Cpu, Some(1))
    };
    let summary = run(&study, &dir.join("out"), &options).unwrap();
    for batch in &summary.transport_batches {
        assert_eq!(batch.steps, 4, "{:?}", batch.fields);
    }
    assert_eq!(
        totals(&dir.join("out"))["time"],
        [0.0, 10.0, 20.0, 30.0, 40.0]
    );
}

#[test]
fn a_lobule_store_has_its_walls_and_outer_cut_as_tags() {
    // The 2D lobule's SPT fields without cells over 10 s at 10 um: its store's image `tags/` has
    // the scene's tags, the portal walls (`corner.tag`) bit 0, the central walls (`centre.tag`)
    // bit 1 and its outer cut (`outer_tag`) bit 2: bits 0 and 1 are the veins each voxel's centre
    // lies in, bit 2 the free voxels (tissue, no vein) beside the grid's side in x or y or
    // beside a voxel of no tissue and no vein. The store has no `properties/held_tag`.
    let dir = studies::scratch("lobule", "tags");
    let study = lobule_study(&dir, "spt_batched.study.json", |study| {
        study.as_object_mut().unwrap().remove("cells");
        study["time"]["end"] = Value::from(10.0);
        study["time"]["dt"] = Value::from(10.0);
        study["time"]["outputs"] = json!([0.0, 10.0]);
    });
    let options = RunOptions {
        voxel_um: Some(10.0),
        ..RunOptions::new(DeviceChoice::Cpu, Some(2))
    };
    let out = dir.join("out");
    run(&study, &out, &options).unwrap();
    let store = out.join(RESULT_STORE);
    let meta = &json(&store.join("zarr.json"))["attributes"]["voxstrata"];
    let spec = flat();
    assert_eq!(
        meta["tags"],
        json!([spec.corner.tag, spec.centre.tag, spec.outer_tag])
    );
    // each a boundary of the field, where the finite elements draw its facets: the walls the
    // voxels of the veins, outside the domain, the outer cut the layer of tissue inside it
    assert_eq!(
        meta["tag_kinds"],
        json!(["boundary_outside", "boundary_outside", "boundary_inside"])
    );
    assert!(!store.join("properties/held_tag").exists());
    let names: Vec<&str> = (meta["properties"].as_array().unwrap().iter())
        .map(|p| p.as_str().unwrap())
        .collect();
    assert!(!names.contains(&"held_tag"), "{names:?}");
    let group = json(&store.join("tags/zarr.json"));
    assert_eq!(group["attributes"]["voxstrata"]["kind"], "tags");
    // its domain, where the boundaries are drawn: the voxels its field covers, with a cell (some
    // tissue, held by no vein), as `zonation` has a value
    assert_eq!(meta["domain"], true);
    let (_, zonation) = zarr_level(&out, "properties/zonation/0");
    let domain = Array::open(Arc::new(FilesystemStore::new(&store).unwrap()), "/domain/0").unwrap();
    let inside: Vec<u8> = domain.retrieve_array_subset(&domain.subset_all()).unwrap();
    assert_eq!(inside.len(), zonation.len());
    for (v, &d) in inside.iter().enumerate() {
        assert_eq!(d == 1, zonation[v].is_finite(), "voxel {v}");
    }

    let voxels = voxelize(&spec, 2, 10.0).unwrap();
    let grid = voxels.grid;
    let tags = Array::open(Arc::new(FilesystemStore::new(&store).unwrap()), "/tags/0").unwrap();
    assert_eq!(tags.shape(), [1, grid.dims[1] as u64, grid.dims[0] as u64]);
    let bits: Vec<u8> = tags.retrieve_array_subset(&tags.subset_all()).unwrap();
    let (_, tissue) = zarr_level(&out, "properties/tissue_fraction/0");
    let [nx, ny, _] = grid.dims;
    let outside = |v: usize| voxels.held_tag[v] == 0 && voxels.fractions.tissue(v) == 0.0;
    let mut cut = 0;
    for (v, &b) in bits.iter().enumerate() {
        assert_eq!(b & 0b11, voxels.held_tag[v], "voxel {:?}", grid.ijk(v));
        assert_eq!(b & !0b111, 0, "voxel {:?}: {b}", grid.ijk(v));
        let [i, j, _] = grid.ijk(v);
        let beside = (i == 0 || j == 0 || i + 1 == nx || j + 1 == ny)
            || [(i > 0, v.wrapping_sub(1)), (i + 1 < nx, v + 1)]
                .into_iter()
                .chain([(j > 0, v.wrapping_sub(nx)), (j + 1 < ny, v + nx)])
                .any(|(within, w)| within && outside(w));
        let expected = free(&voxels, v) && beside;
        assert_eq!(b & 0b100 != 0, expected, "voxel {:?}", grid.ijk(v));
        if b & 0b100 != 0 {
            assert!(tissue[v] > 0.0, "voxel {:?}", grid.ijk(v));
            cut += 1;
        }
        // each tag on the side of the domain its kind names
        if b & 0b11 != 0 {
            assert_eq!(inside[v], 0, "wall voxel {:?}", grid.ijk(v));
        }
        if b & 0b100 != 0 {
            assert_eq!(inside[v], 1, "cut voxel {:?}", grid.ijk(v));
        }
    }
    // The hexagon's border of six sides of 300 um less the portal veins at its corners: a voxel
    // of 10 um per step along the longer axis of each side, some 130 of them.
    assert!((100..200).contains(&cut), "{cut} voxels of the outer cut");
    // Its lumen fraction is its veins' share within the outer border (`LobuleVoxels::lumen`),
    // none beyond it: the corners' veins past the border and the space about the lobules hold
    // no lumen, so a viewer draws no lumen outside the lobules (the finite elements draw nothing
    // there).
    let (_, lumen) = zarr_level(&out, "properties/lumen_fraction/0");
    let lobules = Lobules::new(&spec).unwrap();
    let h = grid.voxel_um;
    let mut beyond = 0;
    for v in 0..grid.len() {
        let c = grid.centre_um(grid.ijk(v));
        let at = grid.ijk(v);
        assert_eq!(lumen[v], voxels.lumen[v], "voxel {at:?}");
        assert!(lumen[v] + tissue[v] <= 1.0 + 1e-6, "voxel {at:?}");
        let border = lobules.border_distance([c[0], c[1]]);
        if voxels.held_tag[v] != 0 && border > h {
            assert!(lumen[v] > 0.0, "a vein well within the border, {at:?}");
        }
        if border < -h {
            assert_eq!(lumen[v], 0.0, "well beyond the border, {at:?}");
            if voxels.held_tag[v] != 0 {
                beyond += 1;
            }
        }
    }
    // the corners' portal veins reach past the hexagon: some of their voxels lie beyond it
    assert!(beyond > 0, "no vein voxel beyond the border");
    // A lobule has no vessel trees: its totals have no amount in a lumen, which would read 0.
    let totals = json(&store.join("totals/zarr.json"));
    let names = totals["attributes"]["names"].as_array().unwrap();
    assert!(
        names
            .iter()
            .any(|n| n.as_str().unwrap().ends_with(".amount.blood"))
    );
    assert!(
        !names.iter().any(|n| n.as_str().unwrap().contains("lumen")),
        "{names:?}"
    );
}

#[test]
fn a_lobule_study_whose_region_misses_the_grid_is_refused_before_anything_is_written() {
    // A voxel study of the 2D lobule (its tissue isotropic, its voxel edge 10 um) with a region
    // far beyond the lobule: the run checks the regions against the grid the lobules make, before
    // it voxelizes and before an earlier run's outputs go.
    let dir = studies::scratch("lobule", "region-off-grid");
    let study = lobule_study(&dir, "spt_batched.study.json", |study| {
        let perfusion = study["perfusion"].as_object_mut().unwrap();
        perfusion.remove("k_along");
        perfusion.remove("direction");
        study["voxel"] = json!({
            "voxel_um": 10.0,
            "regions": [{"id": "far", "min_um": [1.0e6, 0.0, -10.0], "max_um": [1.1e6, 1.0e5, 1.0e5]}]
        });
    });
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("summary.json"), "an earlier run's\n").unwrap();
    let error = run(&study, &out, &RunOptions::new(DeviceChoice::Cpu, Some(1))).unwrap_err();
    let message = error.to_string();
    assert!(matches!(error, VoxelError::Contract(_)), "{message}");
    assert!(
        message.contains("voxel.regions[0] 'far': the box [1000000, 1100000) um on x holds no voxel centre of the grid"),
        "{message}"
    );
    assert_eq!(
        std::fs::read_to_string(out.join("summary.json")).unwrap(),
        "an earlier run's\n"
    );
    assert!(!out.join(RESULT_STORE).exists());
}

#[test]
fn a_lobule_scene_whose_tag_holds_a_slash_is_refused_before_anything_is_written() {
    // The 2D lobule's scene with its outer tag `field/cut`, which would name a bit of the store's
    // tags/ and no node can: the scene is refused as the run loads it, before it voxelizes and
    // before an earlier run's outputs go.
    let dir = studies::scratch("lobule", "slash-tag");
    let mut scene: Value =
        serde_json::from_str(&std::fs::read_to_string(lobules_dir().join("scene.json")).unwrap())
            .unwrap();
    scene["mesh"]["outer_tag"] = json!("field/cut");
    let scene_path = dir.join("scene.json");
    std::fs::write(&scene_path, scene.to_string()).unwrap();
    let study = spt_over(&dir, 10.0, Some(&scene_path));
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("summary.json"), "an earlier run's\n").unwrap();
    let options = RunOptions {
        voxel_um: Some(10.0),
        ..RunOptions::new(DeviceChoice::Cpu, Some(1))
    };
    let error = run(&study, &out, &options).unwrap_err();
    let message = error.to_string();
    assert!(matches!(error, VoxelError::Contract(_)), "{message}");
    assert!(
        message.contains("outer_tag") && message.contains("'field/cut'"),
        "{message}"
    );
    assert_eq!(
        std::fs::read_to_string(out.join("summary.json")).unwrap(),
        "an earlier run's\n"
    );
    assert!(!out.join(RESULT_STORE).exists());
}

#[test]
fn a_slab_runs_and_balances() {
    // The SPT study on the 3D slab of 75 um mapped at 10 um, over 300 s on the CPU: eight layers,
    // the top one partial; the same balance, inflow and outflow as the 2D lobule's.
    let dir = studies::scratch("lobule", "spt-slab");
    let study = spt_over(&dir, 300.0, Some(&slab_h75()));
    let (summary, _) = run_mapped_lobule(&study, &dir.join("out"));
    assert_eq!(summary.grid.dims[2], 8);
}

/// The shape and the values of the array `path` of the store in `out`.
fn zarr_level(out: &Path, path: &str) -> (Vec<u64>, Vec<f32>) {
    let storage = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
    let array = Array::open(storage, &format!("/{path}")).unwrap();
    let values: Vec<f32> = array.retrieve_array_subset(&array.subset_all()).unwrap();
    (array.shape().to_vec(), values)
}

#[test]
fn a_flat_grid_s_levels_stay_one_voxel_thick() {
    // Review Focus 3: the 2D lobule at 2.5 um (228 x 260 x 1 voxels, four levels) mapped without
    // its cells, its images written from level 2 and its MRI at level 1: every level of every
    // image the store holds is one voxel thick, and the MRI is written at its level.
    let dir = studies::scratch("lobule", "flat-levels");
    let source = lobule_study(&dir, "spt_batched.study.json", |study| {
        study.as_object_mut().unwrap().remove("cells");
        study["time"]["end"] = Value::from(20.0);
        study["time"]["outputs"] = json!([0.0, 20.0]);
    });
    let study = Study::load(&source).unwrap();
    let scene = Scene::load(&study.scene).unwrap();
    let mapped = lobule_voxel_study(&study, &scene, 2.5, None).unwrap().study;
    let mut mapped = serde_json::to_value(&mapped).unwrap();
    mapped["voxel"]["images"] = json!([{"level": 2}]);
    mapped["voxel"]["mri"] = json!({"level": 1, "field_t": 3.0, "agents": [{"field": "S"}]});
    let path = dir.join("mapped.study.json");
    std::fs::write(&path, mapped.to_string()).unwrap();
    let out = dir.join("out");
    let summary = run(&path, &out, &RunOptions::new(DeviceChoice::Cpu, Some(1))).unwrap();
    assert_eq!(summary.grid.dims, [228, 260, 1]);
    let levels = contracts::level_dims(summary.grid.dims);
    assert_eq!(levels.len(), 4, "{levels:?}");
    let store = out.join(RESULT_STORE);
    let meta = json(&store.join("zarr.json"))["attributes"]["voxstrata"].clone();
    assert_eq!(meta["mri_level"], 1);
    let mut seen = 0;
    for group in ["properties", "fields"] {
        for entry in std::fs::read_dir(store.join(group)).unwrap() {
            let image = entry.unwrap().path();
            if !image.is_dir() {
                continue;
            }
            for (k, dims) in levels.iter().enumerate() {
                let level = image.join(k.to_string()).join("zarr.json");
                let shape = json(&level)["shape"].clone();
                let shape: Vec<u64> = serde_json::from_value(shape).unwrap();
                let space = &shape[shape.len() - 3..];
                assert_eq!(
                    space,
                    [1, dims[1] as u64, dims[0] as u64],
                    "{}",
                    level.display()
                );
                seen += 1;
            }
        }
    }
    assert!(seen >= 4 * 9, "{seen} levels");
    // The MRI at its level, written from there at both output times; the fields from level 2.
    let (shape, mri) = zarr_level(&out, "fields/mri/1");
    assert_eq!(shape, [2, 1, 130, 114]);
    assert!(mri.iter().any(|v| v.is_finite()), "the MRI is written");
    let (_, s) = zarr_level(&out, "fields/S/2");
    assert!(s.iter().any(|v| v.is_finite()), "S is written from level 2");
    let (_, finest) = zarr_level(&out, "fields/S/0");
    assert!(
        finest.iter().all(|v| v.is_nan()),
        "S is not written at level 0"
    );
}
