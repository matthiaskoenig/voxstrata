//! End to end tests of `voxstrata import`: the binary as a user runs it, on
//! `testdata/models/cube_quad_10.model.json`.

mod common;

use std::path::{Path, PathBuf};

use common::{assert_success, voxstrata};

fn testdata(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(name)
}

fn model() -> PathBuf {
    testdata("models/cube_quad_10.model.json")
}

/// An empty directory for the files of the test `name`.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("import")
        .join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn import(model: &Path, rest: &[&str]) -> test_support::Run {
    let mut args = vec!["import".to_string(), model.display().to_string()];
    args.extend(rest.iter().map(|s| s.to_string()));
    voxstrata(&args)
}

#[test]
fn import_writes_the_store() {
    let dir = scratch("writes");
    let out = dir.join("g.zarr");
    let run = import(&model(), &["--out", out.to_str().unwrap()]);
    assert_success(&run);
    let g = geometry::store::read(&out).expect("store");
    assert_eq!(g.graphs.len(), 4);
    assert!(run.stdout.contains("trees: vessels"), "{}", run.stdout);
    assert!(run.stdout.contains("bounds"), "{}", run.stdout);
    assert!(!g.provenance.voxstrata.is_empty());
    // The commit and whether the tree was dirty, both known in a checkout or neither.
    assert_eq!(
        g.provenance.commit.is_empty(),
        g.provenance.dirty.is_none(),
        "{:?}",
        g.provenance
    );
}

#[test]
fn default_out_is_beside_the_model() {
    let dir = scratch("default_out");
    let from = testdata("models/cube_quad_10.model.json");
    let text = std::fs::read_to_string(from).unwrap();
    let copy = dir.join("tissue.model.json");
    let set = testdata("vessels/Cube_quad_10").canonicalize().unwrap();
    std::fs::write(
        &copy,
        text.replace("../vessels/Cube_quad_10", set.to_str().unwrap()),
    )
    .unwrap();
    assert_success(&import(&copy, &[]));
    assert!(dir.join("tissue.geometry.zarr/zarr.json").is_file());
}

#[test]
fn check_writes_nothing() {
    let dir = scratch("check");
    let copy = dir.join("tissue.model.json");
    let set = testdata("vessels/Cube_quad_10").canonicalize().unwrap();
    let text = std::fs::read_to_string(model()).unwrap();
    std::fs::write(
        &copy,
        text.replace("../vessels/Cube_quad_10", set.to_str().unwrap()),
    )
    .unwrap();
    let run = import(&copy, &["--check"]);
    assert_success(&run);
    assert!(run.stdout.contains("trees: vessels"), "{}", run.stdout);
    let entries: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
    assert_eq!(entries.len(), 1, "only the model file: {entries:?}");
}

#[test]
fn flat_layout_imports_equal() {
    let dir = scratch("flat");
    let set = testdata("vessels/Cube_quad_10");
    let flat = dir.join("flat");
    std::fs::create_dir_all(&flat).unwrap();
    for entry in std::fs::read_dir(set.join("graphs")).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, flat.join(path.file_name().unwrap())).unwrap();
    }
    let text = std::fs::read_to_string(model()).unwrap();
    let write = |name: &str, path: &Path| {
        let file = dir.join(format!("{name}.model.json"));
        let text = text.replace(
            "../vessels/Cube_quad_10",
            path.canonicalize().unwrap().to_str().unwrap(),
        );
        std::fs::write(&file, text).unwrap();
        let out = dir.join(format!("{name}.zarr"));
        assert_success(&import(&file, &["--out", out.to_str().unwrap()]));
        geometry::store::read(&out).unwrap()
    };
    let nested = write("nested", &set);
    let flat = write("flat", &flat);
    // Compared through Debug: the data hold NaN, which is not equal to itself.
    assert_eq!(format!("{:?}", nested.graphs), format!("{:?}", flat.graphs));
    assert_eq!(format!("{:?}", nested.points), format!("{:?}", flat.points));
    assert_eq!(format!("{:?}", nested.params), format!("{:?}", flat.params));
}

#[test]
fn existing_store_refused() {
    let dir = scratch("existing");
    let out = dir.join("g.zarr");
    let arg = out.to_str().unwrap();
    assert_success(&import(&model(), &["--out", arg]));
    let run = import(&model(), &["--out", arg]);
    assert_eq!(run.status.unwrap().code(), Some(1), "{}", run.stderr);
    assert!(run.stderr.contains(arg), "{}", run.stderr);
    // Said once, and before the sources are imported.
    assert_eq!(
        run.stderr
            .matches("cannot write the geometry store")
            .count(),
        1,
        "{}",
        run.stderr
    );
    assert!(!run.stdout.contains("trees: vessels"), "{}", run.stdout);
}

fn field_model(name: &str) -> PathBuf {
    testdata(&format!("studies/slide_fields/{name}/field.model.json"))
}

#[test]
fn slide_field_cli() {
    let dir = scratch("slide_field");
    let out = dir.join("g.zarr");
    let run = import(&field_model("281mg_m1"), &["--out", out.to_str().unwrap()]);
    assert_success(&run);
    assert!(
        run.stdout.contains(
            "  polygons field: 9 areas (11 rings, 853 points), 17 edge chains (542 points)\n"
        ),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("raster zonation: 288 x 288 pixels of 1.7685842225042125 um, values in 1"),
        "{}",
        run.stdout
    );
    let root: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("zarr.json")).unwrap()).unwrap();
    assert_eq!(
        root["attributes"]["voxstrata"]["frame"]["slide"]["name"],
        "mouse_apap_281mg_m1_he"
    );
    let g = geometry::store::read(&out).expect("store");
    assert_eq!(g.rasters.len(), 3);
    assert_eq!(g.polygons.len(), 1);
}

#[test]
fn all_slide_fields_import() {
    for name in ["000mg_m1", "281mg_m1", "500mg_m1"] {
        let run = import(&field_model(name), &["--check"]);
        assert_success(&run);
        assert!(
            run.stdout.contains("checked, nothing written"),
            "{name}: {}",
            run.stdout
        );
    }
}
