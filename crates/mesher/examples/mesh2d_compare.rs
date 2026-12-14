//! Our 2D mesher on the 2D scenes given as arguments: a report of its meshes and times, to compare
//! against other meshers' reports.
//!
//! `cargo run --release -p mesher --example mesh2d_compare -- <scene.json>...`
//!
//! For each scene with a 2D domain (a `polygons` source, or 2D lobules) the domain and the size
//! field come from [`mesh::plane_domain`], as `voxstrata` meshes them, and [`mesher::generate`]
//! (the line `"mesher": "own"`) meshes them 5 times. It prints one JSON line with the quality of
//! its mesh, its largest angle (`max_angle_deg`), the histogram of all its angles
//! (`angle_histogram`: the counts of angles in [0, 10), [10, 20), ..., [170, 180] degrees, three
//! per triangle) and `seconds`, the median of the 5 times, and fails unless the 5 meshes are
//! equal.
//! A scene without a 2D domain (a gmsh file, a 3D scene) is reported on stderr and skipped; a
//! scene which cannot be loaded or meshed is reported too, and the exit status is then 1.

use std::time::Instant;

use contracts::{MeshSource, Scene};
use mesher::{Quality, TaggedMesh};
use serde::Serialize;

/// The runs per scene.
const RUNS: usize = 5;

/// The name of the mesher in the output.
const MESHER: &str = "own";

/// The bins of the angle histogram, 10 degrees each.
const BINS: usize = 18;

/// The largest angle of `mesh` in degrees and the histogram of its angles (three per triangle)
/// in [`BINS`] bins of 10 degrees, the last one closed.
fn angles(mesh: &TaggedMesh) -> (f64, [usize; BINS]) {
    let mut max = 0.0_f64;
    let mut histogram = [0; BINS];
    for t in &mesh.triangles {
        let p = t.map(|v| mesh.vertices[v as usize]);
        for i in 0..3 {
            let (a, b, c) = (p[i], p[(i + 1) % 3], p[(i + 2) % 3]);
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
            let cross = (u[0] * v[1] - u[1] * v[0]).abs();
            let angle = cross.atan2(u[0] * v[0] + u[1] * v[1]).to_degrees();
            max = max.max(angle);
            histogram[((angle / 10.0) as usize).min(BINS - 1)] += 1;
        }
    }
    (max, histogram)
}

/// One line of the output.
#[derive(Serialize)]
struct Line<'a> {
    scene: &'a str,
    mesher: &'a str,
    vertices: usize,
    triangles: usize,
    min_angle_deg: f64,
    max_angle_deg: f64,
    angle_histogram: [usize; BINS],
    min_sicn: f64,
    mean_sicn: f64,
    edge_ratio: Option<[f64; 2]>,
    seconds: f64,
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: mesh2d_compare <scene.json>...");
        std::process::exit(2);
    }
    let mut failed = false;
    for path in &paths {
        let scene = match Scene::load(path) {
            Ok(scene) => scene,
            Err(e) => {
                eprintln!("{path}: {e}");
                failed = true;
                continue;
            }
        };
        let plane = scene.dimension == 2
            && matches!(
                scene.mesh,
                MeshSource::Polygons { .. } | MeshSource::Lobules(_)
            );
        if !plane {
            eprintln!(
                "{path}: skipped: no 2D domain (a scene of dimension {} whose mesh is no polygons \
                 or lobules source)",
                scene.dimension
            );
            continue;
        }
        let (domain, size) = match mesh::plane_domain(&scene) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{path}: {e}");
                failed = true;
                continue;
            }
        };
        let mut seconds = Vec::with_capacity(RUNS);
        let mut result: Option<(TaggedMesh, Quality)> = None;
        for _ in 0..RUNS {
            let start = Instant::now();
            match mesher::generate(&domain, &size) {
                Ok((mesh, quality)) => {
                    seconds.push(start.elapsed().as_secs_f64());
                    if let Some((first, _)) = &result {
                        assert!(*first == mesh, "{path}: {MESHER}: two runs differ");
                    }
                    result = Some((mesh, quality));
                }
                Err(e) => {
                    eprintln!("{path}: {MESHER}: {e}");
                    failed = true;
                    break;
                }
            }
        }
        let Some((mesh, q)) = &result else { continue };
        if seconds.len() < RUNS {
            continue;
        }
        seconds.sort_by(f64::total_cmp);
        let (max_angle_deg, angle_histogram) = angles(mesh);
        let line = Line {
            scene: path,
            mesher: MESHER,
            vertices: q.vertices,
            triangles: q.triangles,
            min_angle_deg: q.min_angle_deg,
            max_angle_deg,
            angle_histogram,
            min_sicn: q.min_sicn,
            mean_sicn: q.mean_sicn,
            edge_ratio: q.edge_ratio,
            seconds: seconds[RUNS / 2],
        };
        let line = serde_json::to_string(&line).expect("a line serializes");
        println!("{line}");
    }
    if failed {
        std::process::exit(1);
    }
}
