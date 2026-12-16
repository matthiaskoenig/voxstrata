//! An offline response on finer tissue, driven by actual native tree output.
mod common;

use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use voxel::run::{DeviceChoice, RunOptions, roi, run};
use voxel::store::RESULT_STORE;
use zarrs::{array::Array, filesystem::FilesystemStore};

fn input(dir: &Path) {
    let mut study = common::studies::exclusive_tree(4);
    study["voxel"]["exclusive"]["semiaxes_um"] = json!([3000., 2500., 2000.]);
    fs::write(dir.join("response.json"), study.to_string()).unwrap();
    study.as_object_mut().unwrap().remove("cells");
    study["voxel"] = json!({"precision":"double","curve_dt":1800.});
    study["time"]["outputs"] = json!([0., 1800., 3600., 5400., 7200.]);
    let path = dir.join("global.json");
    fs::write(&path, study.to_string()).unwrap();
    run(
        &path,
        &dir.join("global"),
        &RunOptions::new(DeviceChoice::Cpu, Some(4)),
    )
    .unwrap();
    let config = json!({"version":"roi/1","study":"response.json","field":"lenvatinib",
        "bounds_um":[[46000.,46000.,6000.],[54000.,54000.,14000.]],"voxel_um":500.});
    fs::write(dir.join("roi.json"), config.to_string()).unwrap();
}

fn execute(
    dir: &Path,
    device: DeviceChoice,
    out: Option<&Path>,
) -> Result<Value, voxel::VoxelError> {
    roi::run(
        &dir.join("roi.json"),
        &dir.join("global").join(RESULT_STORE),
        out,
        &RunOptions::new(device, Some(4)),
    )
}

#[test]
fn response_samples_global_field_without_changing_it() {
    let dir = common::studies::scratch("roi", "cpu");
    input(&dir);
    let source = dir.join("global").join(RESULT_STORE).join("zarr.json");
    let before = fs::read(&source).unwrap();
    let check = execute(&dir, DeviceChoice::Cpu, None).unwrap();
    assert_eq!(check["voxels"], 4096);
    let out = dir.join("response");
    let summary = execute(&dir, DeviceChoice::Cpu, Some(&out)).unwrap();
    assert_eq!(summary["full_lineage_indices"], json!([0, 2]));
    assert_eq!(summary["grid"]["min_um"], json!([46000., 46000., 6000.]));
    assert_eq!(summary["voxel_volume_um3"], 125000000.);
    assert_eq!(summary["ticks"], 2);
    let phases = &summary["phases_s"];
    let sum: f64 = [
        "setup",
        "midpoint_sampling",
        "sbml_with_transfers",
        "scheduler_with_events",
        "output",
    ]
    .iter()
    .map(|name| phases[name].as_f64().unwrap())
    .sum();
    assert!(sum <= phases["total"].as_f64().unwrap() + 1e-9);
    assert_eq!(phases["total"], summary["elapsed_s"]);
    assert_eq!(fs::read(&source).unwrap(), before);
    for i in 0..3 {
        let frame = out.join(format!("exclusive/{i}"));
        let states = fs::read(frame.join("state.u8")).unwrap();
        assert_eq!(states.len(), 4096);
        assert!(states.contains(&1));
        assert!(states.contains(&2));
        assert_eq!(frame.join("cell_id.u32").exists(), i != 1);
    }
    let storage = Arc::new(FilesystemStore::new(out.join(RESULT_STORE)).unwrap());
    let image = Array::open(storage.clone(), "/fields/lenvatinib/0").unwrap();
    assert_eq!(image.shape(), &[3, 16, 16, 16]);
    let values: Vec<f32> = image.retrieve_array_subset(&image.subset_all()).unwrap();
    assert!(values[..4096].iter().all(|v| *v == 0. || v.is_nan()));
    assert!(values[4096..].iter().any(|v| *v > 0.));
    // the domain: the voxels where the field holds a value, and the root says it has one
    let root: Value =
        serde_json::from_slice(&fs::read(out.join(RESULT_STORE).join("zarr.json")).unwrap())
            .unwrap();
    assert_eq!(root["attributes"]["voxstrata"]["domain"], json!(true));
    let domain = Array::open(storage, "/domain/0").unwrap();
    let inside: Vec<u8> = domain.retrieve_array_subset(&domain.subset_all()).unwrap();
    assert!(inside.contains(&1));
    for (v, &d) in inside.iter().enumerate() {
        assert_eq!(d == 1, !values[v].is_nan(), "voxel {v}");
    }
}

#[test]
fn cuda_and_cpu_use_the_same_exposure_and_lineage() {
    let Some(_dev) = voxel::testing::cuda_or_skip() else {
        return;
    };
    let _shared = voxel::testing::device_shared();
    let dir = common::studies::scratch("roi", "cuda");
    input(&dir);
    let out = dir.join("gpu");
    let cpu = dir.join("cpu");
    let summary = execute(&dir, DeviceChoice::Cuda, Some(&out)).unwrap();
    assert!(
        summary["device_peak_bytes"][0].as_u64().unwrap()
            <= summary["cuda_required_bytes"].as_u64().unwrap()
    );
    execute(&dir, DeviceChoice::Cpu, Some(&cpu)).unwrap();
    for file in [
        "exclusive/1/state.u8",
        "exclusive/2/state.u8",
        "exclusive/2/clone_id.u32",
        "exclusive/2/cell_id.u32",
    ] {
        assert!(fs::read(out.join(file)).unwrap() == fs::read(cpu.join(file)).unwrap());
    }
}

#[test]
fn rejects_mismatched_geometry_profiles_and_missing_midpoints_before_output() {
    let dir = common::studies::scratch("roi", "invalid");
    input(&dir);
    let response_path = dir.join("response.json");
    let config_path = dir.join("roi.json");
    let mut bounds: Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    let config = bounds.clone();
    bounds["bounds_um"][0][0] = json!(-1000.);
    fs::write(&config_path, bounds.to_string()).unwrap();
    let err = execute(&dir, DeviceChoice::Cpu, None).unwrap_err();
    assert!(err.to_string().contains("contained"));
    fs::write(config_path, config.to_string()).unwrap();
    let mut study: Value = serde_json::from_slice(&fs::read(&response_path).unwrap()).unwrap();
    study["fields"][0]["boundaries"][0]["dirichlet"] = json!(2e-6);
    fs::write(&response_path, study.to_string()).unwrap();
    let err = execute(&dir, DeviceChoice::Cpu, None).unwrap_err();
    assert!(err.to_string().contains("/fields"), "{err}");
    study["cells"]["split_step"] = json!(1800.);
    study["voxel"]["exclusive"]["step_s"] = json!(1800.);
    study["time"]["dt"] = json!(900.);
    fs::write(response_path, study.to_string()).unwrap();
    let err = execute(&dir, DeviceChoice::Cpu, None).unwrap_err();
    assert!(err.to_string().contains("900 s"), "{err}");
}
