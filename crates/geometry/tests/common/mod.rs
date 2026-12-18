//! Helpers of the tests that write stores.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;

use tempfile::TempDir;

/// A fresh temporary directory under the target's temporary directory (on the build disk), unique
/// per call.
pub fn test_dir() -> TempDir {
    tempfile::Builder::new()
        .prefix("geometry-")
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .expect("temporary directory")
}

/// Every file under `dir` by its relative path, with its bytes.
pub fn tree_bytes(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.insert(name, std::fs::read(&path).expect("read file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// A 2D geometry of a slide: the polygon set `field` (an area with a hole, a MultiPolygon split
/// into two areas, two edge chains and a `meta` object) and the raster `zonation` of `rows` x
/// `cols` pixels (`values[k] = k / 4`), no NaN in either.
pub fn slide_geometry(rows: usize, cols: usize) -> geometry::Geometry {
    use contracts::{AreaPolygon, EdgeChain, GeometryProvenance, Slide};
    use geometry::{Geometry, PolygonSet, Raster};

    let square =
        |x: f64, y: f64, s: f64| vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s], [x, y]];
    let areas = vec![
        AreaPolygon {
            tag: "necrotic".into(),
            value: 2,
            // the outer ring of 5 vertices, a triangular hole of 4
            rings: vec![
                square(0.0, 0.0, 10.0),
                vec![[2.0, 2.0], [4.0, 2.0], [3.0, 4.0], [2.0, 2.0]],
            ],
        },
        // the two polygons of a MultiPolygon, one area each with the feature's tag and value
        AreaPolygon {
            tag: "surviving".into(),
            value: 1,
            rings: vec![square(20.0, 0.0, 5.0)],
        },
        AreaPolygon {
            tag: "surviving".into(),
            value: 1,
            rings: vec![square(30.0, 0.0, 2.5)],
        },
    ];
    let edges = vec![
        EdgeChain {
            tag: "portal_wall".into(),
            value: 1,
            points: vec![[0.0, 0.0], [5.0, 1.0], [10.0, -0.5]],
        },
        EdgeChain {
            tag: "field_cut".into(),
            value: 3,
            points: vec![[-1.0, 12.0], [40.0, 12.0]],
        },
    ];
    let meta = serde_json::json!({
        "slideviz": {"version": "0.4.0", "commit": "abc"},
        "checks": {"closed": true, "areas": 3}
    });
    let polygons = PolygonSet {
        source: "field".into(),
        areas,
        edges,
        meta: Some(meta),
    };
    let mut attributes = serde_json::Map::new();
    attributes.insert("source".into(), serde_json::json!("cyp2e1_lobules"));
    attributes.insert("nodata".into(), serde_json::Value::Null);
    let raster = Raster {
        source: "zonation".into(),
        shape: [rows, cols],
        origin_um: [1.25, -3.5],
        spacing_um: [1.7686, 1.7686],
        unit: "1".into(),
        values: (0..rows * cols).map(|k| k as f64 / 4.0).collect(),
        attributes,
    };
    Geometry {
        dimension: 2,
        bounds_um: [[-1.0, -3.5, 0.0], [40.0, 12.0, 0.0]],
        sources: Vec::new(),
        graphs: BTreeMap::new(),
        points: BTreeMap::new(),
        polygons: BTreeMap::from([("field".into(), polygons)]),
        rasters: BTreeMap::from([("zonation".into(), raster)]),
        params: BTreeMap::new(),
        slide: Some(Slide {
            name: "mouse_apap_281mg_m1_he".into(),
            um_per_px: 0.2210677572676025,
        }),
        provenance: GeometryProvenance {
            voxstrata: "test".into(),
            commit: String::new(),
            dirty: None,
        },
    }
}
