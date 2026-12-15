use std::path::Path;

use contracts::{Scene, Study, check_voxels};
use serde_json::{Value, json};

fn input() -> Value {
    serde_json::from_str(include_str!(
        "../../../testdata/studies/hcc_browser_exclusive/4nM.study.json"
    ))
    .unwrap()
}

fn load(value: Value) -> Result<Study, contracts::ContractError> {
    Study::from_value(value, Path::new("exclusive.study.json"))
}

#[test]
fn exclusive_hcc_has_a_fixed_event_clock_independent_of_output_density() {
    let study = load(input()).unwrap();
    let scene: Scene = serde_json::from_str(include_str!(
        "../../../testdata/studies/hcc_browser_exclusive/scene.json"
    ))
    .unwrap();
    check_voxels(&study, &scene).unwrap();
    let mut sparse = input();
    sparse["time"]["outputs"] = json!([0, 86400, 2419200]);
    assert_eq!(
        load(sparse).unwrap().voxel.unwrap().exclusive,
        study.voxel.unwrap().exclusive
    );
}

#[test]
fn exclusive_rejects_misaligned_outputs_and_ambiguous_starts() {
    let mut value = input();
    value["time"]["outputs"] = json!([0, 3500, 2419200]);
    assert!(load(value).unwrap_err().to_string().contains("aligned"));
    let mut value = input();
    value["time"]["dt"] = json!(1000);
    assert!(load(value).unwrap_err().to_string().contains("time.dt"));
    let mut value = input();
    value["voxel"]["initial_states"] = json!([
        {"id":"integral_hazard_sensitive_death", "center_um":[1500,1500,1500],
        "radius_um":500,"inside":1,"outside":0}
    ]);
    assert!(
        load(value)
            .unwrap_err()
            .to_string()
            .contains("owns its cellular state map")
    );
}

#[test]
fn exclusive_validates_probabilities_and_version() {
    for (field, invalid) in [
        ("tumor_fraction", json!(1.1)),
        ("resistant_fraction", json!(-0.1)),
        ("step_s", json!(0)),
        ("semiaxes_um", json!([500, 0, 500])),
        ("version", json!("exclusive/2")),
    ] {
        let mut value = input();
        value["voxel"]["exclusive"][field] = invalid;
        assert!(load(value).is_err(), "accepted invalid {field}");
    }
}

#[test]
fn vascular_coupling_cannot_run_as_a_dynamic_channel() {
    let mut study = input();
    study["voxel"]["exclusive"]["coupling"] = json!("fixed_vascular");
    let scene: Scene = serde_json::from_str(include_str!(
        "../../../testdata/studies/hcc_browser_exclusive/scene.json"
    ))
    .unwrap();
    let err = check_voxels(&load(study).unwrap(), &scene).unwrap_err();
    assert!(err.to_string().contains("fixed_vascular"));
}
