//! The raster importer: slideviz's maps of a slide field on their pixel grid in the model frame,
//! equal bit for bit to `maps::Map::read` of the same array without a transform. An ignored test
//! checks the maps of a fresh slideviz export too, the scene folder which `VOXSTRATA_SLIDE_EXPORT`
//! names (the `scene/` of a case of `scripts/e2e/slide_import.sh`).

#![cfg(feature = "store")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use contracts::MapSpec;
use contracts::model::{Source, SourceKind, SourceUnits, TransformSpec};
use geometry::import::raster::import;
use geometry::{Geometry, GeometryError, Raster};
use maps::Map;
use serde_json::{Value, json};
use zarrs::array::builder::ArrayBuilderFillValue;
use zarrs::array::{ArrayBuilder, DataType, Element, data_type};
use zarrs::filesystem::FilesystemStore;

mod common;
use common::test_dir;

const FIELD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/studies/slide_fields/281mg_m1"
);

/// The variable naming the scene folder of a fresh slideviz export.
const EXPORT_ENV: &str = "VOXSTRATA_SLIDE_EXPORT";

/// The maps of the scene in `dir`, their paths resolved against it.
fn maps_of(dir: &Path) -> Vec<MapSpec> {
    let scene: Value =
        serde_json::from_slice(&std::fs::read(dir.join("scene.json")).expect("scene")).unwrap();
    let mut maps: Vec<MapSpec> = serde_json::from_value(scene["maps"].clone()).expect("maps");
    for map in &mut maps {
        map.path = dir.join(&map.path);
    }
    assert_eq!(maps.len(), 3);
    maps
}

/// The maps of the scene of the field.
fn scene_maps() -> Vec<MapSpec> {
    maps_of(Path::new(FIELD))
}

/// The raster source `id` of the array `path` with the pixel size and origin of `spec`.
fn source(id: &str, path: &Path, spec: &MapSpec, value_unit: &str) -> Source {
    Source {
        id: id.into(),
        units: SourceUnits {
            length: "px".into(),
            um_per_px: Some(spec.um_per_px),
        },
        transform: None,
        kind: SourceKind::Raster {
            path: path.to_path_buf(),
            origin_um: spec.origin_um.to_vec(),
            no_value: spec.no_value,
            value_unit: value_unit.into(),
        },
    }
}

/// The raster source of the scene's map `spec`, dimensionless.
fn map_source(spec: &MapSpec) -> Source {
    source(&spec.id, &spec.path, spec, "1")
}

fn with_transform(mut source: Source, spec: Value) -> Source {
    source.transform = Some(serde_json::from_value::<TransformSpec>(spec).expect("spec"));
    source
}

fn empty() -> Geometry {
    Geometry {
        dimension: 2,
        bounds_um: [[0.0; 3]; 2],
        sources: Vec::new(),
        graphs: Default::default(),
        points: Default::default(),
        polygons: Default::default(),
        rasters: Default::default(),
        params: Default::default(),
        slide: None,
        provenance: contracts::GeometryProvenance {
            voxstrata: "test".into(),
            commit: String::new(),
            dirty: None,
        },
    }
}

fn run(source: &Source) -> Result<Geometry, GeometryError> {
    let path = source.kind.path().expect("a path").to_path_buf();
    let mut geometry = empty();
    import(source, &path, &mut geometry)?;
    Ok(geometry)
}

fn raster<'a>(g: &'a Geometry, id: &str) -> &'a Raster {
    &g.rasters[id]
}

/// A spec of a test array: 1 um pixels, pixel (0, 0) at the origin.
fn test_spec(id: &str, path: &Path, no_value: Option<f64>) -> MapSpec {
    MapSpec {
        id: id.into(),
        path: path.to_path_buf(),
        units: "1".into(),
        um_per_px: 1.0,
        origin_um: [0.0, 0.0],
        no_value,
    }
}

/// Writes a Zarr v3 array of `shape` and `values` (C order) of `data_type` at `path`, in chunks
/// of 2 along every axis.
fn write_array<T: Element>(
    path: &Path,
    shape: &[u64],
    data_type: DataType,
    fill: impl Into<ArrayBuilderFillValue>,
    values: Vec<T>,
) {
    let store = Arc::new(FilesystemStore::new(path).expect("store"));
    let chunk: Vec<u64> = shape.iter().map(|&n| n.min(2)).collect();
    let array = ArrayBuilder::new(shape.to_vec(), chunk, data_type, fill)
        .build(store, "/")
        .expect("array");
    array.store_metadata().expect("metadata");
    array
        .store_array_subset(&array.subset_all(), values)
        .expect("values");
}

#[test]
fn maps_equal_map_read() {
    for spec in scene_maps() {
        let shape = assert_equals_map_read(&spec);
        assert_eq!(shape, [288, 288]);
    }
}

#[test]
#[ignore = "needs VOXSTRATA_SLIDE_EXPORT: the scene folder of a slide_import.sh case"]
fn fresh_export_equals_map_read() {
    let dir = std::env::var_os(EXPORT_ENV).expect(EXPORT_ENV);
    for spec in maps_of(Path::new(&dir)) {
        let [rows, cols] = assert_equals_map_read(&spec);
        assert!(rows > 0 && cols > 0);
    }
}

/// Imports the map `spec` and checks it against `Map::read` bit for bit; its shape.
fn assert_equals_map_read(spec: &MapSpec) -> [usize; 2] {
    let g = run(&map_source(spec)).expect("import");
    let r = raster(&g, &spec.id);
    assert_eq!(r.source, spec.id);
    assert_eq!(r.unit, "1");
    assert_eq!(
        r.origin_um.map(f64::to_bits),
        spec.origin_um.map(f64::to_bits)
    );
    assert_eq!(r.spacing_um, [spec.um_per_px, spec.um_per_px]);
    // bounds one pixel beyond the raster on every side: the window is the whole array
    let [rows, cols] = r.shape;
    let h = spec.um_per_px;
    let [ox, oy] = spec.origin_um;
    let bounds = [
        [ox - h, oy - h],
        [ox + cols as f64 * h, oy + rows as f64 * h],
    ];
    let map = Map::read(spec, bounds).expect("Map::read");
    assert_eq!(map.window_size(), [rows, cols]);
    assert_eq!(r.values.len(), rows * cols);
    for row in 0..rows {
        for col in 0..cols {
            let want = map.pixel(row, col).expect("in the window");
            assert_eq!(
                r.values[row * cols + col].to_bits(),
                want.to_bits(),
                "{} ({row}, {col})",
                spec.id
            );
        }
    }
    r.shape
}

#[test]
fn array_attributes_kept() {
    for spec in scene_maps() {
        let g = run(&map_source(&spec)).expect("import");
        let meta: Value =
            serde_json::from_slice(&std::fs::read(spec.path.join("zarr.json")).unwrap()).unwrap();
        let want = &meta["attributes"]["provenance"]["sha256"];
        assert!(want.is_string(), "{}: {meta}", spec.id);
        assert_eq!(
            &raster(&g, &spec.id).attributes["provenance"]["sha256"],
            want
        );
        assert_eq!(
            Value::Object(raster(&g, &spec.id).attributes.clone()),
            meta["attributes"]
        );
    }
}

#[test]
fn integer_maps_convert_exactly() {
    let dir = test_dir();
    let mask = dir.path().join("mask.zarr");
    let mask_values: Vec<u8> = vec![0, 1, 1, 0, 1, 0, 0, 1, 1];
    write_array(&mask, &[3, 3], data_type::uint8(), 0u8, mask_values.clone());
    let g = run(&source("mask", &mask, &test_spec("mask", &mask, None), "1")).expect("import");
    let r = raster(&g, "mask");
    assert_eq!(r.shape, [3, 3]);
    let want: Vec<f64> = mask_values.iter().map(|&v| f64::from(v)).collect();
    assert_eq!(r.values, want);

    let labels = dir.path().join("labels.zarr");
    let label_values: Vec<i32> = vec![-2_000_000_000, -1, 0, 7, 2_147_483_647, 42];
    write_array(
        &labels,
        &[2, 3],
        data_type::int32(),
        0i32,
        label_values.clone(),
    );
    let g = run(&source(
        "labels",
        &labels,
        &test_spec("labels", &labels, None),
        "1",
    ))
    .expect("import");
    let r = raster(&g, "labels");
    assert_eq!(r.shape, [2, 3]);
    let want: Vec<f64> = label_values.iter().map(|&v| f64::from(v)).collect();
    assert_eq!(r.values, want);
}

#[test]
fn wide_integers_refused() {
    let dir = test_dir();
    let path = dir.path().join("wide.zarr");
    write_array(
        &path,
        &[2, 2],
        data_type::int64(),
        0i64,
        vec![1i64, 2, 3, 4],
    );
    let err = run(&source("wide", &path, &test_spec("wide", &path, None), "1")).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("wide") && text.contains("int64"), "{text}");
}

#[test]
fn no_value_and_nan_are_nan() {
    let dir = test_dir();
    let path = dir.path().join("holes.zarr");
    let values: Vec<f32> = vec![0.25, -1.0, f32::NAN, 3.5, -1.0, 0.0];
    write_array(&path, &[2, 3], data_type::float32(), 0f32, values);
    let spec = test_spec("holes", &path, Some(-1.0));
    let g = run(&source("holes", &path, &spec, "1")).expect("import");
    let r = raster(&g, "holes");
    assert_eq!(r.values[0], 0.25);
    assert!(r.values[1].is_nan() && r.values[2].is_nan() && r.values[4].is_nan());
    assert_eq!((r.values[3], r.values[5]), (3.5, 0.0));
    // and as Map::read holds them
    let map = Map::read(&spec, [[-1.0, -1.0], [3.0, 2.0]]).expect("Map::read");
    for row in 0..2 {
        for col in 0..3 {
            let want = map.pixel(row, col).unwrap();
            assert_eq!(r.values[row * 3 + col].to_bits(), want.to_bits());
        }
    }
}

#[test]
fn value_unit_converted() {
    let spec = &scene_maps()[0];
    let base = run(&map_source(spec)).expect("import");
    let base = raster(&base, &spec.id);

    let g = run(&source(&spec.id, &spec.path, spec, "mM")).expect("import");
    let r = raster(&g, &spec.id);
    assert_eq!(r.unit, "mM");
    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&r.values), bits(&base.values));

    let g = run(&source(&spec.id, &spec.path, spec, "uM")).expect("import");
    let r = raster(&g, &spec.id);
    assert_eq!(r.unit, "mM");
    let want: Vec<f64> = base.values.iter().map(|v| v * 1e-3).collect();
    assert_eq!(bits(&r.values), bits(&want));

    let err = run(&source(&spec.id, &spec.path, spec, "furlong")).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains(&spec.id) && text.contains("furlong"),
        "{text}"
    );
}

#[test]
fn raster_scaled_and_translated() {
    let spec = &scene_maps()[0];
    let [ox, oy] = spec.origin_um;
    let s = spec.um_per_px;
    let moved = with_transform(
        map_source(spec),
        json!({"scale": 2, "translate_um": [100, -50]}),
    );
    let g = run(&moved).expect("import");
    let r = raster(&g, &spec.id);
    assert_eq!(r.origin_um, [2.0 * ox + 100.0, 2.0 * oy - 50.0]);
    assert_eq!(r.spacing_um, [2.0 * s, 2.0 * s]);
    assert!(g.sources[0].transform.is_some());

    for refused in [
        json!({"rotate_deg": 90}),
        json!({"matrix": [[1, 0.5, 0], [0, 1, 0], [0, 0, 1]]}),
        json!({"matrix": [[2, 0, 0], [0, 3, 0], [0, 0, 1]]}),
        json!({"matrix": [[-1, 0, 0], [0, -1, 0], [0, 0, 1]]}),
    ] {
        let err = run(&with_transform(map_source(spec), refused.clone())).unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains(&spec.id) && text.contains("axis-aligned"),
            "{refused}: {text}"
        );
    }
}

#[test]
fn three_dimensional_array_refused() {
    let dir = test_dir();
    let path = dir.path().join("cube.zarr");
    write_array(
        &path,
        &[2, 3, 4],
        data_type::float32(),
        0f32,
        vec![1f32; 24],
    );
    let err = run(&source("cube", &path, &test_spec("cube", &path, None), "1")).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("cube") && text.contains("[2, 3, 4]"),
        "{text}"
    );
}

#[test]
fn files_recorded() {
    let spec = scene_maps().into_iter().find(|m| m.id == "cyp2e1").unwrap();
    let g = run(&map_source(&spec)).expect("import");
    let source = &g.sources[0];
    assert_eq!(source.id, "cyp2e1");
    assert_eq!(source.kind, "raster");
    assert_eq!(source.length_unit, "px");
    assert_eq!(source.transform, None);
    let names = ["zarr.json", "c/0/0", "c/0/1", "c/1/0", "c/1/1"];
    assert_eq!(source.files.len(), names.len());
    for (file, name) in source.files.iter().zip(names) {
        let path: PathBuf = spec.path.join(name);
        let want = geometry::provenance::file_record(&path).expect("record");
        assert_eq!(file, &want, "{name}");
        assert_eq!(
            file.path,
            std::fs::canonicalize(&path).unwrap().to_string_lossy()
        );
        assert_eq!(file.bytes, std::fs::metadata(&path).unwrap().len());
        assert_eq!(file.sha256.len(), 64);
    }
}

/// Copies the directory `from` into `to`.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn stray_files_are_not_recorded() {
    let spec = scene_maps().into_iter().find(|m| m.id == "cyp2e1").unwrap();
    let work = test_dir();
    let copy = work.path().join("cyp2e1.zarr");
    copy_dir(&spec.path, &copy);
    std::fs::write(copy.join(".DS_Store"), b"stray").unwrap();
    std::fs::write(copy.join("c").join("notes.txt"), b"stray").unwrap();
    let mut copied = spec.clone();
    copied.path = copy.clone();
    let files = |g: &Geometry, dir: &Path| -> Vec<(String, u64, String)> {
        let root = std::fs::canonicalize(dir).unwrap();
        (g.sources[0].files.iter())
            .map(|f| {
                let relative = Path::new(&f.path).strip_prefix(&root).unwrap();
                (
                    relative.to_string_lossy().into_owned(),
                    f.bytes,
                    f.sha256.clone(),
                )
            })
            .collect()
    };
    let original = run(&map_source(&spec)).expect("import");
    let stray = run(&map_source(&copied)).expect("import");
    assert_eq!(files(&stray, &copy), files(&original, &spec.path));
    assert_eq!(stray.sources[0].files.len(), 5);
}

#[test]
fn vti_refused() {
    let spec = &scene_maps()[0];
    let err = run(&source("image", Path::new("field.vti"), spec, "1")).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("image") && text.contains("kind raster from a .vti file is not imported yet"),
        "{text}"
    );
}

#[test]
fn length_other_than_px_refused() {
    let spec = &scene_maps()[0];
    let mut s = map_source(spec);
    s.units = SourceUnits {
        length: "um".into(),
        um_per_px: None,
    };
    let err = run(&s).unwrap_err();
    let text = err.to_string();
    assert!(text.contains(&spec.id) && text.contains("px"), "{text}");
}

#[test]
fn duplicate_id_refused() {
    let spec = &scene_maps()[0];
    let mut g = run(&map_source(spec)).expect("import");
    let err = import(&map_source(spec), &spec.path, &mut g).unwrap_err();
    assert!(err.to_string().contains(&spec.id), "{err}");
    assert_eq!(g.sources.len(), 1);
}

/// A file of the array that cannot be recorded (a chunk that is a dangling link, which Zarr reads
/// as a missing chunk) is an error of the source, by its id.
#[test]
fn unreadable_file_names_the_source() {
    let spec = scene_maps().into_iter().find(|m| m.id == "cyp2e1").unwrap();
    let work = test_dir();
    let copy = work.path().join("cyp2e1.zarr");
    copy_dir(&spec.path, &copy);
    let chunk = copy.join("c").join("1").join("1");
    std::fs::remove_file(&chunk).unwrap();
    std::os::unix::fs::symlink(work.path().join("gone"), &chunk).unwrap();
    let mut copied = spec.clone();
    copied.path = copy;
    let err = run(&map_source(&copied)).unwrap_err();
    assert!(
        matches!(&err, GeometryError::Source { id, .. } if id == "cyp2e1"),
        "{err:?}"
    );
}
