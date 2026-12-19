//! The vessel importer: every tree a graph in um, the terminals a point set, every column data
//! with its unit, the build record's parameters, and the scaled columns by default.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ::arrow::array::{Array, ArrayRef, FixedSizeListArray, Float64Array, RecordBatch};
use ::arrow::datatypes::{DataType, Field, Schema};
use ::arrow::ipc::writer::FileWriter;
use contracts::GeometryProvenance;
use contracts::model::{Columns, Source, SourceKind, SourceUnits, TransformSpec};
use geometry::arrow::{floats, ints, pairs, read_batches, require};
use geometry::import::vessel_set::VesselSet;
use geometry::import::vessels::import;
use geometry::units::{PA_PER_MMHG, UM3_PER_S_PER_L_PER_MIN};
use geometry::{Geometry, GeometryError};

mod common;
use common::test_dir;

const CUBE10: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/vessels/Cube_quad_10"
);
const RECTANGLE10: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/studies/vessels/Rectangle_quad_10"
);

/// An empty 3D geometry for the importer to fill.
fn empty() -> Geometry {
    Geometry {
        dimension: 3,
        bounds_um: [[0.0; 3]; 2],
        sources: Vec::new(),
        graphs: BTreeMap::new(),
        points: BTreeMap::new(),
        polygons: BTreeMap::new(),
        rasters: BTreeMap::new(),
        params: BTreeMap::new(),
        slide: None,
        provenance: GeometryProvenance {
            voxstrata: "test".into(),
            commit: String::new(),
            dirty: None,
        },
    }
}

/// The vessels source `trees` of the set in `dir`, in mm.
fn source(dir: &str, columns: Columns, transform: Option<TransformSpec>) -> Source {
    Source {
        id: "trees".into(),
        units: SourceUnits {
            length: "mm".into(),
            um_per_px: None,
        },
        transform,
        kind: SourceKind::Vessels {
            path: PathBuf::from(dir),
            columns,
        },
    }
}

fn try_import(source: &Source) -> Result<Geometry, GeometryError> {
    let SourceKind::Vessels { path, .. } = &source.kind else {
        unreachable!()
    };
    let set = VesselSet::locate(path)?;
    let mut g = empty();
    import(source, &set, &mut g)?;
    Ok(g)
}

fn import_fixture(dir: &str, columns: Columns) -> Geometry {
    try_import(&source(dir, columns, None)).expect("import")
}

fn tree_file(dir: &str, tree: &str) -> PathBuf {
    Path::new(dir).join("graphs").join(format!("{tree}.arrow"))
}

/// The rows of `all_edges` of a tree file that are vessels: no self-loop, both nodes nodes of
/// the tree. An oracle of its own, so the importer's filter is checked against the file.
fn kept_rows(dir: &str, tree: &str) -> Vec<usize> {
    let path = tree_file(dir, tree);
    let batches = read_batches(&path).unwrap();
    let ids: HashSet<i64> = ints(&require(&batches, "nodes_ids", &path).unwrap(), "", &path)
        .unwrap()
        .into_iter()
        .collect();
    let edges = pairs(&require(&batches, "all_edges", &path).unwrap(), "", &path).unwrap();
    (edges.iter().enumerate())
        .filter(|(_, e)| e[0] != e[1] && ids.contains(&e[0]) && ids.contains(&e[1]))
        .map(|(i, _)| i)
        .collect()
}

/// A per-edge column of a tree file at the rows that are vessels.
fn arrow_column(dir: &str, tree: &str, name: &str) -> Vec<f64> {
    let path = tree_file(dir, tree);
    let batches = read_batches(&path).unwrap();
    let values = floats(&require(&batches, name, &path).unwrap(), name, &path).unwrap();
    kept_rows(dir, tree)
        .into_iter()
        .map(|i| values[i])
        .collect()
}

/// The rows of `T.arrow` times its four trees: one terminal per tree and row.
fn terminal_rows_of_t_arrow() -> usize {
    let path = tree_file(CUBE10, "T");
    let batches = read_batches(&path).unwrap();
    batches.iter().map(|b| b.num_rows()).sum::<usize>() * 4
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Rewrites the Arrow file at `path` with its columns edited by `edit`, batch by batch.
fn rewrite(path: &Path, edit: impl Fn(Vec<(Field, ArrayRef)>, usize) -> Vec<(Field, ArrayRef)>) {
    let batches = read_batches(path).unwrap();
    let edited: Vec<RecordBatch> = (batches.iter())
        .map(|batch| {
            let columns = (batch.schema().fields().iter())
                .zip(batch.columns())
                .map(|(f, c)| (f.as_ref().clone(), c.clone()))
                .collect();
            let (fields, arrays): (Vec<Field>, Vec<ArrayRef>) =
                edit(columns, batch.num_rows()).into_iter().unzip();
            RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays).unwrap()
        })
        .collect();
    let file = fs::File::create(path).unwrap();
    let mut writer = FileWriter::try_new(file, &edited[0].schema()).unwrap();
    for batch in &edited {
        writer.write(batch).unwrap();
    }
    writer.finish().unwrap();
}

/// A copy of the Rectangle set (which has no build record, so a rewritten file is not refused
/// against a recorded hash) in a fresh directory.
fn rectangle_copy() -> (tempfile::TempDir, String) {
    let tmp = test_dir();
    copy_dir(Path::new(RECTANGLE10), tmp.path());
    let dir = tmp.path().display().to_string();
    (tmp, dir)
}

#[test]
fn cube_quad_10_imports() {
    let g = import_fixture(CUBE10, Columns::Scaled);
    assert_eq!(g.graphs.len(), 4);
    assert_eq!(
        g.points["trees.terminals"].points.len(),
        terminal_rows_of_t_arrow()
    );
    assert_eq!(g.graphs["trees.A"].node_data["pressures"].unit, "Pa");
    assert_eq!(
        g.params["trees"].values["pressures.root.A"].value,
        80.0 * 133.322_387_415
    );
    assert_eq!(g.params["trees"].values["pressures.root.A"].unit, "Pa");
    assert_eq!(
        g.params["trees"].values["scaling.A.radius_factor"].unit,
        "1"
    );
    assert_eq!(
        g.params["trees"].values["scaling.A.radius_factor"].value,
        0.655052237283911
    );
    assert_eq!(
        g.params["trees"].values["scaling.A.p_root"].value,
        80.0 * PA_PER_MMHG
    );
    assert_eq!(g.params["trees"].values["scaling.A.p_root"].unit, "Pa");

    let a = &g.graphs["trees.A"];
    assert_eq!(a.tree.as_deref(), Some("A"));
    assert_eq!(a.inflow, Some(true));
    assert!(a.root.is_some());
    assert_eq!(a.edges.len(), kept_rows(CUBE10, "A").len());
    assert_eq!(a.radius_um.len(), a.edges.len());
    // Node data per node, the padding past the last node dropped.
    assert_eq!(a.node_data["pressures"].values.len(), a.nodes.len());
    assert_eq!(a.node_data["target_pressures"].unit, "Pa");
    // Edge data per kept edge, converted to its reference unit, both column sets kept apart.
    for (name, column, unit, factor) in [
        ("flows", "flows_L_per_min", "um^3/s", 1e15 / 60.0),
        (
            "flows_scaled",
            "flows_scaled_L_per_min",
            "um^3/s",
            1e15 / 60.0,
        ),
        ("pressure_drops", "pressure_drops_mmHg", "Pa", PA_PER_MMHG),
        ("length", "length_mm", "um", 1e3),
        (
            "volumes_generator_scaled",
            "volumes_generator_scaled_L",
            "um^3",
            1e15,
        ),
    ] {
        let data = &a.edge_data[name];
        assert_eq!(data.unit, unit, "{name}");
        let want: Vec<f64> = (arrow_column(CUBE10, "A", column).iter())
            .map(|x| x * factor)
            .collect();
        assert_eq!(data.values, want, "{name}");
    }
    assert_eq!(a.edge_data["ODE_groups"].unit, "1");
    // Not data: ids, strings, lists, edge lists.
    for name in [
        "nodes_ids",
        "vascular_tree_id",
        "species_ids",
        "all_edges",
        "start_edge",
    ] {
        assert!(!a.edge_data.contains_key(name) && !a.node_data.contains_key(name));
    }

    let t = &g.points["trees.terminals"];
    assert_eq!(t.labels.len(), t.points.len());
    assert_eq!(&t.labels[..4], ["A", "P", "V", "B"]);
    for (name, unit) in [
        ("pressure", "Pa"),
        ("flow_scaled", "um^3/s"),
        ("pressure_flow", "um^3/s"),
    ] {
        assert_eq!(t.data[name].unit, unit);
        assert_eq!(t.data[name].values.len(), t.points.len());
    }

    let record = &g.sources[0];
    assert_eq!(record.id, "trees");
    assert_eq!(record.kind, "vessels");
    assert_eq!(record.length_unit, "mm");
    assert_eq!(record.transform, None);
    assert_eq!(record.columns, Some(Columns::Scaled));
    for file in [
        "A.arrow",
        "B.arrow",
        "P.arrow",
        "V.arrow",
        "T.arrow",
        "build_info.toml",
    ] {
        assert!(
            record.files.iter().any(|f| f.path.ends_with(file)),
            "{file}"
        );
    }
}

#[test]
fn the_terminals_carry_the_design_flows_of_a_2026_set() {
    // Cube_quad_10 states the generator's design flows of the terminals scaled to the hull, as
    // `flows_scaled_L_per_min_<k>` (the edges' `flows_scaled`), and no `flow_value_*`: the datum
    // `flow_scaled`, one value per tree as the columns state it per species (the draining
    // terminal's under `Outflow`), and none for a biliary terminal.
    let g = import_fixture(CUBE10, Columns::Scaled);
    let t = &g.points["trees.terminals"];
    assert!(!t.data.contains_key("flow"), "the set states no flow_value");
    let flows = &t.data["flow_scaled"];
    assert_eq!(flows.unit, "um^3/s");
    assert_eq!(flows.values.len(), t.points.len());
    for (label, &flow) in t.labels.iter().zip(&flows.values) {
        let l_per_min = match label.as_str() {
            "A" => 0.031818003053745686,
            "P" => 0.09090928145232771,
            "V" => 0.12273912087084575,
            _ => {
                assert!(flow.is_nan(), "{label}: {flow}");
                continue;
            }
        };
        assert_eq!(flow, l_per_min * UM3_PER_S_PER_L_PER_MIN, "{label}");
    }
}

#[test]
fn the_terminals_of_an_older_set_carry_its_flow_values() {
    // Rectangle_quad_10 states the design flows as `flow_value_L_per_min_<k>`: the datum `flow`,
    // finite but for the biliary terminals, and no `flow_scaled`.
    let g = import_fixture(RECTANGLE10, Columns::Scaled);
    let t = &g.points["trees.terminals"];
    assert!(
        !t.data.contains_key("flow_scaled"),
        "the set states no flows_scaled"
    );
    for (label, flow) in t.labels.iter().zip(&t.data["flow"].values) {
        assert_eq!(flow.is_finite(), label != "B", "{label}: {flow}");
    }
}

#[test]
fn no_datum_of_the_store_is_all_nan() {
    // A datum the set does not state at all is not written; a value one terminal or node lacks
    // (a biliary terminal's flow, a node without a pressure) stays NaN.
    let dir = test_dir();
    let out = dir.path().join("cube.geometry.zarr");
    for set in [CUBE10, RECTANGLE10] {
        let g = import_fixture(set, Columns::Scaled);
        if out.exists() {
            fs::remove_dir_all(&out).unwrap();
        }
        geometry::store::write(&g, &out).unwrap();
        let read = geometry::store::read(&out).unwrap();
        let mut data = Vec::new();
        for (id, graph) in &read.graphs {
            data.extend((graph.node_data.iter()).map(|(n, d)| (format!("{id} nodes {n}"), d)));
            data.extend((graph.edge_data.iter()).map(|(n, d)| (format!("{id} edges {n}"), d)));
        }
        for (id, points) in &read.points {
            data.extend((points.data.iter()).map(|(n, d)| (format!("{id} {n}"), d)));
        }
        assert!(!data.is_empty());
        for (name, datum) in data {
            assert!(
                datum.values.iter().any(|x| !x.is_nan()),
                "{set}: {name} is NaN throughout"
            );
        }
    }
}

#[test]
fn scaled_is_default_and_generator_switches_all_three() {
    assert_eq!(Columns::default(), Columns::Scaled);
    let s = import_fixture(CUBE10, Columns::Scaled);
    let r = import_fixture(CUBE10, Columns::Generator);
    let a = &arrow_column(CUBE10, "A", "radius_scaled_mm");
    let b = &arrow_column(CUBE10, "A", "radius_mm");
    assert_eq!(
        s.graphs["trees.A"].radius_um,
        a.iter().map(|x| x * 1000.0).collect::<Vec<_>>()
    );
    assert_eq!(
        r.graphs["trees.A"].radius_um,
        b.iter().map(|x| x * 1000.0).collect::<Vec<_>>()
    );
    assert_ne!(a, b);
    // The record names the column set the radius, the volumes and the conductances were read
    // from, and both sets are there as data under their own names for the transport to take.
    assert_eq!(s.sources[0].columns, Some(Columns::Scaled));
    assert_eq!(r.sources[0].columns, Some(Columns::Generator));
    for g in [&s, &r] {
        let edges = &g.graphs["trees.A"].edge_data;
        for (name, column, factor) in [
            ("volumes", "volumes_L", 1e15),
            ("volumes_scaled", "volumes_scaled_L", 1e15),
            (
                "conductances",
                "conductances_L_per_mmHg_min",
                1e15 / 60.0 / PA_PER_MMHG,
            ),
            (
                "conductances_scaled",
                "conductances_scaled_L_per_mmHg_min",
                1e15 / 60.0 / PA_PER_MMHG,
            ),
        ] {
            let want: Vec<f64> = (arrow_column(CUBE10, "A", column).iter())
                .map(|x| x * factor)
                .collect();
            assert_eq!(edges[name].values, want, "{name}");
        }
    }
}

#[test]
fn rectangle_without_scaled_columns_reads_generator() {
    // The Rectangle set as shipped carries the scaled columns; a set without them is made by
    // dropping them from every tree file.
    let (_tmp, dir) = rectangle_copy();
    for tree in ["A", "P", "V", "B"] {
        rewrite(&tree_file(&dir, tree), |columns, _| {
            (columns.into_iter())
                .filter(|(f, _)| !f.name().contains("_scaled"))
                .collect()
        });
    }
    let s = import_fixture(&dir, Columns::Scaled);
    let r = import_fixture(&dir, Columns::Generator);
    // Compared as their Debug text, where a NaN (a value the file does not state) equals itself.
    assert_eq!(format!("{:?}", s.graphs), format!("{:?}", r.graphs));
    assert_eq!(format!("{:?}", s.points), format!("{:?}", r.points));
    assert_eq!(s.sources[0].columns, Some(Columns::Generator));
    assert_eq!(
        s.graphs["trees.A"].radius_um,
        (arrow_column(&dir, "A", "radius_mm").iter())
            .map(|x| x * 1000.0)
            .collect::<Vec<_>>()
    );
}

#[test]
fn some_scaled_columns_without_the_others_refused() {
    let (_tmp, dir) = rectangle_copy();
    rewrite(&tree_file(&dir, "P"), |columns, _| {
        (columns.into_iter())
            .filter(|(f, _)| f.name() != "volumes_scaled_L")
            .collect()
    });
    let msg = try_import(&source(&dir, Columns::Scaled, None))
        .unwrap_err()
        .to_string();
    assert!(
        msg.contains("P.arrow") && msg.contains("volumes_scaled_L"),
        "{msg}"
    );
}

#[test]
fn column_of_the_wrong_type_named_with_its_type() {
    let (_tmp, dir) = rectangle_copy();
    rewrite(&tree_file(&dir, "A"), |columns, rows| {
        (columns.into_iter())
            .map(|(f, a)| {
                if f.name() == "nodes_coordinates" {
                    (
                        Field::new("nodes_coordinates", DataType::Float64, true),
                        Arc::new(Float64Array::from(vec![1.0; rows])) as ArrayRef,
                    )
                } else {
                    (f, a)
                }
            })
            .collect()
    });
    let msg = try_import(&source(&dir, Columns::Scaled, None))
        .unwrap_err()
        .to_string();
    assert!(
        msg.contains("A.arrow")
            && msg.contains("nodes_coordinates")
            && msg.contains("Float64")
            && !msg.contains("no column"),
        "{msg}"
    );
}

#[test]
fn column_without_unit_refused() {
    let (_tmp, dir) = rectangle_copy();
    rewrite(&tree_file(&dir, "A"), |mut columns, rows| {
        columns.push((
            Field::new("mystery", DataType::Float64, true),
            Arc::new(Float64Array::from(vec![1.0; rows])) as ArrayRef,
        ));
        columns
    });
    let msg = try_import(&source(&dir, Columns::Scaled, None))
        .unwrap_err()
        .to_string();
    assert!(msg.contains("mystery") && msg.contains("A.arrow"), "{msg}");
}

#[test]
fn shear_refused() {
    let shear = TransformSpec::Matrix {
        matrix: vec![
            vec![1.0, 0.5, 0.0, 0.0],
            vec![0.0, 1.0, 0.0, 0.0],
            vec![0.0, 0.0, 1.0, 0.0],
            vec![0.0, 0.0, 0.0, 1.0],
        ],
    };
    let msg = try_import(&source(CUBE10, Columns::Scaled, Some(shear)))
        .unwrap_err()
        .to_string();
    assert!(msg.contains("trees"), "{msg}");
}

#[test]
fn mm_source_in_um() {
    let (_tmp, dir) = rectangle_copy();
    rewrite(&tree_file(&dir, "A"), |columns, _| {
        (columns.into_iter())
            .map(|(field, array)| {
                if field.name() != "nodes_coordinates" {
                    return (field, array);
                }
                let list = array.as_any().downcast_ref::<FixedSizeListArray>().unwrap();
                let DataType::FixedSizeList(item, 3) = field.data_type() else {
                    unreachable!()
                };
                let values = list
                    .values()
                    .as_any()
                    .downcast_ref::<Float64Array>()
                    .unwrap();
                let mut values: Vec<f64> = values.values().to_vec();
                values[..3].copy_from_slice(&[1.0, 2.0, 3.0]);
                let list = FixedSizeListArray::new(
                    item.clone(),
                    3,
                    Arc::new(Float64Array::from(values)),
                    list.nulls().cloned(),
                );
                (field, Arc::new(list) as ArrayRef)
            })
            .collect()
    });
    let g = import_fixture(&dir, Columns::Generator);
    let node = g.graphs["trees.A"].nodes[0];
    assert_eq!(
        node.map(f64::to_bits),
        [1000.0, 2000.0, 3000.0].map(f64::to_bits)
    );
}

#[test]
fn a_similarity_scales_positions_and_radii() {
    let plain = import_fixture(CUBE10, Columns::Scaled);
    let doubled = try_import(&source(
        CUBE10,
        Columns::Scaled,
        Some(TransformSpec::Trs {
            scale: 2.0,
            rotate_deg: None,
            translate_um: Some(vec![10.0, 0.0, 0.0]),
        }),
    ))
    .unwrap();
    let (p, d) = (&plain.graphs["trees.V"], &doubled.graphs["trees.V"]);
    for (a, b) in p.nodes.iter().zip(&d.nodes) {
        assert_eq!(*b, [2.0 * a[0] + 10.0, 2.0 * a[1], 2.0 * a[2]]);
    }
    for (a, b) in p.radius_um.iter().zip(&d.radius_um) {
        assert_eq!(*b, 2.0 * a);
    }
    assert_eq!(
        doubled.sources[0].transform.map(|m| m[0]),
        Some([2.0, 0.0, 0.0, 10.0])
    );
}
