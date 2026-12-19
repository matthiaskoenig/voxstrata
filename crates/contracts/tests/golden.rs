//! The golden stores against the schemas: the run directories `scripts/contract/golden.sh` writes
//! into the directory of `VOXSTRATA_GOLDEN_DIR` (one per case of `testdata/golden/cases.json`, and
//! `manifest.json`), the reference stores of `@voxstrata/contract` that the viewer's readers test
//! against. Every JSON document of a store a reader takes is checked against the committed schema
//! of its format, so a store whose writer drifted from the contract fails here, before it is
//! packed. The tests are ignored, as they need the stores: `scripts/contract/build.sh` (CI's
//! `contract` job and the full `scripts/check.sh`) runs them with `VOXSTRATA_GOLDEN_DIR` set and
//! `-- --ignored`; run so without the variable, they fail.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// The environment variable naming the directory of the golden stores.
const GOLDEN_DIR_ENV: &str = "VOXSTRATA_GOLDEN_DIR";

/// The cases, in their order (`testdata/golden/cases.json`).
const CASES: &str = include_str!("../../../testdata/golden/cases.json");

const RESULT_4: &str = include_str!("../../../schemas/result-4.schema.json");
const RESULT_4_RUN: &str = include_str!("../../../schemas/result-4-run.schema.json");
const RESULT_5: &str = include_str!("../../../schemas/result-5.schema.json");
const IMAGE_INFO: &str = include_str!("../../../schemas/image-info.schema.json");
const SUMMARY: &str = include_str!("../../../schemas/summary.schema.json");
const VOXEL_SUMMARY: &str = include_str!("../../../schemas/voxel-summary-3.schema.json");
const GEOMETRY_1: &str = include_str!("../../../schemas/geometry-1.schema.json");

/// The root key of a store written before the rename to voxstrata.
const OLD_KEY: &str = "slidesim"; // voxstrata-rename: keep

/// The directory of the golden stores, `VOXSTRATA_GOLDEN_DIR`; it must be set and not empty.
fn golden_dir() -> PathBuf {
    std::env::var_os(GOLDEN_DIR_ENV)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .expect(GOLDEN_DIR_ENV)
}

/// The JSON document of `path`, or why it is not one.
fn read_json(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The attributes of the Zarr v3 group `group` (`zarr.json`), or why there are none.
fn attributes(group: &Path) -> Result<Value, String> {
    let path = group.join("zarr.json");
    let doc = read_json(&path)?;
    doc.get("attributes")
        .cloned()
        .ok_or_else(|| format!("{}: no attributes", path.display()))
}

/// Appends to `errors` each way `instance` (`what`, for the message) breaks the schema `schema`.
fn check(schema: &str, what: &str, instance: &Value, errors: &mut Vec<String>) {
    let schema: Value = serde_json::from_str(schema).expect("a committed schema is JSON");
    let validator = jsonschema::validator_for(&schema).expect("a committed schema is valid");
    for error in validator.iter_errors(instance) {
        errors.push(format!("{what}: {error} (at '{}')", error.instance_path));
    }
}

/// The format of the geometry store `dir` (`format` under the key `voxstrata` of its root
/// attributes), else of the store `<dir>/result.zarr`: `version` of its root attributes
/// (`result/4`) or `contract` under their key `voxstrata` (`result/5`).
fn store_format(dir: &Path) -> Result<String, String> {
    if is_import_case(dir) {
        let root = attributes(dir)?;
        return root["voxstrata"]["format"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("{}: no format in its root attributes", dir.display()));
    }
    let root = attributes(&dir.join("result.zarr"))?;
    let format = match root.get("voxstrata") {
        Some(meta) => meta.get("contract"),
        None => root.get("version"),
    };
    format
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("{}: no format in its root attributes", dir.display()))
}

/// Checks the run directory `dir` of a golden case against the schemas: with the key `voxstrata`
/// in the root attributes of `result.zarr` a voxel store (its value against `result/5`, each image
/// of `fields/` and `properties/` its attribute `voxstrata` against the image info, `summary.json`
/// against `voxel-summary/3`), else a store of the finite elements (the root attributes against
/// `result/4`, those of the group `run` against its run record, `summary.json` against the
/// summary). Every way the store breaks them is reported, each naming its document.
fn validate_case(dir: &Path) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    let store = dir.join("result.zarr");
    let root = attributes(&store).map_err(|e| vec![e])?;
    if root.get(OLD_KEY).is_some() {
        errors.push(format!(
            "{}: the root attributes hold the key {OLD_KEY}: {}",
            store.display(),
            contracts::PRE_VOXSTRATA_REFUSED
        ));
    }
    if let Some(meta) = root.get("voxstrata") {
        check(RESULT_5, "result.zarr voxstrata", meta, &mut errors);
        for (group, list) in [("fields", "fields"), ("properties", "properties")] {
            let names = meta.get(list).and_then(Value::as_array);
            for name in names.into_iter().flatten().filter_map(Value::as_str) {
                let image = store.join(group).join(name);
                match attributes(&image) {
                    Ok(attrs) => match attrs.get("voxstrata") {
                        Some(info) => {
                            let what = format!("result.zarr/{group}/{name} voxstrata");
                            check(IMAGE_INFO, &what, info, &mut errors);
                        }
                        None => errors.push(format!(
                            "{}: no attribute voxstrata",
                            image.join("zarr.json").display()
                        )),
                    },
                    Err(e) => errors.push(e),
                }
            }
        }
        match read_json(&dir.join("summary.json")) {
            Ok(summary) => check(VOXEL_SUMMARY, "summary.json", &summary, &mut errors),
            Err(e) => errors.push(e),
        }
    } else {
        check(RESULT_4, "result.zarr", &root, &mut errors);
        match attributes(&store.join("run")) {
            Ok(run) => check(RESULT_4_RUN, "result.zarr/run", &run, &mut errors),
            Err(e) => errors.push(e),
        }
        match read_json(&dir.join("summary.json")) {
            Ok(summary) => check(SUMMARY, "summary.json", &summary, &mut errors),
            Err(e) => errors.push(e),
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// The names of the cases of `testdata/golden/cases.json`, in order.
fn case_names() -> Vec<String> {
    let cases: Value = serde_json::from_str(CASES).expect("cases.json is JSON");
    let cases = cases.as_array().expect("cases.json is an array");
    let names = cases
        .iter()
        .map(|case| case["name"].as_str().expect("a name").to_string());
    names.collect()
}

/// Whether `dir` is the directory of a case of `cases.json` of kind `import`: a `geometry/1`
/// store, not a run directory.
fn is_import_case(dir: &Path) -> bool {
    let name = dir.file_name().and_then(|n| n.to_str());
    import_cases()
        .iter()
        .any(|case| Some(case.as_str()) == name)
}

/// The names of the cases of `cases.json` of kind `import`, in order.
fn import_cases() -> Vec<String> {
    let cases: Value = serde_json::from_str(CASES).expect("cases.json is JSON");
    let cases = cases.as_array().expect("cases.json is an array");
    let imports = cases.iter().filter(|case| case["kind"] == "import");
    let names = imports.map(|case| case["name"].as_str().expect("a name").to_string());
    names.collect()
}

/// A copy of the directory `from` at `to`, recursively.
fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// Every case of `cases.json` has its store in the golden directory, valid against the schemas
/// of its format, and `manifest.json` names the cases in order and, as `formats`, exactly the
/// formats of the stores, sorted.
#[test]
#[ignore = "needs VOXSTRATA_GOLDEN_DIR: the out dir of scripts/contract/golden.sh"]
fn golden_stores_match_the_schemas() {
    let golden = golden_dir();
    let names = case_names();
    assert_eq!(
        names.len(),
        7,
        "the golden cases of testdata/golden/cases.json"
    );
    let manifest = read_json(&golden.join("manifest.json")).unwrap_or_else(|e| panic!("{e}"));
    let listed: Vec<&str> = manifest["cases"]
        .as_array()
        .expect("manifest.json has cases")
        .iter()
        .map(|case| case["name"].as_str().expect("a case's name"))
        .collect();
    assert_eq!(listed, names, "the cases of manifest.json");

    let mut formats = BTreeSet::new();
    let mut failures = Vec::new();
    for name in &names {
        let dir = golden.join(name);
        if !is_import_case(&dir)
            && let Err(errors) = validate_case(&dir)
        {
            failures.extend(errors.into_iter().map(|e| format!("{name}: {e}")));
        }
        match store_format(&dir) {
            Ok(format) => {
                formats.insert(format);
            }
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    assert!(
        failures.is_empty(),
        "golden stores off the schemas:\n{}",
        failures.join("\n")
    );

    let manifest_formats: Vec<&str> = manifest["formats"]
        .as_array()
        .expect("manifest.json has formats")
        .iter()
        .map(|f| f.as_str().expect("a format"))
        .collect();
    let formats: Vec<&str> = formats.iter().map(String::as_str).collect();
    assert_eq!(
        manifest_formats, formats,
        "manifest.json's formats, the stores' sorted"
    );
}

/// A golden store with its key renamed back to the one before the rename (a voxel store's root
/// key, the build of a store of the finite elements in its group `run`) fails the check, which
/// names the key.
#[test]
#[ignore = "needs VOXSTRATA_GOLDEN_DIR: the out dir of scripts/contract/golden.sh"]
fn a_store_with_the_old_key_fails_the_check() {
    let golden = golden_dir();
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("golden-renamed-key");
    let _ = fs::remove_dir_all(&scratch);
    for (case, group) in [("voxel-vessels", ""), ("fem-2d-lobule", "run")] {
        let dir = scratch.join(case);
        copy_dir(&golden.join(case), &dir);
        assert_eq!(
            validate_case(&dir),
            Ok(()),
            "{case} before its key is renamed"
        );

        let path = dir.join("result.zarr").join(group).join("zarr.json");
        let mut doc = read_json(&path).unwrap();
        let attributes = doc["attributes"].as_object_mut().unwrap();
        let value = attributes.remove("voxstrata").expect("the key voxstrata");
        attributes.insert(OLD_KEY.to_string(), value);
        fs::write(&path, serde_json::to_string(&doc).unwrap()).unwrap();

        let errors = validate_case(&dir).expect_err(case);
        assert!(
            errors.iter().any(|e| e.contains(OLD_KEY)),
            "{case}: the check names the key {OLD_KEY}: {errors:#?}"
        );
    }
    fs::remove_dir_all(&scratch).unwrap();
}

/// The number of child groups of `group` in `store`.
fn count_in(store: &Path, group: &str) -> usize {
    fs::read_dir(store.join(group))
        .unwrap_or_else(|e| panic!("{}: {e}", store.join(group).display()))
        .filter(|e| e.as_ref().unwrap().file_type().unwrap().is_dir())
        .count()
}

/// The paths (relative to `store`, `/`-separated) of every node below the root of the Zarr v3
/// store `store`, each with its `zarr.json`.
fn nodes_below(store: &Path) -> Vec<(String, Value)> {
    fn walk(store: &Path, dir: &Path, out: &mut Vec<(String, Value)>) {
        for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            if !path.is_dir() {
                continue;
            }
            let meta = path.join("zarr.json");
            if meta.is_file() {
                let rel = path.strip_prefix(store).unwrap();
                let node: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                out.push((node.join("/"), read_json(&meta).unwrap()));
            }
            walk(store, &path, out);
        }
    }
    let mut out = Vec::new();
    walk(store, store, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Every golden geometry store (the store itself, no `result.zarr`) has the attribute `voxstrata`
/// of its root group valid against `geometry/1`, and its root lists every node below it (inline
/// consolidated metadata, the `zarr.json` of each node by its relative path). `geometry-cube-quad`
/// has 4 graphs and 1 point set, `geometry-slide-field` 1 polygon set and 3 rasters of 288 x 288
/// and the slide frame.
#[test]
#[ignore = "needs VOXSTRATA_GOLDEN_DIR: the out dir of scripts/contract/golden.sh"]
fn geometry_golden_matches_schema() {
    let golden = golden_dir();
    let cases = import_cases();
    assert!(!cases.is_empty(), "cases.json has cases of kind import");
    for case in cases {
        let store = golden.join(&case);
        let root = attributes(&store).unwrap_or_else(|e| panic!("{e}"));
        let attrs = root.get("voxstrata").expect("the root attribute voxstrata");
        let mut errors = Vec::new();
        check(GEOMETRY_1, "geometry store voxstrata", attrs, &mut errors);
        assert!(
            errors.is_empty(),
            "{case}: off geometry/1:\n{}",
            errors.join("\n")
        );
        assert_eq!(attrs["format"], "geometry/1", "{case}");
        let listing = &read_json(&store.join("zarr.json")).unwrap()["consolidated_metadata"];
        assert_eq!(listing["kind"], "inline", "{case}");
        assert_eq!(listing["must_understand"], false, "{case}");
        let listed: Vec<(String, Value)> = listing["metadata"]
            .as_object()
            .unwrap_or_else(|| panic!("{case}: the root lists no nodes"))
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        assert_eq!(
            listed,
            nodes_below(&store),
            "{case}: the listing of the root"
        );
        match case.as_str() {
            "geometry-cube-quad" => {
                assert_eq!(count_in(&store, "graphs"), 4, "graphs");
                assert_eq!(count_in(&store, "points"), 1, "point sets");
                assert_eq!(count_in(&store, "polygons"), 0, "polygon sets");
                assert_eq!(count_in(&store, "rasters"), 0, "rasters");
                assert!(attrs["frame"].get("slide").is_none(), "no slide frame");
                // the label of every terminal, its tree, as a code into the names
                let terminals = store.join("points/trees.terminals");
                let group = read_json(&terminals.join("zarr.json")).unwrap();
                assert_eq!(
                    group["attributes"],
                    json!({"source": "trees"}),
                    "{terminals:?}"
                );
                let label = read_json(&terminals.join("label/zarr.json")).unwrap();
                assert_eq!(label["data_type"], "uint8", "the labels");
                assert_eq!(label["shape"], json!([44]), "the labels");
                assert_eq!(
                    label["attributes"],
                    json!({"units": "1", "label_names": ["A", "B", "P", "V"]}),
                    "the labels"
                );
            }
            "geometry-slide-field" => {
                assert_eq!(count_in(&store, "polygons"), 1, "polygon sets");
                assert_eq!(count_in(&store, "rasters"), 3, "rasters");
                assert!(attrs["frame"].get("slide").is_some(), "the slide frame");
                // the tag of every area and chain as a code into the names
                for entry in fs::read_dir(store.join("polygons")).unwrap() {
                    let set = entry.unwrap().path();
                    if !set.is_dir() {
                        continue; // the zarr.json of the group
                    }
                    let group = read_json(&set.join("zarr.json")).unwrap();
                    assert!(group["attributes"].get("area_tags").is_none(), "{set:?}");
                    for part in ["areas", "edges"] {
                        let tag = read_json(&set.join(part).join("tag/zarr.json")).unwrap();
                        assert_eq!(tag["data_type"], "uint8", "{set:?} {part}");
                        assert!(tag["attributes"]["tag_names"].is_array(), "{set:?} {part}");
                    }
                }
                for entry in fs::read_dir(store.join("rasters")).unwrap() {
                    let values = entry.unwrap().path().join("values");
                    if !values.is_dir() {
                        continue; // the zarr.json of the group
                    }
                    let doc = read_json(&values.join("zarr.json")).unwrap();
                    assert_eq!(doc["shape"], serde_json::json!([288, 288]), "{values:?}");
                }
            }
            other => panic!("no assertions for the import case {other}"),
        }
    }
}
