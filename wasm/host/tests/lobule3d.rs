//! A 3D lobule in the browser build: `voxstrata.wasm` in wasmtime ([`voxstrata_host::run`]) meshes
//! and runs a 3D scene as the native build does. The artifacts are those of
//! `scripts/wasm/build.sh`, as for `agreement.rs`.

mod common;

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Artifacts, read_json, root};
use serde_json::{Value, json};
use voxstrata_host::{Outputs, PAGE, mmg_memory_limit};
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;
use zarrs::group::Group;

/// The 3D lobule scenes and studies.
fn lobules3d() -> PathBuf {
    root().join("testdata/studies/lobules3d")
}

/// The most memory of the browser build: the whole address space of wasm32, 4 GiB
/// (`CreateOptions.memory` of the JavaScript API caps it lower).
const CAP_BYTES: u64 = 4 << 30;

/// The memory of a browser which refuses to grow a wasm memory past 2 GiB, which the live demo's
/// default slab fits (`SMALL_MEMORY_GIB` of `src/live/study.ts` of the viewer, voxstrata-viewer).
const HALF_CAP_BYTES: u64 = 2 << 30;

/// Holds the lock of the slabs' runs, which take up to 3.7 GiB of wasm memory each: one at a time
/// on the machine, whatever runs them (`cargo test` on its threads, a process per test, two
/// runs of the tests at once), so that a 16 GB runner holds them. An exclusive lock of a file
/// (`flock`), which each open of it takes on its own, in this process too, and which ends with
/// the guard, also when its test panics.
fn one_slab_at_a_time() -> File {
    let dir = root().join("target/tmp");
    std::fs::create_dir_all(&dir).unwrap();
    let file = File::create(dir.join("wasm-host-slabs.lock")).unwrap();
    file.lock().unwrap();
    file
}

/// The arrays of a native `result.zarr` the comparison reads.
struct Store {
    meta: Value,
    time: Vec<f64>,
    vertices: Vec<f64>,
    cells: Vec<u32>,
    element: Vec<u64>,
    /// Per field, `[T, V]`.
    fields: BTreeMap<String, Vec<f64>>,
}

fn read_store(path: &Path) -> Store {
    let storage = Arc::new(FilesystemStore::new(path).unwrap());
    let meta = Value::Object(
        Group::open(storage.clone(), "/")
            .unwrap()
            .attributes()
            .clone(),
    );
    fn all<T: zarrs::array::ElementOwned>(storage: &Arc<FilesystemStore>, path: &str) -> Vec<T> {
        let array = Array::open(storage.clone(), path).unwrap();
        array.retrieve_array_subset(&array.subset_all()).unwrap()
    }
    let fields = (meta["fields"].as_array().unwrap().iter())
        .map(|f| {
            let id = f["id"].as_str().unwrap().to_string();
            let values = all(&storage, &format!("/fields/{id}"));
            (id, values)
        })
        .collect();
    Store {
        time: all(&storage, "/time"),
        vertices: all(&storage, "/mesh/vertices"),
        cells: all(&storage, "/mesh/cells"),
        element: all(&storage, "/mesh/element"),
        fields,
        meta,
    }
}

/// The largest `|wasm - native|` of the field `id` over every output time against `1e-5` of the
/// field's largest magnitude (the tolerance of `agreement.rs`): the ratio, which passes at most 1.
fn field_ratio(id: &str, native: &[f64], wasm: &Outputs) -> f64 {
    let max = native.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    assert!(max > 0.0, "field {id}: all zero");
    let t = wasm.outputs.len();
    let n = native.len() / t;
    let mut worst = 0.0_f64;
    for (k, output) in wasm.outputs.iter().enumerate() {
        let row = &output.fields[id];
        assert_eq!(row.len(), n, "field {id}: row {k}");
        for (w, v) in row.iter().zip(&native[k * n..(k + 1) * n]) {
            assert!(
                w.is_finite() && v.is_finite(),
                "field {id}: {w} against {v}"
            );
            worst = worst.max((w - v).abs() / (1e-5 * max));
        }
    }
    eprintln!("field {id}: max |wasm - native| / (1e-5 max) {worst:.3e}, maximum {max:.6e}");
    worst
}

/// The tiny 3D study (the tracer with its flow on the small lobule) in the browser build: once on
/// the native mesh, its fields within the tolerance of `agreement.rs` of the native run (one
/// process), the mesh arrays and the times bitwise; and once meshed by the browser build itself
/// (Mmg's `mmg3d` and its level-set mode in wasm): the native mesh bitwise, its quality, its run
/// as close.
#[test]
fn lobule_3d_runs_in_the_browser_build() {
    let a = Artifacts::load();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("lobule_3d_runs_in_the_browser_build");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (scene, study) = (
        lobules3d().join("small.scene.json"),
        lobules3d().join("small.study.json"),
    );
    a.native(&[
        Path::new("mesh"),
        &scene,
        Path::new("--out"),
        &dir.join("mesh"),
    ]);
    a.native(&[
        Path::new("run"),
        &study,
        Path::new("--out"),
        &dir.join("native"),
    ]);
    let native = read_store(&dir.join("native/result.zarr"));

    let inputs = json!({
        "scene": read_json(&scene),
        "study": read_json(&study),
        "mesh": read_json(&dir.join("mesh/mesh.json")),
    });
    let wasm = a.run_wasm(&inputs, None).unwrap();
    assert_eq!(wasm.stdout, "", "voxstrata.wasm prints nothing");
    for key in [
        "version",
        "dimension",
        "times",
        "fields",
        "tags",
        "refinements",
    ] {
        assert_eq!(wasm.meta[key], native.meta[key], "meta.{key}");
    }
    assert_eq!(wasm.meta["dimension"], json!(3));
    // The mesh of the inputs was made outside the run.
    assert_eq!(wasm.summary["mesh"], json!({"mesher": "external"}));
    assert_eq!(wasm.meta["complete"], json!(true));
    assert_eq!(wasm.mesh.dimension, 3);
    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&wasm.time), bits(&native.time), "time");
    assert_eq!(
        bits(&wasm.mesh.vertices),
        bits(&native.vertices),
        "mesh/vertices"
    );
    assert_eq!(wasm.mesh.cells, native.cells, "mesh/cells");
    assert_eq!(wasm.mesh.element, native.element, "mesh/element");
    assert_eq!(wasm.outputs.len(), native.time.len());
    for (id, values) in &native.fields {
        let ratio = field_ratio(id, values, &wasm);
        assert!(ratio <= 1.0, "field {id}: {ratio}");
    }

    // Meshed in wasm (no mesh in the inputs): Mmg's mmg3d and its level-set mode give the native
    // mesh, bit for bit, of the same quality, and the same run.
    let inputs = json!({"scene": read_json(&scene), "study": read_json(&study)});
    let own = a.run_wasm(&inputs, None).unwrap();
    eprintln!(
        "wasm-meshed small lobule: {} tetrahedra, create {:.2} s",
        own.mesh.cells.len() / 4,
        own.create_seconds
    );
    assert_eq!(own.quality, read_json(&dir.join("mesh/quality.json")));
    // Mmg made it, in the summary and in the quality: the scene names no mesher, and the browser
    // build has no environment to name one.
    assert_eq!(own.summary["mesh"], json!({"mesher": "mmg"}));
    assert_eq!(own.quality["mesher"], json!("mmg"));
    assert!(
        own.log.contains("mesh: "),
        "the quality line is logged: {}",
        own.log
    );
    assert_eq!(
        bits(&own.mesh.vertices),
        bits(&native.vertices),
        "mesh/vertices"
    );
    assert_eq!(own.mesh.cells, native.cells, "mesh/cells");
    assert_eq!(own.mesh.tags, wasm.mesh.tags);
    assert_eq!(own.mesh.facets, wasm.mesh.facets);
    for (id, values) in &native.fields {
        let ratio = field_ratio(id, values, &own);
        assert!(ratio <= 1.0, "field {id}: {ratio}");
    }
}

/// The study of the live demo (`demoStudy` of `src/live/study.ts` of voxstrata-viewer): its
/// `testdata/studies/live/demo.study.json`, which the page runs, to `end` (s) with the outputs
/// `outputs`.
fn demo_study(end: f64, outputs: &[f64]) -> Value {
    let mut study = read_json(&root().join("testdata/studies/live/demo.study.json"));
    study["time"]["end"] = json!(end);
    study["time"]["outputs"] = json!(outputs);
    study
}

/// The MiB of `bytes`.
fn mib(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1 << 20)
}

/// Runs the scene `scene` of the 3D lobules with the demo's study (S, P and the SPT cells) in
/// wasm to its second output time, under a cap of `cap` bytes: the mesh, the flow, the setup and
/// the first split steps, after which the memory hardly grows. Its outputs, with the tetrahedra
/// and the peak memory (a wasm memory never shrinks: its size at the end) printed.
fn run_slab(scene: &str, cap: u64) -> Outputs {
    let _slabs = one_slab_at_a_time();
    let a = Artifacts::load();
    let inputs = json!({
        "scene": read_json(&lobules3d().join(scene)),
        "study": demo_study(60.0, &[0.0, 60.0]),
    });
    let out = a.run_wasm(&inputs, Some(cap / PAGE)).unwrap();
    eprintln!(
        "{scene}: {} tetrahedra, {} vertices, {} cells, create {:.1} s, peak memory {} bytes \
         ({:.0} MiB) of the cap {cap}",
        out.mesh.cells.len() / 4,
        out.mesh.vertices.len() / 3,
        out.cell_elements.len(),
        out.create_seconds,
        out.memory_bytes,
        mib(out.memory_bytes)
    );
    assert_eq!(out.mesh.dimension, 3);
    assert_eq!(out.meta["complete"], json!(true));
    out
}

/// The slab of the live demo's default (`slab_h75.scene.json`, one lobule 75 um high) meshed in
/// wasm, at most 10^5 tetrahedra (32,035, as natively), with the demo's study within 2 GiB: it
/// runs in a browser which refuses a larger memory.
#[test]
fn slab_fits_the_browser() {
    let out = run_slab("slab_h75.scene.json", HALF_CAP_BYTES);
    let tets = out.mesh.cells.len() / 4;
    assert_eq!(tets, 32_035, "the tetrahedra of the native mesh");
    assert!(tets <= 100_000);
    assert!(
        out.memory_bytes < HALF_CAP_BYTES,
        "{} bytes",
        out.memory_bytes
    );
}

/// Part A's slab (`slab.scene.json`, 150 um high, 63,974 tetrahedra as natively), the live
/// demo's second 3D scene, with the demo's study within the 4 GiB of wasm32: two fields at about
/// 24 kB per tetrahedron each (the memory of the solver natively too), about 3.6 GiB.
#[test]
fn tall_slab_fits_the_address_space() {
    let out = run_slab("slab.scene.json", CAP_BYTES);
    assert_eq!(out.mesh.cells.len() / 4, 63_974, "the tetrahedra of part A");
    assert!(
        out.memory_bytes > HALF_CAP_BYTES,
        "{} bytes",
        out.memory_bytes
    );
    assert!(out.memory_bytes < CAP_BYTES, "{} bytes", out.memory_bytes);
}

/// Mmg, the remesher of the mesher, allows itself the whole address space of wasm32 (4 GiB less
/// a byte), not half of it as of the physical memory natively: the memory the host allows is the
/// limit which holds (`scripts/deps/patches/mmg-0001-memory-size-on-wasm.patch`).
#[test]
fn mmg_allows_itself_the_address_space() {
    let a = Artifacts::load();
    let limit = mmg_memory_limit(&a.probe_wasm, &a.spt_kernel(), &a.mathlib).unwrap();
    assert_eq!(
        limit,
        u64::from(u32::MAX),
        "Mmg's limit is not 4 GiB less a byte: a wasi build of Mmg without the patch \
         (deps/install/wasi older than it): rerun scripts/deps/build-wasi.sh"
    );
}

/// Under a cap of 3 GiB, part A's slab (150 um, 63,974 tetrahedra) with the demo's study fails
/// with an error naming the cap and the failed allocation in setup, whether Rust or libCEED
/// reaches the limit first, rather than hanging. Under a cap of 160 MiB the mesher
/// fails first, in Mmg's own allocation (C's calloc, which Mmg reports as an error of voxstrata):
/// named as well, and quickly (the mesh's first steps).
#[test]
fn slab_past_the_cap_names_it() {
    let _slabs = one_slab_at_a_time();
    let a = Artifacts::load();
    let inputs = json!({
        "scene": read_json(&lobules3d().join("slab.scene.json")),
        "study": demo_study(60.0, &[0.0, 60.0]),
    });
    let e = format!(
        "{:#}",
        a.run_wasm(&inputs, Some((3 << 30) / PAGE)).unwrap_err()
    );
    eprintln!("3 GiB: {e}");
    assert!(
        e.contains("needs more memory than its maximum of 49152 wasm pages (3072 MiB)"),
        "{e}"
    );
    assert!(e.contains("what failed:"), "{e}");
    assert!(
        e.contains("memory allocation of") || e.contains("failed to allocate"),
        "{e}"
    );
    let e = format!(
        "{:#}",
        a.run_wasm(&inputs, Some((160 << 20) / PAGE)).unwrap_err()
    );
    eprintln!("160 MiB: {e}");
    assert!(
        e.contains("needs more memory than its maximum of 2560 wasm pages (160 MiB)"),
        "{e}"
    );
    assert!(e.contains("cannot mesh the lobules: Mmg failed"), "{e}");
}

/// The 3D lobules of `scene` natively (as the native `voxstrata` places them), or the error with
/// which `lobules::Lobules3d` refuses them.
fn native_lobules(scene: &Value, path: &Path) -> Result<lobules::Lobules3d, lobules::LobuleError> {
    let scene = contracts::Scene::from_value(scene.clone(), path).unwrap();
    let contracts::MeshSource::Lobules(spec) = &scene.mesh else {
        panic!("not a lobule scene")
    };
    lobules::Lobules3d::new(spec)
}

/// The control points of the vessel axes of `lobules`, in the JSON of `voxstrata_mesh_probe`'s
/// `axes`; `null` for lobules refused.
fn axes_of(lobules: &Result<lobules::Lobules3d, lobules::LobuleError>) -> Value {
    let Ok(lobules) = lobules else {
        return Value::Null;
    };
    let points = |curves: &[lobules::Curve]| -> Vec<Vec<[f64; 3]>> {
        curves.iter().map(|c| c.points().to_vec()).collect()
    };
    json!({
        "centrals": points(lobules.centrals()),
        "portals": points(lobules.portals()),
    })
}

/// The bits of every number of `value`, in order (the members of an object by their keys, which
/// a reader may keep in the order of the text): two JSON values of the same bits.
fn number_bits(value: &Value, bits: &mut Vec<u64>) {
    match value {
        Value::Number(n) => bits.push(n.as_f64().unwrap().to_bits()),
        Value::Array(items) => items.iter().for_each(|v| number_bits(v, bits)),
        Value::Object(map) => {
            let mut members: Vec<(&String, &Value)> = map.iter().collect();
            members.sort_unstable_by_key(|(key, _)| *key);
            members.into_iter().for_each(|(_, v)| number_bits(v, bits));
        }
        _ => {}
    }
}

fn bits_of(value: &Value) -> Vec<u64> {
    let mut bits = Vec::new();
    number_bits(value, &mut bits);
    bits
}

/// The largest difference of the numbers of two values of the same shape (um for the axes).
fn largest_difference(a: &Value, b: &Value) -> f64 {
    let (a, b) = (bits_of(a), bits_of(b));
    assert_eq!(a.len(), b.len(), "the same number of control points");
    (a.iter().zip(&b))
        .map(|(x, y)| (f64::from_bits(*x) - f64::from_bits(*y)).abs())
        .fold(0.0, f64::max)
}

/// Our stuffing (`"mesher": "own"`) in the browser build (`voxstrata_mesh_probe` of
/// `voxstrata-probe.wasm`) and natively (`voxstrata mesh`) on the heavy edge spec of
/// `crates/mesher/tests/volume.rs` (rings 1, R 100 um, jitter 0.25, height 40 um, the largest
/// radii of the 2D check: centre 13 um, corner 11 um, wall 8 um, interior 16 um) for the seeds
/// 0 to 4, whose seed 1 Mmg cannot mesh with wasi-libc's `sin` and `cos`, and on the lobule of
/// the 3D studies (`lobule.scene.json`, rings 0, jitter 0.1). The browser build meshes each as
/// the native build does, or refuses it with the native error.
///
/// The stuffing calls no transcendental function of the platform, so where the vessels lie at
/// the same place in both builds the mesh is the native one bit for bit: its vertices, its
/// tetrahedra, its faces and tags, and its quality. The jitter of the vessels still takes the
/// platform's `sin` and `cos` (glibc natively, wasi-libc in the browser) until phase 5 of our
/// own mesher, so the control points of a jittered spec may differ in their last bits between
/// the builds: they are compared first, and the meshes bit for bit only where the control points
/// are the same; elsewhere both builds must still mesh (or refuse) alike. The scenes whose control
/// points agree today (the seeds 0 and 2 and the lobule) must stay so, so that the bitwise gate
/// cannot shrink unnoticed. A refusal is one of the checks of the lobules (two vessels too close,
/// a vessel at the border, a bend too tight), by the native `Lobules3d` and with its message in
/// both builds' errors; any other error, in either build, fails.
#[test]
fn stuffing_meshes_the_edge_specs_in_wasm() {
    let _slabs = one_slab_at_a_time();
    let a = Artifacts::load();
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("stuffing_meshes_the_edge_specs_in_wasm");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let edge = |seed: u64| {
        json!({
            "version": "scene/1",
            "dimension": 3,
            "units": {"length": "um"},
            "mesh": {
                "format": "lobules",
                "lobule_radius_um": 100.0,
                "rings": 1,
                "jitter": 0.25,
                "seed": seed,
                "centre": {"radius_um": 13.0, "tag": "centre"},
                "corner": {"radius_um": 11.0, "tag": "corner"},
                "outer_tag": "outer",
                "area_tag": "area",
                "size": {"wall_um": 8.0, "interior_um": 16.0},
                "zonation": {"map": "zonation"},
                "axial": {"height_um": 40.0, "spacing_um": 300.0},
                "mesher": "own"
            }
        })
    };
    let mut lobule = read_json(&lobules3d().join("lobule.scene.json"));
    lobule["mesh"]["mesher"] = json!("own");
    let scenes: Vec<(String, Value)> = (0..=4)
        .map(|seed| (format!("edge seed {seed}"), edge(seed)))
        .chain([("lobule".to_string(), lobule)])
        .collect();

    let mut bitwise = Vec::new();
    for (name, scene) in &scenes {
        let path = dir.join(format!("{}.scene.json", name.replace(' ', "_")));
        std::fs::write(&path, scene.to_string()).unwrap();
        let out = dir.join(name.replace(' ', "_"));
        let native = a.native_output(&[Path::new("mesh"), &path, Path::new("--out"), &out]);
        let wasm = a.mesh_wasm(scene).unwrap();
        let lobules = native_lobules(scene, &path);
        let axes = axes_of(&lobules);
        assert_eq!(wasm["axes"].is_null(), axes.is_null(), "{name}: axes");
        let same_axes = bits_of(&wasm["axes"]) == bits_of(&axes);
        if !native.status.success() {
            // A refusal, by the checks of the lobules, with the native error.
            let stderr = String::from_utf8_lossy(&native.stderr);
            let error = wasm["error"].as_str().unwrap_or_else(|| {
                panic!("{name}: the browser build meshes what the native refuses: {stderr}")
            });
            assert!(
                stderr.contains(&format!("error: {error}")),
                "{name}: {error} against {stderr}"
            );
            let refusal = match &lobules {
                Err(
                    e @ (lobules::LobuleError::VesselsTooClose { .. }
                    | lobules::LobuleError::VesselReachesBorder { .. }
                    | lobules::LobuleError::VesselBendsTooTightly { .. }),
                ) => e.to_string(),
                other => panic!(
                    "{name}: both builds fail, not by a check of the lobules: {error} (the native \
                     lobules' error: {:?})",
                    other.as_ref().err()
                ),
            };
            assert!(
                error.contains(&refusal),
                "{name}: {error} against {refusal}"
            );
            eprintln!("{name}: refused by both: {error}");
            continue;
        }
        assert!(
            wasm["error"].is_null(),
            "{name}: the browser build refuses what the native meshes: {}",
            wasm["error"]
        );
        let mesh = read_json(&out.join("mesh.json"));
        let quality = read_json(&out.join("quality.json"));
        assert_eq!(
            wasm["quality"]["mesher"],
            json!("voxstrata-stuffing"),
            "{name}"
        );
        assert_eq!(quality["mesher"], json!("voxstrata-stuffing"), "{name}");
        let count = |m: &Value, key: &str| m[key].as_array().unwrap().len();
        eprintln!(
            "{name}: {} vertices, {} tetrahedra natively, {} and {} in wasm; axes {}",
            count(&mesh, "vertices"),
            count(&mesh, "tetrahedra"),
            count(&wasm["mesh"], "vertices"),
            count(&wasm["mesh"], "tetrahedra"),
            if same_axes {
                "the same bit for bit".to_string()
            } else {
                format!(
                    "apart by up to {:e} um",
                    largest_difference(&wasm["axes"], &axes)
                )
            }
        );
        if same_axes {
            assert_eq!(
                bits_of(&wasm["mesh"]["vertices"]),
                bits_of(&mesh["vertices"]),
                "{name}: vertices"
            );
            assert_eq!(
                wasm["mesh"]["tetrahedra"], mesh["tetrahedra"],
                "{name}: tetrahedra"
            );
            assert_eq!(wasm["mesh"], mesh, "{name}: the faces and tags");
            assert_eq!(
                bits_of(&wasm["quality"]),
                bits_of(&quality),
                "{name}: quality"
            );
            assert_eq!(wasm["quality"], quality, "{name}: quality");
            bitwise.push(name.as_str());
        }
    }
    eprintln!(
        "compared bit for bit: {bitwise:?} of {} scenes",
        scenes.len()
    );
    for name in ["edge seed 0", "edge seed 2", "lobule"] {
        assert!(
            bitwise.contains(&name),
            "{name}: its vessel axes differ between the builds, so its mesh was not compared \
             bit for bit (compared: {bitwise:?})"
        );
    }
}
