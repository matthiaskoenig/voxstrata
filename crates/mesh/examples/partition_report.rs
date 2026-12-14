//! Our partitioner against PT-Scotch on the mesh of a study: `partition_compare <study.json>`,
//! under `mpiexec -n P`.
//!
//! Process 0 makes the coarse mesh of the study's scene once ([`mesh_serial`]). Then the mesh is
//! distributed and refined at the study's refinements ([`Mesh::from_dm`]): once by our
//! partitioner ([`mesh::PARTITIONER`]), then [`STATES`] times with `-petscpartitioner_type
//! ptscotch`. PT-Scotch draws from a random generator global to the process: it is reset once
//! (`Petsc::reset_partitioner_random`) before the first of these distributions, so the first
//! partitions as in a process of its own and each later one from the state the one before left,
//! the same states in every run of the example. Process 0 prints one JSON line per distribution:
//!
//! ```text
//! {"partitioner": "<type>", "ranks": P, "owned_imbalance": <ratio> | null,
//!  "halo_imbalance": <ratio> | null, "halo_total": <n>, "edge_cut": <n>,
//!  "cell_imbalance": <ratio>, "partition_seconds": <s> | null, "seconds": <s>,
//!  "state": <i>}
//! ```
//!
//! - `owned_imbalance` and `halo_imbalance`: [`Partition::imbalance`] (the most over the fewest
//!   owned vertices and halo vertices of the finest level of a process);
//! - `halo_total`: the ghost vertices of the finest level, summed over the processes
//!   ([`Partition::ghost_vertices`]);
//! - `edge_cut`: the faces of the coarse level between cells of two processes
//!   ([`Partition::edge_cut`]);
//! - `cell_imbalance`: the most coarse cells of a process over their mean;
//! - `partition_seconds`: the time process 0 spends computing the partition alone, from a
//!   barrier on, on a fresh copy of the coarse mesh before any distribution: for ours
//!   [`mesh::partition_cells`] (the dual graph and our partitioner, on the coarse mesh before the
//!   2D split of pinched vertices), for PT-Scotch [`petsc::Partitioner::partition`] (PETSc's
//!   graph of the cells and PT-Scotch, from its reset generator; the same on each of its lines);
//!   `null` where ours refuses the mesh;
//! - `seconds`: the time process 0 spends in [`Mesh::from_dm`] from a barrier on: partitioning,
//!   distributing and refining;
//! - `state`: PT-Scotch's lines only, the distribution's place in its sequence, from 0.
//!
//! A partitioner which refuses the mesh (ours, for fewer cells than processes) gives
//! `{"partitioner", "ranks", "skipped": "<message>"}` instead. For ours, the example asserts
//! that no process holds more coarse cells than `ceil(1.01 cells / P)`
//! ([`partition::DEFAULT_BALANCE`]). Process 0 writes the number of coarse cells to stderr.
//!
//! The measurement on the shipped meshes: `docs/results/2026-12-13-own-partitioner.md`.

use std::error::Error;
use std::process::ExitCode;
use std::time::Instant;

use contracts::{Scene, Study};
use mesh::{Mesh, MeshError, Partition, mesh_serial};
use mesher::generated_to_dm;
use petsc::sys::PetscInt;
use petsc::{Comm, Petsc};
use serde_json::{Value, json};

/// The PETSc partitioner ours is compared with.
const OTHER: &str = "ptscotch";

/// The distributions by [`OTHER`], one after the other from its reset random generator.
const STATES: usize = 5;

/// The PETSc option which selects one of PETSc's partitioners instead of ours.
const PARTITIONER_OPTION: &str = "-petscpartitioner_type";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [study] = &args[..] else {
        eprintln!("usage: partition_compare <study.json>");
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

    let generated = (comm.rank() == 0).then(|| mesh_serial(&petsc, &scene, &mut |_| {}));
    // Process 0's outcome on every process: the others would wait for its mesh forever.
    let failed = matches!(generated, Some(Err(_)));
    if comm.max_int(PetscInt::from(failed))? != 0 {
        return Err(match generated {
            Some(Err(e)) => e.into(),
            _ => "process 0 cannot make the mesh".into(),
        });
    }
    let generated = generated.transpose()?.map(|(mesh, _quality)| mesh);

    let ours = partition_alone(&petsc, generated.as_ref(), None)?;
    let line = distributed(&petsc, generated.as_ref(), refinements, None, ours)?;
    if comm.rank() == 0 {
        println!("{line}");
    }
    let other = partition_alone(&petsc, generated.as_ref(), Some(OTHER))?;
    // The states of PT-Scotch: from its initial seed, then each from the one before.
    petsc.reset_partitioner_random();
    for state in 0..STATES {
        let mut line = distributed(&petsc, generated.as_ref(), refinements, Some(OTHER), other)?;
        line["state"] = json!(state);
        if comm.rank() == 0 {
            println!("{line}");
        }
    }
    Ok(())
}

/// The JSON line of the distribution of a fresh copy of the coarse mesh `generated` at
/// `refinements` refinements, by ours (`option` `None`) or PETSc's partitioner of type `option`,
/// whose partition alone took `partition_seconds`. Collective.
fn distributed(
    petsc: &Petsc,
    generated: Option<&mesher::GeneratedMesh>,
    refinements: u32,
    option: Option<&str>,
    partition_seconds: Option<f64>,
) -> Result<Value, Box<dyn Error>> {
    let comm = petsc.comm();
    let coarse = generated_to_dm(generated, &comm)?;
    comm.barrier()?;
    let started = Instant::now();
    let distribute = || Mesh::from_dm(petsc, coarse, refinements);
    let mesh = match option {
        None => distribute(),
        Some(other) => petsc.with_option(PARTITIONER_OPTION, Some(other), distribute),
    };
    let seconds = started.elapsed().as_secs_f64();
    Ok(match mesh {
        Ok(mesh) => {
            let [cells, most] = coarse_cells(&mesh, &comm)?;
            if option.is_none() {
                assert_balanced(cells, most, comm.size());
                if comm.rank() == 0 {
                    eprintln!("coarse mesh: {cells} cells, {refinements} refinements");
                }
            }
            let mean = cells as f64 / comm.size() as f64;
            let mut line = measured(&mesh.partition()?, comm.size(), seconds);
            line["cell_imbalance"] = json!(most as f64 / mean);
            line["partition_seconds"] = json!(partition_seconds);
            line
        }
        Err(MeshError::Partition(message)) => json!({
            "partitioner": option.unwrap_or(mesh::PARTITIONER),
            "ranks": comm.size(),
            "skipped": message,
        }),
        Err(e) => return Err(e.into()),
    })
}

/// The seconds process 0 spends computing the partition of a fresh copy of the coarse mesh
/// `generated` alone, from a barrier on: ours (`option` `None`, [`mesh::partition_cells`]) or
/// PETSc's partitioner of type `option` ([`petsc::Partitioner::partition`]). `None` on the other
/// processes and where ours refuses the mesh. PT-Scotch starts from its initial seed. Collective.
fn partition_alone(
    petsc: &Petsc,
    generated: Option<&mesher::GeneratedMesh>,
    option: Option<&str>,
) -> Result<Option<f64>, Box<dyn Error>> {
    let comm = &petsc.comm();
    let coarse = generated_to_dm(generated, comm)?;
    coarse.set_up_local_coordinates()?;
    let dim = coarse.dimension()?;
    let partitioner = coarse.partitioner()?;
    if let Some(other) = option {
        partitioner.set_type(other)?;
    }
    petsc.reset_partitioner_random();
    comm.barrier()?;
    let started = Instant::now();
    let done = match option {
        None if comm.rank() == 0 => mesh::partition_cells(&coarse, dim, comm.size()).is_ok(),
        None => true,
        Some(_) => {
            partitioner.partition()?;
            true
        }
    };
    let seconds = started.elapsed().as_secs_f64();
    Ok((comm.rank() == 0 && done).then_some(seconds))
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
