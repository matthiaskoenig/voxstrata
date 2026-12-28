//! One-way coarse vascular exposure driving an independently rasterized
//! response region. Only the source grid solves flow and drug transport.

mod exposure;
mod solver;

use contracts::{
    CompositionRecord, Derivation, DeviceChoice, ExclusiveCoupling, GridMeta, ImageInfo, ImageKind,
    MeshSource, Precision, Provenance, RESULT_VOXEL_CONTRACT, RoiSpec, RunRecord, RuntimesRecord,
    Scene, Study, VoxelDevice, VoxelResultMeta,
};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Instant;
use vessels::VesselTrees;
use voxel_core::exclusive::Scheduler;

use super::{
    RunOptions,
    exclusive::{self, ExclusiveRun},
};
use crate::cells::{CellInitial, CellModel, DrivenGpu, coupling::HostIntegrator};
use crate::provenance::{self, images};
use crate::store::Store;
use crate::{CudaDevice, Fractions, Grid, VoxelError};
use exposure::{Sampler, Source};
use solver::{Solver, Step};

fn invalid(message: impl std::fmt::Display) -> VoxelError {
    VoxelError::Contract(contracts::ContractError::Invalid(format!(
        "roi/1: {message}"
    )))
}

fn store(error: impl std::fmt::Display) -> VoxelError {
    VoxelError::Store(format!("ROI: {error}"))
}

fn info(name: &str, description: &str, field: bool) -> ImageInfo {
    let method = if field {
        "Tissue-weighted trilinear sampling at physical voxel centres from the global vascular grid."
    } else {
        "64 samples per fine voxel from the original vessel geometry."
    };
    ImageInfo {
        long_name: name.into(),
        units: if field { "mM" } else { "" }.into(),
        kind: if field {
            ImageKind::Field
        } else {
            ImageKind::Property
        },
        description: description.into(),
        derivation: Derivation {
            method: method.into(),
            inputs: vec![],
            parameters: vec![],
            level: None,
        },
    }
}

/// Validate a roi/1 configuration and its global exposure, then optionally
/// run the prescribed response into a new or empty directory. With no output
/// directory, no fine-grid arrays are allocated.
pub fn run(
    config: &Path,
    exposure: &Path,
    out: Option<&Path>,
    options: &RunOptions,
) -> Result<Value, VoxelError> {
    let threads = super::run_threads(options.threads)?.count;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map_err(store)?;
    pool.install(|| execute(config, exposure, out, options, threads))
}

fn execute(
    config: &Path,
    exposure: &Path,
    out: Option<&Path>,
    options: &RunOptions,
    threads: usize,
) -> Result<Value, VoxelError> {
    let started = Instant::now();
    let started_utc = provenance::now_utc();
    let config_bytes = fs::read(config).map_err(store)?;
    let spec: RoiSpec = serde_json::from_slice(&config_bytes).map_err(invalid)?;
    if spec.version != "roi/1" {
        return Err(invalid("expected version roi/1"));
    }
    let path = config.parent().unwrap_or(Path::new("")).join(&spec.study);
    let (study, study_bytes) = Study::read(&path)?;
    let (scene, scene_bytes) = Scene::read(&study.scene)?;
    contracts::check_voxels(&study, &scene)?;
    let MeshSource::Voxels(global) = &scene.mesh else {
        return Err(invalid("expected a vessel-tree scene"));
    };
    let voxel = study
        .voxel
        .as_ref()
        .ok_or_else(|| invalid("missing voxel settings"))?;
    let event = voxel
        .exclusive
        .as_ref()
        .ok_or_else(|| invalid("missing exclusive settings"))?;
    if event.coupling != ExclusiveCoupling::FixedVascular
        || voxel.precision != Precision::Double
        || !global.carve_lumen
    {
        return Err(invalid(
            "requires fixed_vascular, double precision and carved vessel lumen",
        ));
    }
    let grid = Grid::new(spec.bounds_um, spec.voxel_um)?;
    let coarse = Grid::new(global.bounds_um, global.voxel_um)?;
    if grid.voxel_um > coarse.voxel_um
        || (0..3).any(|d| {
            spec.bounds_um[0][d] < global.bounds_um[0][d]
                || spec.bounds_um[1][d] > global.bounds_um[1][d]
        })
    {
        return Err(invalid(
            "fine grid must be contained in the global grid and no coarser than its source",
        ));
    }
    let n = grid
        .dims
        .into_iter()
        .try_fold(1usize, usize::checked_mul)
        .filter(|&n| n < u32::MAX as usize)
        .ok_or_else(|| invalid("grid exceeds lineage capacity"))?;
    let [field] = study.fields.as_slice() else {
        return Err(invalid("expected one blood field"));
    };
    if field.id != spec.field
        || !voxel.cell_outputs.is_empty()
        || !voxel.images.is_empty()
        || voxel.movie.is_some()
        || voxel.image_bits.is_some()
        || !voxel.regions.is_empty()
        || voxel.ct.is_some()
        || voxel.mri.is_some()
    {
        return Err(invalid(
            "expected the configured field without extra image or cell output requests",
        ));
    }
    let porosity = contracts::voxel_field(field, None)?.porosity;
    let cells = study
        .cells
        .as_ref()
        .ok_or_else(|| invalid("missing cell model"))?;
    let model = CellModel::load(
        &exclusive::with_identity(cells),
        &study.fields,
        path.parent().unwrap_or(Path::new("")),
    )?;
    let shares = model.shares(porosity, 0.);
    crate::cells::check_shares(&model, shares)?;
    let clocks = exclusive::clocks(&model)?;
    if model.stored.len() != 6
        || model.links.len() != 1
        || !model.closes(0)
        || model.mapped_count() != 1
        || model.neighborhood_inputs != 0
        || model
            .stored
            .iter()
            .any(|&k| !matches!(model.initial[k], CellInitial::Value(0.)))
    {
        return Err(invalid(
            "requires one passive blood species and six cumulative hazard clocks starting at zero",
        ));
    }
    let inputs = provenance::run_inputs(
        &path,
        &study,
        &study_bytes,
        &scene_bytes,
        Some(model.sbml.as_bytes()),
        Some(&global.path),
    )?;
    let times = &study.time.outputs;
    let ticks = (study.time.end / event.step_s).round() as u64;
    let source = Source::open(exposure, global, &spec.field, times, ticks, event.step_s)?;
    let record = source
        .meta
        .provenance
        .as_ref()
        .ok_or_else(|| invalid("global result must have run provenance"))?;
    if record.run.ended_utc.is_none()
        || record.simulation.cell_model.is_some()
        || record.simulation.vessels.as_ref().map(|v| &v.sha256)
            != inputs.simulation.vessels.as_ref().map(|v| &v.sha256)
        || record.simulation.scene.sha256 != inputs.simulation.scene.sha256
    {
        return Err(invalid(
            "expected a completed cell-free exposure run with the original vessel set and scene",
        ));
    }
    for key in [
        "/fields",
        "/perfusion",
        "/voxel/inflow",
        "/voxel/inflow_sampling",
        "/voxel/trees",
        "/time/dt",
    ] {
        if record.settings.pointer(key) != inputs.settings.pointer(key) {
            return Err(invalid(format!(
                "global and response settings differ at {key}"
            )));
        }
    }
    let gpu = match options.device {
        DeviceChoice::Cpu => None,
        DeviceChoice::Cuda => Some(CudaDevice::open(0)?),
        DeviceChoice::Auto => match CudaDevice::open(0) {
            Ok(device) => Some(device),
            Err(e) => {
                eprintln!("ROI: CUDA unavailable ({e}), using CPU");
                None
            }
        },
    };
    let used = if gpu.is_some() {
        VoxelDevice::Cuda
    } else {
        VoxelDevice::Cpu
    };
    let device_bytes = DrivenGpu::bytes(n as u64);
    let free = gpu.as_ref().map(CudaDevice::free_memory).transpose()?;
    if let Some(device) = &gpu {
        device.ensure_fits("ROI SBML cells", device_bytes)?;
    }
    let meta_grid = GridMeta {
        min_um: grid.min_um,
        dims: grid.dims,
        voxel_um: grid.voxel_um,
    };
    let mut summary = json!({
        "version":"roi-result/1","source_store":exposure,"source_study_sha256":record.simulation.study.sha256,
        "source_grid":source.meta.grid,"grid":meta_grid, "field":spec.field,"porosity":porosity,
        "times":times, "event_step_s":event.step_s,"interpolation":"tissue_weighted_trilinear",
        "exposure_sampling":"event_midpoint","snapshot_sampling":"output_time",
        "model_time_unit_s":model.time_unit_s,"fallback_limit_um":2.*coarse.voxel_um,
        "full_lineage_indices":[0,times.len()-1],
        "lineage_version":"exclusive-snapshots/1","frame_count":times.len(),"ticks":ticks,
        "voxels":n,"device":used,"cuda_required_bytes":device_bytes,"cuda_free_bytes":free,
        "voxel_volume_um3":grid.voxel_volume_um3(),"check_only":out.is_none(),
    });
    let Some(out) = out else {
        return Ok(summary);
    };
    if out.exists() && fs::read_dir(out).map_err(store)?.next().is_some() {
        return Err(invalid("output directory must be new or empty"));
    }
    let raw = VesselTrees::load(&global.path)?;
    let (capsules, bile) = crate::graph::lumen_capsules(&raw)?;
    let fractions = Fractions::new(&grid, &capsules, &bile, true);
    let tissue = fractions.tissue_values();
    let sampler = Sampler::new(coarse, grid, &source.theta, &tissue)?;
    summary["fallback_voxels"] = json!(sampler.fallback_voxels);
    summary["fallback_max_distance_um"] = json!(sampler.fallback_max_distance_um);
    let mut solver = match &gpu {
        Some(device) => Solver::Cuda(Box::new(DrivenGpu::new(
            device, &model, grid, shares, &tissue,
        )?)),
        None => Solver::Cpu {
            integrator: HostIntegrator::new(&model)?,
            state: vec![[0.; 7]; n],
        },
    };
    let tissue_voxels = tissue.iter().filter(|&&t| t > 0.).count() as u64;
    let tissue_um3 = tissue.iter().map(|&v| f64::from(v)).sum::<f64>() * grid.voxel_volume_um3();
    summary["tissue_voxels"] = json!(tissue_voxels);
    let composition = CompositionRecord {
        tissue_voxels,
        tissue_um3,
        blood_um3: porosity * tissue_um3,
        bile_um3: None,
        lumen_um3: BTreeMap::new(),
        pieces: BTreeMap::new(),
        terminals: BTreeMap::new(),
        roots: BTreeMap::new(),
        held_voxels: 0,
        secreting_voxels: None,
    };
    let provenance = Provenance {
        simulation: inputs.simulation,
        engine: provenance::engine_record(),
        voxels: provenance::voxels(&grid),
        composition,
        settings: inputs.settings,
        run: RunRecord {
            started_utc,
            ended_utc: None,
            command: provenance::command_line(&options.command),
            threads,
            ranks: 1,
            device_requested: options.device,
            device_used: used,
            precision_requested: Precision::Double,
            precision_used: Precision::Double,
        },
        runtimes: None,
        infrastructure: provenance::infrastructure(&gpu.iter().collect::<Vec<_>>()),
    };
    let meta = VoxelResultMeta {
        contract: RESULT_VOXEL_CONTRACT.into(),
        grid: meta_grid,
        times: times.clone(),
        fields: vec![spec.field.clone()],
        properties: vec!["tissue_fraction".into(), "lumen_fraction".into()],
        tags: vec![],
        tag_kinds: vec![],
        domain: true,
        mri_level: None,
        written: None,
        provenance: Some(provenance),
    };
    let mut files: Vec<_> = inputs
        .files
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_slice()))
        .collect();
    files.push(("roi.json", &config_bytes));
    let fields = BTreeMap::from([(
        spec.field.clone(),
        info(
            &spec.field,
            "Prescribed blood concentration sampled from the global transport simulation.",
            true,
        ),
    )]);
    let mut writer = Store::create(out, &grid, &meta, &files, &fields)?;
    writer.write_property(
        "tissue_fraction",
        &info(
            "Tissue fraction",
            "Fraction of the fine voxel outside the vessel lumen.",
            false,
        ),
        &tissue,
        None,
    )?;
    writer.write_property(
        "lumen_fraction",
        &info(
            "Lumen fraction",
            "Fraction of the fine voxel occupied by vessel lumen.",
            false,
        ),
        &fractions.lumen_values(),
        None,
    )?;
    // The domain: the voxels of tissue, where the field holds a value (no bead or vein holds one).
    let inside: Vec<u8> = tissue.par_iter().map(|&t| u8::from(t > 0.)).collect();
    writer.write_domain(&images::domain_info(), &inside)?;
    let (scheduler, seed) =
        Scheduler::new_in_region(grid.dims, grid.voxel_um, &tissue, event, grid.min_um)
            .map_err(invalid)?;
    summary["seed"] = json!(seed);
    eprintln!("ROI seed {}", summary["seed"]);
    let mut exclusive = ExclusiveRun::from_scheduler(scheduler, clocks, vec![vec![0.; n]; 6], out)?;
    // The scheduler swaps these with its previous generation after each race.
    let mut next = vec![vec![0.; n]; 6];
    let mut values = vec![0.; n];
    let mut index = 0;
    let setup = started.elapsed().as_secs_f64();
    let (mut sampling, mut sbml, mut scheduling, mut output) = (0., 0., 0., 0.);
    for tick in 0..=ticks {
        let end = tick as f64 * event.step_s;
        if tick > 0 {
            let start = (tick - 1) as f64 * event.step_s;
            let phase = Instant::now();
            sampler.sample(&source.frame((start + end) * 0.5)?, &mut values);
            sampling += phase.elapsed().as_secs_f64();
            let phase = Instant::now();
            solver.step(
                Step {
                    model: &model,
                    grid,
                    shares,
                    tissue: &tissue,
                    exposure: &values,
                    codes: &exclusive.codes,
                    start,
                    end,
                },
                &mut next,
            )?;
            sbml += phase.elapsed().as_secs_f64();
            let phase = Instant::now();
            exclusive.accept(&mut next, end)?;
            scheduling += phase.elapsed().as_secs_f64();
        }
        if times
            .get(index)
            .is_some_and(|&t| (t - end).abs() <= 1e-9 * event.step_s)
        {
            let phase = Instant::now();
            sampler.sample(&source.frame(times[index])?, &mut values);
            let image: Vec<f32> = values
                .par_iter()
                .zip(&tissue)
                .map(|(&v, &theta)| if theta > 0. { v as f32 } else { f32::NAN })
                .collect();
            writer.write_field(&spec.field, index, &image, Some(&tissue), 0)?;
            writer.write_written(index)?;
            exclusive.snapshot_with_lineage(index, index == 0 || index + 1 == times.len())?;
            output += phase.elapsed().as_secs_f64();
            index += 1;
            eprintln!(
                "ROI {end} s, frame {index}/{} in {:.1} s",
                times.len(),
                started.elapsed().as_secs_f64()
            );
        }
    }
    if index != times.len() {
        return Err(invalid("missing response output"));
    }
    let total = started.elapsed().as_secs_f64();
    let device_peak_bytes = gpu.iter().map(CudaDevice::peak_bytes).collect::<Vec<_>>();
    summary["device_peak_bytes"] = json!(device_peak_bytes);
    summary["elapsed_s"] = json!(total);
    // Wall times are disjoint. Output includes endpoint sampling and snapshots.
    let phases = BTreeMap::from([
        ("setup".into(), setup),
        ("midpoint_sampling".into(), sampling),
        ("sbml_with_transfers".into(), sbml),
        ("scheduler_with_events".into(), scheduling),
        ("output".into(), output),
        ("total".into(), total),
    ]);
    summary["phases_s"] = json!(phases);
    writer.finish_with(RuntimesRecord {
        phases,
        batches: vec![],
        host_peak_bytes: provenance::host_peak_bytes(),
        device_peak_bytes,
    })?;
    fs::write(
        out.join("roi-summary.json"),
        serde_json::to_vec_pretty(&summary).map_err(store)?,
    )
    .map_err(store)?;
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires VOXSTRATA_ROI_TREE pointing to Rectangle_quad_1000 and 4 GiB free memory"]
    fn full_resolution_vessel_seed() {
        let path = std::env::var_os("VOXSTRATA_ROI_TREE").expect("VOXSTRATA_ROI_TREE");
        let raw = VesselTrees::load(Path::new(&path)).unwrap();
        let (capsules, bile) = crate::graph::lumen_capsules(&raw).unwrap();
        let grid = Grid::new([[39000., 41000., 3000.], [61000., 59000., 17000.]], 50.).unwrap();
        let tissue = Fractions::new(&grid, &capsules, &bile, true).tissue_values();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/studies/hcc_tree/4nM.study.json");
        let (study, _) = Study::read(path).unwrap();
        let event = study.voxel.unwrap().exclusive.unwrap();
        let (scheduler, seed) =
            Scheduler::new_in_region(grid.dims, grid.voxel_um, &tissue, &event, grid.min_um)
                .unwrap();
        eprintln!("ROI seed {}", json!(seed));
        assert!(seed.excluded_voxels > 0);
        let mut tumor = 0;
        let mut resistant = 0;
        for (patch, theta) in scheduler.patches.iter().zip(tissue) {
            assert_eq!(patch.cell_id == 0, theta == 0.);
            tumor += usize::from(patch.clone_id > 0);
            resistant += usize::from(patch.state == voxel_core::exclusive::State::Resistant);
        }
        assert_eq!(tumor, seed.component_voxels);
        assert_eq!(
            resistant,
            (tumor as f64 * event.resistant_fraction).round() as usize
        );
        assert_eq!(scheduler.patches.len(), 44352000);
    }
}
