//! Synthetic stores for the tests of the server: the root attributes and the level metadata that
//! it reads, and chunk files of made-up bytes, no real data.
#![allow(dead_code)]

pub mod live;

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use contracts::serve::ServeMessage;
use serde_json::{Value, json};
use serve::{ServeConfig, ServeState};
use tower::ServiceExt;

/// A new directory under the target's temporary directory, removed when dropped.
pub fn temp_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("serve-")
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .expect("a temporary directory")
}

/// Writes `bytes` to `path`, its directories made.
pub fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("the directories");
    std::fs::write(path, bytes).expect("the file");
}

/// The output times of a store of `times` of them.
fn times_of(times: u32) -> Vec<f64> {
    (0..times).map(|t| f64::from(t) * 10.0).collect()
}

/// A result/4 store in `<dir>/<rel>/result.zarr` with `written` of `times` output times: its root
/// attributes, the field `c` with a chunk per written time and its extents chunk.
pub fn fem_store(dir: &Path, rel: &str, written: u32, times: u32) -> PathBuf {
    let store = dir.join(rel).join("result.zarr");
    let root = json!({
        "zarr_format": 3,
        "node_type": "group",
        "attributes": {
            "version": "result/4",
            "study": "study.json",
            "scene": "scene.json",
            "dimension": 2,
            "refinements": 0,
            "times": times_of(times),
            "written": written,
            "complete": written == times,
            "fields": [{"id": "c", "units": "mM"}],
            "cell_values": [],
            "tags": [],
        },
    });
    write(&store.join("zarr.json"), root.to_string().as_bytes());
    for t in 0..written {
        write(&store.join(format!("fields/c/c/{t}/0")), b"fem chunk");
    }
    write(&store.join("extents/fields/c/c/0/0"), b"extents");
    store
}

/// A result/5 store in `<dir>/<rel>/result.zarr` with `written` of `times` output times: its root
/// attributes without a record of the run, the field `c` of one level whose `range` holds the
/// written times, and a shard per written time.
pub fn voxel_store(dir: &Path, rel: &str, written: u32, times: u32) -> PathBuf {
    let store = dir.join(rel).join("result.zarr");
    let root = json!({
        "zarr_format": 3,
        "node_type": "group",
        "attributes": {"voxstrata": {
            "contract": "result/5",
            "grid": {"min_um": [0.0, 0.0, 0.0], "voxel_um": 10.0, "dims": [4, 4, 4]},
            "times": times_of(times),
            "fields": ["c"],
            "properties": [],
            "mri_level": null,
        }},
    });
    write(&store.join("zarr.json"), root.to_string().as_bytes());
    let ranges: Vec<Value> = (0..times)
        .map(|t| {
            if t < written {
                json!([0.0, 1.0])
            } else {
                Value::Null
            }
        })
        .collect();
    let level = json!({
        "zarr_format": 3,
        "node_type": "array",
        "attributes": {"range": ranges},
    });
    write(
        &store.join("fields/c/0/zarr.json"),
        level.to_string().as_bytes(),
    );
    for t in 0..written {
        write(
            &store.join(format!("fields/c/0/c/{t}/0/0/0")),
            b"voxel shard",
        );
    }
    store
}

/// The bytes of the chunk a store of [`geometry_store`] holds.
pub const GEOMETRY_CHUNK: &[u8] = b"radii";

/// The key of the chunk a store of [`geometry_store`] holds.
pub const GEOMETRY_KEY: &str = "graphs/trees.A/edges/radius_um/c/0";

/// A geometry/1 store in the store directory `<dir>/<rel>` (as `cube/geometry.zarr`): the root
/// `zarr.json` of a group with `attributes.voxstrata` of the format, and one chunk
/// ([`GEOMETRY_KEY`]).
pub fn geometry_store(dir: &Path, rel: &str) -> PathBuf {
    let store = dir.join(rel);
    let root = json!({
        "zarr_format": 3,
        "node_type": "group",
        "attributes": {"voxstrata": {
            "format": "geometry/1",
            "dimension": 3,
            "frame": {"length": "um"},
            "bounds_um": [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
            "sources": [],
            "provenance": {"voxstrata": "0.0.0", "commit": ""},
        }},
    });
    write(&store.join("zarr.json"), root.to_string().as_bytes());
    write(&store.join(GEOMETRY_KEY), GEOMETRY_CHUNK);
    store
}

/// The configuration of a server of `dir` on its default address.
pub fn config(dir: &Path) -> ServeConfig {
    ServeConfig {
        dir: dir.to_path_buf(),
        bind: "127.0.0.1:8787".parse().expect("an address"),
        token: None,
        announce_token: false,
        max_runs: 1,
        cors: Vec::new(),
        runner: PathBuf::from("voxstrata"),
        watch: serve::Watch::default(),
    }
}

/// The router of a server of `dir`.
pub fn router(dir: &Path) -> Router {
    serve::router(Arc::new(config(dir)), Arc::new(ServeState::default()))
}

/// The answer of `router` to `GET uri` with the headers `headers`: its status, headers and body.
pub async fn get(
    router: &Router,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, Bytes) {
    let mut request = Request::builder().uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Body::empty()).expect("a request");
    let response = router.clone().oneshot(request).await.expect("an answer");
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("the body");
    (status, headers, body)
}

/// The value of the header `name`, as text.
pub fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .unwrap_or_else(|| panic!("no header {name}"))
        .to_str()
        .expect("a header of text")
}

/// Sets the attribute `key` of the root attributes `voxstrata` of the result/5 store `store` (its
/// `result.zarr`) to `value`.
pub fn set_voxel_attribute(store: &Path, key: &str, value: Value) {
    let path = store.join("zarr.json");
    let mut root: Value =
        serde_json::from_slice(&std::fs::read(&path).expect("the root")).expect("JSON");
    root["attributes"]["voxstrata"][key] = value;
    write(&path, root.to_string().as_bytes());
}

/// Gives the result/5 store `store` (its `result.zarr`) a record of a run started at `started`.
pub fn voxel_started(store: &Path, started: &str) {
    set_voxel_attribute(
        store,
        "provenance",
        json!({"run": {"started_utc": started}}),
    );
}

/// Gives the result/4 store `store` (its `result.zarr`) the group `run` of a run started at
/// `started`.
pub fn fem_started(store: &Path, started: &str) {
    let run = json!({"zarr_format": 3, "node_type": "group", "attributes": {"started": started}});
    write(&store.join("run/zarr.json"), run.to_string().as_bytes());
}

/// The entry of the store `path` among the stores of `dir`.
pub fn entry(dir: &Path, path: &str) -> contracts::serve::StoreEntry {
    (serve::list_stores(dir).into_iter())
        .find(|s| s.path == path)
        .unwrap_or_else(|| panic!("no store {path}"))
}

/// The message of the JSON `bytes`, a body or an event of the server, which must conform to the
/// committed schema `schemas/serve-1.schema.json`, as a viewer generated from it reads it.
pub fn message(bytes: &[u8]) -> ServeMessage {
    static SCHEMA: OnceLock<jsonschema::Validator> = OnceLock::new();
    let validator = SCHEMA.get_or_init(|| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/serve-1.schema.json");
        let schema: Value =
            serde_json::from_slice(&std::fs::read(path).expect("the schema")).expect("JSON");
        jsonschema::validator_for(&schema).expect("a schema")
    });
    let value: Value = serde_json::from_slice(bytes).unwrap_or_else(|e| {
        panic!("not JSON ({e}): {}", String::from_utf8_lossy(bytes));
    });
    if let Err(error) = validator.validate(&value) {
        panic!("not a serve-1 message ({error}): {value}");
    }
    serde_json::from_value(value).expect("a serve-1 message")
}
