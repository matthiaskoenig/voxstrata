//! Directional backward Euler on a uniform avascular box. Solve sealed transverse
//! diffusion first, then axial upwind advection and diffusion in ONE matrix.
//! With transversely uniform data this is exactly the unsplit implicit step.

use super::{Lane, PhasePlan, Sweep};
use crate::VoxelError;
use crate::reduce::Accumulator;
use crate::transport::{TissueCoefficients, invalid};

/// Thomas factors shared by all parallel lines of one lane. Row i of the
/// eliminated system reads u_i = rhs_i + next_i * u_{i+1}.
struct Row {
    previous: f64,
    inverse: f64,
    next: f64,
    source: f64,
}

impl Sweep {
    pub(in crate::transport) fn channel_step(
        &mut self,
        plan: &PhasePlan,
        lanes: &[Lane],
        dt: f64,
    ) -> Result<(), VoxelError> {
        let channel = plan.channel.expect("pressure faces");
        let axis = channel.axis;
        let width = lanes.len();
        for (k, lane) in lanes.iter().enumerate() {
            let g = TissueCoefficients::of_lane(&plan.grid, lane.porosity, lane.diffusion).open;
            let storage = plan.storage(0, lane.porosity);
            let scale = dt / storage;
            let concentrations = [0, 1].map(|i| lane.boundaries[i].inflow.at(0.0));
            for d in [(axis + 1) % 3, (axis + 2) % 3, axis] {
                let axial = d == axis;
                let n = plan.dims[d];
                if !axial && (n == 1 || g == 0.0) {
                    continue;
                }
                let q = if axial { channel.face_flow } else { 0.0 };
                let reservoir = channel
                    .reservoirs
                    .map(|r| if axial && r { 2.0 * g } else { 0.0 });
                let mut factors = Vec::with_capacity(n);
                let mut remaining = 1.0;
                for i in 0..n {
                    // Inflow from the lower and upper neighbours. The outflow on
                    // the diagonal equals total inflow by discrete continuity.
                    let left = scale * (if i == 0 { reservoir[0] } else { g } + q.max(0.0));
                    let right = scale * (if i + 1 == n { reservoir[1] } else { g } + (-q).max(0.0));
                    let mut source = 0.0;
                    if i == 0 {
                        source += left * concentrations[0];
                    }
                    if i + 1 == n {
                        source += right * concentrations[1];
                    }
                    // remaining = 1 - previous row's next, without cancellation.
                    let reduced = 1.0 + left * remaining;
                    let pivot = reduced + right;
                    if !(pivot.is_finite() && source.is_finite()) {
                        return Err(invalid(format!(
                            "channel coefficients overflow for '{}'",
                            lane.field
                        )));
                    }
                    remaining = reduced / pivot;
                    factors.push(Row {
                        previous: left,
                        inverse: pivot.recip(),
                        next: right / pivot,
                        source,
                    });
                }
                let stride = width * plan.dims[..d].iter().product::<usize>();
                for block in self.u.chunks_exact_mut(n * stride) {
                    for start in (k..stride).step_by(width) {
                        // Only the exact nullspace of a sealed line may be skipped.
                        if !axial && (1..n).all(|i| block[start + i * stride] == block[start]) {
                            continue;
                        }
                        let mut previous = 0.0;
                        for (i, row) in factors.iter().enumerate() {
                            let value = &mut block[start + i * stride];
                            previous =
                                (*value + row.source + row.previous * previous) * row.inverse;
                            *value = previous;
                        }
                        let mut next = 0.0;
                        for (i, row) in factors.iter().enumerate().rev() {
                            let value = &mut block[start + i * stride];
                            *value += row.next * next;
                            next = *value;
                            if !next.is_finite() {
                                return Err(invalid(format!(
                                    "channel solution overflow for '{}'",
                                    lane.field
                                )));
                            }
                        }
                    }
                }
            }
            // Each open face is booked once at the axial implicit state.
            for (f, face) in plan.boundary_faces.iter().enumerate() {
                let c = self.u[face.cell as usize * width + k];
                let reservoir = concentrations[face.boundary as usize];
                let (adv, diff) = face.solute_rates(g, reservoir, c);
                self.inflow[f * width + k].add(dt * (adv.max(0.0) + diff.max(0.0)));
                self.outflow[f * width + k].add(dt * ((-adv).max(0.0) + (-diff).max(0.0)));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perfusion::PerfusionSolution;
    use crate::transport::{Boundary, InflowTable, Transport, batch::Lanes};
    use crate::{Grid, PerfusionProblem};
    use contracts::{DarcyChannel, Phase};
    use std::sync::Arc;

    fn box_run(dims: [usize; 3], q: f64, d: f64, dt: f64, concentrations: [f64; 2]) -> Transport {
        let grid = Grid {
            min_um: [0.0; 3],
            voxel_um: 1.0,
            dims,
        };
        let problem = PerfusionProblem::avascular(grid).unwrap();
        let channel = DarcyChannel {
            axis: 0,
            tags: ["x_min", "x_max"],
            pressure_pa: [q * dims[0] as f64, 0.0],
            face_flow: q,
            reservoirs: [true; 2],
        };
        let pressure = PerfusionSolution::channel(grid, channel);
        let mut plan = PhasePlan::new(&problem, &pressure, true).unwrap();
        plan.connect_channel(channel).unwrap();
        assert!(plan.continuity().iter().all(|&x| x == 0.0));
        let lanes = Lanes {
            dt,
            phase: Phase::Blood,
            advection: true,
            lanes: vec![Lane {
                field: "c".into(),
                porosity: 0.2,
                diffusion: d,
                initial: 0.0,
                boundaries: channel
                    .tags
                    .into_iter()
                    .zip(concentrations)
                    .map(|(tag, c)| Boundary {
                        tag: tag.into(),
                        inflow: InflowTable::constant(c),
                    })
                    .collect(),
            }],
        };
        Transport::new(Arc::new(plan), lanes, 1).unwrap()
    }

    #[test]
    fn zero_flow_is_linear_and_upwind_is_implicit() {
        let mut diffusion = box_run([8, 1, 1], 0.0, 1.0, 1000.0, [1.0, 0.0]);
        diffusion.advance(8000.0).unwrap();
        for (i, c) in diffusion.state(0).unwrap().into_iter().enumerate() {
            assert!((c - (1.0 - (i as f64 + 0.5) / 8.0)).abs() < 1e-12);
        }
        let mut upwind = box_run([4, 1, 1], 0.2, 0.0, 1.0, [1.0, 0.0]);
        upwind.advance(1.0).unwrap();
        assert_eq!(upwind.state(0).unwrap(), [0.5, 0.25, 0.125, 0.0625]);
        assert!((upwind.boundary(0).unwrap().outflow[1] - 0.0125).abs() < 1e-14);
    }

    #[test]
    fn pe_three_steady_profile_refines_to_continuum_at_large_courant() {
        let errors = [15, 30, 60, 120].map(|n| {
            let p = 3.0 / n as f64;
            let dt = (n * n) as f64;
            let mut run = box_run([n, 1, 1], 0.2 * p, 1.0, dt, [1.0, 0.0]);
            run.advance(16.0 * dt).unwrap();
            // Constant discrete flux gives c_i=A+B(1+p)^i. Both reservoir
            // faces have twice the interior diffusive conductance.
            let a = 1.0 / (1.0 - 4.0 / ((2.0 + p).powi(2) * (1.0 + p).powi(n as i32 - 1)));
            let b = (1.0 + p / 2.0) * (1.0 - a);
            let flux = run.cpu_lane(0).unwrap().avascular_flux(0);
            let mut error = 0.0_f64;
            for (i, c) in run.state(0).unwrap().into_iter().enumerate() {
                let x = (i as f64 + 0.5) / n as f64;
                let exact = (3_f64.exp() - (3.0 * x).exp()) / 3_f64.exp_m1();
                let discrete = a + b * (1.0 + p).powi(i as i32);
                assert!((c - discrete).abs() < 2e-12, "{n}, {i}: {c} vs {discrete}");
                assert!((f64::from(flux[i]) - a * 0.2 * p).abs() < 1e-8);
                error = error.max((c - exact).abs());
            }
            error
        });
        for pair in errors.windows(2) {
            assert!((1.7..2.2).contains(&(pair[0] / pair[1])), "{errors:?}");
        }
    }

    #[test]
    fn heterogeneous_transverse_diffusion_preserves_mass_and_positivity() {
        let mut run = box_run([5, 3, 3], 0.3, 1.0, 0.4, [0.0, 0.0]);
        let mut initial = vec![0.0; 45];
        initial[22] = 1.0;
        run.set_state(0, &initial).unwrap();
        run.advance(0.4).unwrap();
        let u = run.state(0).unwrap();
        assert!(u.iter().all(|&x| x > 0.0 && x < 1.0));
        assert!(u[22] > u[17] && u[17] > u[2]);
        assert!((u[17] - u[7]).abs() < 1e-14);
        let totals = run.boundary(0).unwrap();
        assert!(
            (0.2 * u.iter().sum::<f64>() + totals.outflow.iter().sum::<f64>() - 0.2).abs() < 1e-13
        );
    }

    #[test]
    fn transient_one_voxel_converges_with_step_halving() {
        // S=0.2, q=0.2, g=0.2. Both reservoirs touch the same cell.
        // 0.2*c' = 0.6 - c.
        let exact = 0.6 * (1.0 - (-1.0_f64).exp());
        let errors = [8, 16, 32, 64].map(|n| {
            let mut run = box_run([1; 3], 0.2, 1.0, 0.2 / f64::from(n), [1.0, 0.0]);
            run.advance(0.2).unwrap();
            (run.state(0).unwrap()[0] - exact).abs()
        });
        for pair in errors.windows(2) {
            assert!((1.8..2.1).contains(&(pair[0] / pair[1])), "{errors:?}");
        }
    }
}
