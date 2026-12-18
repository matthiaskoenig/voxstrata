//! `import_model`: a model's sources into one geometry.

#![cfg(feature = "store")]

mod common;

use std::path::{Path, PathBuf};

use common::{test_dir, tree_bytes};
use contracts::{GeometryProvenance, Model};
use geometry::import::import_model;
use geometry::store;
use serde_json::json;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/vessels/Cube_quad_10"
);

fn provenance() -> GeometryProvenance {
    GeometryProvenance {
        voxstrata: "test".into(),
        commit: String::new(),
        dirty: None,
    }
}

/// A model of the source kind in `source` (its path as given), loaded as if it were the file
/// `dir/m.model.json`.
fn model(dir: &Path, source: serde_json::Value) -> Model {
    let value = json!({
        "version": "model/1",
        "id": "m",
        "dimension": 3,
        "sources": [source],
        "domain": {"bounds_um": [[0, 0, 0], [1, 1, 1]]},
        "tissues": [{"id": "tissue", "rule": "rest"}],
    });
    Model::from_value(value, &dir.join("m.model.json")).expect("model")
}

fn vessels(path: &str) -> serde_json::Value {
    json!({"id": "trees", "kind": "vessels", "path": path, "units": {"length": "mm"}})
}

fn store_of(model: &Model) -> std::collections::BTreeMap<String, Vec<u8>> {
    let g = import_model(model, provenance()).expect("import");
    let out = test_dir();
    let dir = out.path().join("g.zarr");
    store::write(&g, &dir).expect("write");
    tree_bytes(&dir)
}

/// The path from `dir` (canonical) up to the root and down to `target`.
fn relative_from(dir: &Path, target: &str) -> String {
    let depth = dir.components().count() - 1;
    format!(
        "{}{}",
        "../".repeat(depth),
        Path::new(target)
            .canonicalize()
            .unwrap()
            .strip_prefix("/")
            .unwrap()
            .display()
    )
}

/// The slide field's model with the path of every source under `prefix`, loaded as if it were
/// the file `dir/m.model.json`.
fn field_model_at(dir: &Path, prefix: &str) -> Model {
    let text = std::fs::read_to_string(Path::new(FIELD).join("field.model.json")).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    for source in value["sources"].as_array_mut().unwrap() {
        let path = source["path"].as_str().unwrap();
        source["path"] = json!(format!("{prefix}/{path}"));
    }
    Model::from_value(value, &dir.join("m.model.json")).expect("model")
}

#[test]
fn store_independent_of_path_spelling() {
    let work = test_dir();
    let dir = work.path().canonicalize().unwrap();
    let link: PathBuf = dir.join("link");
    std::os::unix::fs::symlink(FIXTURE, &link).unwrap();
    let relative = relative_from(&dir, FIXTURE);

    let by_relative = store_of(&model(&dir, vessels(&relative)));
    let by_absolute = store_of(&model(&dir, vessels(FIXTURE)));
    let by_link = store_of(&model(&dir, vessels("link")));
    assert!(!by_relative.is_empty());
    assert_eq!(by_relative, by_absolute);
    assert_eq!(by_relative, by_link);

    // the polygons and rasters of the slide field, by the same three spellings
    let field_link: PathBuf = dir.join("field_link");
    std::os::unix::fs::symlink(FIELD, &field_link).unwrap();
    let by_relative = store_of(&field_model_at(&dir, &relative_from(&dir, FIELD)));
    let by_absolute = store_of(&field_model_at(&dir, FIELD));
    let by_link = store_of(&field_model_at(&dir, "field_link"));
    assert!(by_relative.keys().any(|k| k.starts_with("polygons/field/")));
    assert!(
        by_relative
            .keys()
            .any(|k| k.starts_with("rasters/zonation/"))
    );
    assert_eq!(by_relative, by_absolute);
    assert_eq!(by_relative, by_link);
}

#[test]
fn later_kinds_refused() {
    let dir = test_dir();
    let m = model(
        dir.path(),
        json!({"id": "hull", "kind": "ply", "path": "hull.ply", "units": {"length": "mm"}}),
    );
    let e = import_model(&m, provenance()).unwrap_err().to_string();
    assert_eq!(e, "source 'hull': kind ply is not imported yet");
}

#[test]
fn bounds_are_the_union_of_the_primitives() {
    let dir = test_dir();
    let m = model(dir.path(), vessels(FIXTURE));
    let g = import_model(&m, provenance()).expect("import");
    for k in 0..3 {
        let nodes = (g.graphs.values().flat_map(|g| g.nodes.iter())).map(|p| p[k]);
        let points = (g.points.values().flat_map(|p| p.points.iter())).map(|p| p[k]);
        let all: Vec<f64> = nodes.chain(points).collect();
        assert_eq!(
            g.bounds_um[0][k],
            all.iter().cloned().fold(f64::INFINITY, f64::min)
        );
        assert_eq!(
            g.bounds_um[1][k],
            all.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
        );
        assert!(g.bounds_um[0][k] < g.bounds_um[1][k]);
    }
}

#[test]
fn a_transform_of_the_wrong_shape_is_refused_naming_the_source() {
    let dir = test_dir();
    let mut source = vessels(FIXTURE);
    source["transform"] = json!({"translate_um": [1.0, 2.0, 3.0]});
    let mut m = model(dir.path(), source);
    m.sources[0].transform = Some(contracts::model::TransformSpec::Trs {
        scale: 1.0,
        rotate_deg: Some(contracts::model::Rotation::Angle(30.0)),
        translate_um: Some(vec![1.0, 2.0]),
    });
    let e = import_model(&m, provenance()).unwrap_err().to_string();
    assert!(
        e.contains("source 'trees'") && e.contains("rotation angles"),
        "{e}"
    );
    m.sources[0].transform = Some(contracts::model::TransformSpec::Matrix {
        matrix: vec![
            vec![1.0, 0.0, 0.0],
            vec![0.0, 1.0, 0.0],
            vec![0.0, 0.0, 1.0],
        ],
    });
    let e = import_model(&m, provenance()).unwrap_err().to_string();
    assert!(e.contains("source 'trees'") && e.contains("4 x 4"), "{e}");
}

#[test]
fn a_vessel_set_in_a_2d_model_is_refused() {
    let dir = test_dir();
    let mut m = model(dir.path(), vessels(FIXTURE));
    m.dimension = 2;
    let e = import_model(&m, provenance()).unwrap_err().to_string();
    assert!(e.contains("source 'trees'") && e.contains("3D"), "{e}");
}

const FIELD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/studies/slide_fields/281mg_m1"
);

fn field_model() -> Model {
    Model::load(Path::new(FIELD).join("field.model.json")).expect("field model")
}

#[test]
fn slide_field_imports() {
    let model = field_model();
    let g = import_model(&model, provenance()).expect("import");
    assert_eq!(g.dimension, 2);
    assert_eq!(g.polygons.len(), 1);
    assert_eq!(g.rasters.len(), 3);
    assert_eq!(g.sources.len(), 4);
    assert_eq!(g.slide, model.slide);
    assert_eq!(g.slide.as_ref().unwrap().name, "mouse_apap_281mg_m1_he");
    // every vertex of the areas and the edges is inside the box
    let [lo, hi] = g.bounds_um;
    assert_eq!((lo[2], hi[2]), (0.0, 0.0));
    let set = &g.polygons["field"];
    let vertices = (set.areas.iter().flat_map(|a| a.rings.iter().flatten()))
        .chain(set.edges.iter().flat_map(|e| e.points.iter()));
    for p in vertices {
        assert!(
            lo[0] <= p[0] && p[0] <= hi[0] && lo[1] <= p[1] && p[1] <= hi[1],
            "{p:?}"
        );
    }
}

#[test]
fn bounds_cover_raster_edges() {
    let g = import_model(&field_model(), provenance()).expect("import");
    let r = &g.rasters["zonation"];
    // the raster of the scene: 288 x 288 pixels of 1.7685842225042125 um, the centre of pixel
    // (0, 0) at (6135.218667867113, 2322.1510841480313)
    let (h, n) = (1.7685842225042125_f64, 288.0_f64);
    let (ox, oy) = (6135.218667867113_f64, 2322.1510841480313_f64);
    assert_eq!(r.shape, [288, 288]);
    let want = [
        [ox - h / 2.0, oy - h / 2.0],
        [ox + (n - 0.5) * h, oy + (n - 0.5) * h],
    ];
    let [lo, hi] = g.bounds_um;
    // the raster reaches beyond the vertices on at least one side, so the box is the union
    for k in 0..2 {
        assert!(lo[k] <= want[0][k] + 1e-9, "{k}: {lo:?} {want:?}");
        assert!(hi[k] >= want[1][k] - 1e-9, "{k}: {hi:?} {want:?}");
    }
    let raster_only = {
        let mut m = field_model();
        m.sources.retain(|s| s.id == "zonation");
        import_model(&m, provenance()).expect("import")
    };
    for k in 0..2 {
        assert!((raster_only.bounds_um[0][k] - want[0][k]).abs() < 1e-9);
        assert!((raster_only.bounds_um[1][k] - want[1][k]).abs() < 1e-9);
    }
    assert_eq!(raster_only.bounds_um[0][2], 0.0);
    assert_eq!(raster_only.bounds_um[1][2], 0.0);
}

#[test]
fn raster_in_a_3d_model_refused() {
    let dir = test_dir();
    let m = model(
        dir.path(),
        json!({
            "id": "zonation", "kind": "raster",
            "path": Path::new(FIELD).join("zonation.zarr"),
            "units": {"length": "px", "um_per_px": 1.0},
            "origin_um": [0, 0, 0], "value_unit": "1",
        }),
    );
    let e = import_model(&m, provenance()).unwrap_err().to_string();
    assert!(e.contains("source 'zonation'") && e.contains("2D"), "{e}");
}
