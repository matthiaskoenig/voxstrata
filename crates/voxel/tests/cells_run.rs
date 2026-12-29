//! A voxel run with cells on the CPU ([`voxel::run::run`]): the gadoxetate cell model of the
//! study of set 10 in every tissue voxel, coupled to the transport by Strang splitting. The
//! balance of blood, lumen and cells closes; an output time inside a split step ends it; the
//! splitting's error falls with the square of the split step; and a failed cell model leaves no
//! store.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use contracts::{Phase, Precision, Scene, Study, VoxelCellLink, VoxelSummary, check_voxels};
use serde_json::{Value, json};
use voxel::VoxelError;
use voxel::run::{DeviceChoice, RunOptions, SUMMARY_FILE, run, run_with};
use voxel::store::RESULT_STORE;
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;

use common::bile::bile_study;
use common::cells::{
    bolus, cells_section, cubic, decay_study, gadoxetate, spt_study, study_cells, two_links,
};
use common::studies::{scratch, shipped_named_study, shipped_study};

/// The threads of the runs.
const THREADS: usize = 4;

/// The edge of a voxel in um.
const VOXEL_UM: f64 = 1000.0;

/// An empty directory for the test `name`.
fn dir(name: &str) -> PathBuf {
    scratch("cells_run", name)
}

/// The shipped study of set 10 in `mode` at 1000 um with the cells of the study of the finite
/// elements, the bolus, the step `dt` s, the split step `split_step` s, the output times
/// `outputs` (to `time.end`, the last) and the curve step `curve_dt` s, in double precision,
/// written into `dir`.
fn cells_study(
    dir: &Path,
    mode: &str,
    dt: f64,
    split_step: f64,
    outputs: &[f64],
    curve_dt: f64,
) -> PathBuf {
    shipped_study(dir, mode, VOXEL_UM, |study| {
        let mut cells = cells_section();
        cells["split_step"] = Value::from(split_step);
        study["cells"] = cells;
        study["time"]["dt"] = Value::from(dt);
        study["time"]["end"] = Value::from(*outputs.last().unwrap());
        study["time"]["outputs"] = Value::from(outputs);
        study["voxel"] = json!({
            "precision": "double",
            "inflow": bolus(mode),
            "curve_dt": curve_dt,
        });
    })
}

/// The total `name` of the store in `out`.
fn total(out: &Path, name: &str) -> Vec<f64> {
    let storage = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
    let array = Array::open(storage, &format!("/totals/{name}")).unwrap();
    array.retrieve_array_subset(&array.subset_all()).unwrap()
}

/// The ids of the species states the cells store, whose amounts the totals hold as
/// `cells.<state>.amount`.
fn species_states() -> Vec<String> {
    let (model, _) = gadoxetate();
    (model.stored.iter())
        .filter(|&&k| model.species[k])
        .map(|&k| model.source.state_ids[k].clone())
        .collect()
}

/// The largest balance residual in magnitude of the field `ged` of the store in `out`.
fn worst_residual(out: &Path) -> f64 {
    (total(out, "ged.residual").iter()).fold(0.0, |m: f64, r| m.max(r.abs()))
}

#[test]
fn a_coupled_run_closes_its_balance_to_1e_12() {
    // The bolus over 60 s, a split step of 5 s: the agent enters the cells, the balance of the
    // blood, the lumen and the cells closes at every curve time, and every species amount in the
    // cells is finite and not negative.
    let dir = dir("balance");
    let species = species_states();
    assert!(!species.is_empty());
    for mode in ["beads", "trees"] {
        let study = cells_study(&dir, mode, 0.25, 5.0, &[0.0, 20.0, 60.0], 5.0);
        let out = dir.join(mode);
        let summary = run(
            &study,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
        )
        .unwrap();
        let worst = worst_residual(&out);
        eprintln!("{mode}: the worst residual {worst:.3e}");
        assert!(worst <= 1e-12, "{mode}: {worst}");
        assert_eq!(summary.transport[0].residual, worst, "{mode}");
        let cells = total(&out, "ged.amount.cells");
        assert_eq!(cells.len(), total(&out, "time").len(), "{mode}");
        assert_eq!(cells[0], 0.0, "{mode}: no agent at time 0");
        assert!(*cells.last().unwrap() > 0.0, "{mode}: {cells:?}");
        for state in &species {
            let amounts = total(&out, &format!("cells.{state}.amount"));
            assert!(
                amounts.iter().all(|a| a.is_finite() && *a >= 0.0),
                "{mode}: {state} {amounts:?}"
            );
        }
        let summary_cells = summary.cells.as_ref().expect("the summary has the cells");
        assert_eq!(summary_cells.split_steps, 12, "{mode}");
        assert_eq!(
            summary_cells.links,
            [VoxelCellLink {
                field: "ged".into(),
                species: "ged_ext".into(),
                phase: Phase::Blood,
                closes: true,
            }],
            "{mode}"
        );
        assert!(summary_cells.steps_accepted > 0, "{mode}");
        assert!(summary.phases.cells > 0.0, "{mode}");
    }
}

#[test]
fn agent_in_the_cells_at_time_0_counts_in_the_balance() {
    // The hepatocytes hold 0.2 mM of the agent at time 0 and the blood none, nothing flows in:
    // the amount in the cells at time 0 is part of the balance's start, which closes while the
    // cells give agent to the blood.
    let dir = dir("cells-at-time-0");
    let (spec, study_dir) = study_cells();
    let sbml = std::fs::read_to_string(study_dir.join(&spec.model)).unwrap();
    let liver = r#"id="ged" name="Gd-EOB-DTPA (liver)" compartment="Vli" initialConcentration="0""#;
    assert_eq!(sbml.matches(liver).count(), 1);
    let model = dir.join("loaded.xml");
    std::fs::write(
        &model,
        sbml.replace(liver, &liver.replace("=\"0\"", "=\"0.2\"")),
    )
    .unwrap();
    let study = shipped_study(&dir, "beads", VOXEL_UM, |study| {
        let mut cells = cells_section();
        cells["model"] = Value::from(model.display().to_string());
        study["cells"] = cells;
        study["fields"][0]["boundaries"] = json!([
            {"tag": "A_terminal", "dirichlet": 0.0},
            {"tag": "P_terminal", "dirichlet": 0.0}
        ]);
        study["time"]["end"] = Value::from(20.0);
        study["time"]["outputs"] = json!([0.0, 20.0]);
        study["voxel"] = json!({"precision": "double", "curve_dt": 5.0});
    });
    let out = dir.join("out");
    run(
        &study,
        &out,
        &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
    )
    .unwrap();
    let cells = total(&out, "ged.amount.cells");
    let blood = total(&out, "ged.amount.blood");
    assert!(cells[0] > 0.0 && blood[0] == 0.0, "{cells:?} {blood:?}");
    assert!(
        blood[4] > 0.0,
        "the cells gave no agent to the blood: {blood:?}"
    );
    let worst = worst_residual(&out);
    eprintln!("the worst residual {worst:.3e}, the cells {cells:?}, the blood {blood:?}");
    assert!(worst <= 1e-12, "{worst}");
}

/// The steps of the transport's rest rule from `t0` s to `t1` s at the step `dt` s
/// ([`voxel::transport::Transport::advance`]): whole steps, then a rest of at most a step in one
/// step and a rest of one to two steps in two.
fn rest_rule_steps(t0: f64, t1: f64, dt: f64) -> u64 {
    let mut steps = 0;
    let mut k = 0u64;
    loop {
        let rest = t1 - (t0 + k as f64 * dt);
        if rest <= 0.0 {
            return steps;
        }
        if rest <= dt * (1.0 + 1e-9) {
            return steps + 1;
        }
        if rest < 2.0 * dt {
            return steps + 2;
        }
        steps += 1;
        k += 1;
    }
}

#[test]
fn outputs_inside_a_split_step_end_it() {
    // Output times at 0.3 s and 1.7 s inside the first split step of 5 s, at a step of 0.25 s:
    // each ends its split step, whose halves advance by the transport's rest rule (no sliver,
    // no step above the step), the cells run over the shortened split steps, and the balance
    // closes. The split steps and the transport's steps the test counts from the stops.
    let dir = dir("outputs-inside");
    let (dt, split_step, outputs) = (0.25, 5.0, [0.0, 0.3, 1.7, 5.0]);
    let study = cells_study(&dir, "beads", dt, split_step, &outputs, 5.0);
    let out = dir.join("out");
    let summary = run(
        &study,
        &out,
        &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
    )
    .unwrap();
    assert_eq!(total(&out, "time"), outputs);
    let (mut split_steps, mut steps) = (0u64, 0u64);
    for stop in outputs.windows(2) {
        // Split steps at the multiples of the split step from time 0, the stop ending the last.
        let (mut t, to) = (stop[0], stop[1]);
        while t < to {
            let next = ((t / split_step + 1e-9).floor() + 1.0) * split_step;
            let end = if next >= to - 1e-9 * split_step {
                to
            } else {
                next
            };
            let half = t + 0.5 * (end - t);
            steps += rest_rule_steps(t, half, dt) + rest_rule_steps(half, end, dt);
            split_steps += 1;
            t = end;
        }
    }
    let batch = &summary.transport_batches[summary.transport[0].batch as usize];
    assert_eq!((batch.dt, batch.steps), (dt, steps));
    let cells = summary.cells.as_ref().expect("the summary has the cells");
    assert_eq!((split_steps, cells.split_steps), (3, 3));
    let worst = worst_residual(&out);
    eprintln!("the worst residual {worst:.3e}, {steps} steps");
    assert!(worst <= 1e-12, "{worst}");
    assert_eq!(summary.transport[0].residual, worst);
    assert!(*total(&out, "ged.amount.cells").last().unwrap() > 0.0);
}

#[test]
fn the_split_error_falls_with_the_split_step() {
    // Strang splitting is of second order: the amount in the cells at 20 s at the split steps 2,
    // 1, 0.5 and 0.25 s of a bolus rising over 2 s, the differences of successive ones `d(S) =
    // A(S) - A(S / 2)` fall by at least 2.8 per halving of the split step (log2 >= 1.5; Lie
    // splitting, the cells after the whole step of the transport, gives 1). The differences
    // need no reference run, whose own error would bias the finest pair. At a step of 0.125 s
    // every half of a split step is whole steps of the transport, the same steps at every split
    // step; the output times cut no split step.
    let dir = dir("strang-order");
    let cells_at_end = |split_step: f64| {
        let study = cells_study(&dir, "trees", 0.125, split_step, &[0.0, 20.0], 20.0);
        // The bolus rising over its first 2 s: its jump at time 0 lowers the order at the
        // coarsest split step (log2 1.36 there, measured).
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&study).unwrap()).unwrap();
        for table in doc["voxel"]["inflow"].as_array_mut().unwrap() {
            table["points"] = json!([[0.0, 0.0], [2.0, 0.5], [20.0, 0.5], [21.0, 0.0]]);
        }
        std::fs::write(&study, doc.to_string()).unwrap();
        let out = dir.join(format!("split-{split_step}"));
        let summary = run(
            &study,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
        )
        .unwrap();
        assert_eq!(summary.transport_batches[0].steps, 160);
        let worst = worst_residual(&out);
        assert!(worst <= 1e-12, "split step {split_step}: {worst}");
        *total(&out, "ged.amount.cells").last().unwrap()
    };
    let amounts: Vec<f64> = [2.0, 1.0, 0.5, 0.25].map(cells_at_end).into();
    let differences: Vec<f64> = amounts.windows(2).map(|a| a[0] - a[1]).collect();
    // Signed: a difference changing sign gives no order (NaN), which fails.
    let orders: Vec<f64> = (differences.windows(2))
        .map(|d| (d[0] / d[1]).log2())
        .collect();
    eprintln!("amounts {amounts:?}, differences {differences:?}, log2 {orders:.3?}");
    for order in &orders {
        assert!(
            *order >= 1.5,
            "differences {differences:?}, log2 {orders:?}"
        );
    }
}

#[test]
fn the_cells_leave_the_other_fields_alone() {
    // A second field beside the one the cells take up: its totals with the cells are bitwise
    // those of the run without them, since it advances from stop to stop as without cells and
    // never to the ends of the split steps between them. Curve times every two split steps (10
    // s) and an output time at 12.1 s, off the grid of the transport's step: from 12.1 s an
    // end of a split step at 15 s would shorten a step of the transport there.
    let dir = dir("other-field");
    let two_fields = |cells: bool| {
        let mut study = cells_study(&dir, "beads", 0.25, 5.0, &[0.0, 12.1, 20.0], 10.0);
        let mut doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&study).unwrap()).unwrap();
        let mut other = doc["fields"][0].clone();
        other["id"] = Value::from("other");
        doc["fields"].as_array_mut().unwrap().push(other);
        let mut inflow = doc["voxel"]["inflow"].as_array().unwrap().clone();
        for table in inflow.clone() {
            let mut table = table.clone();
            table["field"] = Value::from("other");
            inflow.push(table);
        }
        doc["voxel"]["inflow"] = Value::from(inflow);
        if !cells {
            doc.as_object_mut().unwrap().remove("cells");
        }
        let name = if cells { "with-cells" } else { "without-cells" };
        study.set_file_name(format!("{name}.study.json"));
        std::fs::write(&study, doc.to_string()).unwrap();
        let out = dir.join(name);
        let summary = run(
            &study,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
        )
        .unwrap();
        (summary, out)
    };
    let (with, with_out) = two_fields(true);
    let (without, without_out) = two_fields(false);
    // The free field's batch: of its own with the cells, beside the other field without them.
    let steps_of = |summary: &VoxelSummary| {
        summary.transport_batches[summary.transport[1].batch as usize].steps
    };
    assert_eq!(steps_of(&with), steps_of(&without));
    assert_eq!(with.transport[1].residual, without.transport[1].residual);
    // beads: no lumen in the transport, no amount in it
    let mut names = vec!["amount.blood", "continuity", "residual"]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
    for tag in ["A_terminal", "P_terminal", "V_terminal"] {
        names.push(format!("inflow.{tag}"));
        names.push(format!("outflow.{tag}"));
    }
    for name in names {
        let bits = |out: &Path| -> Vec<u64> {
            (total(out, &format!("other.{name}")).iter())
                .map(|v| v.to_bits())
                .collect()
        };
        assert_eq!(bits(&with_out), bits(&without_out), "other.{name}");
    }
    // The field the cells take up does change.
    let blood = |out: &Path| total(out, "ged.amount.blood");
    assert_ne!(blood(&with_out), blood(&without_out));
}

#[test]
fn a_failed_cell_model_leaves_no_store() {
    // A cell model whose state grows without bound within a split step in every voxel: the run
    // fails with the error of the cell step after it has created its store, and leaves neither
    // the store nor a summary behind.
    let dir = dir("failed-model");
    let model = dir.join("cubic.xml");
    std::fs::write(&model, cubic(1e6)).unwrap();
    let study = shipped_study(&dir, "beads", VOXEL_UM, |study| {
        study["cells"] = json!({
            "model": model.display().to_string(),
            "time_unit_s": 60.0,
            "species": [{"species": "S", "field": "ged"}],
            "volumes": {"blood": "Vb", "cells": "Vc"},
            "parameters": [],
            "split_step": 5.0,
        });
        study["time"]["end"] = Value::from(5.0);
        study["time"]["outputs"] = json!([0.0, 5.0]);
        study["voxel"] = json!({"precision": "double", "curve_dt": 5.0});
    });
    let out = dir.join("out");
    let created = AtomicBool::new(false);
    let error = run_with(
        &study,
        &out,
        &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
        |store| {
            created.store(store.is_dir(), Ordering::Relaxed);
        },
    )
    .unwrap_err();
    eprintln!("{error}");
    assert!(
        matches!(&error, VoxelError::CellStep { t0, t1, .. } if *t0 == 0.0 && *t1 == 5.0),
        "{error:?}"
    );
    assert!(created.load(Ordering::Relaxed), "the run created no store");
    assert!(
        !out.join(RESULT_STORE).exists(),
        "the failed run left its store"
    );
    assert!(
        !out.join(SUMMARY_FILE).exists(),
        "the failed run left a summary"
    );
}

/// The summary of a run with cells reads back as `voxel-summary/3`.
#[test]
fn the_summary_of_a_run_with_cells_reads_back() {
    let dir = dir("summary");
    let study = cells_study(&dir, "beads", 0.25, 5.0, &[0.0, 5.0], 5.0);
    let out = dir.join("out");
    let summary = run(
        &study,
        &out,
        &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
    )
    .unwrap();
    let text = std::fs::read_to_string(out.join(SUMMARY_FILE)).unwrap();
    let read: VoxelSummary = serde_json::from_str(&text).unwrap();
    assert_eq!(read, summary);
    let cells = summary.cells.expect("the summary has the cells");
    let (model, _) = gadoxetate();
    let ids = &model.source.state_ids;
    let stored: Vec<&String> = model.stored.iter().map(|&k| &ids[k]).collect();
    let laws: Vec<Vec<&String>> = (model.laws.iter())
        .map(|law| law.states.iter().map(|&(k, _)| &ids[k]).collect())
        .collect();
    assert_eq!(cells.states.iter().collect::<Vec<_>>(), stored);
    let read: Vec<Vec<&String>> = cells.laws.iter().map(|l| l.iter().collect()).collect();
    assert_eq!(read, laws);
    assert_eq!((cells.split_step, cells.split_steps), (5.0, 1));
    assert_eq!((cells.rtol, cells.atol), (model.rtol, model.atol));
    assert!(
        cells.projection.is_finite() && cells.projection >= 0.0,
        "{}",
        cells.projection
    );
    assert!(
        cells.timings.setup > 0.0 && cells.timings.steps > 0.0,
        "{:?}",
        cells.timings
    );
    assert!(
        cells.model.ends_with("gdeobdtpa_liver.xml"),
        "{}",
        cells.model
    );
}

#[test]
fn the_shipped_cell_studies_run_on_the_cpu_at_1000_um() {
    // The shipped cell studies of set 10, beads and trees, at 1000 um over their first 30 s, as
    // they ship (a constant infusion of 0.5 mM, the cells in single precision at rtol 1e-4, the
    // CPU computing in double) but for the MRI's level: 1, the coarsest at 1000 um, where the
    // studies' 2 needs a finer grid. The balance of the blood, the lumen and the cells closes;
    // the MRI curve of each region is finite, flat until the agent reaches the region and rising
    // from then on; and the periportal box, around an arterial bead or terminal, is brighter than
    // the pericentral one, around a venous one, at every curve time after 0.
    let dir = dir("shipped");
    for mode in ["beads", "trees"] {
        let name = format!("vessels_10_ged_{mode}_cells");
        // As shipped, at 400 um, the study and its MRI level 2 pass the checks.
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../testdata/studies/voxels/{name}.study.json"));
        let shipped = Study::load(&shipped).unwrap();
        check_voxels(&shipped, &Scene::load(&shipped.scene).unwrap()).unwrap();
        assert_eq!(
            shipped.voxel.as_ref().unwrap().mri.as_ref().unwrap().level,
            2
        );
        let study = shipped_named_study(&dir, &name, VOXEL_UM, |study| {
            study["time"]["end"] = Value::from(30.0);
            study["time"]["outputs"] = json!([0.0, 15.0, 30.0]);
            study["voxel"]["mri"]["level"] = Value::from(1);
        });
        let out = dir.join(mode);
        let summary = run(
            &study,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
        )
        .unwrap();
        let worst = worst_residual(&out);
        eprintln!("{mode}: the worst residual {worst:.3e}");
        assert!(worst <= 1e-12, "{mode}: {worst}");
        assert_eq!(
            total(&out, "time"),
            [0.0, 5.0, 10.0, 15.0, 20.0, 25.0, 30.0],
            "{mode}"
        );
        let observation = summary.observation.as_ref().expect("an observation");
        assert_eq!(observation.regions, ["all", "periportal", "pericentral"]);
        assert_eq!(observation.mri_level, Some(1));
        for region in &observation.regions {
            let mri = total(&out, &format!("region.{region}.mri"));
            eprintln!("{mode} {region}: the MRI signal {mri:.4?}");
            assert!(
                mri.iter().all(|s| s.is_finite()),
                "{mode} {region}: {mri:?}"
            );
            let reached = (mri.iter().position(|&s| s > mri[0]))
                .unwrap_or_else(|| panic!("{mode} {region}: no agent within 30 s: {mri:?}"));
            assert!(
                mri[..reached].iter().all(|&s| s == mri[0]),
                "{mode} {region}: {mri:?}"
            );
            assert!(
                mri[reached..].windows(2).all(|w| w[1] > w[0]),
                "{mode} {region}: {mri:?}"
            );
        }
        let periportal = total(&out, "region.periportal.mri");
        let pericentral = total(&out, "region.pericentral.mri");
        assert_eq!(
            periportal[0], pericentral[0],
            "{mode}: the tissue without agent"
        );
        assert!(
            (periportal.iter().zip(&pericentral).skip(1)).all(|(pp, pc)| pp > pc),
            "{mode}: {periportal:?} {pericentral:?}"
        );
    }
}

/// The shipped beads cell study at 1000 um over 5 s with the cells' tolerances and the
/// precision left at their defaults, written into `dir`.
fn default_cells_study(dir: &Path) -> PathBuf {
    shipped_named_study(dir, "vessels_10_ged_beads_cells", VOXEL_UM, |study| {
        let cells = study["cells"].as_object_mut().unwrap();
        cells.remove("rtol");
        cells.remove("atol");
        study["voxel"].as_object_mut().unwrap().remove("precision");
        study["time"]["end"] = Value::from(5.0);
        study["time"]["outputs"] = json!([0.0, 5.0]);
        study["voxel"]["mri"]["level"] = Value::from(1);
    })
}

#[test]
fn a_cells_study_with_default_settings_runs_on_the_cpu() {
    // The defaults are a single precision run and the cells at rtol 1e-6, which single cannot
    // hold; the CPU computes in double whatever the study asks, so it runs the study.
    let dir = dir("defaults");
    let study = default_cells_study(&dir);
    let loaded = Study::load(&study).unwrap();
    assert_eq!(loaded.voxel.as_ref().unwrap().precision, Precision::Single);
    let out = dir.join("out");
    let summary = run(
        &study,
        &out,
        &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
    )
    .unwrap();
    assert_eq!(summary.device.precision, Precision::Double);
    let cells = summary.cells.expect("the summary has the cells");
    assert_eq!((cells.rtol, cells.atol), (1e-6, 1e-9));
    assert!(worst_residual(&out) <= 1e-12);
}

/// The values of every image of the store in `out` at every output time and level 0, by name.
fn images(out: &Path) -> Vec<(String, Vec<f32>)> {
    let storage = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
    let fields = out.join(RESULT_STORE).join("fields");
    let mut names: Vec<String> = (std::fs::read_dir(&fields).unwrap())
        .map(|e| e.unwrap().file_name().to_str().unwrap().to_string())
        .filter(|name| fields.join(name).is_dir())
        .collect();
    names.sort();
    (names.into_iter())
        .map(|name| {
            let array = Array::open(storage.clone(), &format!("/fields/{name}/0")).unwrap();
            let values: Vec<f32> = array.retrieve_array_subset(&array.subset_all()).unwrap();
            (name, values)
        })
        .collect()
}

#[test]
fn a_bile_study_with_cells_balances_to_1e_12() {
    // Set 10 trees at 1000 um with the bile phase, the variant of the bile phase linked to the
    // blood's field ged and the bile's field ged_bile, the bolus, 300 s in double on the CPU:
    // the balance of the law over both fields and the cells (blood, lumen, cells, bile, B's
    // lumen; inflow at A and P, outflow at V and B, both continuities) closes at every curve
    // time, the bile's field reporting none of its own; the cells excrete into the bile, which
    // leaves at B's root; and no concentration of any field or state is negative.
    let dir = dir("bile");
    let (spec, study_dir) = two_links();
    let model = study_dir.join(&spec.model).canonicalize().unwrap();
    let study = bile_study(&dir, VOXEL_UM, 0.0, &[0.0, 60.0, 300.0], |study| {
        let mut cells = cells_section();
        cells["model"] = Value::from(model.display().to_string());
        cells["species"] = serde_json::to_value(&spec.species).unwrap();
        cells["volumes"]["bile"] = Value::from("Vbi");
        cells["split_step"] = Value::from(5.0);
        study["cells"] = cells;
        study["voxel"] = json!({
            "precision": "double",
            "inflow": bolus("trees"),
            "curve_dt": 10.0,
        });
    });
    let out = dir.join("run");
    let summary = run(
        &study,
        &out,
        &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
    )
    .unwrap();
    let worst = worst_residual(&out);
    eprintln!("the worst residual of the law over both fields and the cells {worst:.3e}");
    let fields: Vec<&str> = summary.transport.iter().map(|t| t.field.as_str()).collect();
    assert_eq!(fields, ["ged", "ged_bile"]);
    assert_eq!(summary.transport[0].residual, worst);
    assert_eq!(
        summary.transport[1].residual, worst,
        "the bile's is the blood's"
    );
    let store = out.join(RESULT_STORE).join("totals");
    assert!(
        !store.join("ged_bile.residual").exists(),
        "no residual of its own"
    );
    let excreted = total(&out, "ged_bile.outflow.B_root");
    let in_bile = total(&out, "ged_bile.amount.bile");
    eprintln!(
        "in the bile at the end {:.6e}, excreted {:.6e} mM um^3",
        in_bile.last().unwrap(),
        excreted.last().unwrap()
    );
    assert!(*in_bile.last().unwrap() > 0.0, "the cells excreted nothing");
    assert!(*excreted.last().unwrap() > 0.0, "nothing left at B's root");
    let cells = summary.cells.as_ref().expect("the summary has the cells");
    let links: Vec<(&str, &str, Phase, bool)> = (cells.links.iter())
        .map(|l| (l.field.as_str(), l.species.as_str(), l.phase, l.closes))
        .collect();
    assert_eq!(
        links,
        [
            ("ged", "ged_ext", Phase::Blood, true),
            ("ged_bile", "ged_bi", Phase::Bile, false)
        ]
    );
    assert_eq!(cells.states, ["tsim", "ged"]);
    for name in [
        "ged.amount.cells",
        "cells.ged.amount",
        "ged_bile.amount.lumen",
    ] {
        let values = total(&out, name);
        assert!(
            values.iter().all(|a| a.is_finite() && *a >= 0.0),
            "{name}: {values:?}"
        );
    }
    let images = images(&out);
    let names: Vec<&str> = images.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["cells.ged", "ged", "ged_bile"]);
    for (name, values) in &images {
        let least = (values.iter())
            .filter(|v| !v.is_nan())
            .fold(f32::INFINITY, |m, &v| m.min(v));
        eprintln!("{name}: the least value {least:e}");
        assert!(least >= 0.0, "{name}: {least}");
    }
    assert!(worst <= 1e-12, "{worst:e}");
}

/// Every file of the arrays of the store in `out` by its path there: the chunks' bytes and the
/// arrays' metadata, without the root's, which holds the time of the run.
fn store_bytes(out: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, files);
            } else if path.parent() != Some(root) {
                let bytes = std::fs::read(&path).unwrap();
                files.insert(path.strip_prefix(root).unwrap().to_path_buf(), bytes);
            }
        }
    }
    let (root, mut files) = (out.join(RESULT_STORE), BTreeMap::new());
    walk(&root, &root, &mut files);
    files
}

#[test]
fn a_bile_study_with_cells_gives_the_same_store_on_one_thread_and_on_four() {
    // The bile study with cells of the test above with the trees as compartments, 20 s: the
    // blood's batch and the bile's, both linked to the cells, and the cells step in the one
    // pool of the run, of one thread and of four. The stores are the same byte for byte: every
    // image, every total, the lumen of the vessels; and so are the residuals of the summary.
    let dir = dir("threads");
    let (spec, study_dir) = two_links();
    let model = study_dir.join(&spec.model).canonicalize().unwrap();
    let study = bile_study(&dir, VOXEL_UM, 0.0, &[0.0, 10.0, 20.0], |study| {
        let mut cells = cells_section();
        cells["model"] = Value::from(model.display().to_string());
        cells["species"] = serde_json::to_value(&spec.species).unwrap();
        cells["volumes"]["bile"] = Value::from("Vbi");
        cells["split_step"] = Value::from(5.0);
        study["cells"] = cells;
        study["voxel"] = json!({
            "precision": "double",
            "trees": "compartments",
            "inflow": bolus("trees"),
            "curve_dt": 10.0,
        });
    });
    let on = |threads: usize| {
        let out = dir.join(format!("run{threads}"));
        let options = RunOptions::new(DeviceChoice::Cpu, Some(threads));
        let summary = run(&study, &out, &options).unwrap();
        assert_eq!(summary.threads.count, threads);
        assert_eq!(
            summary.transport_batches.len(),
            2,
            "the blood's and the bile's"
        );
        let residuals: Vec<u64> = (summary.transport.iter())
            .map(|t| t.residual.to_bits())
            .collect();
        (store_bytes(&out), residuals)
    };
    let (one, four) = (on(1), on(THREADS));
    assert!(one.0.len() > 10, "the store's files: {}", one.0.len());
    assert_eq!(
        one.0.keys().collect::<Vec<_>>(),
        four.0.keys().collect::<Vec<_>>()
    );
    for (path, bytes) in &one.0 {
        assert!(bytes == &four.0[path], "{} differs", path.display());
    }
    assert_eq!(one.1, four.1);
}

/// Set 10 beads at 1000 um with the SPT model of the lobule studies, S_ext linked to the field S
/// and P_ext to P (`pattern` 7, `protein_ext` 1), S at 5 mM and P at 0 at A_terminal and
/// P_terminal, to `end` s at the step `dt` s and split steps of `split` s, curves every `curve`
/// s, on the CPU, in the directory of the test `name`: S closes the law S_ext + S + P + P_ext,
/// so its balance counts the cells and P, to rounding at every curve time; P reports S's balance
/// and has no amount in the cells of its own; the cells make P, which the blood carries.
fn an_spt_run_balances(name: &str, end: f64, dt: f64, split: f64, curve: f64) {
    let dir = dir(name);
    let study = spt_study(&dir, "beads", end, dt, split, curve, Precision::Double);
    let out = dir.join("run");
    let summary = run(
        &study,
        &out,
        &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
    )
    .unwrap();
    let residual = total(&out, "S.residual");
    let worst = residual.iter().fold(0.0f64, |m, r| m.max(r.abs()));
    eprintln!("the worst residual of S's law {worst:.3e}");
    assert_eq!(total(&out, "time").len(), residual.len());
    let store = out.join(RESULT_STORE).join("totals");
    assert!(store.join("S.amount.cells").exists(), "S closes its law");
    assert!(!store.join("P.amount.cells").exists(), "P closes none");
    assert!(
        !store.join("P.residual").exists(),
        "P has no balance of its own"
    );
    let fields: Vec<&str> = summary.transport.iter().map(|t| t.field.as_str()).collect();
    assert_eq!(fields, ["S", "P"]);
    assert_eq!(summary.transport[0].residual, worst);
    assert_eq!(summary.transport[1].residual, worst, "P's is S's");
    let p_blood = total(&out, "P.amount.blood");
    eprintln!(
        "P in the blood at {end} s {:.6e} mM um^3",
        p_blood.last().unwrap()
    );
    assert!(*p_blood.last().unwrap() > 0.0, "the cells made no P");
    let cells = summary.cells.as_ref().expect("the summary has the cells");
    let links: Vec<(&str, &str, bool)> = (cells.links.iter())
        .map(|l| (l.field.as_str(), l.species.as_str(), l.closes))
        .collect();
    assert_eq!(links, [("S", "S_ext", true), ("P", "P_ext", false)]);
    assert!(worst > 0.0 && worst <= 1e-12, "{worst:e}");
}

#[test]
fn an_spt_run_with_two_fields_balances_to_rounding() {
    // 600 s at a step of 0.25 s and split steps of 5 s.
    an_spt_run_balances("spt", 600.0, 0.25, 5.0, 30.0);
}

#[test]
fn a_short_spt_run_with_two_fields_balances_to_rounding() {
    // The fast tier's twin: 120 s at a step of 1 s and split steps of 4 s.
    an_spt_run_balances("spt_short", 120.0, 1.0, 4.0, 20.0);
}

#[test]
fn a_field_linked_in_no_law_balances_with_the_cells_exchange() {
    // Set 10 beads at 1000 um, its field ged linked to a species S which decays in the blood: S
    // is in no law, so ged takes what the model leaves in S and the cells take the rest. Its
    // balance counts the amount the cells gave it (`ged.exchanged.cells`, below 0: they took),
    // and closes to rounding at every curve time; without that term it would not close by far.
    let dir = dir("no_law");
    let study = decay_study(&dir, Precision::Double);
    let out = dir.join("run");
    let summary = run(
        &study,
        &out,
        &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
    )
    .unwrap();
    let store = out.join(RESULT_STORE).join("totals");
    assert!(!store.join("ged.amount.cells").exists(), "S closes no law");
    let residual = total(&out, "ged.residual");
    let worst = residual.iter().fold(0.0f64, |m, r| m.max(r.abs()));
    let gave = total(&out, "ged.exchanged.cells");
    // The balance without the cells' exchange, from the totals.
    let tags = ["A_terminal", "P_terminal", "V_terminal"];
    let sum = |what: &str| -> Vec<f64> {
        let mut values = vec![0.0; gave.len()];
        for tag in tags {
            for (v, x) in values
                .iter_mut()
                .zip(total(&out, &format!("ged.{what}.{tag}")))
            {
                *v += x;
            }
        }
        values
    };
    let (inflow, outflow) = (sum("inflow"), sum("outflow"));
    // beads: the amount in the blood alone, no lumen in the transport
    assert!(
        !store.join("ged.amount.lumen").exists(),
        "beads carry no lumen"
    );
    let blood = total(&out, "ged.amount.blood");
    let continuity = total(&out, "ged.continuity");
    let last = gave.len() - 1;
    let start = blood[0];
    let without = (blood[last] - start - inflow[last] + outflow[last] - continuity[last])
        / (start + inflow[last]);
    eprintln!(
        "the worst residual {worst:.3e}; the cells gave {:.6e} of an inflow of {:.6e} mM um^3; \
         the balance without them {without:.3e}",
        gave[last], inflow[last]
    );
    assert_eq!(gave[0], 0.0);
    assert!(
        gave[last] < -1e-3 * inflow[last],
        "the cells took nothing: {gave:?}"
    );
    assert!(without.abs() > 1e-3, "{without:e}");
    assert_eq!(residual.len(), gave.len());
    assert!(worst <= 1e-12, "{worst:e}");
    assert_eq!(summary.transport[0].residual, worst);
    assert!(worst > 0.0, "a residual computed, not one of nothing");
}

// Two concurrent invocations must never clear each other's result stores.
fn avascular_dir(name: &str) -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix(name)
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap()
}

/// A dimensionless rate-rule parameter decays in every voxel. The sphere includes the six
/// face neighbours of the centre but excludes the edge and corner neighbours.
fn avascular_study(dir: &Path) -> Value {
    let model = r#"<?xml version="1.0" encoding="UTF-8"?>
<sbml xmlns="http://www.sbml.org/sbml/level3/version2/core" level="3" version="2">
<model id="decay">
<listOfCompartments>
    <compartment id="Vvoxel" size="1e-9" constant="true"/>
    <compartment id="Vb" size="1" constant="true"/>
    <compartment id="Vc" size="1" constant="true"/>
</listOfCompartments>
<listOfSpecies>
    <species id="S" compartment="Vb" initialConcentration="0" hasOnlySubstanceUnits="false"
             boundaryCondition="false" constant="false"/>
</listOfSpecies>
<listOfParameters>
    <parameter id="phi" value="0.15" constant="true"/>
    <parameter id="occupied" units="litre" constant="false"/>
    <parameter id="fraction" units="dimensionless" constant="false"/>
    <parameter id="response" units="dimensionless" constant="false"/>
    <parameter id="f" value="0.7" units="dimensionless" constant="false"/>
    <parameter id="remaining" units="dimensionless" constant="false"/>
</listOfParameters>
<listOfInitialAssignments>
    <initialAssignment symbol="Vb"><math xmlns="http://www.w3.org/1998/Math/MathML">
        <apply><times/><ci>phi</ci><ci>Vvoxel</ci></apply>
    </math></initialAssignment>
    <initialAssignment symbol="Vc"><math xmlns="http://www.w3.org/1998/Math/MathML">
        <apply><times/><apply><minus/><cn>1</cn><ci>phi</ci></apply><ci>Vvoxel</ci></apply>
    </math></initialAssignment>
</listOfInitialAssignments>
<listOfRules>
    <assignmentRule variable="occupied"><math xmlns="http://www.w3.org/1998/Math/MathML">
        <apply><times/><ci>Vc</ci><ci>f</ci></apply>
    </math></assignmentRule>
    <assignmentRule variable="fraction"><math xmlns="http://www.w3.org/1998/Math/MathML">
        <apply><divide/><ci>occupied</ci><ci>Vvoxel</ci></apply>
    </math></assignmentRule>
    <assignmentRule variable="response"><math xmlns="http://www.w3.org/1998/Math/MathML">
        <apply><divide/><ci>S</ci><apply><plus/><cn>1</cn><ci>S</ci></apply></apply>
    </math></assignmentRule>
    <rateRule variable="f"><math xmlns="http://www.w3.org/1998/Math/MathML">
        <apply><minus/><ci>f</ci></apply>
    </math></rateRule>
    <assignmentRule variable="remaining"><math xmlns="http://www.w3.org/1998/Math/MathML">
        <apply><minus/><cn>1</cn><ci>f</ci></apply>
    </math></assignmentRule>
</listOfRules>
</model></sbml>"#;
    std::fs::write(dir.join("model.xml"), model).unwrap();
    let scene = json!({
        "version":"scene/1", "dimension":3,"units":{"length":"um"},
        "mesh":{"format":"avascular","bounds_um":[[-3,0,6],[3,6,12]],"voxel_um":2}
    });
    std::fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
    json!({
        "version":"study/1", "scene":"scene.json",
        "fields":[{"id":"ged","diffusion":1,"porosity":0.2,
            "boundaries":[{"tag":"bath","dirichlet":1}]}],
        "cells":{"model":"model.xml","time_unit_s":1,"split_step":1,
            "species":[{"species":"S","field":"ged"}],"volumes":{"blood":"Vb","cells":"Vc","voxel":"Vvoxel"},
            "parameters":[{"id":"phi","value":0.2}]},
        "time":{"dt":0.5,"end":2,"outputs":[0,1,2]},
        "voxel":{"fluxes":["ged"],"cell_outputs":["fraction","response"],"initial_states":[{"id":"f","center_um":[0,3,9],"radius_um":2,
            "inside":0.5,"outside":0}]}
    })
}

#[test]
fn avascular_rotated_profile_uses_world_coordinates() {
    let dir = avascular_dir("avascular-rotation");
    let path = dir.path().join("study.json");
    let mut study = avascular_study(dir.path());
    let start = &mut study["voxel"]["initial_states"][0];
    start.as_object_mut().unwrap().remove("radius_um");
    start["semiaxes_um"] = json!([2, 1, 0.5]);
    start["rotation_deg"] = json!([0, 0, 90]);
    std::fs::write(&path, study.to_string()).unwrap();
    let out = dir.path().join("run");
    run(&path, &out, &RunOptions::new(DeviceChoice::Cpu, Some(1))).unwrap();
    let fields = images(&out);
    for (v, &value) in fields[0].1[..27].iter().enumerate() {
        assert_eq!(value, if [10, 13, 16].contains(&v) { 0.5 } else { 0.0 });
    }
}

#[test]
fn avascular_profiles_and_diffusion_use_all_tissue_voxels() {
    let scratch = avascular_dir("avascular");
    let dir = scratch.path();
    let path = dir.join("study.json");
    let study = avascular_study(dir);
    std::fs::write(&path, study.to_string()).unwrap();
    let out = dir.join("run");
    let mut previous = None;
    for threads in [1, 3] {
        let summary = run(
            &path,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(threads)),
        )
        .unwrap();
        assert_eq!(summary.grid.dims, [3; 3]);
        assert_eq!(summary.phases.perfusion, 0.0);
        assert!(summary.perfusion.held.is_empty());
        assert_eq!(summary.transport[0].courant, 0.0);
        assert!(worst_residual(&out) < 1e-12);
        let fields = images(&out);
        assert_eq!(fields[0].0, "cells.f");
        assert_eq!(fields[0].1.len(), 3 * 27);
        assert_eq!(fields[1].0, "cells.fraction");
        assert_eq!(fields[2].0, "cells.response");
        assert_eq!(fields[6].0, "ged");
        let storage = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
        for (i, (axis, stride)) in [("x", 1), ("y", 3), ("z", 9)].into_iter().enumerate() {
            let path = format!("/properties/velocity_{axis}/0");
            let velocity = Array::open(storage.clone(), &path).unwrap();
            let values: Vec<f32> = velocity
                .retrieve_array_subset(&velocity.subset_all())
                .unwrap();
            assert_eq!(values, vec![0.0; 27]);
            let (name, q) = &fields[3 + i];
            assert_eq!(name, &format!("flux.ged.{axis}"));
            // At time zero only the bath contributes. The twofold face conductance
            // and the average of both faces give D phi / h = 0.1 mM um/s.
            assert_eq!(q[13 - stride], 0.1);
            assert_eq!(q[13], 0.0);
            assert_eq!(q[13 + stride], -0.1);
            let low = 27 + 13 - stride;
            let c = &fields[6].1;
            let expected = 0.05 * (2.0 * (1.0 - c[low]) + c[low] - c[low + stride]);
            assert!((q[low] - expected).abs() < 1e-7);
        }
        for (t, values) in fields[0].1.as_chunks::<27>().0.iter().enumerate() {
            for (v, &value) in values.iter().enumerate() {
                if [4, 10, 12, 13, 14, 16, 22].contains(&v) {
                    assert!((f64::from(value) - 0.5 * (-(t as f64)).exp()).abs() < 1e-6);
                } else {
                    assert_eq!(value, 0.0);
                }
            }
        }
        let drug = &fields[6].1;
        for (i, &x) in drug.iter().enumerate() {
            assert!((fields[1].1[i] - 0.8 * fields[0].1[i]).abs() < 1e-6);
            assert!((fields[2].1[i] - x / (1.0 + x)).abs() < 1e-6);
        }
        assert!(drug[..27].iter().all(|&x| x == 0.0));
        assert!(drug[27..].iter().all(|&x| x > 0.0 && x < 1.0));
        assert!(drug[27] > drug[27 + 13]);
        assert_eq!(drug[27], drug[27 + 26]);
        if let Some(first) = previous {
            assert_eq!(first, fields);
        }
        previous = Some(fields);
    }
}

#[test]
fn avascular_bath_is_half_a_cell_from_each_exterior_centre() {
    let scratch = avascular_dir("avascular-bath");
    let dir = scratch.path();
    let mut study = avascular_study(dir);
    let scene = json!({
        "version":"scene/1", "dimension":3,"units":{"length":"um"},
        "mesh":{"format":"avascular","bounds_um":[[0,0,0],[1,1,1]],"voxel_um":1}
    });
    std::fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
    study["cells"] = Value::Null;
    study["voxel"] = Value::Null;
    study["time"] = json!({"dt":1,"end":1,"outputs":[0,1]});
    let path = dir.join("study.json");
    std::fs::write(&path, study.to_string()).unwrap();
    let out = dir.join("run");
    run(&path, &out, &RunOptions::new(DeviceChoice::Cpu, Some(1))).unwrap();
    // Six faces with D dt / h^2 = 1 and distance h/2. Backward Euler gives 12/(1+12).
    assert_eq!(images(&out)[0].1, vec![0.0, 12.0 / 13.0]);
}

#[test]
fn an_avascular_box_has_every_voxel_in_its_domain_and_no_tags() {
    // A box of tissue without vessels holds no voxel: its field covers every voxel, where a
    // viewer draws the boundary of the field, and it has no tags.
    let scratch = avascular_dir("avascular-domain");
    let dir = scratch.path();
    let mut study = avascular_study(dir);
    study["cells"] = Value::Null;
    study["voxel"] = Value::Null;
    study["time"] = json!({"dt":1,"end":1,"outputs":[0,1]});
    let path = dir.join("study.json");
    std::fs::write(&path, study.to_string()).unwrap();
    let out = dir.join("run");
    run(&path, &out, &RunOptions::new(DeviceChoice::Cpu, Some(1))).unwrap();
    let store = out.join(RESULT_STORE);
    let root: Value =
        serde_json::from_slice(&std::fs::read(store.join("zarr.json")).unwrap()).unwrap();
    let meta = &root["attributes"]["voxstrata"];
    assert_eq!(meta["domain"], true);
    assert!(
        meta.get("tags").is_none() && meta.get("tag_kinds").is_none(),
        "{meta}"
    );
    let parsed: contracts::VoxelResultMeta = serde_json::from_value(meta.clone()).unwrap();
    parsed.check().unwrap();
    assert!(!store.join("tags").exists());
    let storage = Arc::new(FilesystemStore::new(&store).unwrap());
    let domain = Array::open(storage, "/domain/0").unwrap();
    let inside: Vec<u8> = domain.retrieve_array_subset(&domain.subset_all()).unwrap();
    assert_eq!(inside, vec![1; 27]);
}

#[test]
fn an_avascular_box_s_totals_name_its_extracellular_fluid_and_have_no_lumen() {
    // A box of tissue has no vessels: its field's totals keep the key of the blood phase but
    // name and describe the extracellular fluid it is, and it has no amount in a lumen, which
    // would read 0 throughout; with a region, nor have the region's curves.
    let scratch = avascular_dir("avascular-totals");
    let dir = scratch.path();
    let mut study = avascular_study(dir);
    study["cells"] = Value::Null;
    study["voxel"] =
        json!({"regions": [{"id": "core", "min_um": [-3, 0, 6], "max_um": [3, 6, 12]}]});
    study["time"] = json!({"dt":1,"end":1,"outputs":[0,1]});
    let path = dir.join("study.json");
    std::fs::write(&path, study.to_string()).unwrap();
    let out = dir.join("run");
    run(&path, &out, &RunOptions::new(DeviceChoice::Cpu, Some(1))).unwrap();
    let store = out.join(RESULT_STORE);
    let attributes = |name: &str| -> Value {
        let path = store.join("totals").join(name).join("zarr.json");
        serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap()["attributes"]
            .clone()
    };
    let group: Value =
        serde_json::from_slice(&std::fs::read(store.join("totals/zarr.json")).unwrap()).unwrap();
    let names: Vec<&str> = (group["attributes"]["names"].as_array().unwrap().iter())
        .map(|n| n.as_str().unwrap())
        .collect();
    assert!(names.contains(&"ged.amount.blood"), "{names:?}");
    assert!(names.contains(&"region.core.ged.mean.blood"), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("lumen")), "{names:?}");
    let amount = attributes("ged.amount.blood");
    assert_eq!(amount["long_name"], "ged in the extracellular fluid");
    assert_eq!(
        amount["description"],
        "the amount of ged in the extracellular fluid"
    );
    let residual = attributes("ged.residual");
    assert_eq!(residual["long_name"], "ged balance residual");
    let words = residual["description"].as_str().unwrap();
    assert!(
        words.ends_with("the amount is that in the extracellular fluid"),
        "{words}"
    );
    assert_eq!(
        attributes("region.core.ged.mean.blood")["long_name"],
        "ged mean in the extracellular fluid (core)"
    );
    assert_eq!(
        attributes("ged.inflow.bath")["long_name"],
        "ged in through bath"
    );
    for name in &names {
        let text = attributes(name).to_string();
        assert!(
            !text.contains("blood") && !text.contains("lumen"),
            "{name}: {text}"
        );
    }
}

#[test]
fn avascular_bad_inputs_are_refused_before_the_run() {
    let scratch = avascular_dir("avascular-errors");
    let dir = scratch.path();
    let study = avascular_study(dir);
    let path = dir.join("study.json");
    std::fs::write(&path, study.to_string()).unwrap();
    let err = run(
        &path,
        &dir.join("run"),
        &RunOptions::new(DeviceChoice::Cuda, Some(1)),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("require the CPU"), "{err}");
    let profile = &study["voxel"]["initial_states"][0];
    for (key, value, reason) in [
        (
            "/cells/volumes/voxel",
            json!("Vb"),
            "independent compartment",
        ),
        ("/voxel/fluxes", json!(["ged", "ged"]), "unique field"),
        ("/voxel/fluxes", json!(["unknown"]), "unique field"),
        ("/cells/parameters/0/value", json!(0.3), "initial share"),
        (
            "/voxel/cell_outputs",
            json!(["fraction", "fraction"]),
            "unique",
        ),
        ("/voxel/cell_outputs/0", json!("occupied"), "dimensionless"),
        ("/voxel/cell_outputs/0", json!("f"), "assignment rule"),
        ("/voxel/cell_outputs/0", json!("unknown"), "assignment rule"),
        ("/voxel/initial_states", json!([profile, profile]), "unique"),
        ("/voxel/initial_states/0/id", json!("S"), "rate rule"),
        ("/voxel/initial_states/0/id", json!("unknown"), "rate rule"),
        (
            "/voxel/initial_states/0/id",
            json!("remaining"),
            "rate rule",
        ),
        ("/voxel/initial_states/0/radius_um", json!(0), "radius_um"),
        ("/fields/0/boundaries/0/tag", json!("artery"), "bath"),
        ("/fields/0/boundaries", json!([]), "bath"),
        ("/fields/0/boundaries/0/dirichlet", json!(-1), "nonnegative"),
    ] {
        let mut bad = study.clone();
        *bad.pointer_mut(key).unwrap() = value;
        std::fs::write(&path, bad.to_string()).unwrap();
        let err = run(
            &path,
            &dir.join("run"),
            &RunOptions::new(DeviceChoice::Cpu, Some(1)),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains(reason), "{key}: {err}");
    }
}

fn neighborhood_study(dir: &Path) -> Value {
    let mut study = avascular_study(dir);
    // Two contacting voxels. During one frozen step, f' = adjacent - f.
    std::fs::write(
        dir.join("model.xml"),
        include_str!("common/neighborhood.xml"),
    )
    .unwrap();
    let scene = json!({
        "version":"scene/1", "dimension":3,"units":{"length":"um"},
        "mesh":{"format":"avascular","bounds_um":[[0,0,0],[4,2,2]],"voxel_um":2}
    });
    std::fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
    study["voxel"] = json!({
        "initial_states":[{"id":"f","center_um":[1,1,1],"radius_um":0.1,"inside":1,"outside":0}],
        "neighborhoods":[{"occupancy":"f","target":"adjacent","support_target":"available",
            "operator":"face_contact"}],
        "cell_outputs":["signal","support","fraction"]
    });
    study
}

#[test]
fn avascular_neighborhoods_freeze_synchronized_inputs() {
    let scratch = avascular_dir("neighborhoods");
    let dir = scratch.path();
    let mut study = neighborhood_study(dir);
    let path = dir.join("study.json");
    let out = dir.join("run");
    let simulate = |study: &Value, threads| {
        std::fs::write(&path, study.to_string()).unwrap();
        run(
            &path,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(threads)),
        )
        .unwrap();
        assert!(worst_residual(&out) < 1e-12);
        images(&out)
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let fields = simulate(&study, 1);
    assert_eq!(fields, simulate(&study, 3));
    let a = (-1.0_f32).exp();
    let b = 1.0 - a;
    for (i, expected) in [1.0, 0.0, a, b, a * a + b * b, 2.0 * a * b]
        .into_iter()
        .enumerate()
    {
        assert!((fields["cells.f"][i] - expected).abs() < 2e-6);
        assert_eq!(fields["cells.signal"][i ^ 1], fields["cells.f"][i]);
        assert_eq!(fields["cells.support"][i], 1.0 / 6.0);
        assert!((fields["cells.fraction"][i] - 0.8 * expected).abs() < 2e-6);
    }
    // The simultaneous (unfrozen) pair has f0+f1 = 1 and f0-f1 = exp(-2t).
    // Only the split step varies. At the same t = 1, each halving should
    // approximately halve the error of the explicit neighbour lag.
    let mut refined = study.clone();
    refined["time"]["dt"] = json!(1.0 / 64.0);
    let exact = 0.5 * (1.0 + (-2.0_f64).exp());
    let errors = [4, 8, 16, 32].map(|steps| {
        refined["cells"]["split_step"] = json!(1.0 / f64::from(steps));
        let result = simulate(&refined, 1);
        let pair = &result["cells.f"][2..4];
        assert!((pair[0] + pair[1] - 1.0).abs() < 2e-6);
        (f64::from(pair[0]) - exact).abs()
    });
    for pair in errors.windows(2) {
        assert!((1.9..2.2).contains(&(pair[0] / pair[1])), "{errors:?}");
    }
    assert!(errors[3] < 0.0022);
    let mut radial = study.clone();
    radial["voxel"]["neighborhoods"][0]["operator"] = json!("radius_mean");
    radial["voxel"]["neighborhoods"][0]["radius_um"] = json!(2);
    assert_eq!(fields, simulate(&radial, 1));
    study["voxel"]["neighborhoods"][0]["blocked_faces"] = json!([{"voxel":[0,0,0],"axis":"x"}]);
    let isolated = simulate(&study, 1);
    assert_eq!(isolated["cells.signal"], [0.0; 6]);
    assert_eq!(isolated["cells.support"], [0.0; 6]);
    assert_eq!(isolated["cells.f"][3], 0.0);
    assert_eq!(isolated["ged"], fields["ged"]);
    radial["voxel"]["neighborhoods"][0]["radius_um"] = json!(1);
    assert_eq!(isolated, simulate(&radial, 1));
}

#[test]
fn avascular_neighborhoods_refuse_invalid_signals() {
    let scratch = avascular_dir("neighborhood-errors");
    let dir = scratch.path();
    let study = neighborhood_study(dir);
    let path = dir.join("study.json");
    let refuse = |bad: &Value, reason: &str| {
        std::fs::write(&path, bad.to_string()).unwrap();
        let err = run(
            &path,
            &dir.join("run"),
            &RunOptions::new(DeviceChoice::Cpu, Some(1)),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains(reason), "{reason}: {err}");
    };
    let face = json!({"voxel":[0,0,0],"axis":"x"});
    for (key, value, reason) in [
        ("occupancy", json!("fraction"), "rate rule"),
        ("occupancy", json!("S"), "rate rule"),
        ("posterior", json!("f"), "unknown field"),
        ("volume", json!("Vc"), "unknown field"),
        ("target", json!("signal"), "independent"),
        ("target", json!("f"), "independent"),
        ("target", json!("unknown"), "independent"),
        ("target", json!("phi"), "distinct from cells.parameters"),
        ("target", json!("available"), "unique input"),
        ("operator", json!("radius_mean"), "requires finite"),
        ("radius_um", json!(2), "takes no radius"),
        (
            "blocked_faces",
            json!([face, face]),
            "distinct interior faces",
        ),
        (
            "blocked_faces",
            json!([{"voxel":[1,0,0],"axis":"x"}]),
            "distinct interior faces",
        ),
    ] {
        let mut bad = study.clone();
        bad["voxel"]["neighborhoods"][0][key] = value;
        refuse(&bad, reason);
    }
    let mut bad = study.clone();
    bad["voxel"]["initial_states"][0]["inside"] = json!(1.1);
    refuse(&bad, "must be in [0, 1]");
    let mut bad = study.clone();
    bad["voxel"]["neighborhoods"][0]["operator"] = json!("radius_mean");
    bad["voxel"]["neighborhoods"][0]["radius_um"] = json!(256);
    refuse(&bad, "less than 128 voxel widths");
    bad["voxel"]["neighborhoods"][0]["radius_um"] = json!(2);
    bad["voxel"]["neighborhoods"][0]["blocked_faces"] = json!([face]);
    refuse(&bad, "cannot use blocked_faces");
    let path = dir.join("model.xml");
    let model = std::fs::read_to_string(&path).unwrap().replace(
        "<listOfInitialAssignments>",
        r#"<listOfInitialAssignments>
    <initialAssignment symbol="f"><math xmlns="http://www.w3.org/1998/Math/MathML">
        <ci>signal</ci>
    </math></initialAssignment>"#,
    );
    std::fs::write(path, model).unwrap();
    refuse(&study, "the start of 'f' reads");
}

#[test]
fn sinusoid_cell_tables_and_zarr_follow_the_pressure_gradient() {
    let scratch = avascular_dir("sinusoid");
    let dir = scratch.path();
    let path = dir.join("study.json");
    let out = dir.join("run");
    let mut study = avascular_study(dir);
    // Let f decay at its local rate k, so a table lookup is observable in the result.
    let model = dir.join("model.xml");
    let xml = std::fs::read_to_string(&model)
        .unwrap()
        .replace(
            "<listOfParameters>",
            r#"<listOfParameters><parameter id="k" value="1" constant="true"/>"#,
        )
        .replace(
            "<minus/><ci>f</ci>",
            "<minus/><apply><times/><ci>k</ci><ci>f</ci></apply>",
        );
    std::fs::write(&model, xml).unwrap();
    study["voxel"] = json!({});
    study["cells"]["parameters"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"k","value":{"map":"zonation","points":[[0,0],[1,1]]}}));
    study["fields"][0]["advection"] = json!(true);
    for (axis, d, reverse) in [("x", 0, false), ("y", 1, true), ("z", 2, false)] {
        let mut dims = [1; 3];
        dims[d] = 4;
        let scene = json!({"version":"scene/1","dimension":3,"units":{"length":"um"},
            "mesh":{"format":"avascular","bounds_um":[[0,0,0],dims],"voxel_um":1}});
        std::fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
        let tags = [format!("{axis}_min"), format!("{axis}_max")];
        let inlet = usize::from(reverse);
        study["fields"][0]["boundaries"][0]["tag"] = json!(tags[inlet]);
        study["perfusion"] = json!({"viscosity":1,"k_across":1,"boundaries":[
            {"tag":tags[inlet],"pressure":2},{"tag":tags[1-inlet],"pressure":0}]});
        std::fs::write(&path, study.to_string()).unwrap();
        run(&path, &out, &RunOptions::new(DeviceChoice::Cpu, Some(1))).unwrap();
        let store = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
        let array = Array::open(store, "/properties/zonation/0").unwrap();
        let z: Vec<f32> = array.retrieve_array_subset(&array.subset_all()).unwrap();
        let fields = images(&out);
        let f = &fields.iter().find(|(k, _)| k == "cells.f").unwrap().1;
        for i in 0..4 {
            let from_inlet = if reverse { 3 - i } else { i };
            assert_eq!(z[i], (from_inlet as f32 + 0.5) / 4.0);
            let expected = 0.7 * (-z[i]).exp();
            assert!(
                (f[4 + i] - expected).abs() < 0.001,
                "{axis} at {i}: {} vs {expected}",
                f[4 + i]
            );
        }
    }
}

#[test]
fn avascular_channel_uses_signed_darcy_upwind_and_books_both_faces() {
    let scratch = avascular_dir("channel");
    let dir = scratch.path();
    let path = dir.join("study.json");
    let out = dir.join("run");
    for (axis, d, sign, porosity) in [("x", 0, 1.0, 0.5), ("y", 1, -1.0, 0.5), ("z", 2, 1.0, 0.25)]
    {
        let mut dims = [1; 3];
        dims[d] = 4;
        let scene = json!({"version":"scene/1","dimension":3,"units":{"length":"um"},
            "mesh":{"format":"avascular","bounds_um":[[0,0,0],dims],"voxel_um":1}});
        std::fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
        let tags = [format!("{axis}_min"), format!("{axis}_max")];
        let inlet = usize::from(sign < 0.0);
        let outlet = 1 - inlet;
        let study = json!({"version":"study/1","scene":"scene.json",
            "fields":[{"id":"ged","diffusion":1,"porosity":porosity,"advection":true,
                "boundaries":[{"tag":tags[inlet],"dirichlet":1}]}],
            "perfusion":{"viscosity":1,"k_across":1,"boundaries":[
                {"tag":tags[inlet],"pressure":2},{"tag":tags[outlet],"pressure":0}]},
            "time":{"dt":1,"end":1,"outputs":[0,1]},"voxel":{"fluxes":["ged"]}});
        std::fs::write(&path, study.to_string()).unwrap();
        let summary = run(&path, &out, &RunOptions::new(DeviceChoice::Cpu, Some(1))).unwrap();
        assert_eq!(summary.perfusion.faces[inlet].flow_um3_per_s, 0.5);
        assert_eq!(summary.perfusion.faces[outlet].flow_um3_per_s, -0.5);
        assert_eq!(summary.transport[0].courant, 0.5 / porosity);
        assert!(worst_residual(&out) < 1e-12);
        let fields = images(&out)
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        let storage = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
        let property = |name: &str| {
            let array = Array::open(storage.clone(), &format!("/properties/{name}/0")).unwrap();
            array
                .retrieve_array_subset::<Vec<f32>>(&array.subset_all())
                .unwrap()
        };
        let pressure = property("pressure");
        let velocity = property(&format!("velocity_{axis}"));
        let into = total(&out, &format!("ged.inflow.{}", tags[inlet]))[1];
        let outflow = total(&out, &format!("ged.outflow.{}", tags[outlet]))[1];
        let mut rate = into;
        for offset in 0..4 {
            let v = if inlet == 0 { offset } else { 3 - offset };
            let c = f64::from(fields["ged"][4 + v]);
            assert_eq!(velocity[v], (0.5 * sign) as f32);
            assert_eq!(pressure[v], 1.75 - 0.5 * offset as f32);
            if offset == 0 {
                assert!((into - (0.5 + 2.0 * porosity * (1.0 - c))).abs() < 1e-7);
            }
            // Positive in flow direction. Upwind advection at the outlet
            // still uses the last interior cell, with no diffusive exchange.
            let next = if offset == 3 {
                c
            } else {
                f64::from(fields["ged"][4 + if inlet == 0 { v + 1 } else { v - 1 }])
            };
            let leaving = 0.5 * c + porosity * (c - next);
            assert!((rate - leaving - porosity * c).abs() < 1e-7);
            let flux = fields[&format!("flux.ged.{axis}")][4 + v];
            assert!((f64::from(flux) - sign * 0.5 * (rate + leaving)).abs() < 1e-7);
            rate = leaving;
        }
        assert!((outflow - rate).abs() < 1e-7);
    }
}

#[test]
fn avascular_channel_matches_single_lane_images_and_balances_in_a_batch() {
    // All lanes share the pressure solve. The first and third have the same
    // coefficients. The second has a different diffusion class and porosity.
    let scratch = avascular_dir("channel-batch");
    let dir = scratch.path();
    let path = dir.join("study.json");
    let out = dir.join("out");
    let scene = json!({"version":"scene/1","dimension":3,"units":{"length":"um"},
        "mesh":{"format":"avascular","bounds_um":[[0,0,0],[3,4,2]],"voxel_um":1}});
    std::fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
    let fields = [
        ("a", 0.5, 0.2, 0.0, 1.0),
        ("b", 2.0, 0.7, 0.3, 1.2),
        ("c", 0.5, 0.2, 1.0, 0.1),
    ]
    .map(|(id, d, phi, initial, inlet)| {
        json!({
            "id":id,"diffusion":d,"porosity":phi,"initial":initial,"advection":true,
            "boundaries":[{"tag":"y_max","dirichlet":inlet},{"tag":"y_min","dirichlet":0.0}]
        })
    });
    let simulate = |lanes: &[Value]| {
        let ids: Vec<_> = lanes.iter().map(|f| f["id"].as_str().unwrap()).collect();
        let study = json!({"version":"study/1","scene":"scene.json","fields":lanes,
            "perfusion":{"viscosity":1,"k_across":1,"boundaries":[
                {"tag":"y_min","pressure":0},{"tag":"y_max","pressure":2}]},
            "time":{"dt":0.5,"end":3,"outputs":[0,1,3]},"voxel":{"fluxes":ids}});
        std::fs::write(&path, study.to_string()).unwrap();
        let summary = run(&path, &out, &RunOptions::new(DeviceChoice::Cpu, Some(1))).unwrap();
        assert_eq!(summary.transport_batches.len(), 1);
        assert_eq!(summary.transport_batches[0].lanes as usize, lanes.len());
        assert_eq!(
            summary.transport_batches[0].diffusion_classes.len(),
            lanes.len().min(2)
        );
        assert!(summary.transport.iter().all(|t| t.residual < 1e-12));
        let fields = images(&out)
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut amounts = std::collections::BTreeMap::new();
        for id in ids {
            for suffix in ["inflow.y_max", "outflow.y_min", "residual"] {
                let key = format!("{id}.{suffix}");
                amounts.insert(key.clone(), total(&out, &key));
            }
        }
        (fields, amounts)
    };
    let (all, totals) = simulate(&fields);
    for f in &fields {
        let (single, amounts) = simulate(std::slice::from_ref(f));
        for (name, values) in single {
            assert_eq!(all[&name], values, "{name}");
        }
        for (name, values) in amounts {
            assert_eq!(totals[&name], values, "{name}");
        }
    }
}

#[test]
fn exclusive_tree_applies_sbml_hazards_and_preserves_lineage() {
    let dir = dir("exclusive-tree");
    let mut study = common::studies::exclusive_tree(4);
    // Force switching to isolate lineage retention and the update of the
    // mapped SBML input from the stochastic birth and death outcomes.
    for p in study["cells"]["parameters"].as_array_mut().unwrap() {
        match p["id"].as_str().unwrap() {
            "kg_tumor" | "kd_tumor" => p["value"] = json!(0.),
            "k_resistance_tumor" => p["value"] = json!(2.),
            _ => (),
        }
    }
    study["voxel"]["cell_outputs"] = json!(["is_sensitive"]);
    let path = dir.join("study.json");
    std::fs::write(&path, study.to_string()).unwrap();
    let out = dir.join("out");
    run(
        &path,
        &out,
        &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
    )
    .unwrap();
    let read = |i, key| std::fs::read(out.join(format!("exclusive/{i}/{key}"))).unwrap();
    let before = read(0, "state.u8");
    let after = read(1, "state.u8");
    assert!(before.contains(&1));
    assert!(before.contains(&2));
    assert!(before.contains(&255));
    let fields = images(&out);
    let sensitive = &fields
        .iter()
        .find(|f| f.0 == "cells.is_sensitive")
        .unwrap()
        .1;
    for (i, &code) in before.iter().enumerate() {
        if code != 255 {
            assert_eq!(sensitive[i], f32::from(code == 1));
            assert_eq!(sensitive[i + before.len()], 0.);
        }
    }
    assert_eq!(after, read(2, "state.u8"));
    for (a, b) in before.iter().zip(&after) {
        assert_eq!(*b, if *a == 1 { 2 } else { *a });
    }
    assert_eq!(read(0, "cell_id.u32"), read(1, "cell_id.u32"));
    assert_eq!(read(0, "clone_id.u32"), read(1, "clone_id.u32"));
    let events = std::fs::read_to_string(out.join("exclusive.jsonl")).unwrap();
    assert_eq!(
        events.lines().count(),
        before.iter().filter(|&&s| s == 1).count()
    );
}

#[test]
fn exclusive_tree_drug_reaches_tumor_and_induces_death() {
    let dir = dir("exclusive-tree-dose");
    let [control, treated] = [0, 4].map(|dose| {
        let study = common::studies::exclusive_tree(dose);
        let path = dir.join(format!("{dose}.json"));
        std::fs::write(&path, study.to_string()).unwrap();
        let out = dir.join(dose.to_string());
        let summary = run(
            &path,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
        )
        .unwrap();
        assert!(summary.transport[0].residual < 1e-10);
        let load = |i| std::fs::read(out.join(format!("exclusive/{i}/state.u8"))).unwrap();
        (load(0), load(2))
    });
    assert!(control.0 == treated.0);
    assert!(!control.1.contains(&3));
    assert!(treated.1.contains(&3));
}

#[test]
fn exclusive_tree_captures_pk_peaks_between_transport_times() {
    let dir = dir("exclusive-tree-pk");
    let [reference, driver] = [
        common::studies::exclusive_tree(4),
        common::studies::exclusive_tree_profiles(),
    ]
    .map(|study| {
        let name = if study["voxel"]["inflow"].is_array() {
            "profile"
        } else {
            "constant"
        };
        let path = dir.join(format!("{name}.json"));
        std::fs::write(&path, study.to_string()).unwrap();
        let out = dir.join(name);
        let summary = run(
            &path,
            &out,
            &RunOptions::new(DeviceChoice::Cpu, Some(THREADS)),
        )
        .unwrap();
        assert!(summary.transport[0].residual < 1e-10);
        ["A_root", "P_root"].map(|tag| total(&out, &format!("lenvatinib.inflow.{tag}")))
    });
    for (root, (expected, actual)) in reference.iter().zip(driver.iter()).enumerate() {
        assert!(expected[1] > 0.);
        let first = if root == 0 {
            expected[1]
        } else {
            0.5 * expected[1]
        };
        assert!((actual[1] / first - 1.).abs() < 1e-12);
        assert!((actual[2] / expected[2] - 1.).abs() < 1e-12);
    }
}
