//! Our isosurface stuffing against Mmg on the 3D lobule scenes given as arguments: a report of
//! their meshes and times.
//!
//! `cargo run --release -p mesher --example mesh3d_compare -- [--runs <n>] <scene.json>...`
//!
//! For each scene of 3D lobules the domain comes from [`mesher::lobule_volume_domain`], as
//! `voxstrata` meshes it, and each mesher meshes it `n` times (3 by default): the stuffing
//! ([`mesher::stuff_volume`] at the spacing of [`mesher::StuffOptions::for_domain`], what
//! [`mesher::generate_volume`] runs for `"mesher": "own"`) and Mmg ([`mesher::generate_volume`]
//! with [`mesher::VolumeMesher::Mmg`]). Every run is a process of its own (this program again,
//! with `--one <own|mmg> <scene.json>`), and the meshers alternate: own, Mmg, own, Mmg, ...
//!
//! It prints one JSON line per scene and mesher: the counts, the smallest and the largest
//! dihedral angle, the share of tetrahedra whose angles are all at least 15 degrees, the
//! histogram of all dihedral angles (`dihedral_histogram`: the counts of angles in [0, 10),
//! [10, 20), ..., [170, 180] degrees, six per tetrahedron), the face error (`face_error_um`: the
//! largest `|f|` at the centroid and the edge midpoints of every boundary face, `f` the smallest
//! of the level sets and the distances to the planes, as `StuffReport::face_error_um`) against
//! the bound Mmg's cut gets (`hausdorff_um`, the smallest of the level sets), the volume, and
//! `seconds`, the median of the times of the mesher (the domain built before the clock starts),
//! with every time in `runs_seconds`. For the stuffing also the spacing and the counts of its
//! report. It fails unless the runs of a mesher give the same mesh, bit for bit.
//!
//! A scene without 3D lobules is reported on stderr and skipped; a scene which cannot be loaded or
//! meshed is reported too, and the exit status is then 1.

use std::process::Command;
use std::time::Instant;

use contracts::{MeshSource, Scene};
use lobules::Lobules3d;
use mesher::{
    StuffOptions, TetMesh, VolumeDomain, VolumeMesher, generate_volume, lobule_volume_domain,
    stuff_volume, tetrahedron_volume,
};
use serde::{Deserialize, Serialize};

type P3 = [f64; 3];

/// The runs per scene and mesher, unless `--runs` says otherwise.
const RUNS: usize = 3;

/// The bins of the dihedral histogram, 10 degrees each.
const BINS: usize = 18;

/// What the stuffing reported (`StuffReport`), for its line.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Stuffing {
    h_um: f64,
    lattice_points: usize,
    refused: usize,
    steiner: usize,
    unbracketed_cuts: usize,
    accuracy_met: bool,
    face_error_um: f64,
}

/// One mesh of one scene by one mesher, in one process.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Run {
    scene: String,
    mesher: String,
    vertices: usize,
    tetrahedra: usize,
    min_dihedral_deg: f64,
    max_dihedral_deg: f64,
    dihedral_15_share: f64,
    dihedral_histogram: [usize; BINS],
    face_error_um: f64,
    hausdorff_um: f64,
    volume_um3: f64,
    seconds: f64,
    /// FNV-1a over the vertices (bits) and the tetrahedra: equal for equal meshes.
    hash: String,
    stuffing: Option<Stuffing>,
}

/// One line of the output: a scene and a mesher over its runs.
#[derive(Serialize)]
struct Line {
    #[serde(flatten)]
    run: Run,
    runs_seconds: Vec<f64>,
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The six dihedral angles of the tetrahedron `p` in degrees (as the mesher's quality measures
/// them: the angle between the directions to the other two vertices, perpendicular to the edge).
fn dihedral_angles(p: [P3; 4]) -> [f64; 6] {
    const EDGES: [[usize; 4]; 6] = [
        [0, 1, 2, 3],
        [0, 2, 1, 3],
        [0, 3, 1, 2],
        [1, 2, 0, 3],
        [1, 3, 0, 2],
        [2, 3, 0, 1],
    ];
    EDGES.map(|[a, b, c, d]| {
        let e = sub(p[b], p[a]);
        let ee = dot(e, e);
        let normal = |q: P3| {
            let u = sub(q, p[a]);
            let s = dot(u, e) / ee;
            [u[0] - s * e[0], u[1] - s * e[1], u[2] - s * e[2]]
        };
        let (u, w) = (normal(p[c]), normal(p[d]));
        let x = cross(u, w);
        libm::atan2(dot(x, x).sqrt(), dot(u, w)).to_degrees()
    })
}

/// The histogram of the dihedral angles of `mesh` (six per tetrahedron) in [`BINS`] bins of 10
/// degrees, the last one closed.
fn histogram(mesh: &TetMesh) -> [usize; BINS] {
    let mut bins = [0; BINS];
    for t in &mesh.tetrahedra {
        for angle in dihedral_angles(t.map(|v| mesh.vertices[v as usize])) {
            bins[((angle / 10.0) as usize).min(BINS - 1)] += 1;
        }
    }
    bins
}

/// The face error of `mesh` against `domain` (see the module documentation).
fn face_error(domain: &VolumeDomain, mesh: &TetMesh) -> f64 {
    let [lo, hi] = domain.bounds;
    let f = |x: P3| {
        (domain.level_sets.iter())
            .fold((x[2] - lo[2]).min(hi[2] - x[2]), |v, l| v.min((l.value)(x)))
    };
    let middle = |a: P3, b: P3| [0, 1, 2].map(|i| 0.5 * (a[i] + b[i]));
    let mut worst: f64 = 0.0;
    for face in &mesh.faces {
        let p = face.map(|v| mesh.vertices[v as usize]);
        let centroid = [0, 1, 2].map(|i| (p[0][i] + p[1][i] + p[2][i]) / 3.0);
        for x in [
            centroid,
            middle(p[0], p[1]),
            middle(p[1], p[2]),
            middle(p[2], p[0]),
        ] {
            worst = worst.max(f(x).abs());
        }
    }
    worst
}

/// FNV-1a over the vertices (bits) and the tetrahedra of `mesh`.
fn hash(mesh: &TetMesh) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut eat = |x: u64| {
        for b in x.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    mesh.vertices
        .iter()
        .flatten()
        .for_each(|c| eat(c.to_bits()));
    mesh.tetrahedra
        .iter()
        .flatten()
        .for_each(|&v| eat(v.into()));
    h
}

/// Meshes the scene `path` once with `mesher` (`own` or `mmg`) and prints its [`Run`].
fn one(mesher: &str, path: &str) -> Result<(), String> {
    let scene = Scene::load(path).map_err(|e| e.to_string())?;
    let MeshSource::Lobules(spec) = &scene.mesh else {
        return Err("no lobules".into());
    };
    if scene.dimension != 3 {
        return Err("not 3D".into());
    }
    let lobules = Lobules3d::new(spec).map_err(|e| e.to_string())?;
    let mut domain = lobule_volume_domain(&lobules, spec);
    let start = Instant::now();
    let (mesh, quality, stuffing) = match mesher {
        "own" => {
            domain.mesher = VolumeMesher::Stuffing;
            let options = StuffOptions::for_domain(&domain).map_err(|e| e.to_string())?;
            let (mesh, quality, report) =
                stuff_volume(&domain, &options, &mut |_| {}).map_err(|e| e.to_string())?;
            let stuffing = Stuffing {
                h_um: report.h_um,
                lattice_points: report.lattice_points,
                refused: report.refused,
                steiner: report.steiner,
                unbracketed_cuts: report.unbracketed_cuts,
                accuracy_met: report.accuracy_met,
                face_error_um: report.face_error_um,
            };
            (mesh, quality, Some(stuffing))
        }
        "mmg" => {
            domain.mesher = VolumeMesher::Mmg;
            let (mesh, quality) =
                generate_volume(&domain, &mut |_| {}).map_err(|e| e.to_string())?;
            (mesh, quality, None)
        }
        other => return Err(format!("no mesher {other}: own or mmg")),
    };
    let seconds = start.elapsed().as_secs_f64();
    let face_error_um = face_error(&domain, &mesh);
    if let Some(stuffing) = &stuffing {
        assert_eq!(
            face_error_um.to_bits(),
            stuffing.face_error_um.to_bits(),
            "{path}: the face error measured here is the stuffing's"
        );
    }
    let run = Run {
        scene: path.to_string(),
        mesher: mesher.to_string(),
        vertices: mesh.vertices.len(),
        tetrahedra: mesh.tetrahedra.len(),
        min_dihedral_deg: quality.min_dihedral_deg,
        max_dihedral_deg: quality.max_dihedral_deg,
        dihedral_15_share: quality.dihedral_15_share,
        dihedral_histogram: histogram(&mesh),
        face_error_um,
        hausdorff_um: (domain.level_sets.iter())
            .map(|l| l.hausdorff_um)
            .fold(f64::INFINITY, f64::min),
        volume_um3: (mesh.tetrahedra.iter())
            .map(|t| tetrahedron_volume(t.map(|v| mesh.vertices[v as usize])))
            .sum(),
        seconds,
        hash: format!("{:016x}", hash(&mesh)),
        stuffing,
    };
    println!("{}", serde_json::to_string(&run).expect("a run serializes"));
    Ok(())
}

/// Runs this program with `--one <mesher> <path>`: its [`Run`].
fn spawn(mesher: &str, path: &str) -> Result<Run, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let output = Command::new(exe)
        .args(["--one", mesher, path])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.lines().last().ok_or("no output")?;
    serde_json::from_str(line).map_err(|e| format!("{e}: {line}"))
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--one") && args.len() == 3 {
        if let Err(e) = one(&args[1], &args[2]) {
            eprintln!("{}: {}: {e}", args[2], args[1]);
            std::process::exit(1);
        }
        return;
    }
    let mut runs = RUNS;
    if args.first().map(String::as_str) == Some("--runs") && args.len() >= 2 {
        runs = args[1].parse().unwrap_or_else(|_| {
            eprintln!("--runs takes a number");
            std::process::exit(2)
        });
        args.drain(..2);
    }
    if args.is_empty() || runs == 0 {
        eprintln!("usage: mesh3d_compare [--runs <n>] <scene.json>...");
        std::process::exit(2);
    }
    let mut failed = false;
    for path in &args {
        match Scene::load(path) {
            Ok(scene) if scene.dimension == 3 && matches!(scene.mesh, MeshSource::Lobules(_)) => {}
            Ok(scene) => {
                eprintln!(
                    "{path}: skipped: no 3D lobules (a scene of dimension {})",
                    scene.dimension
                );
                continue;
            }
            Err(e) => {
                eprintln!("{path}: {e}");
                failed = true;
                continue;
            }
        }
        let meshers = ["own", "mmg"];
        let mut done: [Vec<Run>; 2] = [Vec::new(), Vec::new()];
        'runs: for _ in 0..runs {
            for (k, mesher) in meshers.iter().enumerate() {
                match spawn(mesher, path) {
                    Ok(run) => done[k].push(run),
                    Err(e) => {
                        eprintln!("{path}: {mesher}: {e}");
                        failed = true;
                        break 'runs;
                    }
                }
            }
        }
        for (k, mesher) in meshers.iter().enumerate() {
            let all = &done[k];
            if all.len() < runs {
                continue;
            }
            if let Some(other) = all.iter().find(|r| r.hash != all[0].hash) {
                eprintln!(
                    "{path}: {mesher}: two runs differ ({} and {})",
                    all[0].hash, other.hash
                );
                failed = true;
                continue;
            }
            let mut seconds: Vec<f64> = all.iter().map(|r| r.seconds).collect();
            let runs_seconds = seconds.clone();
            seconds.sort_by(f64::total_cmp);
            let mut run = all[0].clone();
            run.seconds = seconds[runs / 2];
            let line = Line { run, runs_seconds };
            println!(
                "{}",
                serde_json::to_string(&line).expect("a line serializes")
            );
        }
    }
    if failed {
        std::process::exit(1);
    }
}
