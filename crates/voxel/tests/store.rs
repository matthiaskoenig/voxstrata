//! The store `result/5`: OME-Zarr 0.5 multiscale images of the voxel grid on Zarr v3, sharded,
//! their coarse levels, metadata and ranges, the vessel pieces and the totals; and the writer of
//! a run's store on threads of its own.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use contracts::{
    GridMeta, ImageInfo, ImageKind, RESULT_VOXEL_CONTRACT, TagKind, VoxelOptions, VoxelResultMeta,
};
use rayon::ThreadPoolBuilder;
use serde_json::{Value, json};
use vessels::TreeId;
use voxel::run::output::{OutputJob, Writer};
use voxel::run::{DeviceChoice, RunOptions, run, run_with};
use voxel::store::{
    MovieSpec, OutputPlan, RESULT_STORE, Store, StoreOptions, Total, multiscale, rounded,
};
use voxel::testing::{field_infos, image_info};
use voxel::transport::PendingLevels;
use voxel::{Edge, Grid, Node, VesselGraph, VoxelError};
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;

mod common;

/// `f` on a rayon pool of `threads` threads, the pool the writer encodes its chunks on.
fn on_threads<T: Send>(threads: usize, f: impl FnOnce() -> T + Send) -> T {
    let pool = ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(f)
}

/// An empty output directory for the test `name`.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("voxel-store-{name}"));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The grid of `dims` voxels (x, y, z) of 10 um from the corner `[-50, 20, 1000]` um.
fn grid(dims: [usize; 3]) -> Grid {
    let min = [-50.0, 20.0, 1000.0];
    let max = std::array::from_fn(|a| min[a] + 10.0 * dims[a] as f64);
    Grid::new([min, max], 10.0).unwrap()
}

/// The root attributes of a store of `grid` with the output times `times`, the fields `fields`
/// and the properties `properties`.
fn meta(grid: &Grid, times: &[f64], fields: &[&str], properties: &[&str]) -> VoxelResultMeta {
    VoxelResultMeta {
        contract: RESULT_VOXEL_CONTRACT.to_string(),
        grid: GridMeta {
            min_um: grid.min_um,
            voxel_um: grid.voxel_um,
            dims: grid.dims,
        },
        times: times.to_vec(),
        fields: fields.iter().map(|s| s.to_string()).collect(),
        properties: properties.iter().map(|s| s.to_string()).collect(),
        tags: Vec::new(),
        tag_kinds: Vec::new(),
        domain: false,
        mri_level: None,
        written: None,
        provenance: None,
    }
}

/// [`Store::create`] of the store in `out` with the description [`image_info`] of each field.
fn create(
    out: &Path,
    grid: &Grid,
    meta: &VoxelResultMeta,
    inputs: &[(&str, &[u8])],
) -> Result<Store, VoxelError> {
    Store::create(out, grid, meta, inputs, &field_infos(meta))
}

/// The JSON of the metadata `zarr.json` of the node `path` (`a/b`) of the store in `out`.
fn zarr_json(out: &Path, path: &str) -> Value {
    let file = out.join(RESULT_STORE).join(path).join("zarr.json");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file:?}: {e}"));
    serde_json::from_str(&text).unwrap()
}

/// The array `path` (`/a/b`) of the store in `out`.
fn open(out: &Path, path: &str) -> Array<FilesystemStore> {
    let storage = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
    Array::open(storage, path).unwrap()
}

/// The shape and the values of the array `path` of the store in `out`.
fn read<T: zarrs::array::ElementOwned>(out: &Path, path: &str) -> (Vec<u64>, Vec<T>) {
    let array = open(out, path);
    let values: Vec<T> = array.retrieve_array_subset(&array.subset_all()).unwrap();
    (array.shape().to_vec(), values)
}

/// A value per voxel of `grid`, `f` of its `(i, j, k)`.
fn per_voxel(grid: &Grid, f: impl Fn([usize; 3]) -> f32) -> Vec<f32> {
    (0..grid.len()).map(|n| f(grid.ijk(n))).collect()
}

#[test]
fn pyramid_levels_halve_until_one_chunk() {
    // 300 x 200 x 100 voxels: each level halves every axis, rounding up, until the image fits
    // one chunk of 64 voxels per axis.
    let expected = vec![[300, 200, 100], [150, 100, 50], [75, 50, 25], [38, 25, 13]];
    assert_eq!(contracts::level_dims([300, 200, 100]), expected);
    // One chunk is one level; a voxel past it is a second.
    assert_eq!(contracts::level_dims([64, 64, 64]), vec![[64, 64, 64]]);
    assert_eq!(contracts::level_dims([1, 1, 1]), vec![[1, 1, 1]]);
    assert_eq!(
        contracts::level_dims([65, 1, 3]),
        vec![[65, 1, 3], [33, 1, 2]]
    );

    // The store has those levels, as arrays z, y, x, and no more.
    let out = scratch("levels");
    let grid = grid([300, 200, 100]);
    let values = per_voxel(&grid, |[i, j, k]| (i + j + k) as f32);
    on_threads(1, || {
        let mut store = create(&out, &grid, &meta(&grid, &[], &[], &["p"]), &[]).unwrap();
        store
            .write_property("p", &image_info("p"), &values, None)
            .unwrap();
        store.finish().unwrap();
    });
    for (level, [nx, ny, nz]) in expected.iter().enumerate() {
        let array = open(&out, &format!("/properties/p/{level}"));
        assert_eq!(
            array.shape(),
            [*nz as u64, *ny as u64, *nx as u64],
            "level {level}"
        );
    }
    assert!(!out.join(RESULT_STORE).join("properties/p/4").exists());
}

#[test]
fn levels_past_the_alignment_from_level_4_equal_the_host_pyramid() {
    // Random values with NaN and weights with zeros on 300 x 200 x 70 voxels, halved down to one
    // voxel (ten levels): the levels past the alignment (5 to 9), made from level 4's means and
    // weights in double, as a run takes them from the device, are the host pyramid's bits.
    let dims = [300, 200, 70];
    let mut levels = vec![dims];
    while levels.last().unwrap().iter().any(|&n| n > 1) {
        levels.push(levels.last().unwrap().map(|n: usize| n.div_ceil(2)));
    }
    assert_eq!(levels.len(), 10);
    let n: usize = dims.iter().product();
    let draws = common::sweep::random_state(3 * n, 9);
    let values: Vec<f32> = (0..n)
        .map(|v| match draws[v] < 0.2 {
            true => f32::NAN,
            false => (10.0 * draws[n + v]) as f32,
        })
        .collect();
    let weights: Vec<f32> = (0..n)
        .map(|v| match draws[2 * n + v] {
            w if w < 0.2 => 0.0,
            w => (0.15 * w) as f32,
        })
        .collect();
    let host = on_threads(1, || {
        multiscale::coarse_levels(&levels, &values, Some(&weights), 5)
    });
    let past = on_threads(1, || {
        let mut level = multiscale::coarsen(
            dims,
            |v| f64::from(values[v]),
            |v| match values[v].is_nan() {
                true => 0.0,
                false => f64::from(weights[v]),
            },
        );
        for _ in 2..=4 {
            let (values, weights) = (&level.values, &level.weights);
            level = multiscale::coarsen(level.dims, |v| values[v], |v| weights[v]);
        }
        assert_eq!(level.dims, levels[4]);
        multiscale::levels_past(&level, &levels[5..])
    });
    assert_eq!(past.len(), host.len());
    for (k, (past, host)) in (5..).zip(past.iter().zip(&host)) {
        assert_eq!(past.dims, levels[k], "level {k}");
        let past: Vec<u32> = past.values.iter().map(|&v| (v as f32).to_bits()).collect();
        let host: Vec<u32> = host.iter().map(|v| v.to_bits()).collect();
        assert_eq!(past, host, "level {k}");
    }
}

#[test]
fn coarse_level_is_the_weighted_mean_and_nan_without_weight() {
    // 131 x 3 x 2 voxels: three levels (131, 66, 33 along x), the last block of each axis of odd
    // length a lone child.
    let out = scratch("coarse");
    let grid = grid([131, 3, 2]);
    let value = |[i, j, k]: [usize; 3]| (1 + i + 7 * j + 31 * k) as f32 * 0.25;
    // Weights 0 in every voxel of x below 4 and in the block of x 8..9 the weight 0 too: those
    // blocks of level 1 and 2 have no weight. Voxels at x 20..23 hold NaN.
    let weight = |[i, j, k]: [usize; 3]| {
        if i < 4 || (8..10).contains(&i) {
            0.0
        } else {
            (1 + (i + 2 * j + 3 * k) % 5) as f32 * 0.1
        }
    };
    let nan = |[i, _, _]: [usize; 3]| (20..24).contains(&i);
    let values = per_voxel(&grid, |ijk| if nan(ijk) { f32::NAN } else { value(ijk) });
    let weights = per_voxel(&grid, weight);
    on_threads(1, || {
        let mut store = create(&out, &grid, &meta(&grid, &[0.0], &["c"], &["plain"]), &[]).unwrap();
        store
            .write_property("plain", &image_info("plain"), &values, None)
            .unwrap();
        store
            .write_field("c", 0, &values, Some(&weights), 0)
            .unwrap();
        store.finish().unwrap();
    });

    // The reference: the mean over the voxels of level 0 of each block of 2^level voxels per
    // axis, weighted (the weights of NaN voxels left out) or plain (of the voxels not NaN).
    for (level, dims) in contracts::level_dims(grid.dims).into_iter().enumerate() {
        let block = 1 << level;
        let [nx, ny, nz] = dims;
        let (shape, plain) = read::<f32>(&out, &format!("/properties/plain/{level}"));
        assert_eq!(shape, [nz as u64, ny as u64, nx as u64]);
        let (shape, weighted) = read::<f32>(&out, &format!("/fields/c/{level}"));
        assert_eq!(shape, [1, nz as u64, ny as u64, nx as u64]);
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let (mut sum, mut count, mut wsum, mut w) = (0.0, 0.0, 0.0, 0.0);
                    for kk in k * block..((k + 1) * block).min(grid.dims[2]) {
                        for jj in j * block..((j + 1) * block).min(grid.dims[1]) {
                            for ii in i * block..((i + 1) * block).min(grid.dims[0]) {
                                let v = values[grid.index([ii, jj, kk])];
                                if v.is_nan() {
                                    continue;
                                }
                                let wt = f64::from(weights[grid.index([ii, jj, kk])]);
                                sum += f64::from(v);
                                count += 1.0;
                                wsum += wt * f64::from(v);
                                w += wt;
                            }
                        }
                    }
                    let n = i + nx * (j + ny * k);
                    let at = format!("level {level} at {:?}", [i, j, k]);
                    let (expected_plain, expected_weighted) = if level == 0 {
                        // Level 0 is the values as given.
                        let v = f64::from(values[n]);
                        (v, v)
                    } else {
                        let plain = if count > 0.0 { sum / count } else { f64::NAN };
                        (plain, if w > 0.0 { wsum / w } else { f64::NAN })
                    };
                    for (found, expected, what) in [
                        (plain[n], expected_plain, "plain"),
                        (weighted[n], expected_weighted, "weighted"),
                    ] {
                        if expected.is_nan() {
                            assert!(found.is_nan(), "{what} {at}: {found}, expected NaN");
                        } else {
                            let found = f64::from(found);
                            assert!(
                                (found - expected).abs() <= 1e-6 * expected.abs(),
                                "{what} {at}: {found}, expected {expected}"
                            );
                        }
                    }
                }
            }
        }
    }
    // The blocks of x 0..3 and 8..9 have no weight: NaN at level 1 there, and at level 2 the
    // block of x 0..3; the block 8..11 of level 2 has the weight of x 10 and 11.
    let (_, level_1) = read::<f32>(&out, "/fields/c/1");
    for i in [0, 1, 4] {
        assert!(level_1[i].is_nan(), "level 1 at x {i}: {}", level_1[i]);
    }
    let (_, level_2) = read::<f32>(&out, "/fields/c/2");
    assert!(level_2[0].is_nan());
    assert!(!level_2[2].is_nan());
}

#[test]
fn ome_metadata_has_scale_and_translation_per_level() {
    let out = scratch("ome");
    let grid = grid([100, 30, 70]);
    let values = per_voxel(&grid, |[i, j, k]| (i * j + k) as f32);
    on_threads(1, || {
        let mut store =
            create(&out, &grid, &meta(&grid, &[0.0, 2.5], &["c"], &["p"]), &[]).unwrap();
        store
            .write_property("p", &image_info("p"), &values, None)
            .unwrap();
        store.write_field("c", 1, &values, None, 0).unwrap();
        store.finish().unwrap();
    });

    // The root: the attributes of the contract and no OME image, no output time marked written.
    let root = zarr_json(&out, "");
    assert_eq!(root["node_type"], "group");
    assert_eq!(root["zarr_format"], 3);
    assert_eq!(
        root["attributes"],
        json!({"voxstrata": {
            "contract": "result/5",
            "grid": {"min_um": [-50.0, 20.0, 1000.0], "voxel_um": 10.0, "dims": [100, 30, 70]},
            "times": [0.0, 2.5],
            "fields": ["c"],
            "properties": ["p"],
            "mri_level": null,
            "written": 0,
        }})
    );

    // Two levels: 100 voxels along x need two chunks of 64, 50 one.
    let space = [
        json!({"name": "z", "type": "space", "unit": "micrometer"}),
        json!({"name": "y", "type": "space", "unit": "micrometer"}),
        json!({"name": "x", "type": "space", "unit": "micrometer"}),
    ];
    let time = json!({"name": "t", "type": "time", "unit": "second"});
    // Level k: voxels of 10 * 2^k um, the first one centred half of that past the corner.
    let datasets = |with_time: bool| -> Value {
        (0..2)
            .map(|k| {
                let s = 10.0 * f64::from(1 << k);
                let mut scale = vec![s, s, s];
                let mut translation = vec![1000.0 + s / 2.0, 20.0 + s / 2.0, -50.0 + s / 2.0];
                if with_time {
                    // The output times 0 and 2.5 s are uniform: the axis is in seconds.
                    scale.insert(0, 2.5);
                    translation.insert(0, 0.0);
                }
                json!({
                    "path": k.to_string(),
                    "coordinateTransformations": [
                        {"type": "scale", "scale": scale},
                        {"type": "translation", "translation": translation},
                    ],
                })
            })
            .collect()
    };
    let property = zarr_json(&out, "properties/p");
    assert_eq!(property["node_type"], "group");
    assert_eq!(
        property["attributes"]["ome"],
        json!({"version": "0.5", "multiscales": [{
            "name": "p",
            "axes": space,
            "datasets": datasets(false),
        }]})
    );
    let field = zarr_json(&out, "fields/c");
    let mut axes = vec![time];
    axes.extend(space);
    assert_eq!(
        field["attributes"]["ome"],
        json!({"version": "0.5", "multiscales": [{
            "name": "c",
            "axes": axes,
            "datasets": datasets(true),
        }]})
    );

    // The dimension names of the arrays are the axes; each level has the range of its values,
    // per output time for a field (null before it is written).
    let level_0 = zarr_json(&out, "properties/p/0");
    assert_eq!(level_0["dimension_names"], json!(["z", "y", "x"]));
    let max = values.iter().copied().fold(f32::MIN, f32::max);
    assert_eq!(level_0["attributes"]["range"], json!([0.0, max]));
    let level_1 = zarr_json(&out, "properties/p/1");
    let range = &level_1["attributes"]["range"];
    let (lo, hi) = (range[0].as_f64().unwrap(), range[1].as_f64().unwrap());
    assert!(lo >= 0.0 && hi <= f64::from(max) && lo < hi, "{range}");
    let field_0 = zarr_json(&out, "fields/c/0");
    assert_eq!(field_0["dimension_names"], json!(["t", "z", "y", "x"]));
    assert_eq!(field_0["attributes"]["range"], json!([null, [0.0, max]]));
}

/// The time axis of a field of the output times `times`: its unit (`None` without one) and its
/// scale and translation at level 0.
fn time_axis(name: &str, times: &[f64]) -> (Option<String>, f64, f64) {
    let out = scratch(name);
    let grid = grid([2, 2, 2]);
    on_threads(1, || {
        let store = create(&out, &grid, &meta(&grid, times, &["c"], &[]), &[]).unwrap();
        store.finish().unwrap();
    });
    let ome = &zarr_json(&out, "fields/c")["attributes"]["ome"];
    let axis = &ome["multiscales"][0]["axes"][0];
    assert_eq!(
        (&axis["name"], &axis["type"]),
        (&json!("t"), &json!("time"))
    );
    let unit = axis.get("unit").map(|u| u.as_str().unwrap().to_string());
    let transforms = &ome["multiscales"][0]["datasets"][0]["coordinateTransformations"];
    let scale = transforms[0]["scale"][0].as_f64().unwrap();
    let translation = transforms[1]["translation"][0].as_f64().unwrap();
    (unit, scale, translation)
}

#[test]
fn time_axis_is_the_output_times_where_uniform_else_their_index_without_a_unit() {
    let seconds = Some("second".to_string());
    // Uniform output times: the step and the first time, in seconds.
    assert_eq!(
        time_axis("time-uniform", &[5.0, 7.5, 10.0]),
        (seconds.clone(), 2.5, 5.0)
    );
    // Uniform within the rounding of their decimal digits.
    let (unit, scale, translation) = time_axis("time-decimal", &[0.0, 0.1, 0.2, 0.3]);
    assert_eq!((unit, translation), (seconds.clone(), 0.0));
    assert!((scale - 0.1).abs() < 1e-12, "{scale}");
    // One output time: index 0 at that time, in seconds.
    assert_eq!(time_axis("time-one", &[7.0]), (seconds, 1.0, 7.0));
    // Not uniform, as the shipped studies' 0, 5, 15, 30, 60, 120 and 300 s: the axis is the
    // index of the output time, without a unit, so a viewer does not read the indices as
    // seconds; the times stay in the root's attributes.
    let shipped = [0.0, 5.0, 15.0, 30.0, 60.0, 120.0, 300.0];
    assert_eq!(time_axis("time-index", &shipped), (None, 1.0, 0.0));
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("voxel-store-time-index");
    assert_eq!(
        zarr_json(&out, "")["attributes"]["voxstrata"]["times"],
        json!(shipped)
    );
    assert_eq!(time_axis("time-none", &[]), (None, 1.0, 0.0));
}

#[test]
fn shards_hold_up_to_four_chunks_per_axis_clamped_to_the_level() {
    // 300 x 70 x 10 voxels: level 0 needs shards of 256 along x (two of them), 128 along y and
    // 64 along z; level 3 (38 x 9 x 2) a shard of one chunk.
    let out = scratch("shards");
    let grid = grid([300, 70, 10]);
    let values = per_voxel(&grid, |[i, j, _]| (i + j) as f32);
    on_threads(1, || {
        let mut store = create(&out, &grid, &meta(&grid, &[0.0], &["c"], &["p"]), &[]).unwrap();
        store
            .write_property("p", &image_info("p"), &values, None)
            .unwrap();
        store.write_field("c", 0, &values, None, 0).unwrap();
        store.finish().unwrap();
    });
    assert_eq!(contracts::level_dims(grid.dims).len(), 4);
    for (path, shard, chunk) in [
        ("properties/p/0", json!([64, 128, 256]), json!([64, 64, 64])),
        ("properties/p/3", json!([64, 64, 64]), json!([64, 64, 64])),
        (
            "fields/c/0",
            json!([1, 64, 128, 256]),
            json!([1, 64, 64, 64]),
        ),
        ("fields/c/3", json!([1, 64, 64, 64]), json!([1, 64, 64, 64])),
    ] {
        let array = zarr_json(&out, path);
        assert_eq!(array["data_type"], "float32", "{path}");
        assert_eq!(array["fill_value"], "NaN", "{path}");
        assert_eq!(
            array["chunk_grid"]["configuration"]["chunk_shape"], shard,
            "{path}"
        );
        let codecs = array["codecs"].as_array().unwrap();
        assert_eq!(codecs.len(), 1, "{path}: {codecs:?}");
        assert_eq!(codecs[0]["name"], "sharding_indexed", "{path}");
        let sharding = &codecs[0]["configuration"];
        assert_eq!(sharding["chunk_shape"], chunk, "{path}");
        let inner: Vec<&str> = (sharding["codecs"].as_array().unwrap().iter())
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        assert_eq!(inner, ["bytes", "zstd"], "{path}");
        assert_eq!(sharding["codecs"][1]["configuration"]["level"], 3, "{path}");
    }
    // The rule: up to 4 chunks per space axis, no more than the level needs.
    assert_eq!(multiscale::shard_dims([300, 70, 10]), [256, 128, 64]);
    assert_eq!(multiscale::shard_dims([1, 64, 65]), [64, 64, 128]);
    assert_eq!(multiscale::shard_dims([1000, 257, 256]), [256, 256, 256]);
    // The values read back through the shards.
    let (_, read_back) = read::<f32>(&out, "/properties/p/0");
    assert_eq!(read_back, values);
}

#[test]
fn a_store_is_the_same_bit_for_bit_on_one_and_eight_threads() {
    // Full shards of 4 x 4 x 1 chunks, none of them empty, at levels 0 and 1, so the order the
    // chunks of a shard are encoded in shows in its bytes.
    let grid = grid([256, 256, 64]);
    let values = per_voxel(&grid, |[i, j, k]| ((i * 13 + j * 7 + k) % 17) as f32 / 3.0);
    let weights = per_voxel(&grid, |[i, j, _]| ((i + j) % 3) as f32);
    let write = |threads: usize, run: usize| {
        let out = scratch(&format!("threads-{threads}-{run}"));
        on_threads(threads, || {
            let mut store = create(&out, &grid, &meta(&grid, &[0.0], &["c"], &["p"]), &[]).unwrap();
            store
                .write_property("p", &image_info("p"), &values, None)
                .unwrap();
            store
                .write_field("c", 0, &values, Some(&weights), 0)
                .unwrap();
            store.finish().unwrap();
        });
        files(&out.join(RESULT_STORE))
    };
    let one = write(1, 0);
    for other in [write(8, 0), write(8, 1)] {
        assert_eq!(
            one.keys().collect::<Vec<_>>(),
            other.keys().collect::<Vec<_>>()
        );
        for (path, bytes) in &one {
            assert!(other[path] == *bytes, "{path} differs");
        }
    }
}

#[test]
fn a_level_written_shard_by_shard_is_the_bytes_of_a_write_of_the_whole_level() {
    // Level 0 of 300 x 270 x 70 voxels in shards of 256 x 256 x 128: two along x and y, those
    // at the far edges partly outside the level, the one at x and y >= 256 all NaN (no file);
    // the coarse levels in a shard each.
    let out = scratch("shard-by-shard");
    let grid = grid([300, 270, 70]);
    let values = per_voxel(&grid, |[i, j, k]| {
        if i >= 256 && j >= 256 {
            f32::NAN
        } else {
            ((i * 13 + j * 7 + k) % 17) as f32 / 3.0
        }
    });
    on_threads(8, || {
        let mut store = create(&out, &grid, &meta(&grid, &[0.0], &["c"], &["p"]), &[]).unwrap();
        store
            .write_property("p", &image_info("p"), &values, None)
            .unwrap();
        store.write_field("c", 0, &values, None, 0).unwrap();
        store.finish().unwrap();
    });
    // Each shard where its voxels are: level 0 reads back as written, NaN where written NaN.
    for path in ["/properties/p/0", "/fields/c/0"] {
        let (_, read_back) = read::<f32>(&out, path);
        assert_eq!(read_back.len(), values.len(), "{path}");
        for (n, (a, b)) in read_back.iter().zip(&values).enumerate() {
            assert!(
                a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()),
                "{path}: voxel {:?} reads {a}, written {b}",
                grid.ijk(n)
            );
        }
    }
    let dir = out.join(RESULT_STORE);
    let shards = files(&dir);
    assert!(
        shards.contains_key("properties/p/0/c/0/0/0"),
        "{:?}",
        shards.keys()
    );
    assert!(!shards.contains_key("properties/p/0/c/0/1/1"));
    // Each level written again whole, on one thread so its chunks are encoded in C order.
    let levels = contracts::level_dims(grid.dims).len();
    let options = zarrs::array::CodecOptions::default()
        .with_store_empty_chunks(false)
        .with_concurrent_target(1);
    on_threads(1, || {
        for path in ["/properties/p", "/fields/c"] {
            for k in 0..levels {
                let array = open(&out, &format!("{path}/{k}"));
                let all = array.subset_all();
                let level: Vec<f32> = array.retrieve_array_subset(&all).unwrap();
                array
                    .store_array_subset_opt(&all, level.as_slice(), &options)
                    .unwrap();
            }
        }
    });
    let whole = files(&dir);
    assert_eq!(
        shards.keys().collect::<Vec<_>>(),
        whole.keys().collect::<Vec<_>>()
    );
    for (path, bytes) in &shards {
        assert!(whole[path] == *bytes, "{path} differs");
    }
}

/// Every file under `dir` by its path relative to it, with its bytes.
fn files(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap().display().to_string();
                files.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    files
}

#[test]
fn vessels_hold_each_piece_with_its_tree_and_flow() {
    let out = scratch("vessels");
    let grid = grid([4, 4, 4]);
    let node = |tree, start_um: [f64; 3], end_um: [f64; 3], radius_um| Node {
        segment: 0,
        tree,
        voxel: Some(0),
        centre_um: std::array::from_fn(|a| 0.5 * (start_um[a] + end_um[a])),
        start_um,
        end_um,
        length_um: 10.0,
        radius_um,
        volume_um3: 1.0,
    };
    let graph = VesselGraph {
        nodes: vec![
            node(TreeId::P, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0], 5.0),
            node(TreeId::P, [10.0, 0.0, 0.0], [20.0, 0.0, 0.0], 4.0),
            node(TreeId::V, [1.0, 2.0, 3.0], [4.0, 5.0, 6.0], 3.0),
        ],
        edges: vec![Edge {
            a: 0,
            b: 1,
            conductance: 1.0,
        }],
        roots: Vec::new(),
        terminals: Vec::new(),
    };
    on_threads(1, || {
        let mut store = create(&out, &grid, &meta(&grid, &[], &[], &[]), &[]).unwrap();
        store.write_vessels(&graph, &[2.0, 1.5, -3.0]).unwrap();
        // A flow per node, no fewer.
        let e = store.write_vessels(&graph, &[1.0]).unwrap_err();
        assert!(matches!(e, VoxelError::Store(_)), "{e}");
        assert!(e.to_string().contains("3 nodes"), "{e}");
        store.finish().unwrap();
    });
    assert_eq!(
        zarr_json(&out, "vessels")["attributes"]["trees"],
        json!(["P", "V"])
    );
    let (shape, start) = read::<f64>(&out, "/vessels/start");
    assert_eq!(shape, [3, 3]);
    assert_eq!(start, [0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 1.0, 2.0, 3.0]);
    let (_, end) = read::<f64>(&out, "/vessels/end");
    assert_eq!(end, [10.0, 0.0, 0.0, 20.0, 0.0, 0.0, 4.0, 5.0, 6.0]);
    assert_eq!(read::<f64>(&out, "/vessels/radius").1, [5.0, 4.0, 3.0]);
    assert_eq!(read::<u8>(&out, "/vessels/tree").1, [0, 0, 1]);
    assert_eq!(read::<f64>(&out, "/vessels/flow").1, [2.0, 1.5, -3.0]);
    assert_eq!(
        zarr_json(&out, "vessels/flow")["attributes"]["units"],
        "um^3/s"
    );
    assert_eq!(
        zarr_json(&out, "vessels/start")["attributes"]["units"],
        "um"
    );
}

/// The plan of `images` (each `{"images", "times", "level"}`) over the output times `times`, the
/// images `names` of `levels` levels and the MRI's level `mri_level`.
fn plan(
    images: Value,
    times: &[f64],
    names: &[&str],
    levels: usize,
    mri_level: Option<u32>,
) -> Result<OutputPlan, VoxelError> {
    let options: VoxelOptions = serde_json::from_value(json!({ "images": images })).unwrap();
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    OutputPlan::new(&options, times, &names, levels, mri_level)
}

#[test]
fn an_image_no_entry_selects_stays_nan_with_null_ranges() {
    // 131 x 3 x 2 voxels: three levels. `a` is written from level 1 at every time and from
    // level 0 at time 0, `b` from level 0 at time 0 alone: at time 10 `a` has no chunk of
    // level 0 (NaN where read, range null) and `b` none of any level, all its ranges null.
    let out = scratch("image-selection");
    let grid = grid([131, 3, 2]);
    let times = [0.0, 10.0];
    let plan = plan(
        json!([{"images": ["a"], "level": 1}, {"times": [0], "level": 0}]),
        &times,
        &["a", "b"],
        3,
        None,
    )
    .unwrap();
    assert_eq!(
        [0, 1].map(|t| [plan.first("a", t), plan.first("b", t)]),
        [[Some(0), Some(0)], [Some(1), None]]
    );
    let values = per_voxel(&grid, |[i, j, k]| (1 + i + j + k) as f32);
    on_threads(1, || {
        let mut store = create(&out, &grid, &meta(&grid, &times, &["a", "b"], &[]), &[]).unwrap();
        for name in ["a", "b"] {
            for t in 0..times.len() {
                if let Some(first) = plan.first(name, t) {
                    store.write_field(name, t, &values, None, first).unwrap();
                }
            }
        }
        store.finish().unwrap();
    });
    for name in ["a", "b"] {
        for level in 0..3 {
            let (shape, read) = read::<f32>(&out, &format!("/fields/{name}/{level}"));
            let per_time = (shape[1..].iter().product::<u64>()) as usize;
            let (first, second) = read.split_at(per_time);
            assert!(
                first.iter().all(|v| v.is_finite()),
                "{name} {level}, time 0"
            );
            let range = &zarr_json(&out, &format!("fields/{name}/{level}"))["attributes"]["range"];
            assert!(range[0].is_array(), "{name} {level}: {range}");
            if name == "a" && level > 0 {
                assert_eq!(first, second, "{name} {level}");
                assert_eq!(range[0], range[1], "{name} {level}");
            } else {
                assert!(second.iter().all(|v| v.is_nan()), "{name} {level}, time 10");
                assert!(range[1].is_null(), "{name} {level}: {range}");
                let chunks = (out.join(RESULT_STORE)).join(format!("fields/{name}/{level}/c/1"));
                assert!(!chunks.exists(), "{chunks:?}");
            }
        }
    }
}

#[test]
fn the_least_level_of_the_entries_holding_an_image_wins() {
    // Every image from level 2, `a` from level 1, every image at time 10 from level 0: the least
    // level holding each image at each time, in any order of the entries.
    let entries = [
        json!({"level": 2}),
        json!({"images": ["a"], "level": 1}),
        json!({"times": [10], "level": 0}),
    ];
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
        let images = json!(order.map(|k| entries[k].clone()));
        let plan = plan(images, &[0.0, 10.0, 20.0], &["a", "b"], 3, None).unwrap();
        let firsts = |name| [0, 1, 2].map(|t| plan.first(name, t));
        assert_eq!(firsts("a"), [Some(1), Some(0), Some(1)], "{order:?}");
        assert_eq!(firsts("b"), [Some(2), Some(0), Some(2)], "{order:?}");
    }
    // No entries: every image at every time from level 0; no image or time of the plan: none.
    let plan = plan(json!([]), &[0.0, 10.0], &["a"], 3, None).unwrap();
    assert_eq!([plan.first("a", 0), plan.first("a", 1)], [Some(0); 2]);
    assert_eq!([plan.first("z", 0), plan.first("a", 2)], [None; 2]);
}

#[test]
fn mri_is_written_from_at_most_its_level() {
    // The MRI at level 1: `mri` and `ct` from at most level 1 wherever an entry writes them, a
    // field from its entry's level; an image no entry holds at a time stays unwritten.
    let names = ["ged", "mri", "ct"];
    let plan = |images, mri_level| plan(images, &[0.0, 10.0], &names, 4, mri_level).unwrap();
    let selected = plan(
        json!([{"level": 3}, {"images": ["mri"], "times": [0], "level": 0}]),
        Some(1),
    );
    let firsts = |plan: &OutputPlan, name| [0, 1].map(|t| plan.first(name, t));
    assert_eq!(firsts(&selected, "ged"), [Some(3), Some(3)]);
    assert_eq!(firsts(&selected, "mri"), [Some(0), Some(1)]);
    assert_eq!(firsts(&selected, "ct"), [Some(1), Some(1)]);
    let some = plan(json!([{"images": ["ged"], "level": 2}]), Some(1));
    assert_eq!(firsts(&some, "mri"), [None, None]);
    assert_eq!(firsts(&some, "ged"), [Some(2), Some(2)]);
    // Without the MRI's level `ct` is a field's.
    let without = plan(json!([{"level": 3}]), None);
    assert_eq!(firsts(&without, "ct"), [Some(3), Some(3)]);
}

#[test]
fn an_output_plan_refuses_what_the_run_does_not_make() {
    // An image the run does not make (a state the cells do not store), a time not among the
    // output times, a level past the coarsest: each refused, naming its entry.
    for (images, says) in [
        (
            json!([{}, {"images": ["cells.nope"]}]),
            "voxel.images[1].images: 'cells.nope'",
        ),
        (json!([{"times": [5]}]), "voxel.images[0].times: 5"),
        (json!([{"level": 3}]), "voxel.images[0].level 3"),
    ] {
        let e = plan(images.clone(), &[0.0, 10.0], &["a", "cells.S"], 3, None).unwrap_err();
        assert!(matches!(e, VoxelError::Contract(_)), "{images}: {e:?}");
        assert!(e.to_string().contains(says), "{images}: {e}");
    }
}

#[test]
fn a_first_level_past_the_coarsest_is_refused() {
    let out = scratch("first-past-coarsest");
    let grid = grid([65, 1, 3]);
    let values = per_voxel(&grid, |[i, _, _]| i as f32);
    let mut store = create(&out, &grid, &meta(&grid, &[0.0], &["c"], &[]), &[]).unwrap();
    let e = store.write_field("c", 0, &values, None, 2).unwrap_err();
    assert!(e.to_string().contains("first level 2"), "{e}");
}

#[test]
fn vessel_fields_hold_the_lumen_concentration_per_output_time() {
    let out = scratch("vessel-fields");
    let grid = grid([4, 4, 4]);
    let node = |start_um: [f64; 3]| Node {
        segment: 0,
        tree: TreeId::A,
        voxel: Some(0),
        centre_um: start_um,
        start_um,
        end_um: start_um,
        length_um: 10.0,
        radius_um: 1.0,
        volume_um3: 1.0,
    };
    let graph = VesselGraph {
        nodes: vec![node([0.0; 3]), node([1.0; 3])],
        edges: Vec::new(),
        roots: Vec::new(),
        terminals: Vec::new(),
    };
    on_threads(1, || {
        let mut store = create(&out, &grid, &meta(&grid, &[0.0, 5.0], &["ged"], &[]), &[]).unwrap();
        let e = store.write_vessel_field("ged", 0, &[1.0, 2.0]).unwrap_err();
        assert!(e.to_string().contains("not written yet"), "{e}");
        store.write_vessels(&graph, &[1.0, 1.0]).unwrap();
        store.write_vessel_field("ged", 1, &[0.25, 0.5]).unwrap();
        for (name, time, values, needle) in [
            ("ged", 1, &[1.0, 2.0][..], "twice"),
            ("ged", 2, &[1.0, 2.0], "time index 2"),
            ("ged", 0, &[1.0], "2 vessel pieces"),
            ("other", 0, &[1.0, 2.0], "'other'"),
        ] {
            let e = store.write_vessel_field(name, time, values).unwrap_err();
            assert!(e.to_string().contains(needle), "{needle}: {e}");
        }
        // NaN alone (the beads mode's lumen) written as a chunk too: a reader finds it
        store.write_vessel_field("ged", 0, &[f32::NAN; 2]).unwrap();
        store.finish().unwrap();
    });
    let chunk = out.join(RESULT_STORE).join("vessels/ged/c/0/0");
    assert!(chunk.is_file(), "{chunk:?}");
    let (shape, values) = read::<f32>(&out, "/vessels/ged");
    assert_eq!(shape, [2, 2]);
    assert!(values[..2].iter().all(|v| v.is_nan()), "{values:?}");
    assert_eq!(values[2..], [0.25, 0.5]);
    let metadata = zarr_json(&out, "vessels/ged");
    assert_eq!(metadata["attributes"]["units"], "mM");
    assert_eq!(metadata["dimension_names"], json!(["t", "piece"]));
}

#[test]
fn totals_are_time_courses_over_their_time() {
    let out = scratch("totals");
    let grid = grid([2, 2, 2]);
    let total = |name: &str, units: &str, values: &[f64]| Total {
        name: name.to_string(),
        long_name: format!("{name} in words"),
        units: units.to_string(),
        description: format!("the {name}"),
        values: values.to_vec(),
    };
    on_threads(1, || {
        let mut store = create(&out, &grid, &meta(&grid, &[], &[], &[]), &[]).unwrap();
        // Every total has a value per time, and `time` is one of them.
        let e = (store.write_totals(&[total("a", "mM um^3", &[1.0])])).unwrap_err();
        assert!(e.to_string().contains("time"), "{e}");
        let e = store
            .write_totals(&[
                total("time", "s", &[0.0, 1.0]),
                total("a", "mM um^3", &[1.0]),
            ])
            .unwrap_err();
        assert!(e.to_string().contains("'a'"), "{e}");
        store
            .write_totals(&[
                total("time", "s", &[0.0, 1.0, 2.0]),
                total("ged.amount", "mM um^3", &[1.0, 2.0, 4.0]),
                total("region.none.mean", "mM", &[f64::NAN; 3]),
            ])
            .unwrap();
        store.finish().unwrap();
    });
    // A time course of NaN alone (a region without the phase) has its chunk too: a reader over
    // HTTP finds every chunk it asks for, without a 404 for the fill value.
    let chunk = out.join(RESULT_STORE).join("totals/region.none.mean/c/0");
    assert!(chunk.is_file(), "{chunk:?}");
    assert!(
        read::<f64>(&out, "/totals/region.none.mean")
            .1
            .iter()
            .all(|v| v.is_nan())
    );
    assert_eq!(
        zarr_json(&out, "totals")["attributes"]["names"],
        json!(["ged.amount", "region.none.mean"])
    );
    assert_eq!(read::<f64>(&out, "/totals/time").1, [0.0, 1.0, 2.0]);
    assert_eq!(read::<f64>(&out, "/totals/ged.amount").1, [1.0, 2.0, 4.0]);
    let attributes = &zarr_json(&out, "totals/ged.amount")["attributes"];
    assert_eq!(
        *attributes,
        json!({
            "long_name": "ged.amount in words",
            "units": "mM um^3",
            "description": "the ged.amount"
        })
    );
}

#[test]
fn a_store_refuses_what_its_attributes_do_not_name() {
    let out = scratch("refuses");
    let grid = grid([3, 2, 2]);
    let values = vec![1.0; grid.len()];
    on_threads(1, || {
        // Attributes of another grid.
        let other = self::grid([3, 2, 3]);
        let e = create(&out, &grid, &meta(&other, &[], &[], &[]), &[]).unwrap_err();
        assert!(e.to_string().contains("dims"), "{e}");
        // Output times that do not increase.
        let e = create(&out, &grid, &meta(&grid, &[1.0, 1.0], &[], &[]), &[]).unwrap_err();
        assert!(e.to_string().contains("times"), "{e}");

        let mut store =
            create(&out, &grid, &meta(&grid, &[0.0], &["c"], &["p", "q"]), &[]).unwrap();
        let e = store
            .write_property("r", &image_info("r"), &values, None)
            .unwrap_err();
        assert!(e.to_string().contains("'r'"), "{e}");
        let e = store
            .write_property("p", &image_info("p"), &values[1..], None)
            .unwrap_err();
        assert!(e.to_string().contains("12 voxels"), "{e}");
        let e =
            (store.write_property("p", &image_info("p"), &values, Some(&values[1..]))).unwrap_err();
        assert!(e.to_string().contains("weight"), "{e}");
        // Weights that are negative or not finite.
        for bad in [-1.0, f32::NAN, f32::INFINITY] {
            let mut weights = values.clone();
            weights[5] = bad;
            let e =
                (store.write_property("p", &image_info("p"), &values, Some(&weights))).unwrap_err();
            let e = e.to_string();
            assert!(e.contains(&format!("weight {bad}")), "{bad}: {e}");
            assert!(e.contains("[2, 1, 0]"), "{bad}: {e}");
        }
        let e = store.write_field("c", 1, &values, None, 0).unwrap_err();
        assert!(e.to_string().contains("time index 1"), "{e}");
        let e = store.write_field("d", 0, &values, None, 0).unwrap_err();
        assert!(e.to_string().contains("'d'"), "{e}");
        // Levels other than those from `first` to the coarsest, or not of a value per voxel.
        let e =
            (store.write_field_levels("c", 0, &[values.clone(), values.clone()], 0)).unwrap_err();
        assert!(e.to_string().contains("2 levels from level 0"), "{e}");
        let e = (store.write_field_levels("c", 0, &[values[1..].to_vec()], 0)).unwrap_err();
        assert!(e.to_string().contains("11 values for 12 voxels"), "{e}");
        store
            .write_field_levels("c", 0, std::slice::from_ref(&values), 0)
            .unwrap();
        let e = (store.write_field_levels("c", 0, std::slice::from_ref(&values), 0)).unwrap_err();
        assert!(e.to_string().contains("written twice"), "{e}");
        store
            .write_property("p", &image_info("p"), &values, None)
            .unwrap();
        let e = store
            .write_property("p", &image_info("p"), &values, None)
            .unwrap_err();
        assert!(e.to_string().contains("twice"), "{e}");
        // `q` is never written.
        let e = store.finish().unwrap_err();
        assert!(e.to_string().contains("'q'"), "{e}");
    });
}

#[test]
fn every_image_group_holds_its_description_and_a_store_without_one_does_not_finish() {
    // Each image group of a store has its description as its attribute `voxstrata`, as given; a
    // field without one, or one of no field, stops the store as it is created; and a store one
    // of whose image groups lost its description refuses to finish, naming the image.
    let out = scratch("descriptions");
    let grid = grid([3, 2, 2]);
    let values = vec![1.0; grid.len()];
    on_threads(1, || {
        let attributes = meta(&grid, &[0.0], &["c"], &["p"]);
        let mut store = create(&out, &grid, &attributes, &[]).unwrap();
        store
            .write_property("p", &image_info("p"), &values, None)
            .unwrap();
        store.finish().unwrap();
        for (path, name) in [("fields/c", "c"), ("properties/p", "p")] {
            let info = &zarr_json(&out, path)["attributes"]["voxstrata"];
            assert_eq!(
                info,
                &serde_json::to_value(image_info(name)).unwrap(),
                "{path}"
            );
        }

        let mut without = field_infos(&attributes);
        without.remove("c");
        let e = Store::create(&out, &grid, &attributes, &[], &without).unwrap_err();
        assert!(e.to_string().contains("'c'"), "{e}");
        let mut other = field_infos(&attributes);
        other.insert("d".into(), image_info("d"));
        let e = Store::create(&out, &grid, &attributes, &[], &other).unwrap_err();
        assert!(e.to_string().contains("'d'"), "{e}");

        let mut store = create(&out, &grid, &attributes, &[]).unwrap();
        store
            .write_property("p", &image_info("p"), &values, None)
            .unwrap();
        let file = out.join(RESULT_STORE).join("fields/c/zarr.json");
        let mut group = zarr_json(&out, "fields/c");
        group["attributes"]
            .as_object_mut()
            .unwrap()
            .remove("voxstrata");
        std::fs::write(&file, group.to_string()).unwrap();
        let e = store.finish().unwrap_err();
        assert!(e.to_string().contains("/fields/c"), "{e}");
        assert!(e.to_string().contains("no description"), "{e}");
    });
}

#[test]
fn a_store_holds_its_inputs_as_plain_files_by_name() {
    // The inputs are files of inputs/ beside the Zarr nodes, their bytes as given; a name that is
    // no plain file name of a few characters, or named twice, is refused before anything is
    // written.
    let grid = grid([3, 4, 5]);
    let out = scratch("inputs");
    let inputs: [(&str, &[u8]); 2] = [("a.study.json", b"{}"), ("model-1_x.xml", b"<sbml/>")];
    let store = create(&out, &grid, &meta(&grid, &[], &[], &[]), &inputs).unwrap();
    store.finish().unwrap();
    for (name, bytes) in inputs {
        let path = out.join(RESULT_STORE).join("inputs").join(name);
        assert_eq!(std::fs::read(path).unwrap(), bytes, "{name}");
    }
    for name in ["", ".hidden", "a b.json", "a/b.json", "..", "zarr.json"] {
        let out = scratch("inputs-refused");
        let e = create(&out, &grid, &meta(&grid, &[], &[], &[]), &[(name, b"")]);
        let e = e.unwrap_err().to_string();
        assert!(e.contains(&format!("'{name}'")), "{e}");
        assert!(!out.join(RESULT_STORE).exists(), "{name}: {e}");
    }
    let twice: [(&str, &[u8]); 2] = [("a.json", b""), ("a.json", b"")];
    let out = scratch("inputs-twice");
    let e = create(&out, &grid, &meta(&grid, &[], &[], &[]), &twice).unwrap_err();
    assert!(e.to_string().contains("named twice"), "{e}");
}

#[test]
fn the_store_does_not_depend_on_the_writer_threads() {
    // A CPU run of set 10 with beads at 1000 um (two levels) over 10 s, its outputs at 0, 5 and
    // 10 s, on 1 and on 8 threads, the store's writer on 1 and on 2: every file of the store has
    // the same bytes, the root's but for the sections of the run's record that differ from run to
    // run (its runtimes, the machine and the run itself, which names its threads).
    let dir = scratch("writer-threads");
    let study = common::studies::shipped_study(&dir, "beads", 1000.0, |study| {
        study["time"]["end"] = Value::from(10.0);
        study["time"]["outputs"] = json!([0.0, 5.0, 10.0]);
    });
    let stores = [1, 8].map(|threads| {
        let out = dir.join(format!("threads-{threads}"));
        run(
            &study,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(threads)),
        )
        .unwrap();
        let mut files = files(&out.join(RESULT_STORE));
        let root = files.get_mut("zarr.json").expect("the root's metadata");
        *root = common::without_run_details(root);
        files
    });
    assert!(stores[0].len() > 10, "{} files", stores[0].len());
    // The beads' tags (A_terminal, P_terminal, V_terminal) among them, a byte per voxel, each a
    // region of voxels (a bead), not a boundary of the field.
    assert!(stores[0].contains_key("tags/0/zarr.json"), "no image tags/");
    let root: Value = serde_json::from_slice(&stores[0]["zarr.json"]).unwrap();
    let meta = &root["attributes"]["voxstrata"];
    assert_eq!(
        meta["tags"],
        json!(["A_terminal", "P_terminal", "V_terminal"])
    );
    assert_eq!(meta["tag_kinds"], json!(["region", "region", "region"]));
    assert_eq!(
        stores[0].keys().collect::<Vec<_>>(),
        stores[1].keys().collect::<Vec<_>>()
    );
    for (path, bytes) in &stores[0] {
        assert!(stores[1][path] == *bytes, "{path} differs");
    }
}

/// Sets the directories under `dir` (and it) read-only, or writable again.
fn read_only(dir: &Path, on: bool) {
    use std::os::unix::fs::PermissionsExt;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            read_only(&path, on);
        }
    }
    let mode = if on { 0o555 } else { 0o755 };
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A directory made read-only with the directories under it, writable again when dropped (the
/// next run of the test removes it).
struct ReadOnly(PathBuf);

impl ReadOnly {
    fn new(dir: PathBuf) -> ReadOnly {
        read_only(&dir, true);
        ReadOnly(dir)
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        read_only(&self.0, false);
    }
}

#[test]
fn an_output_error_in_the_background_fails_the_run() {
    // The directories of the store's field made read-only after the store is created: the first
    // field's job fails on the writer's thread, and the run's next submit that waits for it
    // returns the store's error instead of waiting for ever; a call after that, a submit or the
    // finish, says the writer stopped.
    let out = scratch("read-only");
    let grid = grid([70, 9, 5]);
    let times = [0.0, 1.0, 2.0, 3.0, 4.0];
    let store = create(&out, &grid, &meta(&grid, &times, &["c"], &[]), &[]).unwrap();
    let field = ReadOnly::new(out.join(RESULT_STORE).join("fields/c"));
    let values = per_voxel(&grid, |[i, j, k]| (i + j + k) as f32);
    let levels = || {
        let dims = contracts::level_dims(grid.dims);
        let mut levels = vec![values.clone()];
        levels.extend(multiscale::coarse_levels(&dims, &values, None, 1));
        PendingLevels::ready(0, levels)
    };
    let writer = Writer::new(store, 2, 0).unwrap();
    // The writer holds 2 jobs unwritten: the third submit waits for the first job, which fails.
    let error = (0..3)
        .find_map(|time| {
            let job = OutputJob::Image {
                name: "c".into(),
                time,
                levels: levels(),
            };
            writer.submit(job).err()
        })
        .expect("a submit returns the first job's error");
    let job = OutputJob::Property {
        name: "p".into(),
        info: image_info("p"),
        values: values.clone(),
        weight: None,
    };
    let after = writer.submit(job).unwrap_err();
    let finished = writer.finish().unwrap_err();
    drop(field);
    assert!(matches!(error, VoxelError::Store(_)), "{error}");
    assert!(error.to_string().contains("fields/c"), "{error}");
    for e in [&after, &finished] {
        assert!(e.to_string().contains("writer stopped"), "{e}");
    }
    eprintln!("{error}");
}

#[test]
fn an_output_error_in_the_background_fails_a_run() {
    // A CPU run of set 10 with beads at 1000 um whose field's directories the test makes
    // read-only once the store is created, before its writer starts (on the run's thread): the
    // writer's first write of the field fails on its thread, and the run returns its error,
    // `VoxelError::Store`, within a minute instead of waiting for the writer.
    let dir = scratch("read-only-run");
    let study = common::studies::shipped_study(&dir, "beads", 1000.0, |study| {
        study["time"]["end"] = Value::from(10.0);
        study["time"]["outputs"] = json!([0.0, 10.0]);
    });
    let out = dir.join("out");
    let (sent, received) = channel();
    let (made, read_only) = channel();
    std::thread::spawn(move || {
        let on_store = |store: &Path| made.send(ReadOnly::new(store.join("fields/ged"))).unwrap();
        let ran = run_with(
            &study,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(2)),
            on_store,
        )
        .map(|_| ());
        sent.send(ran).unwrap();
    });
    let ran =
        (received.recv_timeout(Duration::from_secs(60))).expect("the run ends within a minute");
    drop(read_only.recv().expect("the run created its store"));
    let error = ran.expect_err("the run fails");
    assert!(matches!(error, VoxelError::Store(_)), "{error}");
    assert!(error.to_string().contains("fields/ged"), "{error}");
    eprintln!("{error}");
}

/// The description of the image `tags/` of a test.
fn tags_info() -> ImageInfo {
    ImageInfo {
        kind: ImageKind::Tags,
        ..image_info("tags")
    }
}

/// The root attributes of a store of `grid` without fields and properties, with the tags `tags`.
fn tagged(grid: &Grid, tags: &[&str]) -> VoxelResultMeta {
    VoxelResultMeta {
        tags: tags.iter().map(|t| t.to_string()).collect(),
        tag_kinds: vec![TagKind::Region; tags.len()],
        ..meta(grid, &[0.0], &[], &[])
    }
}

#[test]
fn the_tags_image_is_written_with_its_names_and_or_coarsened() {
    // The tags of a grid of 128 x 64 x 8 voxels, two of them: bit k of a voxel is the tag
    // `tags[k]` of the root attributes, a byte per voxel (at most 8 tags), each coarse voxel the
    // OR of its block, fill 0, and each level's range [0, OR of all its voxels].
    let out = scratch("tags-image");
    let grid = grid([128, 64, 8]);
    let mut bits = vec![0u16; grid.len()];
    bits[grid.index([3, 4, 5])] = 1;
    bits[grid.index([100, 10, 2])] = 3;
    bits[grid.index([101, 10, 2])] = 2;
    on_threads(1, || {
        let meta = tagged(&grid, &["portal_wall", "central_wall"]);
        let mut store = create(&out, &grid, &meta, &[]).unwrap();
        store.write_tags(&tags_info(), &bits).unwrap();
        store.finish().unwrap();
    });
    let root = zarr_json(&out, "");
    assert_eq!(
        root["attributes"]["voxstrata"]["tags"],
        json!(["portal_wall", "central_wall"])
    );
    let group = zarr_json(&out, "tags");
    assert_eq!(group["attributes"]["voxstrata"]["kind"], "tags");
    let multiscale = &group["attributes"]["ome"]["multiscales"][0];
    assert_eq!(multiscale["name"], "tags");
    assert_eq!(multiscale["datasets"].as_array().unwrap().len(), 2);
    for level in 0..2 {
        let array = zarr_json(&out, &format!("tags/{level}"));
        assert_eq!(array["data_type"], "uint8", "level {level}");
        assert_eq!(array["fill_value"], 0, "level {level}");
        assert_eq!(array["dimension_names"], json!(["z", "y", "x"]));
        assert_eq!(array["attributes"]["range"], json!([0, 3]), "level {level}");
    }
    let (shape, level_0) = read::<u8>(&out, "/tags/0");
    assert_eq!(shape, [8, 64, 128]);
    let expected: Vec<u8> = bits.iter().map(|&b| b as u8).collect();
    assert_eq!(level_0, expected);
    let (shape, level_1) = read::<u8>(&out, "/tags/1");
    assert_eq!(shape, [4, 32, 64]);
    let coarse = Grid::new([[0.0; 3], [640.0, 320.0, 40.0]], 10.0).unwrap();
    let at = |ijk: [usize; 3]| level_1[coarse.index(ijk)];
    assert_eq!(at([1, 2, 2]), 1);
    assert_eq!(at([50, 5, 1]), 3);
    assert_eq!(level_1.iter().filter(|&&b| b != 0).count(), 2);
    assert_eq!(
        multiscale::or_levels(grid.dims, &bits)
            .iter()
            .map(Vec::len)
            .collect::<Vec<_>>(),
        [64 * 32 * 4]
    );
}

/// The description of the image `domain/` of a test.
fn domain_info() -> ImageInfo {
    ImageInfo {
        kind: ImageKind::Domain,
        ..image_info("domain")
    }
}

#[test]
fn the_domain_image_is_written_as_a_mask_or_coarsened() {
    // The domain of a grid of 128 x 64 x 8 voxels, the voxels its field covers: a byte per voxel,
    // 1 inside, 0 (the fill) outside, each coarse voxel inside where a voxel of its block is,
    // each level's range [0, 1]; the root says the store has it.
    let out = scratch("domain-image");
    let grid = grid([128, 64, 8]);
    let inside: Vec<u8> = (0..grid.len())
        .map(|v| u8::from(grid.ijk(v)[0] >= 61))
        .collect();
    on_threads(1, || {
        let meta = VoxelResultMeta {
            domain: true,
            ..meta(&grid, &[0.0], &[], &[])
        };
        let mut store = create(&out, &grid, &meta, &[]).unwrap();
        store.write_domain(&domain_info(), &inside).unwrap();
        store.finish().unwrap();
    });
    assert_eq!(
        zarr_json(&out, "")["attributes"]["voxstrata"]["domain"],
        true
    );
    let group = zarr_json(&out, "domain");
    assert_eq!(group["attributes"]["voxstrata"]["kind"], "domain");
    for level in 0..2 {
        let array = zarr_json(&out, &format!("domain/{level}"));
        assert_eq!(array["data_type"], "uint8", "level {level}");
        assert_eq!(array["fill_value"], 0, "level {level}");
        assert_eq!(array["attributes"]["range"], json!([0, 1]), "level {level}");
    }
    let (shape, level_0) = read::<u8>(&out, "/domain/0");
    assert_eq!(shape, [8, 64, 128]);
    assert_eq!(level_0, inside);
    // level 1: x 61 lies in the block of coarse x 30, which is inside
    let (_, level_1) = read::<u8>(&out, "/domain/1");
    let coarse = Grid::new([[0.0; 3], [640.0, 320.0, 40.0]], 10.0).unwrap();
    for (v, &d) in level_1.iter().enumerate() {
        assert_eq!(d, u8::from(coarse.ijk(v)[0] >= 30), "{:?}", coarse.ijk(v));
    }
}

#[test]
fn a_domain_named_and_not_written_or_not_a_mask_is_refused() {
    let grid = grid([4, 3, 2]);
    let named = VoxelResultMeta {
        domain: true,
        ..meta(&grid, &[0.0], &[], &[])
    };
    on_threads(1, || {
        let store = create(&scratch("domain-missing"), &grid, &named, &[]).unwrap();
        let e = store.finish().unwrap_err().to_string();
        assert!(e.contains("domain") && e.contains("not written"), "{e}");
        let mut store = create(&scratch("domain-two"), &grid, &named, &[]).unwrap();
        let mut inside = vec![1u8; grid.len()];
        inside[5] = 2;
        let e = store
            .write_domain(&domain_info(), &inside)
            .unwrap_err()
            .to_string();
        assert!(e.contains("domain") && e.contains("2"), "{e}");
        let plain = meta(&grid, &[0.0], &[], &[]);
        let mut store = create(&scratch("domain-unnamed"), &grid, &plain, &[]).unwrap();
        let e = (store.write_domain(&domain_info(), &vec![1u8; grid.len()]))
            .unwrap_err()
            .to_string();
        assert!(e.contains("domain"), "{e}");
    });
}

#[test]
fn a_bead_store_s_domain_is_where_its_field_has_values() {
    // A CPU run of set 10 with beads at 1000 um over 10 s: its domain is the voxels its field
    // covers, where `ged` holds a value (tissue, held by no bead), at the first output time.
    let dir = scratch("beads-domain");
    let study = common::studies::shipped_study(&dir, "beads", 1000.0, |study| {
        study["time"]["end"] = Value::from(10.0);
        study["time"]["outputs"] = json!([0.0, 10.0]);
    });
    let out = dir.join("out");
    run(&study, &out, &RunOptions::new(DeviceChoice::Cpu, Some(2))).unwrap();
    assert_eq!(
        zarr_json(&out, "")["attributes"]["voxstrata"]["domain"],
        true
    );
    let (shape, domain) = read::<u8>(&out, "/domain/0");
    let (_, ged) = read::<f32>(&out, "/fields/ged/0");
    let n = domain.len();
    assert_eq!(n as u64, shape.iter().product::<u64>());
    let inside = domain.iter().filter(|&&d| d == 1).count();
    assert!(inside > 0 && inside < n, "{inside} of {n} voxels inside");
    for (v, &d) in domain.iter().enumerate() {
        assert_eq!(d == 1, ged[v].is_finite(), "voxel {v}");
    }
}

#[test]
fn nine_tags_take_uint16() {
    // Past 8 tags a voxel's bits take two bytes: bit 8, the ninth tag, kept at every level.
    let out = scratch("tags-uint16");
    let grid = grid([4, 3, 2]);
    let names: Vec<String> = (0..9).map(|k| format!("tag_{k}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut bits = vec![0u16; grid.len()];
    bits[grid.index([1, 2, 1])] = 1 << 8;
    bits[grid.index([3, 0, 0])] = 1 | 1 << 4;
    on_threads(1, || {
        let meta = tagged(&grid, &names);
        let mut store = create(&out, &grid, &meta, &[]).unwrap();
        store.write_tags(&tags_info(), &bits).unwrap();
        store.finish().unwrap();
    });
    let array = zarr_json(&out, "tags/0");
    assert_eq!(array["data_type"], "uint16");
    assert_eq!(array["attributes"]["range"], json!([0, 256 | 17]));
    let (_, level_0) = read::<u16>(&out, "/tags/0");
    assert_eq!(level_0, bits);
}

#[test]
fn tags_given_as_bytes_or_as_u16_write_the_same_store() {
    // A run builds its tags as a byte per voxel where at most 8 fit: the store it writes from
    // them is the one of the same bits as u16, byte for byte, of uint8 levels.
    let grid = grid([70, 9, 3]);
    let bits: Vec<u16> = (0..grid.len())
        .map(|v| (v % 7 == 0) as u16 | ((v % 11 == 0) as u16) << 1)
        .collect();
    let bytes: Vec<u8> = bits.iter().map(|&b| b as u8).collect();
    let meta = tagged(&grid, &["portal_wall", "central_wall"]);
    let wide = scratch("tags-of-u16");
    let narrow = scratch("tags-of-u8");
    on_threads(1, || {
        let mut store = create(&wide, &grid, &meta, &[]).unwrap();
        store.write_tags(&tags_info(), &bits).unwrap();
        store.finish().unwrap();
        let mut store = create(&narrow, &grid, &meta, &[]).unwrap();
        store.write_tags(&tags_info(), &bytes).unwrap();
        store.finish().unwrap();
    });
    assert_eq!(zarr_json(&narrow, "tags/0")["data_type"], "uint8");
    assert_eq!(
        files(&wide.join(RESULT_STORE)),
        files(&narrow.join(RESULT_STORE))
    );
    let (_, read) = read::<u8>(&narrow, "/tags/1");
    let coarse: Vec<u8> = multiscale::or_levels(grid.dims, &bytes).remove(0);
    assert_eq!(read, coarse);
}

#[test]
fn a_store_without_tags_has_no_tags_group_and_no_tags_key() {
    // A store whose attributes name no tags has no image `tags/` and no key `tags`, and takes
    // none: a store with tags refuses bits of no tag, bits not one per voxel, a description of
    // another kind, a second image, and does not finish without its image.
    let out = scratch("no-tags");
    let grid = grid([4, 3, 2]);
    let bits = vec![0u16; grid.len()];
    on_threads(1, || {
        let mut store = create(&out, &grid, &meta(&grid, &[0.0], &[], &[]), &[]).unwrap();
        let e = store.write_tags(&tags_info(), &bits).unwrap_err();
        assert!(e.to_string().contains("no tags"), "{e}");
        store.finish().unwrap();
    });
    assert!(!out.join(RESULT_STORE).join("tags").exists());
    let root = zarr_json(&out, "");
    assert!(
        root["attributes"]["voxstrata"].get("tags").is_none(),
        "{root}"
    );

    let refused = scratch("tags-refused");
    on_threads(1, || {
        let meta = tagged(&grid, &["portal_wall", "central_wall"]);
        let store = create(&refused, &grid, &meta, &[]).unwrap();
        let e = store.finish().unwrap_err();
        assert!(
            e.to_string().contains("tags") && e.to_string().contains("not written"),
            "{e}"
        );
        let mut store = create(&refused, &grid, &meta, &[]).unwrap();
        let mut beyond = bits.clone();
        beyond[grid.index([2, 1, 1])] = 4;
        let e = store.write_tags(&tags_info(), &beyond).unwrap_err();
        assert!(
            e.to_string().contains("bit 2") && e.to_string().contains("[2, 1, 1]"),
            "{e}"
        );
        let e = store.write_tags(&tags_info(), &bits[1..]).unwrap_err();
        assert!(e.to_string().contains("23 values for 24 voxels"), "{e}");
        let e = store.write_tags(&image_info("tags"), &bits).unwrap_err();
        assert!(e.to_string().contains("kind"), "{e}");
        store.write_tags(&tags_info(), &bits).unwrap();
        let e = store.write_tags(&tags_info(), &bits).unwrap_err();
        assert!(e.to_string().contains("written twice"), "{e}");
        store.finish().unwrap();
    });
}

/// A new store holds `voxstrata` with the contract `result/5` and no old key.
#[test]
fn a_new_store_holds_voxstrata_and_result_5() {
    let out = scratch("new_voxstrata");
    let g = grid([4, 4, 4]);
    let m = meta(&g, &[0.0], &["c"], &[]);
    create(&out, &g, &m, &[]).unwrap().finish().unwrap();
    let root = zarr_json(&out, "");
    assert_eq!(root["attributes"]["voxstrata"]["contract"], "result/5");
    assert!(root["attributes"].get("slidesim").is_none()); // voxstrata-rename: keep
}

/// The FNV-1a hash of the store of the run in `out` (`result.zarr`): every file by its path in
/// the order of the paths and its bytes, but the inputs (`inputs/`, the scene naming the vessel
/// set by its absolute path), what was written since the pin was taken (the domain, `domain/`
/// and the root's `domain` and `written`; each total's `long_name`, the line of its attributes
/// taken out) and in the root's metadata the record's sections that differ from checkout to
/// checkout or from run to run ([`common::without_run_details`], the engine with its commit and
/// the input files with their hashes).
fn store_hash(out: &Path) -> u64 {
    let mut files = files(&out.join(RESULT_STORE));
    files.retain(|path, _| !path.starts_with("inputs/") && !path.starts_with("domain/"));
    for (path, bytes) in files.iter_mut() {
        if path.starts_with("totals/") && path.ends_with("/zarr.json") && path != "totals/zarr.json"
        {
            let text = String::from_utf8(bytes.clone()).unwrap();
            let line = (text.lines())
                .find(|l| l.starts_with("    \"long_name\": \""))
                .unwrap_or_else(|| panic!("{path} has no long_name"));
            assert!(
                line.len() > "    \"long_name\": \"\",".len(),
                "{path}: {line}"
            );
            *bytes = text.replacen(&format!("{line}\n"), "", 1).into_bytes();
        }
    }
    let root = files.get_mut("zarr.json").expect("the root's metadata");
    let mut doc: Value = serde_json::from_slice(&common::without_run_details(root)).unwrap();
    let record = (doc["attributes"]["voxstrata"]["provenance"].as_object_mut())
        .expect("a run's store has its record");
    for section in ["engine", "simulation"] {
        assert!(record.remove(section).is_some(), "no section {section}");
    }
    // its key out, the others kept in their order
    let meta = doc["attributes"]["voxstrata"].as_object_mut().unwrap();
    assert_eq!(
        meta.shift_remove("domain"),
        Some(Value::Bool(true)),
        "a run writes its domain"
    );
    // every output time done as the run ends, each raised after its images and lumen
    let times = meta["times"].as_array().expect("the output times").len();
    assert_eq!(
        meta.shift_remove("written"),
        Some(Value::from(times)),
        "a run counts its output times written"
    );
    *root = serde_json::to_vec(&doc).unwrap();
    let fnv = |hash: u64, bytes: &[u8]| {
        (bytes.iter()).fold(hash, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    };
    (files.iter()).fold(0xcbf2_9ce4_8422_2325, |hash, (path, bytes)| {
        fnv(fnv(hash, path.as_bytes()), bytes)
    })
}

/// The hash ([`store_hash`]) of the store of the shipped set 10 trees study at 1000 um on the CPU,
/// taken on main at 45403ff4 (after the rename to voxstrata, its record under `voxstrata` and of
/// `result/5`), before the run stepped its fields in batches.
const MAIN_S_TREES_1000_STORE: u64 = 0x8fce_9b87_2d9f_2038;

#[test]
fn a_batched_run_writes_today_s_store() {
    // The shipped study of set 10 trees at 1000 um on the CPU, its field a batch of one lane:
    // every file of its store has main's bytes, but the summary (beside the store), its domain
    // (written since) and the record's sections that differ from run to run or checkout to
    // checkout.
    let dir = scratch("batched-run");
    let study = common::studies::shipped_study(&dir, "trees", 1000.0, |_| {});
    let out = dir.join("out");
    run(&study, &out, &RunOptions::new(DeviceChoice::Cpu, Some(4))).unwrap();
    assert_eq!(
        store_hash(&out),
        MAIN_S_TREES_1000_STORE,
        "the store of set 10 trees at 1000 um"
    );
    // its domain, which the hash leaves out: the voxels where its field holds a value (tissue;
    // the trees hold no voxel), and at level 1 the OR of each block of 2 x 2 x 2
    let (shape, domain) = read::<u8>(&out, "/domain/0");
    let (_, ged) = read::<f32>(&out, "/fields/ged/0");
    let inside = domain.iter().filter(|&&d| d == 1).count();
    assert!(
        inside > 0 && inside < domain.len(),
        "{inside} of {} inside",
        domain.len()
    );
    for (v, &d) in domain.iter().enumerate() {
        assert_eq!(d == 1, ged[v].is_finite(), "voxel {v}");
    }
    let [nz, ny, nx] = [shape[0], shape[1], shape[2]].map(|n| n as usize);
    let (coarse_shape, coarse) = read::<u8>(&out, "/domain/1");
    let [cz, cy, cx] = [coarse_shape[0], coarse_shape[1], coarse_shape[2]].map(|n| n as usize);
    assert_eq!([cz, cy, cx], [nz, ny, nx].map(|n| n.div_ceil(2)));
    for z in 0..cz {
        for y in 0..cy {
            for x in 0..cx {
                let mut or = 0;
                for (k, j, i) in
                    (0..8).map(|b| (2 * z + (b >> 2), 2 * y + (b >> 1 & 1), 2 * x + (b & 1)))
                {
                    if k < nz && j < ny && i < nx {
                        or |= domain[(k * ny + j) * nx + i];
                    }
                }
                assert_eq!(
                    coarse[(z * cy + y) * cx + x],
                    or,
                    "level 1 voxel {x} {y} {z}"
                );
            }
        }
    }
    // its totals' names in words, as the run means them: the trees carry a lumen
    let long_name =
        |name: &str| zarr_json(&out, &format!("totals/{name}"))["attributes"]["long_name"].clone();
    assert_eq!(long_name("ged.amount.blood"), "ged in the blood");
    assert_eq!(long_name("ged.amount.lumen"), "ged in the lumen");
    assert_eq!(long_name("ged.outflow.V_root"), "ged out through V root");
}

#[test]
fn metadata_is_replaced_atomically() {
    // While the store's writer writes a field at one output time after the other on its thread,
    // each write rewriting the level's `zarr.json` with its ranges, every read of that file on
    // this thread parses as JSON: 1000 reads at least, over 200 rewrites at least. The file is
    // replaced by a rename, never seen half written.
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let out = scratch("atomic-metadata");
    let grid = grid([4, 4, 4]);
    let times: Vec<f64> = (0..2000).map(f64::from).collect();
    let mut store = create(&out, &grid, &meta(&grid, &times, &["c"], &[]), &[]).unwrap();
    let values = per_voxel(&grid, |[i, j, k]| (i + j + k) as f32);
    let level = out.join(RESULT_STORE).join("fields/c/0/zarr.json");
    let (written, stop) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let writer = {
        let (written, stop) = (written.clone(), stop.clone());
        std::thread::spawn(move || {
            for t in 0..times.len() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                store.write_field("c", t, &values, None, 0).unwrap();
                written.store(t + 1, Ordering::SeqCst);
            }
        })
    };
    let mut reads = 0;
    while reads < 1000 || written.load(Ordering::SeqCst) < 200 {
        let bytes = std::fs::read(&level).unwrap();
        if let Err(e) = serde_json::from_slice::<Value>(&bytes) {
            panic!("read {reads}: {} bytes: {e}", bytes.len());
        }
        assert!(
            !writer.is_finished(),
            "the writer ended after {reads} reads"
        );
        reads += 1;
    }
    stop.store(true, Ordering::SeqCst);
    writer.join().unwrap();
}

/// A store of `grid` with the field `c` at the times 0 and 1 and `options`.
fn create_with(out: &Path, grid: &Grid, options: &StoreOptions) -> Store {
    let meta = meta(grid, &[0.0, 1.0], &["c"], &[]);
    Store::create_with(out, grid, &meta, &[], &field_infos(&meta), options).unwrap()
}

#[test]
fn rounded_values_keep_their_mantissa_bits_and_are_shuffled_before_zstd() {
    let grid = grid([70, 9, 5]);
    let values = per_voxel(&grid, |[i, j, k]| {
        if i == 3 {
            f32::NAN
        } else {
            0.1 + (i as f32).sin() * 1e-3 + j as f32 + 100.0 * k as f32
        }
    });
    let out = scratch("rounded");
    let options = StoreOptions {
        image_bits: Some(8),
        movie: None,
    };
    let mut store = create_with(&out, &grid, &options);
    store.write_field("c", 0, &values, None, 0).unwrap();
    let (_, stored): (_, Vec<f32>) = read(&out, "/fields/c/0");
    for (&v, &r) in values.iter().zip(&stored) {
        if v.is_nan() {
            assert!(r.is_nan());
            continue;
        }
        // nearest of the values of 8 mantissa bits: half a unit of the last bit kept
        assert!(((r - v) / v).abs() <= 2f32.powi(-9), "{v} read as {r}");
        assert_eq!(
            r.to_bits() & ((1 << 15) - 1),
            0,
            "{r} keeps more than 8 bits"
        );
        assert_eq!(r, rounded(v, 8));
    }
    let array = zarr_json(&out, "fields/c/0");
    assert_eq!(array["attributes"]["mantissa_bits"], 8);
    let inner = &array["codecs"][0]["configuration"]["codecs"];
    let names: Vec<&str> = (inner.as_array().unwrap().iter())
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["bytes", "numcodecs.shuffle", "zstd"]);
    assert_eq!(inner[1]["configuration"]["elementsize"], 4);

    // without the option: the values as given, the codecs as before
    let plain = scratch("rounded-plain");
    let mut store = create_with(&plain, &grid, &StoreOptions::default());
    store.write_field("c", 0, &values, None, 0).unwrap();
    let (_, exact): (_, Vec<f32>) = read(&plain, "/fields/c/0");
    assert!((values.iter().zip(&exact)).all(|(a, b)| a.to_bits() == b.to_bits() || a.is_nan()));
    let array = zarr_json(&plain, "fields/c/0");
    assert!(array["attributes"].get("mantissa_bits").is_none());
    assert_eq!(
        array["codecs"][0]["configuration"]["codecs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn rounding_carries_into_the_exponent_and_leaves_what_is_not_finite() {
    assert_eq!(rounded(1.0, 4), 1.0);
    assert_eq!(rounded(1.03, 4), 1.0);
    assert_eq!(rounded(1.04, 4), 1.0625);
    assert_eq!(rounded(1.99, 4), 2.0);
    assert_eq!(rounded(-1.99, 4), -2.0);
    assert_eq!(rounded(0.3, 23), 0.3);
    assert_eq!(rounded(0.0, 4), 0.0);
    assert_eq!(rounded(f32::MAX, 4), f32::MAX);
    assert!(rounded(f32::NAN, 4).is_nan());
    assert_eq!(rounded(f32::INFINITY, 4), f32::INFINITY);
}

/// The movie of `bits` bits of the image `c` at `times` from `level`.
fn movie(times: &[f64], bits: u32, level: usize) -> StoreOptions {
    StoreOptions {
        image_bits: None,
        movie: Some(MovieSpec {
            times: times.to_vec(),
            bits,
            level,
            images: vec![("c".into(), image_info("c"))],
        }),
    }
}

#[test]
fn a_movie_holds_its_images_as_integers_on_the_scale_of_their_range() {
    let grid = grid([140, 70, 5]);
    let times = [0.0, 0.5, 1.0, 3.0];
    let dims = contracts::level_dims(grid.dims);
    assert!(dims.len() >= 2);
    for bits in [8u32, 16] {
        let out = scratch(&format!("movie-{bits}"));
        let mut store = create_with(&out, &grid, &movie(&times, bits, 1));
        let root = zarr_json(&out, "movie");
        assert_eq!(
            root["attributes"]["movie"],
            json!({"times": times, "written": 0, "bits": bits, "level": 1, "images": ["c"]})
        );
        // no array of a level below the movie's
        assert!(!out.join(RESULT_STORE).join("movie/c/0").exists());
        let group = zarr_json(&out, "movie/c");
        let multiscale = &group["attributes"]["ome"]["multiscales"][0];
        let paths: Vec<&str> = (multiscale["datasets"].as_array().unwrap().iter())
            .map(|d| d["path"].as_str().unwrap())
            .collect();
        let expected: Vec<String> = (1..dims.len()).map(|k| k.to_string()).collect();
        assert_eq!(paths, expected);
        // the movie times are not uniform: an axis of their index, without a unit
        assert_eq!(multiscale["axes"][0], json!({"name": "t", "type": "time"}));
        assert_eq!(group["attributes"]["voxstrata"], json!(image_info("c")));

        let max = f64::from((1u32 << bits) - 1);
        for (t, scale) in [(0usize, 0.0f32), (1, 1.0), (2, 250.0)] {
            // time 0: one value everywhere it has one
            let values = per_voxel(&grid, |[i, j, k]| {
                if i < 4 {
                    f32::NAN
                } else {
                    2.0 + scale * ((i * 7 + j * 3 + k) % 97) as f32
                }
            });
            let levels = multiscale::levels_from(&dims, values, None, 1);
            store.write_movie_levels("c", t, &levels).unwrap();
            store.write_movie_written(t).unwrap();
            for (k, level) in (1..).zip(&levels) {
                let path = format!("/movie/c/{k}");
                let array = zarr_json(&out, &path[1..]);
                assert_eq!(array["data_type"], format!("uint{bits}"));
                assert_eq!(array["fill_value"], 0);
                let [lo, hi] = multiscale::range(level).unwrap();
                assert_eq!(
                    array["attributes"]["range"][t],
                    json!([f64::from(lo), f64::from(hi)])
                );
                assert_eq!(array["attributes"]["range"][3], Value::Null);
                let stored: Vec<f64> = if bits == 8 {
                    let (_, all): (_, Vec<u8>) = read(&out, &path);
                    all.into_iter().map(f64::from).collect()
                } else {
                    let (_, all): (_, Vec<u16>) = read(&out, &path);
                    all.into_iter().map(f64::from).collect()
                };
                let stored = &stored[t * level.len()..][..level.len()];
                let step = f64::from(hi - lo) / (max - 1.0);
                for (&v, &q) in level.iter().zip(stored) {
                    if v.is_nan() {
                        assert_eq!(q, 0.0);
                        continue;
                    }
                    assert!((1.0..=max).contains(&q));
                    let back = f64::from(lo) + (q - 1.0) * step;
                    assert!(
                        (back - f64::from(v)).abs() <= 0.5 * step * (1.0 + 1e-9),
                        "level {k}: {v} stored as {q}, read as {back} (step {step})"
                    );
                }
                if scale == 0.0 {
                    assert!(stored.iter().all(|&q| q <= 1.0));
                }
            }
        }
        let root = zarr_json(&out, "movie");
        assert_eq!(root["attributes"]["movie"]["written"], 3);
        // 16 bits are shuffled, a byte is not
        let inner = &zarr_json(&out, "movie/c/1")["codecs"][0]["configuration"]["codecs"];
        let names: Vec<&str> = (inner.as_array().unwrap().iter())
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        if bits == 8 {
            assert_eq!(names, ["bytes", "zstd"]);
        } else {
            assert_eq!(names, ["bytes", "numcodecs.shuffle", "zstd"]);
        }
    }
}

#[test]
fn a_movie_refuses_what_it_does_not_hold() {
    let grid = grid([140, 70, 5]);
    let dims = contracts::level_dims(grid.dims);
    let out = scratch("movie-refused");
    let message = |e: VoxelError| e.to_string();
    let meta = meta(&grid, &[0.0, 1.0], &["c"], &[]);
    let make = |options: &StoreOptions| {
        Store::create_with(&out, &grid, &meta, &[], &field_infos(&meta), options)
    };
    for (options, said) in [
        (movie(&[], 8, 0), "needs a time"),
        (movie(&[0.0], 12, 0), "8 or 16 bits"),
        (movie(&[0.0], 8, dims.len()), "a level of the image's"),
    ] {
        let e = message(make(&options).unwrap_err());
        assert!(e.contains(said), "{e}");
    }
    let twice = StoreOptions {
        image_bits: None,
        movie: Some(MovieSpec {
            images: vec![("c".into(), image_info("c")), ("c".into(), image_info("c"))],
            ..movie(&[0.0], 8, 0).movie.unwrap()
        }),
    };
    assert!(message(make(&twice).unwrap_err()).contains("'c' twice"));
    let bits = StoreOptions {
        image_bits: Some(24),
        movie: None,
    };
    assert!(message(make(&bits).unwrap_err()).contains("1 to 23"));

    let mut plain = make(&StoreOptions::default()).unwrap();
    let levels = multiscale::levels_from(&dims, vec![1.0; grid.len()], None, 0);
    let e = message(plain.write_movie_levels("c", 0, &levels).unwrap_err());
    assert!(e.contains("no movie"), "{e}");
    assert!(message(plain.write_movie_written(0).unwrap_err()).contains("no movie"));

    let mut store = make(&movie(&[0.0, 1.0], 8, 0)).unwrap();
    for (name, time, from, said) in [
        ("d", 0, 0, "no such image"),
        ("c", 2, 0, "the movie has 2 times"),
        ("c", 0, 1, "levels, and the movie holds"),
    ] {
        let e = message(
            store
                .write_movie_levels(name, time, &levels[from..])
                .unwrap_err(),
        );
        assert!(e.contains(said), "{e}");
    }
    store.write_movie_levels("c", 0, &levels).unwrap();
    let e = message(store.write_movie_levels("c", 0, &levels).unwrap_err());
    assert!(e.contains("written twice"), "{e}");
    let e = message(store.write_movie_written(1).unwrap_err());
    assert!(e.contains("written in turn"), "{e}");
}

#[test]
fn a_run_with_a_movie_writes_it_and_changes_no_number_of_the_run() {
    // Set 10 trees at 1000 um over 30 s with the curve times every 5 s, once as it is and once
    // with a movie at 0, 5, 10, 20 and 30 s and its float images rounded to 10 bits.
    let dir = scratch("movie-run");
    for run in ["plain", "movie"] {
        std::fs::create_dir_all(dir.join(run)).unwrap();
    }
    let shorter = |study: &mut Value| {
        study["time"]["end"] = json!(30.0);
        study["time"]["outputs"] = json!([0.0, 15.0, 30.0]);
        study["voxel"]["curve_dt"] = json!(5.0);
    };
    let plain = common::studies::shipped_study(&dir.join("plain"), "trees", 1000.0, shorter);
    let with = common::studies::shipped_study(&dir.join("movie"), "trees", 1000.0, |study| {
        shorter(study);
        study["voxel"]["image_bits"] = json!(10);
        study["voxel"]["movie"] = json!({
            "every": [{"until": 10, "step": 5}, {"until": 30, "step": 10}],
            "bits": 16,
        });
    });
    let (out, movie) = (dir.join("plain/out"), dir.join("movie/out"));
    let options = RunOptions::new(DeviceChoice::Cpu, Some(4));
    run(&plain, &out, &options).unwrap();
    run(&with, &movie, &options).unwrap();

    // the totals, bit for bit: the movie times are stops of the run anyway
    for name in [
        "time",
        "ged.amount.blood",
        "ged.outflow.V_root",
        "ged.residual",
    ] {
        let path = format!("/totals/{name}");
        let (a, b) = (read::<f64>(&out, &path).1, read::<f64>(&movie, &path).1);
        assert!(!a.is_empty());
        assert!(
            a.iter().zip(&b).all(|(a, b)| a.to_bits() == b.to_bits()),
            "{name}"
        );
    }
    assert!(!out.join(RESULT_STORE).join("movie").exists());
    let attributes = zarr_json(&movie, "movie")["attributes"]["movie"].clone();
    assert_eq!(
        attributes,
        json!({"times": [0.0, 5.0, 10.0, 20.0, 30.0], "written": 5, "bits": 16, "level": 0,
               "images": ["ged"]})
    );
    // the float images: the plain run's, rounded
    let (_, exact) = read::<f32>(&out, "/fields/ged/0");
    let (shape, kept) = read::<f32>(&movie, "/fields/ged/0");
    assert!(exact.iter().any(|v| v.is_finite() && *v > 0.0));
    for (a, b) in exact.iter().zip(&kept) {
        assert!(a.is_nan() && b.is_nan() || rounded(*a, 10) == *b, "{a} {b}");
    }
    // the movie at 30 s, its last time: the last output time's image to half a step
    let voxels = (shape[1] * shape[2] * shape[3]) as usize;
    let (_, stored) = read::<u16>(&movie, "/movie/ged/0");
    let range = zarr_json(&movie, "movie/ged/0")["attributes"]["range"][4].clone();
    let (lo, hi) = (range[0].as_f64().unwrap(), range[1].as_f64().unwrap());
    assert!(hi > lo);
    let step = (hi - lo) / 65534.0;
    for (v, &q) in exact[2 * voxels..].iter().zip(&stored[4 * voxels..]) {
        if v.is_nan() {
            assert_eq!(q, 0);
        } else {
            let back = lo + (f64::from(q) - 1.0) * step;
            assert!(
                (back - f64::from(*v)).abs() <= 0.5 * step * (1.0 + 1e-9),
                "{v} {back}"
            );
        }
    }
}
