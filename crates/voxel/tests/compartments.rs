//! The vessel trees as compartment equations beside the sweep (`voxel.trees: "compartments"`)
//! on the shipped trees of set 10: the books, a constant, the lanes and the sweep it stands for.

mod common;

use std::path::Path;
use std::sync::Arc;

use common::studies::{scratch, shipped_named_study};
use common::transport::{batch_at, cpu_transport, field, set_10_flow_on};
use contracts::{FieldSpec, VoxelOptions};
use serde_json::{Value, json};
use voxel::run::{DeviceChoice, RunOptions, run};
use voxel::store::RESULT_STORE;
use voxel::testing::{transport_with_compartments, transport_with_compartments_in};
use voxel::transport::Transport;
use voxel::transport::batch::Lanes;
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;

/// The threads of these tests.
const THREADS: usize = 4;

/// The inflow tags of the blood's trees.
const INFLOWS: [&str; 2] = ["A_root", "P_root"];

/// The transports of `fields` through set 10's trees at 1000 um at the step `dt` s: the sweep
/// over every piece, and the trees as compartments.
fn both(fields: &[&FieldSpec], dt: f64) -> (Transport, Transport, usize) {
    let (mut problem, mut flow, _) = set_10_flow_on("trees", 1000.0, THREADS);
    let options = VoxelOptions::default();
    let sweep = cpu_transport(batch_at(&problem, &flow, fields, &options, dt), THREADS).unwrap();
    let lanes = Lanes::of(&problem, fields, &options, dt).unwrap();
    let nodes = problem.graph.nodes.len();
    let before = (problem.graph.clone(), flow.edge_flow.clone());
    let apart = transport_with_compartments(&mut problem, &mut flow, lanes, THREADS).unwrap();
    assert_eq!(
        (problem.graph, flow.edge_flow),
        before,
        "the problem is as before"
    );
    (sweep, apart, nodes)
}

/// `amount(t) - start - inflow + outflow - continuity` of lane `k` over `start + inflow`.
fn balance(transport: &Transport, k: usize, start: f64) -> f64 {
    let amounts = transport.amounts(k).unwrap();
    let totals = transport.boundary(k).unwrap();
    let inflow: f64 = totals.inflow.iter().sum();
    let outflow: f64 = totals.outflow.iter().sum();
    let amount = amounts.tissue + amounts.lumen;
    (amount - start - inflow + outflow - totals.continuity) / (start + inflow)
}

fn amount(transport: &Transport, k: usize) -> f64 {
    let amounts = transport.amounts(k).unwrap();
    amounts.tissue + amounts.lumen
}

#[test]
fn the_compartments_show_the_whole_graph_and_close_the_balance() {
    let ged = field(0.0, true, &INFLOWS, 0.5);
    let (mut sweep, mut apart, nodes) = both(&[&ged], 0.25);
    // the readers are those of the whole graph: a value per piece, a boundary per root
    assert_eq!(apart.nodes(0).unwrap().len(), nodes);
    assert!(
        apart.cells() < sweep.cells(),
        "the sweep holds the terminals' pieces alone"
    );
    let tags =
        |t: &Transport| -> Vec<String> { t.boundaries(0).iter().map(|b| b.tag.clone()).collect() };
    assert_eq!(tags(&apart), tags(&sweep));
    assert_eq!(tags(&apart), ["A_root", "P_root", "V_root"]);

    let mut worst: f64 = 0.0;
    for t in [1.0, 5.0, 20.0, 60.0] {
        sweep.advance(t).unwrap();
        apart.advance(t).unwrap();
        worst = worst.max(balance(&apart, 0, 0.0).abs());
        let nodes = apart.nodes(0).unwrap();
        assert!(
            nodes.iter().all(|&u| (0.0..=0.5 + 1e-6).contains(&u)),
            "within the inflow"
        );
    }
    assert!(worst < 1e-13, "the balance closes: {worst:e}");
    let continuity = apart.boundary(0).unwrap().continuity.abs();
    assert!(
        continuity < 1e-6 * amount(&apart, 0),
        "little is booked as continuity"
    );

    // what entered is the roots' flow times the inflow, as the sweep's
    let (of_sweep, of_apart) = (sweep.boundary(0).unwrap(), apart.boundary(0).unwrap());
    for r in 0..2 {
        let (a, b) = (of_apart.inflow[r], of_sweep.inflow[r]);
        assert!((a - b).abs() < 1e-12 * b, "root {r}: {a} against {b}");
        assert_eq!(of_apart.outflow[r], 0.0);
    }
    assert_eq!(of_apart.inflow[2], 0.0);
    // after a minute the outflow and the amounts are the sweep's within the coarser trees
    let close = |a: f64, b: f64, rel: f64, what: &str| {
        eprintln!(
            "{what}: compartments {a:e}, sweep {b:e}, {:+.2e}",
            a / b - 1.0
        );
        assert!((a - b).abs() < rel * b, "{what}: {a} against {b}");
    };
    close(
        of_apart.outflow[2],
        of_sweep.outflow[2],
        1e-3,
        "venous outflow",
    );
    close(amount(&apart, 0), amount(&sweep, 0), 1e-3, "amount");
    let lumen = |t: &Transport| t.amounts(0).unwrap().lumen;
    close(lumen(&apart), lumen(&sweep), 1e-3, "amount in the lumen");
}

#[test]
fn the_compartments_keep_a_constant() {
    // everything at the inflow's concentration stays there
    let ged = field(0.5, true, &INFLOWS, 0.5);
    let (_, mut apart, _) = both(&[&ged], 0.25);
    let start = amount(&apart, 0);
    apart.advance(10.0).unwrap();
    let nodes = apart.nodes(0).unwrap();
    let worst = nodes.iter().fold(0f32, |w, u| w.max((u - 0.5).abs()));
    assert!(worst < 1e-6, "the pieces stay at 0.5 mM: {worst:e}");
    let tissue = apart.tissue(0).unwrap();
    let worst = (tissue.iter().filter(|u| u.is_finite())).fold(0f32, |w, u| w.max((u - 0.5).abs()));
    assert!(worst < 1e-5, "the tissue stays at 0.5 mM: {worst:e}");
    assert!(balance(&apart, 0, start).abs() < 1e-13);
    assert!((amount(&apart, 0) - start).abs() < 1e-7 * start);
}

#[test]
fn the_lanes_of_a_batch_do_not_see_each_other() {
    let ged = field(0.0, true, &INFLOWS, 0.5);
    let mut double = field(0.0, true, &INFLOWS, 1.0);
    double.id = "double".into();
    let (_, mut one, _) = both(&[&ged], 0.5);
    let (_, mut two, _) = both(&[&ged, &double], 0.5);
    one.advance(20.0).unwrap();
    two.advance(20.0).unwrap();
    let (alone, first, second) = (
        one.nodes(0).unwrap(),
        two.nodes(0).unwrap(),
        two.nodes(1).unwrap(),
    );
    assert_eq!(alone, first, "a lane beside another is the lane alone");
    for (a, b) in first.iter().zip(&second) {
        assert!(
            (2.0 * a - b).abs() <= 1e-6 * b.max(1e-3),
            "twice the inflow: {a}, {b}"
        );
    }
    let (a, b) = (two.boundary(0).unwrap(), two.boundary(1).unwrap());
    assert!((2.0 * a.outflow[2] - b.outflow[2]).abs() < 1e-12 * b.outflow[2]);
    assert!(balance(&two, 1, 0.0).abs() < 1e-13);
}

#[test]
fn the_same_bits_on_one_thread_and_on_four() {
    let ged = field(0.0, true, &INFLOWS, 0.5);
    let run = |threads: usize| {
        let (mut problem, mut flow, _) = set_10_flow_on("trees", 1000.0, THREADS);
        let lanes = Lanes::of(&problem, &[&ged], &VoxelOptions::default(), 0.25).unwrap();
        let mut transport =
            transport_with_compartments(&mut problem, &mut flow, lanes, threads).unwrap();
        transport.advance(5.0).unwrap();
        let totals = transport.boundary(0).unwrap();
        (
            transport.nodes(0).unwrap(),
            transport.state(0).unwrap(),
            totals.outflow,
        )
    };
    assert_eq!(run(1), run(4));
}

#[test]
fn two_batches_side_by_side_in_one_pool_give_the_bits_of_one_after_the_other() {
    // The batches of a run share its pool. A run steps them one after the other (side by side
    // they were no faster on the CPU, docs/methods/voxel/transport.md), but nothing in a batch
    // needs it: a step reads and writes its own transport alone, so two batches which advance
    // in the pool at once have the bits of the batches one after the other.
    let ged = field(0.0, true, &INFLOWS, 0.5);
    let mut icg = field(0.0, true, &INFLOWS, 0.02);
    icg.id = "icg".into();
    let pool = Arc::new(
        rayon::ThreadPoolBuilder::new()
            .num_threads(THREADS)
            .build()
            .unwrap(),
    );
    let batch = |fields: &[&FieldSpec]| {
        let (mut problem, mut flow, _) = set_10_flow_on("trees", 1000.0, THREADS);
        let lanes = Lanes::of(&problem, fields, &VoxelOptions::default(), 0.25).unwrap();
        transport_with_compartments_in(&mut problem, &mut flow, lanes, &pool).unwrap()
    };
    let bits = |transport: &Transport| {
        (0..transport.lanes())
            .map(|k| {
                let totals = transport.boundary(k).unwrap();
                (
                    transport.nodes(k).unwrap(),
                    transport.state(k).unwrap(),
                    (totals.inflow, totals.outflow, totals.continuity),
                )
            })
            .collect::<Vec<_>>()
    };
    let pair = || (batch(&[&ged, &icg]), batch(&[&icg]));
    let (mut a, mut b) = pair();
    pool.install(|| {
        a.advance(5.0).unwrap();
        b.advance(5.0).unwrap();
    });
    let (mut c, mut d) = pair();
    pool.install(|| {
        let (c, d) = rayon::join(|| c.advance(5.0), || d.advance(5.0));
        c.and(d).unwrap();
    });
    assert_eq!(bits(&a), bits(&c));
    assert_eq!(bits(&b), bits(&d));
}

/// The total `name` of the store in `out`.
fn total(out: &Path, name: &str) -> Vec<f64> {
    let storage = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
    let array = Array::open(storage, &format!("/totals/{name}"))
        .unwrap_or_else(|e| panic!("the total {name}: {e}"));
    array.retrieve_array_subset(&array.subset_all()).unwrap()
}

/// The shipped study `name` at 1000 um over its first 20 s, in double.
fn first_20_s(dir: &Path, name: &str, change: impl FnOnce(&mut Value)) -> std::path::PathBuf {
    shipped_named_study(dir, name, 1000.0, |study| {
        study["time"]["end"] = json!(20.0);
        study["time"]["outputs"] = json!([0.0, 10.0, 20.0]);
        study["voxel"]["precision"] = json!("double");
        study["voxel"]["curve_dt"] = json!(5.0);
        study["voxel"].as_object_mut().unwrap().remove("mri");
        change(study);
    })
}

#[test]
fn the_shipped_studies_run_with_compartments_and_close_their_balance() {
    let dir = scratch("compartments", "runs");
    let options = RunOptions::new(DeviceChoice::Cpu, Some(THREADS));
    let worst = |out: &Path, field: &str| {
        (total(out, &format!("{field}.residual")).iter()).fold(0.0, |m: f64, r| m.max(r.abs()))
    };

    // gadoxetate with its liver model: the compartments beside the sweep of every piece
    let name = "vessels_10_ged_trees_cells_compartments";
    let study = first_20_s(&dir, name, |_| ());
    let apart = dir.join("ged-compartments");
    let summary = run(&study, &apart, &options).unwrap();
    let study = first_20_s(&dir, name, |study| {
        study["voxel"]["trees"] = json!("sweep");
    });
    let sweep = dir.join("ged-sweep");
    let of_sweep = run(&study, &sweep, &options).unwrap();
    assert_eq!(summary.perfusion.nodes, of_sweep.perfusion.nodes);
    for out in [&apart, &sweep] {
        let residual = worst(out, "ged");
        assert!(residual <= 1e-12, "{}: {residual:e}", out.display());
    }
    for name in ["ged.inflow.A_root", "ged.inflow.P_root"] {
        let (a, b) = (total(&apart, name), total(&sweep, name));
        for (a, b) in a.iter().zip(&b) {
            assert!((a - b).abs() <= 1e-12 * b, "{name}: {a} against {b}");
        }
    }
    for (name, rel) in [
        ("ged.amount.blood", 0.02),
        ("ged.amount.lumen", 0.02),
        ("ged.amount.cells", 0.05),
        ("ged.outflow.V_root", 0.05),
    ] {
        let (a, b) = (total(&apart, name), total(&sweep, name));
        let (a, b) = (*a.last().unwrap(), *b.last().unwrap());
        eprintln!(
            "{name} at 20 s: compartments {a:e}, sweep {b:e}, {:+.2e}",
            a / b - 1.0
        );
        assert!(
            b > 0.0 && (a - b).abs() < rel * b,
            "{name}: {a} against {b}"
        );
    }

    // gadoxetate and an ICG bolus through the same trees, their two liver models the members of
    // one top model, each excreted into the bile
    let study = first_20_s(&dir, "vessels_10_ged_icg_trees_cells", |_| ());
    let out = dir.join("ged-icg");
    let summary = run(&study, &out, &options).unwrap();
    let links = &summary.cells.as_ref().unwrap().links;
    let linked: Vec<&str> = links.iter().map(|l| l.species.as_str()).collect();
    assert_eq!(linked, ["Cpl_ged", "Cpl_icg", "Cbile_ged", "Cbile_icg"]);
    for field in ["ged", "icg"] {
        let residual = worst(&out, field);
        assert!(residual <= 1e-12, "{field}: {residual:e}");
        let bile = total(&out, &format!("{field}_bile.amount.bile"));
        assert!(*bile.last().unwrap() > 0.0, "{field} reaches the bile");
    }
    for state in ["Cis_ged", "Cic_ged", "Cis_icg", "Cic_icg"] {
        let amounts = total(&out, &format!("cells.{state}.amount"));
        assert!(
            amounts.iter().all(|a| a.is_finite() && *a >= 0.0),
            "{state}: {amounts:?}"
        );
        assert!(
            *amounts.last().unwrap() > 0.0,
            "{state} takes up its substance"
        );
    }
    for field in ["ged", "icg"] {
        let left = total(&out, &format!("{field}.outflow.V_root"));
        assert!(*left.last().unwrap() > 0.0, "{field} leaves by the vein");
    }
    // the phases of the top model do not fill the voxel: the hepatocytes are the model's 78 %
    // beside the plasma's 5.8 %, not the rest beside the blood and the bile
    let volume = |compartment: &str| {
        let amount = total(&out, &format!("region.all.ged.amount.{compartment}"));
        let mean = total(&out, &format!("region.all.ged.mean.{compartment}"));
        amount.last().unwrap() / mean.last().unwrap()
    };
    let ratio = volume("cells") / volume("blood");
    assert!((ratio - 0.78 / 0.058).abs() < 1e-9 * ratio, "{ratio}");
}

#[test]
fn hepatocytes_beyond_the_rest_of_the_tissue_are_refused() {
    let dir = scratch("compartments", "shares");
    let model =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/models/ged_icg_liver.xml");
    let text = std::fs::read_to_string(model).unwrap();
    let share = "<cn sbml:units=\"litre\"> 0.78 </cn>";
    assert_eq!(text.matches(share).count(), 1);
    let larger = dir.join("larger.xml");
    std::fs::write(
        &larger,
        text.replace(share, "<cn sbml:units=\"litre\"> 0.95 </cn>"),
    )
    .unwrap();
    let options = RunOptions::new(DeviceChoice::Cpu, Some(THREADS));
    let study = first_20_s(&dir, "vessels_10_ged_icg_trees_cells", |study| {
        study["cells"]["model"] = json!(larger.display().to_string());
    });
    let error = run(&study, &dir.join("out"), &options)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("initial share of 'Vcell' is 0.95") && error.contains("leave 0.938"),
        "{error}"
    );
    // the blood's share stays the transport's
    let study = first_20_s(&dir, "vessels_10_ged_icg_trees_cells", |study| {
        for field in study["fields"].as_array_mut().unwrap() {
            if field.get("phase").is_none() {
                field["porosity"] = json!(0.1);
            }
        }
    });
    let error = run(&study, &dir.join("out"), &options)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("initial share of 'Vplasma' is 0.058"),
        "{error}"
    );
}

#[test]
fn compartments_run_on_the_cpu_alone() {
    let dir = scratch("compartments", "cuda");
    let study = first_20_s(&dir, "vessels_10_ged_trees_cells_compartments", |_| ());
    let options = RunOptions::new(DeviceChoice::Cuda, Some(THREADS));
    let error = run(&study, &dir.join("out"), &options)
        .unwrap_err()
        .to_string();
    assert!(error.contains("require the CPU"), "{error}");
}
