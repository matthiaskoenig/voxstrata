//! The shipped voxel studies of set 10 as the run tests write them: into a scratch directory,
//! with their scene at a voxel size of the test's choosing, and the vessel set and the cell model
//! by their absolute paths.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// An empty directory for the test `name` of the test binary `binary`, under the target's
/// temporary directory.
pub fn scratch(binary: &str, name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("voxel-{binary}-{name}"));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The shipped study of set 10 in `mode` (`beads` or `trees`), the transport alone, at
/// `voxel_um`, changed by `change`, written into `dir` ([`shipped_named_study`]). Returns the
/// study's path.
pub fn shipped_study(
    dir: &Path,
    mode: &str,
    voxel_um: f64,
    change: impl FnOnce(&mut Value),
) -> PathBuf {
    shipped_named_study(dir, &format!("vessels_10_ged_{mode}"), voxel_um, change)
}

/// The shipped voxel study `name` (`testdata/studies/voxels/<name>.study.json`) at `voxel_um`,
/// changed by `change`, written into `dir` as `<name>.study.json` with its scene as
/// `<name>.scene.json` (the vessel set by its absolute path) and its cell model, where it has
/// cells, by its absolute path. Returns the study's path.
pub fn shipped_named_study(
    dir: &Path,
    name: &str,
    voxel_um: f64,
    change: impl FnOnce(&mut Value),
) -> PathBuf {
    let voxels = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/studies/voxels");
    let read = |file: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(voxels.join(file)).unwrap()).unwrap()
    };
    let absolute = |relative: &Value| -> Value {
        let path = voxels
            .join(relative.as_str().unwrap())
            .canonicalize()
            .unwrap();
        Value::from(path.display().to_string())
    };
    let mut study = read(&format!("{name}.study.json"));
    let mut scene = read(study["scene"].as_str().unwrap());
    scene["mesh"]["path"] = absolute(&scene["mesh"]["path"]);
    scene["mesh"]["voxel_um"] = Value::from(voxel_um);
    study["scene"] = Value::from(format!("{name}.scene.json"));
    if let Some(cells) = study.get_mut("cells") {
        cells["model"] = absolute(&cells["model"]);
    }
    change(&mut study);
    std::fs::write(dir.join(format!("{name}.scene.json")), scene.to_string()).unwrap();
    let path = dir.join(format!("{name}.study.json"));
    std::fs::write(&path, study.to_string()).unwrap();
    path
}

/// Two hourly steps of the shipped tree model, with the original geometry,
/// clocks and initial founder distribution.
pub fn exclusive_tree(dose_nm: u32) -> Value {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/studies/hcc_tree");
    let mut study: Value = serde_json::from_slice(
        &std::fs::read(fixture.join(format!("{dose_nm}nM.study.json"))).unwrap(),
    )
    .unwrap();
    study["scene"] = json!(fixture.join("scene.json"));
    study["cells"]["model"] = json!(fixture.join("hcc_vascular.xml"));
    study["time"]["end"] = json!(7200.);
    study["time"]["outputs"] = json!([0., 3600., 7200.]);
    study
}

/// A piecewise-linear arterial pulse train and a distinct affine portal
/// profile. Each delivers a 4 nM mean over two hours. At one hour only
/// the portal concentration mean differs, at 2 nM.
pub fn exclusive_tree_profiles() -> Value {
    let mut study = exclusive_tree(4);
    let peaks: Vec<_> = (0..=16)
        .map(|i| json!([450 * i, if i % 2 == 0 { 0. } else { 8e-6 }]))
        .collect();
    study["time"]["dt"] = json!(900.);
    study["fields"][0]["boundaries"] = json!([]);
    study["voxel"]["inflow_sampling"] = json!("step_mean");
    study["voxel"]["inflow"] = json!([
        {"tag":"A_root","field":"lenvatinib","points":peaks},
        {"tag":"P_root","field":"lenvatinib","points":[[0.,0.],[7200.,8e-6]]}
    ]);
    study
}
