//! The geometry store: what is written is read back equal, rewriting is byte-identical, a NaN
//! survives, and a store is never written over an existing directory.

#![cfg(feature = "store")]

use std::collections::BTreeMap;

use contracts::model::{Columns, Quantity};
use contracts::{GeometryFile, GeometryProvenance, GeometrySource};
use geometry::store;
use geometry::{Data, Geometry, Graph, Params, PointSet};

mod common;
use common::{test_dir, tree_bytes};

fn small_geometry() -> Geometry {
    let pressure = Data {
        unit: "Pa".into(),
        values: vec![1000.0, f64::NAN, -0.0],
    };
    let flow = Data {
        unit: "m^3/s".into(),
        values: vec![1.5e-12, 2.5e-12],
    };
    let graph = Graph {
        source: "trees".into(),
        tree: Some("A".into()),
        inflow: Some(true),
        root: Some(0),
        nodes: vec![[0.0, 0.0, 0.0], [10.0, 0.5, 0.0], [20.0, 1.0, 0.25]],
        edges: vec![[0, 1], [1, 2]],
        radius_um: vec![4.0, 3.5],
        node_data: BTreeMap::from([("pressure".into(), pressure)]),
        edge_data: BTreeMap::from([("flow".into(), flow)]),
    };
    let terminals = PointSet {
        source: "trees".into(),
        points: vec![[20.0, 1.0, 0.25], [30.0, 2.0, 0.0]],
        labels: vec!["A_1".into(), "A_2".into()],
        data: BTreeMap::from([(
            "weight".into(),
            Data {
                unit: "1".into(),
                values: vec![0.25, 0.75],
            },
        )]),
    };
    let params = Params {
        source: "lobule".into(),
        values: BTreeMap::from([(
            "radius".into(),
            Quantity {
                value: 500.0,
                unit: "um".into(),
            },
        )]),
    };
    Geometry {
        dimension: 3,
        bounds_um: [[0.0, 0.0, 0.0], [30.0, 2.0, 0.25]],
        sources: vec![GeometrySource {
            id: "trees".into(),
            kind: "vessels".into(),
            files: vec![GeometryFile {
                path: "/data/trees/A.arrow".into(),
                bytes: 1234,
                sha256: "ab".repeat(32),
            }],
            length_unit: "mm".into(),
            transform: None,
            columns: Some(Columns::Scaled),
        }],
        graphs: BTreeMap::from([("trees.A".into(), graph)]),
        points: BTreeMap::from([("trees.terminals".into(), terminals)]),
        params: BTreeMap::from([("lobule".into(), params)]),
        provenance: GeometryProvenance {
            voxstrata: "0.2.0".into(),
            commit: "abc".into(),
            dirty: Some(true),
        },
    }
}

/// Every float of the geometry as bits, so that NaN compares and -0.0 differs from 0.0.
fn bits(g: &Geometry) -> Vec<u64> {
    let mut out = Vec::new();
    for graph in g.graphs.values() {
        for d in graph.node_data.values().chain(graph.edge_data.values()) {
            out.extend(d.values.iter().map(|v| v.to_bits()));
        }
    }
    out
}

#[test]
fn round_trip_is_equal() {
    let mut g = small_geometry();
    // a NaN is not equal to itself, so the round trip is compared without the datum
    g.graphs
        .get_mut("trees.A")
        .unwrap()
        .node_data
        .get_mut("pressure")
        .unwrap()
        .values[1] = 0.0;
    let d = test_dir();
    let dir = d.path().join("store");
    store::write(&g, &dir).unwrap();
    assert_eq!(store::read(&dir).unwrap(), g);
}

#[test]
fn rewrite_is_byte_identical() {
    let g = small_geometry();
    let (a, b) = (test_dir(), test_dir());
    store::write(&g, a.path()).unwrap();
    store::write(&store::read(a.path()).unwrap(), b.path()).unwrap();
    assert_eq!(tree_bytes(a.path()), tree_bytes(b.path()));
}

#[test]
fn nan_survives() {
    let g = small_geometry();
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    let read = store::read(d.path()).unwrap();
    assert_eq!(bits(&read), bits(&g));
    let p = &read.graphs["trees.A"].node_data["pressure"].values;
    assert!(p[1].is_nan() && p[2].is_sign_negative());
}

#[test]
fn non_empty_target_refused() {
    let d = test_dir();
    std::fs::write(d.path().join("keep.txt"), "x").unwrap();
    let e = store::write(&small_geometry(), d.path())
        .unwrap_err()
        .to_string();
    assert!(e.contains(&d.path().display().to_string()), "{e}");
    assert!(d.path().join("keep.txt").exists());
}

/// The names of the entries of `dir`.
fn entries(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_write_that_fails_midway_leaves_nothing() {
    // A data name the store takes and no filesystem does (longer than a file name may be): the
    // write fails after the first arrays are written.
    let mut g = small_geometry();
    let graph = g.graphs.get_mut("trees.A").unwrap();
    let flow = graph.edge_data["flow"].clone();
    graph.edge_data.insert("x".repeat(300), flow);
    let d = test_dir();
    let dir = d.path().join("g.zarr");
    let e = store::write(&g, &dir).unwrap_err().to_string();
    assert!(e.contains("xxxx"), "{e}");
    assert!(!dir.exists(), "a partial store at the target");
    assert_eq!(
        entries(d.path()),
        Vec::<String>::new(),
        "a temporary directory left"
    );
}

#[test]
fn an_existing_empty_target_is_replaced_by_the_store() {
    let d = test_dir();
    let dir = d.path().join("g.zarr");
    std::fs::create_dir(&dir).unwrap();
    store::write(&small_geometry(), &dir).unwrap();
    assert_eq!(bits(&store::read(&dir).unwrap()), bits(&small_geometry()));
    assert_eq!(entries(d.path()), vec!["g.zarr".to_string()]);
}

#[test]
fn the_target_is_checked_before_any_work() {
    let d = test_dir();
    store::check_target(&d.path().join("absent")).unwrap();
    store::check_target(d.path()).unwrap();
    std::fs::write(d.path().join("keep.txt"), "x").unwrap();
    let e = store::check_target(d.path()).unwrap_err().to_string();
    assert_eq!(
        e,
        format!("'{}' exists and is not empty", d.path().display())
    );
}

#[test]
fn a_missing_directory_is_created() {
    let d = test_dir();
    let dir = d.path().join("a").join("b");
    store::write(&small_geometry(), &dir).unwrap();
    assert!(dir.join("zarr.json").exists());
}

#[test]
fn an_empty_geometry_round_trips() {
    let mut g = small_geometry();
    g.graphs.clear();
    g.points.clear();
    g.params.clear();
    g.sources.clear();
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    assert_eq!(store::read(d.path()).unwrap(), g);
}

#[test]
fn more_than_a_chunk_of_rows_round_trips() {
    let mut g = small_geometry();
    let n = 70_000usize;
    let graph = g.graphs.get_mut("trees.A").unwrap();
    graph.nodes = (0..n).map(|i| [i as f64, (i as f64).sin(), 0.0]).collect();
    graph.edges = (1..n as u32).map(|i| [i - 1, i]).collect();
    graph.radius_um = vec![2.0; n - 1];
    graph.root = Some(0);
    graph.node_data.clear();
    graph.edge_data.clear();
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    assert_eq!(store::read(d.path()).unwrap(), g);
}

#[test]
fn a_store_of_another_format_is_refused() {
    let g = small_geometry();
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    let path = d.path().join("zarr.json");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("geometry/1", "geometry/9")).unwrap();
    let e = store::read(d.path()).unwrap_err().to_string();
    assert!(e.contains("geometry/9") && e.contains("geometry/1"), "{e}");
}
