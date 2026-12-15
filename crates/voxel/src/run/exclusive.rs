//! Exclusive vessel-tree patches. The native transport already advances the
//! blood on either side of the SBML step. Only the extravascular label changes
//! here. The vascular volume, its drug mass and the steady flows are untouched.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use contracts::{CellParameter, CellsSpec, Coefficient, ExclusiveOptions, Table};
use voxel_core::exclusive::{CLOCKS, Scheduler};

use crate::cells::{CellModel, Cells};
use crate::{Grid, VoxelError};

/// Reserve the sole mapped parameter of a vessel study for the scheduler.
/// The identity map makes the normal model loader check its SBML binding,
/// including that initial values do not depend on a changing input.
pub(super) fn with_identity(spec: &CellsSpec) -> CellsSpec {
    let mut spec = spec.clone();
    spec.parameters.push(CellParameter {
        id: "state_code".into(),
        value: Coefficient::Table(Table {
            map: "state_code".into(),
            points: vec![[0., 0.], [4., 4.]],
        }),
        replace: None,
    });
    spec
}

pub(super) struct ExclusiveRun {
    scheduler: Scheduler,
    clocks: [usize; 6],
    previous: Vec<Vec<f64>>,
    pub(super) codes: Vec<u8>,
    events: BufWriter<File>,
    dir: PathBuf,
}

fn store(e: impl std::fmt::Display) -> VoxelError {
    VoxelError::Store(format!("exclusive patch output: {e}"))
}

fn invalid(message: &str) -> VoxelError {
    VoxelError::Cells(format!("voxel.exclusive: {message}"))
}

pub(super) fn clocks(model: &CellModel) -> Result<[usize; 6], VoxelError> {
    let mut indices = [0; 6];
    for (index, id) in indices.iter_mut().zip(CLOCKS) {
        *index = model
            .stored
            .iter()
            .position(|&k| !model.species[k] && model.source.state_ids[k] == id)
            .ok_or_else(|| invalid(&format!("missing SBML clock {id}")))?;
    }
    Ok(indices)
}

impl ExclusiveRun {
    pub(super) fn new(
        options: &ExclusiveOptions,
        grid: Grid,
        cells: &mut Cells,
        out: &Path,
    ) -> Result<Self, VoxelError> {
        let model = cells.model();
        if model.mapped_count() != 1 || model.neighborhood_inputs != 0 {
            return Err(invalid("expected state_code as sole spatial input"));
        }
        let clocks = clocks(model)?;
        let previous = cells.stored()?;
        // Cells::stored marks voxels without a tissue cell by NaN. Use the
        // actual transport layout so no lumen slot can acquire a patch.
        let tissue = previous[clocks[0]].iter().map(|x| !x.is_nan()).collect();
        let run = Self::from_grid(options, grid, tissue, clocks, previous, out)?;
        run.update(cells)?;
        Ok(run)
    }

    pub(super) fn from_grid(
        options: &ExclusiveOptions,
        grid: Grid,
        tissue: Vec<bool>,
        clocks: [usize; 6],
        previous: Vec<Vec<f64>>,
        out: &Path,
    ) -> Result<Self, VoxelError> {
        let scheduler = Scheduler::new(grid.dims, grid.voxel_um, tissue, options, grid.min_um)
            .map_err(invalid)?;
        let codes = scheduler
            .patches
            .iter()
            .map(|p| {
                if p.cell_id == 0 {
                    u8::MAX
                } else {
                    p.state as u8
                }
            })
            .collect();
        let dir = out.join("exclusive");
        fs::create_dir(&dir).map_err(store)?;
        let events = BufWriter::new(File::create_new(out.join("exclusive.jsonl")).map_err(store)?);
        fs::write(dir.join("version"), "exclusive/1\n").map_err(store)?;
        Ok(Self {
            scheduler,
            clocks,
            previous,
            codes,
            events,
            dir,
        })
    }

    fn update(&self, cells: &mut Cells) -> Result<(), VoxelError> {
        match cells {
            Cells::Cpu(cpu) => {
                cpu.set_identity(&self.codes);
                Ok(())
            }
            Cells::Cuda(gpu) => gpu.set_identity(&self.codes),
        }
    }

    pub(super) fn advance(&mut self, cells: &mut Cells, end: f64) -> Result<(), VoxelError> {
        self.accept(cells.stored()?, end)?;
        if !self.scheduler.events.is_empty() {
            self.update(cells)?;
        }
        Ok(())
    }

    pub(super) fn accept(&mut self, next: Vec<Vec<f64>>, end: f64) -> Result<(), VoxelError> {
        let expected = (self.scheduler.tick + 1) as f64 * self.scheduler.step_s;
        if (end - expected).abs() > 1e-9 * self.scheduler.step_s {
            return Err(invalid("unaligned native event clock"));
        }
        self.scheduler.events.clear();
        self.scheduler
            .finish_tick_with(|i| self.clocks.map(|k| next[k][i] - self.previous[k][i]))
            .map_err(invalid)?;
        self.previous = next;
        for event in &self.scheduler.events {
            self.codes[event.target] = event.to;
            serde_json::to_writer(&mut self.events, event).map_err(store)?;
            self.events.write_all(b"\n").map_err(store)?;
        }
        Ok(())
    }

    /// The same x-fastest layout as the tissue fraction, integer lineage IDs
    /// preserved losslessly even above the exact range of f32 images.
    pub(super) fn snapshot(&mut self, index: usize) -> Result<(), VoxelError> {
        self.snapshot_with_lineage(index, true)
    }

    pub(super) fn snapshot_with_lineage(
        &mut self,
        index: usize,
        lineage: bool,
    ) -> Result<(), VoxelError> {
        self.events.flush().map_err(store)?;
        let dir = self.dir.join(index.to_string());
        fs::create_dir(&dir).map_err(store)?;
        fs::write(dir.join("state.u8"), &self.codes).map_err(store)?;
        if !lineage {
            return Ok(());
        }
        let patches = &self.scheduler.patches;
        let mut bytes = Vec::with_capacity(8 * patches.len());
        let mut write = |name: &str, value: fn(&voxel_core::exclusive::Patch) -> u32| {
            bytes.clear();
            bytes.extend(patches.iter().flat_map(|p| value(p).to_le_bytes()));
            fs::write(dir.join(name), &bytes).map_err(store)
        };
        write("cell_id.u32", |p| p.cell_id)?;
        write("clone_id.u32", |p| p.clone_id)?;
        write("parent_id.u32", |p| p.parent)?;
        bytes.clear();
        bytes.extend(patches.iter().flat_map(|p| p.birth_s.to_le_bytes()));
        fs::write(dir.join("birth_s.f64"), &bytes).map_err(store)
    }
}

/// Remove only sidecars belonging to an earlier exclusive run.
pub(super) fn clean(out: &Path) -> Result<(), VoxelError> {
    let dir = out.join("exclusive");
    if fs::read_to_string(dir.join("version")).as_deref().ok() == Some("exclusive/1\n") {
        let events = out.join("exclusive.jsonl");
        if events.exists() {
            fs::remove_file(events).map_err(store)?;
        }
        fs::remove_dir_all(dir).map_err(store)?;
    }
    Ok(())
}
