//! The layout of a vessel set and its build record: both layouts are found, an ambiguous or
//! empty directory is refused, and the recorded hashes are checked before anything is read.

use std::fs;
use std::path::Path;

use geometry::import::vessel_set::{BuildInfo, VesselSet};

mod common;
use common::test_dir;

const SET: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../testdata/vessels/Cube_quad_10"
);

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn graphs() -> std::path::PathBuf {
    Path::new(SET).join("graphs")
}

#[test]
fn graphs_layout_found() {
    let set = VesselSet::locate(Path::new(SET)).unwrap();
    assert!(set.arrow_dir.ends_with("graphs"));
    assert!(set.build_info.is_some());
}

#[test]
fn flat_layout_found() {
    let tmp = test_dir();
    copy_dir(&graphs(), tmp.path());
    let set = VesselSet::locate(tmp.path()).unwrap();
    assert_eq!(set.arrow_dir, set.dir);
    assert!(set.build_info.is_some());
}

#[test]
fn ambiguous_layout_refused() {
    let tmp = test_dir();
    copy_dir(&graphs(), &tmp.path().join("graphs"));
    copy_dir(&graphs(), tmp.path());
    let msg = VesselSet::locate(tmp.path()).unwrap_err().to_string();
    assert!(
        msg.contains(&tmp.path().join("graphs").display().to_string()),
        "{msg}"
    );
    assert!(
        msg.contains(&tmp.path().join("A.arrow").display().to_string()),
        "{msg}"
    );
}

#[test]
fn no_arrow_refused() {
    let tmp = test_dir();
    let msg = VesselSet::locate(tmp.path()).unwrap_err().to_string();
    assert!(msg.contains(&tmp.path().display().to_string()), "{msg}");
}

#[test]
fn verified_set_returns_the_files_read() {
    let set = VesselSet::locate(Path::new(SET)).unwrap();
    let records = set.verify().unwrap();
    let names: Vec<_> = records
        .iter()
        .map(|r| {
            Path::new(&r.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    for name in [
        "A.arrow",
        "B.arrow",
        "P.arrow",
        "V.arrow",
        "T.arrow",
        "cube_1.5L.ply",
    ] {
        assert!(names.iter().any(|n| n == name), "{name} in {names:?}");
    }
    assert!(records.iter().all(|r| r.sha256.len() == 64));
}

#[test]
fn stale_file_refused() {
    let tmp = test_dir();
    copy_dir(&graphs(), tmp.path());
    let mut bytes = fs::read(tmp.path().join("A.arrow")).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(tmp.path().join("A.arrow"), bytes).unwrap();
    let set = VesselSet::locate(tmp.path()).unwrap();
    let msg = set.verify().unwrap_err().to_string();
    assert!(msg.contains("A.arrow"), "{msg}");
    assert!(
        msg.contains("36e5c52525515db1ab13b56145c5f511ef82609859e8019aa64a93009142291d"),
        "{msg}"
    );
}

#[test]
fn stale_hull_refused() {
    let tmp = test_dir();
    copy_dir(Path::new(SET), tmp.path());
    fs::write(tmp.path().join("cube_1.5L.ply"), b"ply\n").unwrap();
    let set = VesselSet::locate(tmp.path()).unwrap();
    let msg = set.verify().unwrap_err().to_string();
    assert!(msg.contains("cube_1.5L.ply"), "{msg}");
}

#[test]
fn missing_arrow_file_refused() {
    let tmp = test_dir();
    copy_dir(&graphs(), tmp.path());
    fs::remove_file(tmp.path().join("T.arrow")).unwrap();
    let set = VesselSet::locate(tmp.path()).unwrap();
    let msg = set.verify().unwrap_err().to_string();
    assert!(msg.contains("T.arrow"), "{msg}");
}

#[test]
fn optional_b_arrow_may_be_missing() {
    let tmp = test_dir();
    copy_dir(&graphs(), tmp.path());
    fs::remove_file(tmp.path().join("B.arrow")).unwrap();
    let set = VesselSet::locate(tmp.path()).unwrap();
    set.verify().unwrap();
}

#[test]
fn build_info_of_cube_quad_10_parses() {
    let b = BuildInfo::parse(include_str!(
        "../../../testdata/vessels/Cube_quad_10/graphs/build_info.toml"
    ))
    .unwrap();
    let p = &b.liver_parameters["pressures_mmHg.root_mmHg.A"];
    assert_eq!(p.value, 80.0);
    assert_eq!(p.unit, "mmHg");
    assert_eq!(
        b.liver_parameters["flows_L_per_min.root_L_per_min.P"].value,
        1.0
    );
    assert_eq!(
        b.liver_parameters["flows_L_per_min.root_L_per_min.P"].unit,
        "L/min"
    );
    assert_eq!(b.liver_parameters["blood_viscosity_Pa_s"].unit, "Pa*s");
    assert_eq!(b.liver_parameters["liver_volume_L"].unit, "L");
    assert_eq!(
        b.liver_parameters["flows_L_per_min.buffer_fraction"].unit,
        "1"
    );
    assert_eq!(b.liver_parameters["radii_mm.root_mm.V"].unit, "mm");
    assert!(b.outputs.contains_key("T"));
    assert_eq!(b.outputs["A"].file_name, "A.arrow");
    assert_eq!(b.scaling["A"]["radius_factor"], 0.655052237283911);
    assert_eq!(b.mesh_lo_hi_mm.unwrap()[1][0], 114.47142791748047);
    assert_eq!(b.mesh_input[0].file_name, "cube_1.5L.ply");
}

#[test]
fn unknown_unit_in_liver_parameters_refused() {
    let err = BuildInfo::parse("[liver_parameters.pressures_furlong.root_furlong]\nA = 1.0\n")
        .unwrap_err()
        .to_string();
    assert!(err.contains("pressures_furlong.root_furlong.A"), "{err}");
}
