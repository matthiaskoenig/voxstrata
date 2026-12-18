//! The importer of `geometry` against this crate: the capsules `Vessels::new` builds from
//! `VesselTrees::load` are the edges of the imported graphs, bit for bit, so the engines can be
//! fed from the store with the results of today.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use contracts::GeometryProvenance;
use contracts::model::{Columns, Source, SourceKind, SourceUnits};
use geometry::Geometry;
use geometry::import::vessel_set::VesselSet;
use geometry::import::vessels::import;
use vessels::fixture::{FixtureSchema, write_fixture};
use vessels::{TreeId, VesselTrees, Vessels};

const SETS: [&str; 2] = [
    "testdata/studies/vessels/Rectangle_quad_10",
    "testdata/vessels/Cube_quad_10",
];

/// The sets compared: the two of the test data, whose radius is a column, and the fixture in
/// both of its schemas, the older of which states no radius, so it is derived from the volume.
/// The directory of the fixtures is removed when the returned guard is dropped.
fn sets() -> (Vec<PathBuf>, TempDir) {
    let mut dirs: Vec<PathBuf> = (SETS.iter())
        .map(|set| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(set)
        })
        .collect();
    let tmp = tempfile::Builder::new()
        .prefix("vessels-store-")
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap();
    for (name, schema) in [
        ("regenerated", FixtureSchema::Regenerated),
        ("original", FixtureSchema::Original),
    ] {
        let dir = tmp.path().join(name);
        write_fixture(&dir, 3, schema).unwrap();
        dirs.push(dir);
    }
    (dirs, tmp)
}

/// The set imported as the source `trees` in mm, with the generator's columns, the ones
/// `VesselTrees::load` reads.
fn imported(dir: &Path) -> Geometry {
    let source = Source {
        id: "trees".into(),
        units: SourceUnits {
            length: "mm".into(),
            um_per_px: None,
        },
        transform: None,
        kind: SourceKind::Vessels {
            path: dir.to_path_buf(),
            columns: Columns::Generator,
        },
    };
    let mut g = Geometry {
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
    };
    import(&source, &VesselSet::locate(dir).unwrap(), &mut g).unwrap();
    g
}

fn bits(p: [f64; 3]) -> [u64; 3] {
    p.map(f64::to_bits)
}

#[test]
fn capsules_match_vessels_new() {
    let (dirs, _tmp) = sets();
    for dir in &dirs {
        let set = dir.display();
        let vessels = Vessels::new(&VesselTrees::load(dir).unwrap(), 0.0, None).unwrap();
        // With no cutoff every segment is a wall, in the order of the trees and the files.
        assert!(vessels.unmeshed().is_empty(), "{set}");
        let g = imported(dir);

        let mut edges = Vec::new();
        for tree in TreeId::ALL {
            let Some(graph) = g.graphs.get(&format!("trees.{}", tree.letter())) else {
                continue;
            };
            for (edge, &r) in graph.edges.iter().zip(&graph.radius_um) {
                let [a, b] = edge.map(|n| graph.nodes[n as usize]);
                edges.push((tree, a, b, r));
            }
        }
        let walls = vessels.walls();
        assert_eq!(walls.len(), edges.len(), "{set}");
        for (i, (capsule, &(tree, a, b, r))) in walls.iter().zip(&edges).enumerate() {
            assert_eq!(vessels.tree_of(i), tree, "{set}: wall {i}");
            assert_eq!(bits(capsule.a), bits(a), "{set}: wall {i}");
            assert_eq!(bits(capsule.b), bits(b), "{set}: wall {i}");
            assert_eq!(capsule.r.to_bits(), r.to_bits(), "{set}: wall {i}");
        }

        // The terminals of the trees that exchange, in the order of the table.
        let points = &g.points["trees.terminals"];
        let stored: Vec<[u64; 3]> = (points.points.iter().zip(&points.labels))
            .filter(|(_, label)| *label != "B")
            .map(|(&p, _)| bits(p))
            .collect();
        let beads: Vec<[u64; 3]> = vessels.terminals().iter().map(|t| bits(t.at)).collect();
        assert!(!beads.is_empty(), "{set}");
        assert_eq!(beads, stored, "{set}");
    }
}
