//! Our 2D mesher against Mmg on the 2D scenes given as arguments.
//!
//! `cargo run --release -p mesher --example mesh2d_compare -- <scene.json>...`
//!
//! For each scene with a 2D domain (a `polygons` source, or 2D lobules) the domain and the size
//! field come from [`mesh::plane_domain`], as `voxstrata` meshes them. Two meshers run on them:
//! `own` is [`mesher::generate`]; `mmg` is [`mesher::triangulate`], then [`mesher::adapt`] (Mmg
//! through PETSc), then [`mesher::improve`] and the quality. Each runs 5 times, alternating, and
//! prints one JSON line with the quality of its mesh and `seconds`, the median of the 5 times.
//! A scene without a 2D domain (a gmsh file, a 3D scene) is reported on stderr and skipped; a
//! scene which cannot be loaded or meshed is reported too, and the exit status is then 1.

use std::time::Instant;

use contracts::{MeshSource, Scene};
use mesher::{Domain, Quality, Size, TaggedMesh};
use petsc::Petsc;
use serde::Serialize;

/// The runs of each mesher per scene.
const RUNS: usize = 5;

/// One line of the output.
#[derive(Serialize)]
struct Line<'a> {
    scene: &'a str,
    mesher: &'a str,
    vertices: usize,
    triangles: usize,
    min_angle_deg: f64,
    min_sicn: f64,
    mean_sicn: f64,
    edge_ratio: Option<[f64; 2]>,
    seconds: f64,
}

/// The mesh and quality of `mesher` on `domain` and `size`, and the seconds it took.
fn run(
    petsc: &Petsc,
    mesher: &str,
    domain: &Domain,
    size: &Size,
) -> Result<(TaggedMesh, Quality, f64), String> {
    let start = Instant::now();
    let (mesh, quality) = match mesher {
        "own" => mesher::generate(domain, size).map_err(|e| e.to_string())?,
        _ => {
            let input = mesher::triangulate(domain, size).map_err(|e| e.to_string())?;
            let mut mesh = mesher::adapt(petsc, &input, size).map_err(|e| e.to_string())?;
            mesher::improve(&mut mesh, size);
            let quality = mesh.quality(Some(size)).map_err(|e| e.to_string())?;
            (mesh, quality)
        }
    };
    Ok((mesh, quality, start.elapsed().as_secs_f64()))
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: mesh2d_compare <scene.json>...");
        std::process::exit(2);
    }
    let petsc = Petsc::init(&[]).expect("PETSc initializes");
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
        let meshers = ["own", "mmg"];
        let mut seconds = [Vec::new(), Vec::new()];
        let mut results: [Option<(TaggedMesh, Quality)>; 2] = [None, None];
        'runs: for _ in 0..RUNS {
            for (i, mesher) in meshers.iter().enumerate() {
                match run(&petsc, mesher, &domain, &size) {
                    Ok((mesh, quality, s)) => {
                        seconds[i].push(s);
                        if let Some((first, _)) = &results[i] {
                            assert!(*first == mesh, "{path}: {mesher}: two runs differ");
                        }
                        results[i] = Some((mesh, quality));
                    }
                    Err(e) => {
                        eprintln!("{path}: {mesher}: {e}");
                        failed = true;
                        break 'runs;
                    }
                }
            }
        }
        for (i, mesher) in meshers.iter().enumerate() {
            let Some((_, q)) = &results[i] else { continue };
            if seconds[i].len() < RUNS {
                continue;
            }
            seconds[i].sort_by(f64::total_cmp);
            let line = Line {
                scene: path,
                mesher,
                vertices: q.vertices,
                triangles: q.triangles,
                min_angle_deg: q.min_angle_deg,
                min_sicn: q.min_sicn,
                mean_sicn: q.mean_sicn,
                edge_ratio: q.edge_ratio,
                seconds: seconds[i][RUNS / 2],
            };
            let line = serde_json::to_string(&line).expect("a line serializes");
            println!("{line}");
        }
    }
    if failed {
        std::process::exit(1);
    }
}
