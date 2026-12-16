use crate::cells::{CellModel, DrivenGpu, PhaseShares, coupling::HostIntegrator, failure};
use crate::{Grid, VoxelError};
use rayon::prelude::*;

pub(super) enum Solver {
    Cpu {
        integrator: HostIntegrator<f64>,
        state: Vec<[f64; 7]>,
    },
    Cuda(Box<DrivenGpu>),
}

pub(super) struct Step<'a> {
    pub model: &'a CellModel,
    pub grid: Grid,
    pub shares: PhaseShares,
    pub tissue: &'a [f32],
    pub exposure: &'a [f64],
    pub codes: &'a [u8],
    pub start: f64,
    pub end: f64,
}

impl Solver {
    pub fn step(&mut self, step: Step<'_>, next: &mut [Vec<f64>]) -> Result<(), VoxelError> {
        let Step {
            model,
            grid,
            shares,
            tissue,
            exposure,
            codes,
            start,
            end,
        } = step;
        match self {
            Self::Cuda(gpu) => gpu.step(model, codes, exposure, start, end, next),
            Self::Cpu { integrator, state } => {
                let volume = grid.voxel_volume_um3();
                let span = (end - start) / model.time_unit_s;
                let atol = model.integration_atol(shares);
                state.par_iter_mut().enumerate().try_for_each_init(
                    || (vec![0.; model.source.parameter_ids.len()], [0.; 7]),
                    |(p, y), (i, cell)| {
                        if tissue[i] == 0. {
                            return Ok(());
                        }
                        let theta = f64::from(tissue[i]);
                        for (dst, value) in p.iter_mut().zip(model.point(
                            shares,
                            theta,
                            volume,
                            &[f64::from(codes[i])],
                        )) {
                            *dst = value;
                        }
                        for (j, &k) in model.stored.iter().enumerate() {
                            y[k] = cell[j];
                        }
                        // Same amount/voxel normalization as the native CUDA cell kernel.
                        y[model.links[0].state] =
                            shares.blood * theta * volume * exposure[i] / volume;
                        let integrated = integrator.integrate(
                            [0., span],
                            y,
                            p,
                            &mut cell[6],
                            model.rtol,
                            atol,
                            model.max_steps,
                        );
                        if integrated.status != 0 {
                            return Err(failure(model, grid.ijk(i), start, end, integrated.status));
                        }
                        for (j, &k) in model.stored.iter().enumerate() {
                            cell[j] = y[k];
                        }
                        Ok(())
                    },
                )?;
                for (j, clock) in next.iter_mut().enumerate() {
                    state.par_iter().map(|row| row[j]).collect_into_vec(clock);
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cells::coupling::{CellScratch, CellState, LinkState, Voxel, couple};
    use crate::run::exclusive::with_identity;
    use contracts::Study;
    use std::path::Path;

    #[test]
    fn hourly_clocks_match_standard_cell_coupling_in_partial_fine_voxel() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/studies/hcc_tree");
        let (study, _) = Study::read(dir.join("4nM.study.json")).unwrap();
        let model = CellModel::load(
            &with_identity(study.cells.as_ref().unwrap()),
            &study.fields,
            &dir,
        )
        .unwrap();
        assert_eq!(model.time_unit_s, 60.);
        let grid = Grid::new([[0.; 3], [50.; 3]], 50.).unwrap();
        assert_eq!(grid.voxel_volume_um3(), 125000.);
        let shares = PhaseShares {
            blood: 0.2,
            bile: 0.,
        };
        let tissue = [0.625];
        // Vblood, Vli and Vvoxel are normalized to a 125000 um^3 voxel.
        let point: Vec<_> = model.point(shares, 0.625, 125000., &[1.]).take(3).collect();
        assert_eq!(point, [0.125, 0.5, 1.]);
        let mut solver = Solver::Cpu {
            integrator: HostIntegrator::new(&model).unwrap(),
            state: vec![[0.; 7]],
        };
        let integrator = HostIntegrator::new(&model).unwrap();
        let mut scratch = CellScratch::new(&model);
        let mut stored = [0.; 6];
        let mut h = 0.;
        let mut concentration = 4e-6;
        let mut register = 0.;
        let mut clocks = vec![vec![0.]; 6];
        for (tick, code) in [1u8, 2, 3].into_iter().enumerate() {
            let start = tick as f64 * 3600.;
            let end = start + 3600.;
            solver
                .step(
                    Step {
                        model: &model,
                        grid,
                        shares,
                        tissue: &tissue,
                        exposure: &[4e-6],
                        codes: &[code],
                        start,
                        end,
                    },
                    &mut clocks,
                )
                .unwrap();
            let result = couple(
                &model,
                &integrator,
                start,
                end,
                Voxel {
                    tissue: 0.625,
                    shares,
                    volume: 125000.,
                    storage: [15625., 0.],
                    mapped: &[f64::from(code)],
                },
                CellState {
                    links: vec![LinkState {
                        u: &mut concentration,
                        register: &mut register,
                    }],
                    stored: &mut stored,
                    h: &mut h,
                },
                &mut scratch,
            );
            assert_eq!(result.status, 0);
            assert_eq!(concentration, 4e-6);
            assert!(stored.iter().any(|&v| v > 0.));
            for (clock, expected) in clocks.iter().zip(stored) {
                assert!((clock[0] - expected).abs() < 1e-14);
            }
        }
    }
}
