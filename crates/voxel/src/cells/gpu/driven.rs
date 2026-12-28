//! Dense ROI slots use the same double precision SBML kernel as native
//! transport. Its linked concentration is a private copy of the prescribed
//! field. No array of the source store is ever writable by the kernel.

use super::*;
use crate::Grid;
use crate::cuda::memory::{in_chunks, pool_bytes};
use crate::transport::device_plan::NODE;

pub(crate) struct DrivenGpu {
    device: CudaDevice,
    kernel: CudaFunction,
    _module: Arc<Module>,
    words: Buffer<u32>,
    field: Buffer<f64>,
    mapped: Buffer<f64>,
    y: Buffer<f64>,
    h: Buffer<f64>,
    counts: Buffer<u64>,
    table: Buffer<u64>,
    grid: Grid,
    shares: PhaseShares,
    _released: Released,
}

impl DrivenGpu {
    /// Each grid slot holds tissue bits, exposure, identity, next step and six
    /// cumulative states. Add the single link's table and status counters.
    pub(crate) fn bytes(n: u64) -> u64 {
        in_chunks(pool_bytes(&[
            4 * n,
            8 * n,
            8 * n,
            8 * n,
            48 * n,
            8 * LINK_WORDS as u64,
            8 * CELL_COUNTS as u64,
        ]))
    }

    pub(crate) fn new(
        device: &CudaDevice,
        model: &CellModel,
        grid: Grid,
        shares: PhaseShares,
        tissue: &[f32],
    ) -> Result<Self, VoxelError> {
        let n = grid.len();
        if model.stored.len() != 6
            || model.links.len() != 1
            || !model.closes(0)
            || model.mapped_count() != 1
            || model.neighborhood_inputs != 0
            || tissue.len() != n
        {
            return Err(VoxelError::Cells(
                "ROI requires six clocks, one conserved blood field and one identity input".into(),
            ));
        }
        let module = module(model, device, Precision::Double)?;
        let kernel = module.function("couple")?;
        device.ensure_fits("ROI SBML cells", Self::bytes(n as u64))?;
        let words: Vec<_> = tissue
            .iter()
            .map(|t| if *t > 0. { t.to_bits() } else { NODE })
            .collect();
        let field = Buffer::zeros(device, n)?;
        let link = LinkArg {
            u: address(&field, device.stream()),
            ..Default::default()
        };
        Ok(Self {
            device: device.clone(),
            kernel,
            _module: module,
            words: Buffer::from_host(device, &words)?,
            field,
            mapped: Buffer::zeros(device, n)?,
            y: Buffer::zeros(device, 6 * n)?,
            h: Buffer::zeros(device, n)?,
            counts: Buffer::zeros(device, CELL_COUNTS)?,
            table: Buffer::from_host(device, &link.words())?,
            grid,
            shares,
            _released: Released(device.clone()),
        })
    }

    pub(crate) fn step(
        &mut self,
        model: &CellModel,
        codes: &[u8],
        exposure: &[f64],
        t: f64,
        end: f64,
        next: &mut [Vec<f64>],
    ) -> Result<(), VoxelError> {
        let stream = self.device.stream();
        let n = self.grid.len();
        let labels: Vec<f64> = codes.par_iter().map(|&code| f64::from(code)).collect();
        stream
            .memcpy_htod(&labels, &mut self.mapped.slice)
            .map_err(|e| cuda_error("ROI identity", e))?;
        stream
            .memcpy_htod(exposure, &mut self.field.slice)
            .map_err(|e| cuda_error("ROI exposure", e))?;
        stream
            .memcpy_htod(&[u64::MAX, 0, 0, 0], &mut self.counts.slice)
            .map_err(|e| cuda_error("ROI counts", e))?;
        let arg = CellsArg {
            slots: n as u64,
            blood: self.shares.blood,
            bile: 0.,
            cells: self.shares.cells,
            volume: self.grid.voxel_volume_um3(),
            span: (end - t) / model.time_unit_s,
            atol: model.integration_atol(self.shares),
            links: address(&self.table, stream),
            gave: 0,
            word: address(&self.words, stream),
            y: address(&self.y, stream),
            h: address(&self.h, stream),
            counts: address(&self.counts, stream),
            mapped: address(&self.mapped, stream),
        };
        let mut launch = stream.launch_builder(&self.kernel);
        launch.arg(&arg);
        // SAFETY: a dense slot per voxel, six double clocks, one mapped
        // parameter and one closing link. Only nonclosing links use gave,
        // and only single precision accesses the fixed-point buffers.
        unsafe { launch.launch(linear(n, CELL_THREADS)) }
            .map_err(|e| cuda_error("ROI SBML step", e))?;
        let counts = download(&self.device, &self.counts, 0..CELL_COUNTS, "ROI status")?;
        if counts[0] != u64::MAX {
            return Err(failure(
                model,
                self.grid.ijk((counts[0] >> 32) as usize),
                t,
                end,
                counts[0] as i32,
            ));
        }
        // Reuse two generations of host clocks. A fresh allocation for every
        // readback would fault in several GiB of pages on the calling thread.
        for (j, clock) in next.iter_mut().enumerate() {
            stream
                .memcpy_dtoh(&self.y.slice.slice(j * n..(j + 1) * n), clock)
                .map_err(|e| cuda_error("ROI hazard clocks", e))?;
        }
        self.device.synchronize()
    }
}
