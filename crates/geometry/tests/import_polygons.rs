//! The polygons importer: the areas and edge chains of a slide field in um in the model frame,
//! equal bit for bit to `contracts::Polygons::load` where the file is in um without a transform.
//! An ignored test checks the polygons of a fresh slideviz export too, the scene folder which
//! `VOXSTRATA_SLIDE_EXPORT` names (the `scene/` of a case of `scripts/e2e/slide_import.sh`).

use std::path::{Path, PathBuf};

use contracts::Polygons;
use contracts::model::{Source, SourceKind, SourceUnits, TransformSpec};
use geometry::import::polygons::import;
use geometry::{Geometry, GeometryError, PolygonSet};
use serde_json::{Value, json};

mod common;

const FIELD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/studies/slide_fields/281mg_m1/polygons.geojson"
);

/// The variable naming the scene folder of a fresh slideviz export.
const EXPORT_ENV: &str = "VOXSTRATA_SLIDE_EXPORT";

fn source(length: &str, um_per_px: Option<f64>, transform: Option<Value>) -> Source {
    source_at(Path::new(FIELD), length, um_per_px, transform)
}

fn source_at(
    path: &Path,
    length: &str,
    um_per_px: Option<f64>,
    transform: Option<Value>,
) -> Source {
    Source {
        id: "field".into(),
        units: SourceUnits {
            length: length.into(),
            um_per_px,
        },
        transform: transform.map(|t| serde_json::from_value::<TransformSpec>(t).expect("spec")),
        kind: SourceKind::Polygons {
            path: path.to_path_buf(),
        },
    }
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

fn run(source: &Source, path: &Path) -> Result<Geometry, GeometryError> {
    let mut geometry = empty();
    import(source, path, &mut geometry)?;
    Ok(geometry)
}

fn field(g: &Geometry) -> &PolygonSet {
    &g.polygons["field"]
}

fn bits(p: [f64; 2]) -> [u64; 2] {
    p.map(f64::to_bits)
}

/// Imports the polygons file `path` in um and checks it against `Polygons::load` bit for bit; the
/// geometry.
fn assert_equals_polygons_load(path: &Path) -> Geometry {
    let g = run(&source_at(path, "um", None, None), path).expect("import");
    let want = Polygons::load(path).expect("load");
    let set = field(&g);
    assert_eq!(set.source, "field");
    assert_eq!(set.areas.len(), want.areas.len());
    assert_eq!(set.edges.len(), want.edges.len());
    for (a, b) in set.areas.iter().zip(&want.areas) {
        assert_eq!((&a.tag, a.value), (&b.tag, b.value));
        assert_eq!(a.rings.len(), b.rings.len());
        for (ra, rb) in a.rings.iter().zip(&b.rings) {
            let ra: Vec<_> = ra.iter().copied().map(bits).collect();
            let rb: Vec<_> = rb.iter().copied().map(bits).collect();
            assert_eq!(ra, rb);
        }
    }
    for (a, b) in set.edges.iter().zip(&want.edges) {
        assert_eq!((&a.tag, a.value), (&b.tag, b.value));
        let pa: Vec<_> = a.points.iter().copied().map(bits).collect();
        let pb: Vec<_> = b.points.iter().copied().map(bits).collect();
        assert_eq!(pa, pb);
    }
    assert_eq!(g.sources.len(), 1);
    assert_eq!(g.sources[0].kind, "polygons");
    assert_eq!(g.sources[0].length_unit, "um");
    assert_eq!(g.sources[0].transform, None);
    g
}

#[test]
fn field_equals_polygons_load() {
    let g = assert_equals_polygons_load(Path::new(FIELD));
    assert_eq!(field(&g).areas.len(), 9);
}

/// The polygons file of the scene in the folder of `VOXSTRATA_SLIDE_EXPORT` (its `mesh.path`,
/// relative to the folder).
fn export_polygons() -> PathBuf {
    let dir = PathBuf::from(std::env::var_os(EXPORT_ENV).expect(EXPORT_ENV));
    let scene: Value =
        serde_json::from_slice(&std::fs::read(dir.join("scene.json")).expect("scene")).unwrap();
    let path = scene["mesh"]["path"].as_str().expect("mesh.path");
    dir.join(path)
}

#[test]
#[ignore = "needs VOXSTRATA_SLIDE_EXPORT: the scene folder of a slide_import.sh case"]
fn fresh_export_equals_polygons_load() {
    let path = export_polygons();
    let g = assert_equals_polygons_load(&path);
    assert!(!field(&g).areas.is_empty());
    assert!(!field(&g).edges.is_empty());
}

fn file_value() -> Value {
    serde_json::from_slice(&std::fs::read(FIELD).expect("read")).expect("json")
}

#[test]
fn meta_kept_verbatim() {
    let g = run(&source("um", None, None), Path::new(FIELD)).expect("import");
    assert_eq!(field(&g).meta.as_ref(), file_value().get("meta"));

    let mut value = file_value();
    value["meta"]["future_key"] = json!([1, 2]);
    let dir = common::test_dir();
    let copy = dir.path().join("polygons.geojson");
    std::fs::write(&copy, serde_json::to_vec(&value).unwrap()).unwrap();
    let g = run(&source("um", None, None), &copy).expect("import");
    let meta = field(&g).meta.as_ref().expect("meta");
    assert_eq!(meta["future_key"], json!([1, 2]));
    assert_eq!(Some(meta), value.get("meta"));
}

#[test]
fn px_units_scaled() {
    let um = run(&source("um", None, None), Path::new(FIELD)).expect("import");
    let px = run(&source("px", Some(0.5), None), Path::new(FIELD)).expect("import");
    let (a, b) = (field(&um), field(&px));
    assert_eq!(a.areas.len(), b.areas.len());
    for (x, y) in a.areas.iter().zip(&b.areas) {
        for (rx, ry) in x.rings.iter().zip(&y.rings) {
            for (p, q) in rx.iter().zip(ry) {
                assert_eq!(bits(*q), bits([p[0] * 0.5, p[1] * 0.5]));
            }
        }
    }
    for (x, y) in a.edges.iter().zip(&b.edges) {
        for (p, q) in x.points.iter().zip(&y.points) {
            assert_eq!(bits(*q), bits([p[0] * 0.5, p[1] * 0.5]));
        }
    }
}

#[test]
fn affine_transform_applied() {
    let spec = json!({"matrix": [[2, 1, 10], [0, 3, 20], [0, 0, 1]]});
    let base = run(&source("um", None, None), Path::new(FIELD)).expect("import");
    let g = run(&source("um", None, Some(spec)), Path::new(FIELD)).expect("import");
    let (a, b) = (field(&base), field(&g));
    for (x, y) in a.areas.iter().zip(&b.areas) {
        for (rx, ry) in x.rings.iter().zip(&y.rings) {
            for (p, q) in rx.iter().zip(ry) {
                assert_eq!(
                    bits(*q),
                    bits([2.0 * p[0] + p[1] + 10.0, 3.0 * p[1] + 20.0])
                );
            }
        }
    }
    for (x, y) in a.edges.iter().zip(&b.edges) {
        for (p, q) in x.points.iter().zip(&y.points) {
            assert_eq!(
                bits(*q),
                bits([2.0 * p[0] + p[1] + 10.0, 3.0 * p[1] + 20.0])
            );
        }
    }
    assert!(g.sources[0].transform.is_some());
}

#[test]
fn singular_transform_refused() {
    let spec = json!({"matrix": [[1, 2, 0], [2, 4, 0], [0, 0, 1]]});
    let err = run(&source("um", None, Some(spec)), Path::new(FIELD)).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("field") && text.contains("invertible"),
        "{text}"
    );
}

#[test]
fn file_recorded() {
    let g = run(&source("um", None, None), Path::new(FIELD)).expect("import");
    let files = &g.sources[0].files;
    assert_eq!(files.len(), 1);
    let want = geometry::provenance::file_record(Path::new(FIELD)).expect("record");
    assert_eq!(files[0], want);
    assert_eq!(
        files[0].path,
        std::fs::canonicalize(FIELD).unwrap().to_string_lossy()
    );
    assert_eq!(files[0].bytes, std::fs::metadata(FIELD).unwrap().len());
    assert_eq!(files[0].sha256.len(), 64);
}

/// A `meta` of `null` is no `meta`: the set holds none, as a store of it reads back.
#[test]
fn null_meta_dropped() {
    let mut value = file_value();
    value["meta"] = Value::Null;
    let dir = common::test_dir();
    let copy = dir.path().join("polygons.geojson");
    std::fs::write(&copy, serde_json::to_vec(&value).unwrap()).unwrap();
    let g = run(&source_at(&copy, "um", None, None), &copy).expect("import");
    assert_eq!(field(&g).meta, None);
}

/// The geometry of a polygons file whose `meta` is `null` reads back from its store as it was.
#[cfg(feature = "store")]
#[test]
fn null_meta_round_trips() {
    let mut value = file_value();
    value["meta"] = Value::Null;
    let dir = common::test_dir();
    let copy = dir.path().join("polygons.geojson");
    std::fs::write(&copy, serde_json::to_vec(&value).unwrap()).unwrap();
    let g = run(&source_at(&copy, "um", None, None), &copy).expect("import");
    let store = dir.path().join("g.zarr");
    geometry::store::write(&g, &store).expect("write");
    assert_eq!(geometry::store::read(&store).expect("read"), g);
}

#[test]
fn duplicate_id_refused() {
    let mut g = run(&source("um", None, None), Path::new(FIELD)).expect("import");
    let err = import(&source("um", None, None), Path::new(FIELD), &mut g).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("field") && text.contains("already"), "{text}");
    assert_eq!(g.sources.len(), 1);
    assert_eq!(g.polygons.len(), 1);
}

#[test]
fn px_without_um_per_px_refused() {
    let err = run(&source("px", None, None), Path::new(FIELD)).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("field") && text.contains("units.um_per_px"),
        "{text}"
    );
}

#[test]
fn length_unit_not_a_length_refused() {
    let err = run(&source("s", None, None), Path::new(FIELD)).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("field") && text.contains("'s' is not a length"),
        "{text}"
    );
}

#[test]
fn three_dimensional_model_refused() {
    let mut g = empty();
    g.dimension = 3;
    let err = import(&source("um", None, None), Path::new(FIELD), &mut g).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("field") && text.contains("3D"), "{text}");
    assert!(g.sources.is_empty() && g.polygons.is_empty());
}

/// A file that cannot be read is an error of the source, by its id.
#[test]
fn unreadable_file_names_the_source() {
    let dir = common::test_dir();
    let missing = dir.path().join("missing.geojson");
    let err = run(&source_at(&missing, "um", None, None), &missing).unwrap_err();
    assert!(
        matches!(&err, GeometryError::Source { id, .. } if id == "field"),
        "{err:?}"
    );
    assert!(err.to_string().contains("missing.geojson"), "{err}");
}
