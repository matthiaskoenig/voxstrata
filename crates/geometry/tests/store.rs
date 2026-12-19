//! The geometry store: what is written is read back equal, rewriting is byte-identical, a NaN
//! survives, and a store is never written over an existing directory.

#![cfg(feature = "store")]

use std::collections::BTreeMap;

use contracts::model::{Columns, Quantity};
use contracts::{GeometryFile, GeometryProvenance, GeometrySource};
use geometry::store;
use geometry::{Data, Geometry, Graph, Params, PointSet};

mod common;
use common::{slide_geometry, test_dir, tree_bytes};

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
        polygons: BTreeMap::new(),
        rasters: BTreeMap::new(),
        params: BTreeMap::from([("lobule".into(), params)]),
        slide: None,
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

/// The JSON of the metadata (`zarr.json`) of the node `node` of the store in `dir`.
fn metadata(dir: &std::path::Path, node: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(dir.join(node).join("zarr.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The values of the array `node` of the store in `dir` as `T`, read with zarrs.
fn read_values<T: zarrs::array::ElementOwned>(dir: &std::path::Path, node: &str) -> Vec<T> {
    use zarrs::array::Array;
    let storage = std::sync::Arc::new(zarrs::filesystem::FilesystemStore::new(dir).unwrap());
    let array = Array::open(storage, &format!("/{node}")).unwrap();
    array
        .retrieve_array_subset::<Vec<T>>(&array.subset_all())
        .unwrap()
}

/// The values of the u64 array `node` of the store in `dir`, read with zarrs.
fn read_u64(dir: &std::path::Path, node: &str) -> Vec<u64> {
    read_values(dir, node)
}

#[test]
fn polygons_round_trip() {
    let mut g = slide_geometry(3, 5);
    g.rasters.clear();
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    assert_eq!(store::read(d.path()).unwrap(), g);

    let shape = |node: &str| metadata(d.path(), &format!("polygons/field/{node}"))["shape"].clone();
    assert_eq!(shape("areas/points"), serde_json::json!([19, 2]));
    assert_eq!(shape("areas/ring_ends"), serde_json::json!([4]));
    assert_eq!(shape("areas/ends"), serde_json::json!([3]));
    assert_eq!(shape("areas/value"), serde_json::json!([3]));
    assert_eq!(shape("edges/points"), serde_json::json!([5, 2]));
    assert_eq!(shape("edges/ends"), serde_json::json!([2]));
    assert_eq!(shape("edges/value"), serde_json::json!([2]));
    // the outer ring of 5 vertices and the hole of 4, then the two polygons of the MultiPolygon
    assert_eq!(
        read_u64(d.path(), "polygons/field/areas/ring_ends"),
        [5, 9, 14, 19]
    );
    assert_eq!(read_u64(d.path(), "polygons/field/areas/ends"), [2, 3, 4]);
    assert_eq!(read_u64(d.path(), "polygons/field/edges/ends"), [3, 5]);
    let attrs = &metadata(d.path(), "polygons/field")["attributes"];
    assert_eq!(attrs["source"], "field");
    assert!(attrs.get("area_tags").is_none() && attrs.get("edge_tags").is_none());
    assert_eq!(attrs["meta"]["slideviz"]["version"], "0.4.0");
    // the tags as codes into their names, sorted: no name repeated per element in metadata
    for (node, names, codes) in [
        (
            "areas/tag",
            serde_json::json!(["necrotic", "surviving"]),
            vec![0u8, 1, 1],
        ),
        (
            "edges/tag",
            serde_json::json!(["field_cut", "portal_wall"]),
            vec![1, 0],
        ),
    ] {
        let node = format!("polygons/field/{node}");
        let meta = metadata(d.path(), &node);
        assert_eq!(meta["data_type"], "uint8", "{node}");
        assert_eq!(meta["attributes"]["tag_names"], names, "{node}");
        assert_eq!(meta["attributes"]["units"], "1", "{node}");
        assert_eq!(read_values::<u8>(d.path(), &node), codes, "{node}");
    }
}

#[test]
fn raster_round_trip() {
    let mut g = slide_geometry(3, 5);
    let raster = g.rasters.get_mut("zonation").unwrap();
    raster.values[5 + 2] = f64::NAN;
    raster.values[0] = -0.0;
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    let read = store::read(d.path()).unwrap();
    let (a, b) = (&read.rasters["zonation"], &g.rasters["zonation"]);
    assert_eq!(a.shape, [3, 5]);
    assert_eq!(
        a.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        b.values.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
    assert!(a.values[7].is_nan() && a.values[0].is_sign_negative());
    assert_eq!(a.source, b.source);
    assert_eq!(a.origin_um, b.origin_um);
    assert_eq!(a.spacing_um, b.spacing_um);
    assert_eq!(a.unit, b.unit);
    assert_eq!(a.attributes, b.attributes);
    let values = metadata(d.path(), "rasters/zonation/values");
    assert_eq!(values["shape"], serde_json::json!([3, 5]));
    assert_eq!(values["attributes"]["units"], "1");
}

#[test]
fn raster_tiled_in_two_dimensions() {
    let mut g = slide_geometry(2100, 1300);
    g.polygons.clear();
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    let values = metadata(d.path(), "rasters/zonation/values");
    assert_eq!(
        values["chunk_grid"]["configuration"]["chunk_shape"],
        serde_json::json!([1024, 1024])
    );
    let sharding = &values["codecs"][0];
    assert_eq!(sharding["name"], "sharding_indexed");
    assert_eq!(
        sharding["configuration"]["chunk_shape"],
        serde_json::json!([256, 256])
    );
    assert!(values["attributes"].get("_zarrs").is_none());
    assert_eq!(store::read(d.path()).unwrap(), g);
}

#[test]
fn slide_in_the_frame() {
    let g = slide_geometry(3, 5);
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    let root = metadata(d.path(), "");
    assert_eq!(
        root["attributes"]["voxstrata"]["frame"]["slide"],
        serde_json::json!({"name": "mouse_apap_281mg_m1_he", "um_per_px": 0.2210677572676025})
    );
    assert_eq!(store::read(d.path()).unwrap().slide, g.slide);
    // a geometry without a slide writes no key `slide`
    let d = test_dir();
    store::write(&small_geometry(), d.path()).unwrap();
    let frame = &metadata(d.path(), "")["attributes"]["voxstrata"]["frame"];
    assert_eq!(frame, &serde_json::json!({"length": "um"}));
}

#[test]
fn a_raster_off_its_grid_is_refused() {
    let refused = |change: fn(&mut geometry::Raster)| {
        let mut g = slide_geometry(3, 5);
        change(g.rasters.get_mut("zonation").unwrap());
        let d = test_dir();
        let e = store::write(&g, d.path()).unwrap_err().to_string();
        assert!(!d.path().join("zarr.json").exists());
        e
    };
    let e = refused(|r| r.values.pop().map(drop).unwrap());
    assert!(
        e.contains("raster 'zonation' has 14 values for 3 x 5 pixels"),
        "{e}"
    );
    let e = refused(|r| r.spacing_um[1] = 0.0);
    assert!(e.contains("spacing") && e.contains("> 0"), "{e}");
    let e = refused(|r| r.spacing_um[0] = f64::INFINITY);
    assert!(e.contains("spacing"), "{e}");
    let e = refused(|r| r.origin_um[0] = f64::NAN);
    assert!(e.contains("origin"), "{e}");
}

#[test]
fn ids_of_polygons_and_rasters_are_store_names() {
    let mut g = slide_geometry(3, 5);
    let set = g.polygons.remove("field").unwrap();
    g.polygons.insert("a/b".into(), set);
    let e = store::write(&g, test_dir().path()).unwrap_err().to_string();
    assert!(e.contains("polygon set id 'a/b'"), "{e}");
    let mut g = slide_geometry(3, 5);
    let raster = g.rasters.remove("zonation").unwrap();
    g.rasters.insert("__x".into(), raster);
    let e = store::write(&g, test_dir().path()).unwrap_err().to_string();
    assert!(e.contains("raster id '__x'"), "{e}");
}

#[test]
fn tags_other_than_the_areas_and_chains_are_refused_on_read() {
    let g = slide_geometry(3, 5);
    for node in ["areas/tag", "edges/tag"] {
        let d = test_dir();
        store::write(&g, d.path()).unwrap();
        let path = d.path().join("polygons/field").join(node).join("zarr.json");
        let mut meta: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        meta["attributes"]["tag_names"]
            .as_array_mut()
            .unwrap()
            .pop();
        std::fs::write(&path, meta.to_string()).unwrap();
        let e = store::read(d.path()).unwrap_err().to_string();
        assert!(
            e.contains(&format!("/polygons/field/{node}"))
                && e.contains("holds the code 1, past its 1 names"),
            "{e}"
        );
    }
}

#[test]
fn labels_are_codes_into_their_names() {
    let mut g = small_geometry();
    let terminals = g.points.get_mut("trees.terminals").unwrap();
    terminals.labels = vec!["V".into(), "A".into()];
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    let attrs = &metadata(d.path(), "points/trees.terminals")["attributes"];
    assert_eq!(attrs, &serde_json::json!({"source": "trees"}));
    let meta = metadata(d.path(), "points/trees.terminals/label");
    assert_eq!(meta["data_type"], "uint8");
    assert_eq!(meta["shape"], serde_json::json!([2]));
    assert_eq!(
        meta["attributes"],
        serde_json::json!({"units": "1", "label_names": ["A", "V"]})
    );
    assert_eq!(
        read_values::<u8>(d.path(), "points/trees.terminals/label"),
        [1, 0]
    );
    let read = store::read(d.path()).unwrap();
    assert_eq!(read.points["trees.terminals"].labels, ["V", "A"]);
    assert!(!read.points["trees.terminals"].data.contains_key("label"));
}

#[test]
fn labels_of_more_than_256_names_are_u32_codes() {
    let mut g = small_geometry();
    let n = 300;
    let terminals = g.points.get_mut("trees.terminals").unwrap();
    terminals.points = vec![[0.0; 3]; n];
    terminals.labels = (0..n).rev().map(|i| format!("t{i:03}")).collect();
    terminals.data.clear();
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    let meta = metadata(d.path(), "points/trees.terminals/label");
    assert_eq!(meta["data_type"], "uint32");
    assert_eq!(meta["attributes"]["label_names"][0], "t000");
    let codes = read_values::<u32>(d.path(), "points/trees.terminals/label");
    assert_eq!((codes[0], codes[n - 1]), (n as u32 - 1, 0));
    assert_eq!(
        store::read(d.path()).unwrap().points["trees.terminals"],
        g.points["trees.terminals"]
    );
}

#[test]
fn a_point_datum_named_label_is_refused() {
    let mut g = small_geometry();
    let terminals = g.points.get_mut("trees.terminals").unwrap();
    let weight = terminals.data.remove("weight").unwrap();
    terminals.data.insert("label".into(), weight);
    let e = store::write(&g, test_dir().path()).unwrap_err().to_string();
    assert!(e.contains("data name 'label' is reserved"), "{e}");
}

#[test]
fn ends_off_their_points_are_refused_on_read() {
    use zarrs::array::Array;
    let g = slide_geometry(3, 5);
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    let storage = std::sync::Arc::new(zarrs::filesystem::FilesystemStore::new(d.path()).unwrap());
    let array = Array::open(storage, "/polygons/field/areas/ring_ends").unwrap();
    array
        .store_array_subset(&array.subset_all(), &[5u64, 9, 14, 18])
        .unwrap();
    let e = store::read(d.path()).unwrap_err().to_string();
    assert!(
        e.contains("ring_ends") && e.contains("19 elements") && e.contains("ends at 18"),
        "{e}"
    );
}

/// A polygon set without areas and one without edge chains (arrays of length 0) read back as they
/// were written, and so does a set with neither.
#[test]
fn empty_polygon_sets_round_trip() {
    let mut g = slide_geometry(3, 5);
    g.rasters.clear();
    let set = g.polygons["field"].clone();
    let mut no_areas = set.clone();
    no_areas.areas.clear();
    let mut no_edges = set.clone();
    no_edges.edges.clear();
    let mut nothing = set;
    nothing.areas.clear();
    nothing.edges.clear();
    nothing.meta = None;
    g.polygons.insert("no_areas".into(), no_areas);
    g.polygons.insert("no_edges".into(), no_edges);
    g.polygons.insert("nothing".into(), nothing);
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    assert_eq!(store::read(d.path()).unwrap(), g);
    let shape = |node: &str| metadata(d.path(), node)["shape"].clone();
    assert_eq!(
        shape("polygons/no_areas/areas/points"),
        serde_json::json!([0, 2])
    );
    assert_eq!(
        shape("polygons/no_areas/areas/ring_ends"),
        serde_json::json!([0])
    );
    assert_eq!(
        shape("polygons/no_edges/edges/points"),
        serde_json::json!([0, 2])
    );
    assert_eq!(
        shape("polygons/no_edges/edges/ends"),
        serde_json::json!([0])
    );
}

/// A store whose raster was edited off its grid (a spacing of 0 or < 0; JSON holds no value that
/// is not finite) is refused on read, as on write.
#[test]
fn a_raster_off_its_grid_is_refused_on_read() {
    for spacing in [[1.5, 0.0], [-1.5, 1.5]] {
        let g = slide_geometry(3, 5);
        let d = test_dir();
        store::write(&g, d.path()).unwrap();
        let path = d.path().join("rasters/zonation/zarr.json");
        let mut meta: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        meta["attributes"]["spacing_um"] = serde_json::json!(spacing);
        std::fs::write(&path, meta.to_string()).unwrap();
        let e = store::read(d.path()).unwrap_err().to_string();
        assert!(
            e.contains("raster 'zonation' has the spacing") && e.contains("> 0"),
            "{spacing:?}: {e}"
        );
    }
}

/// The metadata (`zarr.json`) of every node below the root of the store in `dir`, by its path
/// relative to the root (`/`-separated).
fn nodes(dir: &std::path::Path) -> BTreeMap<String, serde_json::Value> {
    tree_bytes(dir)
        .into_iter()
        .filter_map(|(key, bytes)| {
            let key = key.replace(std::path::MAIN_SEPARATOR, "/");
            let node = key.strip_suffix("/zarr.json")?.to_string();
            Some((node, serde_json::from_slice(&bytes).unwrap()))
        })
        .collect()
}

/// A geometry of every kind of node: two graphs, a point set, a polygon set and a raster.
fn every_kind() -> Geometry {
    let mut g = small_geometry();
    let tree = g.graphs["trees.A"].clone();
    g.graphs.insert("trees.V".into(), tree);
    let slide = slide_geometry(3, 5);
    g.polygons = slide.polygons;
    g.rasters = slide.rasters;
    g
}

/// The root lists every group and array below it, as zarr-python writes the inline consolidated
/// metadata and zarrita reads it: the paths relative to the root, sorted, each with the node's
/// own `zarr.json`.
#[test]
fn the_root_lists_every_node_of_the_store() {
    let g = every_kind();
    let d = test_dir();
    store::write(&g, d.path()).unwrap();
    let root = metadata(d.path(), "");
    let listing = &root["consolidated_metadata"];
    assert_eq!(listing["kind"], "inline");
    assert_eq!(listing["must_understand"], false);
    let listed = listing["metadata"].as_object().expect("the listing");
    let keys: Vec<&String> = listed.keys().collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "the keys in order");
    let nodes = nodes(d.path());
    for node in [
        "graphs",
        "graphs/trees.A",
        "graphs/trees.A/edges/flow",
        "graphs/trees.V/nodes/pressure",
        "points/trees.terminals/weight",
        "polygons/field/areas/ring_ends",
        "rasters/zonation/values",
    ] {
        assert!(nodes.contains_key(node), "{node} in {:?}", nodes.keys());
    }
    let listed: BTreeMap<String, serde_json::Value> =
        listed.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    assert_eq!(listed, nodes);
    assert_eq!(store::read(d.path()).unwrap().rasters, g.rasters);
}

/// A store whose root lists its nodes otherwise than they are is refused, naming the node: a
/// node changed after the write, a node the listing misses, a listed node the store lacks, and a
/// root that lists nothing.
#[test]
fn a_store_whose_listing_disagrees_is_refused() {
    type Change = fn(&std::path::Path, &mut serde_json::Value);
    let cases: [(Change, &str); 4] = [
        (
            |dir, _| {
                let path = dir.join("graphs/trees.A/edges/flow/zarr.json");
                let mut meta: serde_json::Value =
                    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
                meta["attributes"]["units"] = serde_json::json!("um^3/s");
                std::fs::write(&path, meta.to_string()).unwrap();
            },
            "'graphs/trees.A/edges/flow' differs from its listing in the root",
        ),
        (
            |_, root| {
                let listed = root["consolidated_metadata"]["metadata"]
                    .as_object_mut()
                    .unwrap();
                listed.remove("points/trees.terminals/weight").unwrap();
            },
            "'points/trees.terminals/weight' is not listed in the root",
        ),
        (
            |_, root| {
                let listed = root["consolidated_metadata"]["metadata"]
                    .as_object_mut()
                    .unwrap();
                let group = listed["graphs"].clone();
                listed.insert("graphs/trees.X".into(), group);
            },
            "'graphs/trees.X' is listed in the root and not in the store",
        ),
        (
            |_, root| {
                root.as_object_mut()
                    .unwrap()
                    .remove("consolidated_metadata")
                    .unwrap();
            },
            "lists no nodes in its root",
        ),
    ];
    for (change, message) in cases {
        let d = test_dir();
        store::write(&small_geometry(), d.path()).unwrap();
        let path = d.path().join("zarr.json");
        let mut root: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        change(d.path(), &mut root);
        std::fs::write(&path, root.to_string()).unwrap();
        let e = store::read(d.path()).unwrap_err().to_string();
        assert!(e.contains(message), "{message}: {e}");
    }
}
