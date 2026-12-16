//! Today's bits of the one-field transport, pinned per field before the batched transport
//! changes anything: set 10 in both modes at 1000, 400 and 200 um on the CPU and on CUDA in
//! single and in double, each field alone after 3, 20 and 80 steps, and the runs of the shipped
//! studies at their last output. `capture_today_s_pins` prints the table `common::fields::PINS`
//! holds; every later task of the batched transport proves its lanes equal these pins.
//!
//! The CUDA tests skip where no device opens, and fail where `VOXSTRATA_REQUIRE_CUDA=1`
//! ([`voxel::testing::cuda_or_skip`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use contracts::{
    FieldSpec, Inflow, Precision, Scene, Study, VoxelOptions, VoxelWellLinks, lobule_voxel_study,
};
use serde_json::{Value, json};
use voxel::perfusion::{DevicePerfusion, PerfusionSolution};
use voxel::run::{DeviceChoice, RunOptions, run};
use voxel::store::RESULT_STORE;
use voxel::testing::cuda_or_skip;
use voxel::transport::batch::Lanes;
use voxel::transport::{DeviceFlows, Transport};
use voxel::{CudaDevice, PerfusionProblem};
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;

mod common;

use common::fields::{
    PINS, STORAGE_PIN, batch_order, bolus, level_hash, pin, pin_hash, six_fields, six_fields_still,
    six_inflow, six_options, tags,
};
use common::lobule::lobule_study;
use common::studies;
use common::transport::{
    batch_at, cpu_transport, plan_at, set_10_flow_at, set_10_flow_on, set_10_recorded_flow_at,
    storage_of,
};

/// The step of every case in s.
const DT: f64 = 0.25;

/// The steps each field is pinned after.
const STEPS: [u32; 3] = [3, 20, 80];

/// The threads of the host's work.
const THREADS: usize = 8;

/// The runs of the shipped studies.
const RUNS: [&str; 4] = [
    "ged-cells-1000",
    "ged-bile-1000",
    "spt-lobule",
    "linked-six-1000",
];

/// The end of the set 10 runs in s.
const RUN_END: f64 = 20.0;

/// The sink of the pins: called with the case, the field's id, the steps and the hash.
type Sink<'a> = &'a mut (dyn FnMut(&str, &str, u32, u64) + Send);

/// A case of a field alone: set 10 in `mode` at `um` with the fields and options it steps.
struct Case {
    /// The case's name after its device, `trees-1000`.
    tail: &'static str,
    /// `trees` or `beads`.
    mode: &'static str,
    /// The voxel edge in um.
    um: f64,
    /// Whether the flow is that of the frozen references (the terminals drain,
    /// [`set_10_recorded_flow_at`]).
    recorded: bool,
    /// The fields; `None` for the study's field.
    fields: Option<Vec<FieldSpec>>,
    /// The options.
    options: VoxelOptions,
}

/// The cases of both devices: the shipped field at 1000 and 400 um, `six_fields()` at 400 um, the
/// fields that do not diffuse in both modes and on the draining chain.
fn cases() -> Vec<Case> {
    let shipped = |tail, mode, um| Case {
        tail,
        mode,
        um,
        recorded: false,
        fields: None,
        options: VoxelOptions::default(),
    };
    let with = |tail, mode, recorded, fields: Vec<FieldSpec>| Case {
        tail,
        mode,
        um: 400.0,
        recorded,
        options: six_options(&fields, tags(mode)),
        fields: Some(fields),
    };
    vec![
        shipped("trees-1000", "trees", 1000.0),
        shipped("beads-1000", "beads", 1000.0),
        shipped("trees-400", "trees", 400.0),
        shipped("beads-400", "beads", 400.0),
        with("six-trees-400", "trees", false, six_fields()),
        with("six-beads-400", "beads", false, six_fields()),
        with("still-beads-400", "beads", false, six_fields_still()),
        with("still-trees-400", "trees", false, six_fields_still()),
        with("still-chain-400", "trees", true, six_fields_still()),
    ]
}

/// `f` on a pool of `threads` threads.
fn on_threads<T: Send>(threads: usize, f: impl FnOnce() -> T + Send) -> T {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
        .install(f)
}

/// The hash of `transport`'s results.
fn hash_of(transport: &Transport) -> u64 {
    let fixed = voxel::testing::fixed_amounts(transport)
        .unwrap()
        .map(|(_, amounts)| amounts);
    pin_hash(
        &transport.state(0).unwrap(),
        fixed.as_deref(),
        &transport.boundary(0).unwrap(),
    )
}

/// Steps `transport` to each of [`STEPS`] and gives the hash after each to `sink`.
fn step_and_pin(transport: &mut Transport, case: &str, sink: Sink) {
    for n in STEPS {
        transport.advance(f64::from(n) * DT).unwrap();
        assert_eq!(transport.steps(), u64::from(n));
        sink(case, transport.field(0), n, hash_of(transport));
    }
}

/// The problem, flow and the study's field of `case`.
fn flow_of(case: &Case) -> (PerfusionProblem, PerfusionSolution, FieldSpec) {
    match case.recorded {
        true => set_10_recorded_flow_at(case.mode, case.um),
        false => set_10_flow_on(case.mode, case.um, THREADS),
    }
}

/// Every field of `case` alone on the CPU after each of [`STEPS`].
fn cpu_case(case: &Case, sink: Sink) {
    let (problem, flow, shipped) = flow_of(case);
    let fields = case.fields.clone().unwrap_or(vec![shipped]);
    let name = format!("cpu-{}", case.tail);
    for field in &fields {
        let plan = plan_at(&problem, &flow, field, &case.options, DT);
        let mut transport = cpu_transport(plan, THREADS).unwrap();
        step_and_pin(&mut transport, &name, sink);
    }
}

/// Every field of `case` alone on `dev` in `precision` after each of [`STEPS`], on flows built
/// once.
fn gpu_case(case: &Case, dev: &CudaDevice, precision: Precision, sink: Sink) {
    let (problem, flow, shipped) = flow_of(case);
    let fields = case.fields.clone().unwrap_or(vec![shipped]);
    let name = format!("gpu-{}-{}", precision_name(precision), case.tail);
    on_threads(THREADS, || {
        let perfusion = DevicePerfusion::upload(&problem, &flow, dev)
            .unwrap()
            .with_precision(precision);
        let flows = DeviceFlows::build(&problem, perfusion, dev, VoxelWellLinks::Table).unwrap();
        for field in &fields {
            let lanes = Lanes::of(&problem, &[field], &case.options, DT).unwrap();
            let mut transport = Transport::on_device(&flows, &problem, lanes, precision).unwrap();
            step_and_pin(&mut transport, &name, sink);
        }
    });
}

/// The name of `precision` in a case.
fn precision_name(precision: Precision) -> &'static str {
    match precision {
        Precision::Single => "single",
        Precision::Double => "double",
    }
}

/// The CPU's cases and runs: the hash of the storage, and each run's summary by its name.
fn cpu_pins(sink: Sink) -> (u64, Vec<(&'static str, Value)>) {
    for case in cases() {
        cpu_case(&case, sink);
    }
    let summaries = RUNS.map(|run| (run, run_case("cpu", run, sink))).to_vec();
    (storage_hash(), summaries)
}

/// The hash of every cell's storage of set 10 trees at 400 um, porosity 0.15.
fn storage_hash() -> u64 {
    let (problem, flow, field) = set_10_flow_at("trees", 400.0);
    assert_eq!(field.porosity, contracts::Coefficient::Constant(0.15));
    let batch = plan_at(&problem, &flow, &field, &VoxelOptions::default(), DT);
    common::fnv1a(0xcbf2_9ce4_8422_2325, &storage_of(&batch))
}

/// The CUDA cases of `precision` (and in single the trees at 200 um) and the runs on `dev`.
fn gpu_pins(dev: &CudaDevice, precision: Precision, sink: Sink) {
    for case in cases() {
        gpu_case(&case, dev, precision, sink);
    }
    if precision == Precision::Single {
        let case = Case {
            tail: "trees-200",
            mode: "trees",
            um: 200.0,
            recorded: false,
            fields: None,
            options: VoxelOptions::default(),
        };
        gpu_case(&case, dev, precision, sink);
    }
    for run in RUNS {
        run_case(&format!("gpu-{}", precision_name(precision)), run, sink);
    }
}

/// The study of the run `run` in `dir` for `precision`, and the ids of the fields it pins.
fn run_study(dir: &Path, run: &str, precision: &str) -> (PathBuf, Vec<String>) {
    let short = |study: &mut Value| {
        study["time"]["end"] = Value::from(RUN_END);
        study["time"]["outputs"] = json!([0.0, RUN_END]);
        study["voxel"]["precision"] = Value::from(precision);
        study["voxel"].as_object_mut().unwrap().remove("images");
        // The grid of 1000 um has two levels: the shipped MRI level 2 is past its coarsest.
        study["voxel"]["mri"]["level"] = Value::from(1);
    };
    let ids = |study: &Value| -> Vec<String> {
        (study["fields"].as_array().unwrap().iter())
            .map(|f| f["id"].as_str().unwrap().to_string())
            .collect()
    };
    let mut fields = Vec::new();
    let path = match run {
        "ged-cells-1000" | "ged-bile-1000" => {
            let name = match run {
                "ged-cells-1000" => "vessels_10_ged_trees_cells",
                _ => "vessels_10_ged_trees_bile",
            };
            studies::shipped_named_study(dir, name, 1000.0, |study| {
                short(study);
                fields = ids(study);
            })
        }
        "linked-six-1000" => {
            studies::shipped_named_study(dir, "vessels_10_ged_trees_cells", 1000.0, |study| {
                short(study);
                let six = six_fields();
                let added = &six[1..];
                for field in added {
                    let mut field = serde_json::to_value(field).unwrap();
                    // A study refuses a diffusion of 0 (only the transport's API takes it): f4
                    // diffuses 1e-6 um^2/s in the run.
                    if field["diffusion"] == 0.0 {
                        field["diffusion"] = Value::from(1e-6);
                    }
                    study["fields"].as_array_mut().unwrap().push(field);
                }
                let inflow = six_inflow(added, tags("trees"));
                // The shipped study has no `voxel.inflow`; were one there it would be kept.
                let mut table = study["voxel"]["inflow"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                table.extend(inflow.iter().map(|i| serde_json::to_value(i).unwrap()));
                study["voxel"]["inflow"] = Value::Array(table);
                fields = ids(study);
            })
        }
        "spt-lobule" => {
            let source = lobule_study(dir, "spt_batched.study.json", |study| {
                study["time"]["end"] = Value::from(240.0);
                study["time"]["outputs"] = json!([0.0, 240.0]);
            });
            let study = Study::load(&source).unwrap();
            let scene = Scene::load(&study.scene).unwrap();
            let mapped = lobule_voxel_study(&study, &scene, 10.0, None)
                .unwrap()
                .study;
            let mut text = serde_json::to_value(&mapped).unwrap();
            text["voxel"]["precision"] = Value::from(precision);
            // The cells' tolerance single precision can hold, on every device alike.
            text["cells"]["rtol"] = Value::from(1e-4);
            fields = ids(&text);
            let path = dir.join("mapped.study.json");
            std::fs::write(&path, text.to_string()).unwrap();
            path
        }
        run => panic!("no run {run}"),
    };
    (path, fields)
}

/// The level 0 of the image `field` of the store in `out` at its last output.
fn last_level_0(out: &Path, field: &str) -> Vec<f32> {
    let storage = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
    let array = Array::open(storage, &format!("/fields/{field}/0")).unwrap();
    let values: Vec<f32> = array.retrieve_array_subset(&array.subset_all()).unwrap();
    let outputs = array.shape()[0] as usize;
    assert!(outputs >= 2, "{field}: {outputs} outputs");
    let each = values.len() / outputs;
    values[each * (outputs - 1)..].to_vec()
}

/// The run `run_name` on `dev` (`cpu`, `gpu-single` or `gpu-double`): each field's level 0 at the
/// last output, from the store, pinned with 0 steps; returns the run's summary.
fn run_case(dev: &str, run_name: &str, sink: Sink) -> Value {
    let precision = if dev == "gpu-single" {
        "single"
    } else {
        "double"
    };
    let dir = studies::scratch("batch_pins", &format!("{dev}-{run_name}"));
    let (study, fields) = run_study(&dir, run_name, precision);
    let device = match dev {
        "cpu" => DeviceChoice::Cpu,
        _ => DeviceChoice::Cuda,
    };
    let out = dir.join("out");
    run(&study, &out, &RunOptions::new(device, Some(THREADS))).unwrap();
    let case = format!("run-{dev}-{run_name}");
    for field in fields {
        sink(&case, &field, 0, level_hash(&last_level_0(&out, &field)));
    }
    let summary: Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("summary.json")).unwrap()).unwrap();
    // The record's runtimes name the batches in the order of the summary's.
    let root = out.join(RESULT_STORE).join("zarr.json");
    let root: Value = serde_json::from_str(&std::fs::read_to_string(root).unwrap()).unwrap();
    let runtimes = &root["attributes"]["voxstrata"]["provenance"]["runtimes"];
    let fields_of = |batches: &Value| -> Vec<Value> {
        (batches.as_array().unwrap().iter())
            .map(|b| b["fields"].clone())
            .collect()
    };
    assert_eq!(
        fields_of(&runtimes["batches"]),
        fields_of(&summary["transport_batches"]),
        "{case}: the record's batches"
    );
    std::fs::remove_dir_all(&dir).unwrap();
    summary
}

/// Asserts a pin against [`PINS`].
fn check(case: &str, field: &str, steps: u32, hash: u64) {
    assert_eq!(
        hash,
        pin(case, field, steps),
        "{case} {field} after {steps} steps"
    );
}

#[test]
#[ignore = "prints the table of pins to paste into common::fields::PINS"]
fn capture_today_s_pins() {
    let print = &mut |case: &str, field: &str, steps: u32, hash: u64| {
        println!("(\"{case}\", \"{field}\", {steps}, {hash:#018x}),");
    };
    let (storage, _) = cpu_pins(print);
    println!("STORAGE_PIN {storage:#018x}");
    let Some(dev) = cuda_or_skip() else { return };
    let _shared = voxel::testing::device_shared();
    for precision in [Precision::Double, Precision::Single] {
        gpu_pins(&dev, precision, print);
    }
}

#[test]
fn today_s_bits_per_field_are_pinned() {
    assert!(!PINS.is_empty(), "the table of pins is empty");
    let (storage, summaries) = cpu_pins(&mut check);
    assert_eq!(
        storage, STORAGE_PIN,
        "the storage of set 10 trees at 400 um"
    );
    // The runs step their fields in batches, every field's level 0 its pin (above). The linked six
    // fields fall in two batches, the cells' field and the five free ones, the free ones by their
    // diffusion classes.
    let (_, summary) = (summaries.iter())
        .find(|(run, _)| *run == "linked-six-1000")
        .expect("the run of the linked six fields");
    let batches: Vec<(Vec<&str>, &str)> = (summary["transport_batches"].as_array())
        .unwrap_or_else(|| panic!("{summary}"))
        .iter()
        .map(|b| {
            let fields = b["fields"].as_array().unwrap().iter();
            let fields = fields.map(|f| f.as_str().unwrap()).collect();
            (fields, b["coupling"].as_str().unwrap())
        })
        .collect();
    assert_eq!(
        batches,
        [
            (vec!["ged"], "cells"),
            (vec!["f1", "f2", "f3", "f4", "f5"], "free")
        ],
        "{summary}"
    );
}

#[test]
fn batched_lanes_equal_their_pins_on_the_cpu() {
    // The six fields and the still ones in both modes and on the draining chain (the chain of
    // the one-chain order, whose lanes take their own loop),
    // batched as six lanes and as f0 and f2 (one diffusion class): every lane's bits are its
    // field's alone, after each of the steps pinned.
    let batched = ["f0", "f1", "f2", "f3", "f4", "f5"];
    for case in cases().into_iter().filter(|case| case.fields.is_some()) {
        let (problem, flow, _) = flow_of(&case);
        let fields = case.fields.as_ref().unwrap();
        let name = format!("cpu-{}", case.tail);
        for ids in [&batched[..], &["f0", "f2"][..]] {
            let specs = batch_order(fields, ids);
            let (phase, lanes) = batch_at(&problem, &flow, &specs, &case.options, DT);
            let mut transport = Transport::new(phase, lanes, THREADS).unwrap();
            assert_eq!(transport.lanes(), ids.len());
            for n in STEPS {
                transport.advance(f64::from(n) * DT).unwrap();
                for k in 0..transport.lanes() {
                    let hash = pin_hash(
                        &transport.state(k).unwrap(),
                        None,
                        &transport.boundary(k).unwrap(),
                    );
                    let field = transport.field(k);
                    assert_eq!(
                        hash,
                        pin(&name, field, n),
                        "{name} {field} as lane {k} of {ids:?} after {n} steps"
                    );
                }
            }
        }
    }
}

/// The six fields of `case` and their clones `g0` to `g5` (each `f<k>` under another id, with the
/// same inflows), and the options holding the clones' inflows beside the case's.
fn with_clones(case: &Case) -> (Vec<FieldSpec>, VoxelOptions) {
    let mut fields = case.fields.clone().unwrap();
    let mut options = case.options.clone();
    for k in 0..6 {
        let mut clone = fields[k].clone();
        clone.id = format!("g{k}");
        for tag in tags(case.mode) {
            options.inflow.push(Inflow {
                tag: tag.into(),
                field: clone.id.clone(),
                points: bolus(k),
            });
        }
        fields.push(clone);
    }
    (fields, options)
}

/// The widths of the batches of [`assert_widths_keep_their_pins`]: three lanes (a chunk of 4
/// with a lane of padding), nine (a chunk of 8 and one of 1) and twelve (8 and 4), the clones
/// `g<k>` of the six fields beside them. Their ids are in their batch's lane order whether the
/// fields diffuse or not, and the busy class of `f0` and `f2` (the bolus from time 0 and the
/// initial 0.1 mM) comes last: it fills the second chunk of twelve and the lane of nine's second
/// chunk, so a sweep that skipped a later chunk would leave the pinned values of a busy field.
const WIDTHS: [&[&str]; 3] = [
    &["f0", "f1", "f3"],
    &["f3", "g3", "f5", "g5", "f4", "g4", "f1", "g1", "f0"],
    &[
        "f3", "g3", "f5", "g5", "f4", "g4", "f1", "g1", "f0", "f2", "g0", "g2",
    ],
];

/// Every batch of [`WIDTHS`] of each of `cases` (cases of the six fields) on the CPU after each of
/// `steps` steps: each lane its field's pin, a clone's its original's.
fn assert_widths_keep_their_pins(cases: &[Case], steps: &[u32]) {
    for case in cases {
        let (problem, flow, _) = flow_of(case);
        let (fields, options) = with_clones(case);
        let name = format!("cpu-{}", case.tail);
        for ids in WIDTHS {
            let specs = batch_order(&fields, ids);
            let ordered: Vec<&str> = specs.iter().map(|f| f.id.as_str()).collect();
            assert_eq!(ordered, ids, "{name}: the ids in their lane order");
            let (phase, lanes) = batch_at(&problem, &flow, &specs, &options, DT);
            let mut transport = Transport::new(phase, lanes, THREADS).unwrap();
            assert_eq!(transport.lanes(), ids.len());
            for &n in steps {
                transport.advance(f64::from(n) * DT).unwrap();
                for k in 0..transport.lanes() {
                    let hash = pin_hash(
                        &transport.state(k).unwrap(),
                        None,
                        &transport.boundary(k).unwrap(),
                    );
                    let (field, pinned) =
                        (transport.field(k), transport.field(k).replace('g', "f"));
                    assert_eq!(
                        hash,
                        pin(&name, &pinned, n),
                        "{name} {field} as lane {k} of {} lanes after {n} steps",
                        ids.len()
                    );
                }
            }
        }
    }
}

#[test]
fn batches_of_any_width_and_of_several_chunks_equal_their_pins_on_the_cpu() {
    // The sweep takes a batch's lanes in chunks of 1, 2, 4 or 8: the widths of WIDTHS in both
    // modes and on the draining chain, after 3, 20 and 80 steps (by 80 steps every field's bolus
    // has entered).
    let cases: Vec<Case> = (cases().into_iter())
        .filter(|case| case.fields.is_some())
        .collect();
    assert_widths_keep_their_pins(&cases, &STEPS);
}

#[test]
fn batches_of_any_width_on_one_mode_equal_their_pins_on_the_cpu() {
    // The fast tier's twin of the test above: the six fields of the trees at 400 um, after 3 and
    // 20 steps.
    let case = (cases().into_iter())
        .find(|case| case.tail == "six-trees-400")
        .expect("the six fields of the trees");
    assert_widths_keep_their_pins(&[case], &[3, 20]);
}

#[test]
fn cuda_today_s_bits_per_field_are_pinned() {
    let Some(dev) = cuda_or_skip() else { return };
    let _shared = voxel::testing::device_shared();
    for precision in [Precision::Double, Precision::Single] {
        gpu_pins(&dev, precision, &mut check);
    }
}
