//! A single-process runner for native voxel studies, independent of PETSc and MPI.
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use voxel::cli::{DeviceArg, install};
use voxel::run::{RunOptions, run};

#[derive(Parser)]
#[command(version, about)]
enum Command {
    /// Run a voxel study on a CPU or CUDA device.
    Run {
        /// Path to a study/1 file.
        study: PathBuf,
        /// Output directory for the summary, totals and Zarr store.
        #[arg(long)]
        out: PathBuf,
        /// Accept the same engine flag as the full CLI.
        #[arg(long, value_parser = ["voxel"], default_value = "voxel")]
        engine: String,
        /// Host worker threads. Defaults to VOXSTRATA_THREADS or available cores.
        #[arg(long)]
        threads: Option<NonZeroUsize>,
        /// With auto, prefer CUDA where available.
        #[arg(long, value_enum, default_value = "auto")]
        device: DeviceArg,
    },
}

fn main() -> ExitCode {
    let Command::Run {
        study,
        out,
        threads,
        device,
        ..
    } = Command::parse();
    let mut options = RunOptions::new(device.into(), threads.map(NonZeroUsize::get));
    options.command = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    install();
    match run(&study, &out, &options) {
        Ok(summary) => {
            println!(
                "voxel run on {:?} with {} host threads",
                summary.device.used, summary.threads.count
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
