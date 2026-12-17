//! The layout of a vessel set and its build record: both layouts are found, an ambiguous or
//! empty directory is refused, and the recorded hashes are checked before anything is read.

use std::fs;
use std::path::Path;

use geometry::import::vessel_set::{BuildInfo, VesselSet};
use geometry::units::{PA_PER_MMHG, UM3_PER_S_PER_L_PER_MIN};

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
    // A vessel set that is none is a fault of the input, not of a geometry.
    assert!(!msg.contains("invalid geometry"), "{msg}");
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
        "build_info.toml",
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
    let p = |key: &str| {
        let q = b
            .params
            .get(key)
            .unwrap_or_else(|| panic!("{key} in {:?}", b.params.keys()));
        (q.value, q.unit.as_str())
    };
    // Every value in its reference unit, under its key without the unit suffixes.
    assert_eq!(p("pressures.root.A"), (80.0 * PA_PER_MMHG, "Pa"));
    assert_eq!(p("flows.root.P"), (UM3_PER_S_PER_L_PER_MIN, "um^3/s"));
    assert_eq!(p("blood_viscosity").1, "Pa*s");
    assert_eq!(p("liver_volume").1, "um^3");
    assert_eq!(p("flows.buffer_fraction").1, "1");
    assert_eq!(p("radii.root.V").1, "um");
    // The scaling of each tree: its pressures, flows and volumes converted, its factors and
    // ratios dimensionless.
    assert_eq!(p("scaling.A.radius_factor"), (0.655052237283911, "1"));
    assert_eq!(p("scaling.A.volume_ratio").1, "1");
    assert_eq!(p("scaling.A.p_root"), (80.0 * PA_PER_MMHG, "Pa"));
    assert_eq!(p("scaling.A.Q_root").1, "um^3/s");
    assert_eq!(p("scaling.A.mesh_volume").1, "um^3");
    // The hull's corners in um.
    assert_eq!(p("hull.lo.x"), (0.0, "um"));
    assert_eq!(p("hull.hi.z"), (114.47142791748047 * 1000.0, "um"));
    for key in b.params.keys() {
        for suffix in ["_mmHg", "_mm", "_L", "_L_per_min", "_Pa_s"] {
            assert!(
                !key.split('.').any(|s| s.ends_with(suffix)),
                "{key} keeps the suffix {suffix}"
            );
        }
    }
    assert!(b.outputs.contains_key("T"));
    assert_eq!(b.outputs["A"].file_name, "A.arrow");
    assert_eq!(b.mesh_input[0].file_name, "cube_1.5L.ply");
}

#[test]
fn unknown_unit_in_liver_parameters_refused() {
    let err = BuildInfo::parse("[liver_parameters.pressures_furlong.root_furlong]\nA = 1.0\n")
        .unwrap_err()
        .to_string();
    assert!(err.contains("pressures_furlong.root_furlong.A"), "{err}");
}

/// The refusal of a set whose build record is `text`, as `VesselSet::locate` gives it.
fn refusal_of_build_info(text: &str) -> (String, String) {
    let tmp = test_dir();
    fs::write(tmp.path().join("A.arrow"), b"").unwrap();
    let info = tmp.path().join("build_info.toml");
    fs::write(&info, text).unwrap();
    let err = VesselSet::locate(tmp.path()).unwrap_err().to_string();
    (err, info.display().to_string())
}

#[test]
fn scaling_key_without_unit_refused_naming_key_and_file() {
    let (err, file) = refusal_of_build_info("[outputs.A.scaling]\nsteepness = 2.0\n");
    assert!(err.contains("outputs.A.scaling.steepness"), "{err}");
    assert!(err.contains(&file), "{err}");
    assert!(!err.contains("invalid geometry"), "{err}");
}

#[test]
fn keys_equal_without_their_suffixes_refused() {
    let (err, file) = refusal_of_build_info(
        "[liver_parameters.flows_L_per_min]\ntotal_L_per_min = 1.0\ntotal_L = 2.0\n",
    );
    assert!(err.contains("flows_L_per_min.total_L_per_min"), "{err}");
    assert!(err.contains("flows_L_per_min.total_L"), "{err}");
    assert!(err.contains("flows.total"), "{err}");
    assert!(err.contains(&file), "{err}");
}

#[test]
fn non_finite_parameter_refused_naming_key_and_file() {
    for (text, key) in [
        (
            "[liver_parameters]\nliver_volume_L = nan\n",
            "liver_volume_L",
        ),
        (
            "[outputs.A.scaling]\nradius_factor = inf\n",
            "radius_factor",
        ),
        (
            "[mesh]\nlength_unit = \"mm\"\nlo = [0.0, -inf, 0.0]\nhi = [1.0, 1.0, 1.0]\n",
            "mesh.lo",
        ),
    ] {
        let (err, file) = refusal_of_build_info(text);
        assert!(err.contains(key) && err.contains("finite"), "{err}");
        assert!(err.contains(&file), "{err}");
    }
}

#[test]
fn hull_in_its_recorded_unit() {
    let b = BuildInfo::parse(
        "[mesh]\nlength_unit = \"um\"\nlo = [1.0, 2.0, 3.0]\nhi = [4.0, 5.0, 6.0]\n",
    )
    .unwrap();
    assert_eq!(b.params["hull.lo.y"].value, 2.0);
    assert_eq!(b.params["hull.hi.z"].value, 6.0);
    assert_eq!(b.params["hull.hi.z"].unit, "um");
    let (err, _) = refusal_of_build_info(
        "[mesh]\nlength_unit = \"furlong\"\nlo = [0.0, 0.0, 0.0]\nhi = [1.0, 1.0, 1.0]\n",
    );
    assert!(
        err.contains("mesh.length_unit") && err.contains("furlong"),
        "{err}"
    );
}
