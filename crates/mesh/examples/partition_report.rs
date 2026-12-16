//! Our partitioner on the mesh of a study: `partition_report <study.json>`, under
//! `mpiexec -n P`.
//!
//! Process 0 makes the coarse mesh of the study's scene once ([`mesh_serial`]), and our
//! partitioner ([`mesh::PARTITIONER`]) distributes it, refined at the study's refinements
//! ([`Mesh::from_dm`]). Process 0 prints one JSON line:
//!
//! ```text
//! {"partitioner": "voxstrata-multilevel", "ranks": P, "owned_imbalance": <ratio> | null,
//!  "halo_imbalance": <ratio> | null, "halo_total": <n>, "edge_cut": <n>,
//!  "cell_imbalance": <ratio>, "partition_seconds": <s>, "seconds": <s>}
//! ```
//!
//! - `owned_imbalance` and `halo_imbalance`: [`Partition::imbalance`] (the most over the fewest
//!   owned vertices and halo vertices of the finest level of a process);
//! - `halo_total`: the ghost vertices of the finest level, summed over the processes
//!   ([`Partition::ghost_vertices`]);
//! - `edge_cut`: the faces of the coarse level between cells of two processes
//!   ([`Partition::edge_cut`]);
//! - `cell_imbalance`: the most coarse cells of a process over their mean;
//! - `partition_seconds`: the time process 0 spends computing the partition alone
//!   ([`mesh::partition_cells`]: the dual graph and our partitioner, on a fresh copy of the
//!   coarse mesh before the 2D split of pinched vertices), from a barrier on;
//! - `seconds`: the time process 0 spends in [`Mesh::from_dm`] from a barrier on: partitioning,
//!   distributing and refining.
//!
//! If our partitioner refuses the mesh (for fewer cells than processes), the line is
//! `{"partitioner", "ranks", "skipped": "<message>"}` instead. The example asserts that no
//! process holds more coarse cells than `ceil(1.01 cells / P)` ([`partition::DEFAULT_BALANCE`]).
//! Process 0 writes the number of coarse cells to stderr.
//!
//! Once `partition_compare`, it compared ours with the graph partitioner PETSc was built with
//! before: that measurement is recorded in `docs/results/2026-12-13-own-partitioner.md`.

use std::error::Error;
use std::process::ExitCode;
use std::time::Instant;

use contracts::{Scene, Study};
use mesh::{Mesh, MeshError, Partition, mesh_serial};
use mesher::generated_to_dm;
use petsc::sys::PetscInt;
use petsc::{Comm, Petsc};
use serde_json::{Value, json};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [study] = &args[..] else {
        eprintln!("usage: partition_report <study.json>");
        return ExitCode::from(2);
    };
    match run(study) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(study: &str) -> Result<(), Box<dyn Error>> {
    let petsc = Petsc::init(&[])?;
    petsc.abort_world_on_panic(1);
    let comm = petsc.comm();
    let study = Study::load(study)?;
    let scene = Scene::load(&study.scene)?;
    let refinements = study.mesh.refinements;

    let generated = (comm.rank() == 0).then(|| mesh_serial(&petsc, &scene, None, &mut |_| {}));
    // Process 0's outcome on every process: the others would wait for its mesh forever.
    let failed = matches!(generated, Some(Err(_)));
    if comm.max_int(PetscInt::from(failed))? != 0 {
        return Err(match generated {
            Some(Err(e)) => e.into(),
            _ => "process 0 cannot make the mesh".into(),
        });
    }
    let generated = generated.transpose()?.map(|(mesh, _quality, _mesher)| mesh);

    let partition_seconds = partition_alone(&petsc, generated.as_ref())?;
    let line = distributed(&petsc, generated.as_ref(), refinements, partition_seconds)?;
    if comm.rank() == 0 {
        println!("{line}");
    }
    Ok(())
}

/// The JSON line of the distribution of a fresh copy of the coarse mesh `generated` at
/// `refinements` refinements by ours, whose partition alone took `partition_seconds`.
/// Collective.
fn distributed(
    petsc: &Petsc,
    generated: Option<&mesher::GeneratedMesh>,
    refinements: u32,
    partition_seconds: Option<f64>,
) -> Result<Value, Box<dyn Error>> {
    let comm = petsc.comm();
    let coarse = generated_to_dm(generated, &comm)?;
    comm.barrier()?;
    let started = Instant::now();
    let mesh = Mesh::from_dm(petsc, coarse, refinements);
    let seconds = started.elapsed().as_secs_f64();
    Ok(match mesh {
        Ok(mesh) => {
            let [cells, most] = coarse_cells(&mesh, &comm)?;
            assert_balanced(cells, most, comm.size());
            if comm.rank() == 0 {
                eprintln!("coarse mesh: {cells} cells, {refinements} refinements");
            }
            let mean = cells as f64 / comm.size() as f64;
            let mut line = measured(&mesh.partition()?, comm.size(), seconds);
            line["cell_imbalance"] = json!(most as f64 / mean);
            line["partition_seconds"] = json!(partition_seconds);
            line
        }
        Err(MeshError::Partition(message)) => json!({
            "partitioner": mesh::PARTITIONER,
            "ranks": comm.size(),
            "skipped": message,
        }),
        Err(e) => return Err(e.into()),
    })
}

/// The seconds process 0 spends computing our partition of a fresh copy of the coarse mesh
/// `generated` alone ([`mesh::partition_cells`]), from a barrier on. `None` on the other
/// processes and where ours refuses the mesh. Collective.
fn partition_alone(
    petsc: &Petsc,
    generated: Option<&mesher::GeneratedMesh>,
) -> Result<Option<f64>, Box<dyn Error>> {
    let comm = &petsc.comm();
    let coarse = generated_to_dm(generated, comm)?;
    coarse.set_up_local_coordinates()?;
    let dim = coarse.dimension()?;
    comm.barrier()?;
    let started = Instant::now();
    let done = comm.rank() == 0 && mesh::partition_cells(&coarse, dim, comm.size()).is_ok();
    let seconds = started.elapsed().as_secs_f64();
    Ok(done.then_some(seconds))
}

/// The cells of the coarse level of `mesh` over all processes, and the most a process holds:
/// `[cells, most]`. Without overlap a process owns all its cells. Collective.
fn coarse_cells(mesh: &Mesh, comm: &Comm) -> Result<[usize; 2], MeshError> {
    let local = mesh.levels()[0].height_stratum(0)?.len();
    let local = PetscInt::try_from(local).expect("a count of points of a DM");
    let [cells, most] = [comm.sum_int(local)?, comm.max_int(local)?];
    Ok([cells, most].map(|n| usize::try_from(n).expect("a count")))
}

/// Panics if a process holds more than `ceil(DEFAULT_BALANCE * cells / processes)` of the
/// `cells` coarse cells, the bound of our partitioner; `most` is the most a process holds.
fn assert_balanced(cells: usize, most: usize, processes: usize) {
    let bound = (partition::DEFAULT_BALANCE * cells as f64 / processes as f64).ceil() as usize;
    assert!(
        most <= bound,
        "a process holds {most} of {cells} coarse cells on {processes} processes, more than \
         the bound {bound}"
    );
}

/// The JSON line of a distribution by a partitioner over `ranks` processes which took
/// `seconds`.
fn measured(partition: &Partition, ranks: usize, seconds: f64) -> Value {
    let [owned, halo] = partition.imbalance();
    json!({
        "partitioner": partition.partitioner,
        "ranks": ranks,
        "owned_imbalance": owned,
        "halo_imbalance": halo,
        "halo_total": partition.ghost_vertices,
        "edge_cut": partition.edge_cut,
        "seconds": seconds,
    })
}
