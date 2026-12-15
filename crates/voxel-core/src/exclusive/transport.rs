//! Finite volumes on a cube grid with constant intrinsic permeability.
//! Work in fractions of a voxel per transport interval until reporting
//! amounts, pressure and face-averaged fluxes in physical units.

use super::linear::{Row, bicgstab, cg};
use crate::ChannelStep;
use contracts::DarcyChannel;
use serde::Serialize;

#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub dims: [usize; 3],
    pub h: f64,
    pub channel: DarcyChannel,
    pub concentrations: [f64; 2],
    pub porosity: f64,
    pub diffusion: f64,
    /// Intrinsic permeability divided by viscosity, um²/(Pa s).
    pub mobility: f64,
}

impl Grid {
    pub fn len(&self) -> usize {
        self.dims.iter().product()
    }
    pub fn is_empty(&self) -> bool {
        self.dims.contains(&0)
    }

    pub fn coordinates(&self, i: usize) -> [usize; 3] {
        let [nx, ny, _] = self.dims;
        [i % nx, i / nx % ny, i / (nx * ny)]
    }

    fn laplacian(&self) -> Vec<Row> {
        let stride = [1, self.dims[0], self.dims[0] * self.dims[1]];
        (0..self.len())
            .map(|i| {
                let at = self.coordinates(i);
                let mut row = Row {
                    neighbors: [i; 6],
                    ..Row::default()
                };
                for d in 0..6 {
                    let axis = d / 2;
                    let lower = d % 2 == 0;
                    let boundary = if lower {
                        at[axis] == 0
                    } else {
                        at[axis] + 1 == self.dims[axis]
                    };
                    if !boundary {
                        row.neighbors[d] = if lower {
                            i - stride[axis]
                        } else {
                            i + stride[axis]
                        };
                        row.diagonal += 1.;
                        row.weights[d] = 1.;
                    } else if axis == self.channel.axis {
                        row.diagonal += 2.;
                    }
                }
                row
            })
            .collect()
    }
}

/// Signed residual = stored - initial - inflow + outflow. Positive
/// boundary amounts here are total material in each direction.
#[derive(Clone, Copy, Default, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Balance {
    pub biomass_added: f64,
    pub healthy_exported: f64,
    pub debris_cleared: f64,
    pub fluid_residual: f64,
    pub fluid_in: f64,
    pub fluid_out: f64,
    pub fluid_stored: f64,
    pub solute_residual: f64,
    pub solute_in: f64,
    pub solute_out: f64,
    pub solute_stored: f64,
}

/// Compensated accumulation of small face amounts into long-run totals.
#[derive(Clone, Copy, Default)]
struct Sum {
    total: f64,
    lost: f64,
}

impl Sum {
    fn add(&mut self, value: f64) {
        let term = value - self.lost;
        let new = self.total + term;
        self.lost = (new - self.total) - term;
        self.total = new;
    }
}

pub struct Transport {
    boundary: [Sum; 4],
    pub grid: Grid,
    laplace: Vec<Row>,
    mobile: Vec<f64>,
    pub concentration: Vec<f64>,
    pub pressure: Vec<f64>,
    pub velocity: Vec<[f64; 3]>,
    pub flux: Vec<[f64; 3]>,
    pub balance: Balance,
    initial: Balance,
    uniform_planes: bool,
}

impl Transport {
    pub fn new(grid: Grid, initial: f64) -> Result<Self, &'static str> {
        if grid.is_empty()
            || grid.channel.axis >= 3
            || grid.channel.reservoirs != [true, true]
            || !(grid.h > 0.
                && grid.mobility > 0.
                && grid.diffusion > 0.
                && grid.porosity > 0.
                && grid.porosity < 1.
                && initial >= 0.
                && initial.is_finite()
                && grid
                    .concentrations
                    .iter()
                    .all(|v| v.is_finite() && *v >= 0.))
        {
            return Err("invalid exclusive transport grid or reservoir");
        }
        let n = grid.len();
        let fluid_stored = grid.h.powi(3) * grid.porosity * n as f64;
        let balance = Balance {
            fluid_stored,
            solute_stored: initial * fluid_stored,
            ..Balance::default()
        };
        let mut transport = Self {
            grid,
            laplace: grid.laplacian(),
            boundary: [Sum::default(); 4],
            mobile: vec![grid.porosity; n],
            concentration: vec![initial; n],
            pressure: vec![0.; n],
            velocity: vec![[0.; 3]; n],
            flux: vec![[0.; 3]; n],
            initial: balance,
            balance,
            uniform_planes: true,
        };
        transport.pressure(&vec![0.; n], 1.);
        transport.observe(0.);
        Ok(transport)
    }

    pub fn neighbors(&self, i: usize) -> [usize; 6] {
        self.laplace[i].neighbors
    }

    fn pressure(&mut self, correction: &[f64], dt: f64) {
        let g = self.grid;
        let axis = g.channel.axis;
        let [lo, hi] = g.channel.pressure_pa;
        let scale = g.h.powi(2) / (dt * g.mobility);
        for (i, p) in self.pressure.iter_mut().enumerate() {
            let t = (g.coordinates(i)[axis] as f64 + 0.5) / g.dims[axis] as f64;
            *p = lo + t * (hi - lo) + scale * correction[i];
        }
    }

    /// The signed outward Darcy speed and the diffusive transfer
    /// coefficient on this voxel face (both in um/s).
    fn face(&self, i: usize, d: usize) -> (f64, f64) {
        let g = self.grid;
        let j = self.laplace[i].neighbors[d];
        let phi = self.mobile[i];
        if i == j {
            if d / 2 != g.channel.axis {
                return (0., 0.);
            }
            let drop = self.pressure[i] - g.channel.pressure_pa[d % 2];
            return (2. * g.mobility * drop / g.h, 2. * g.diffusion * phi / g.h);
        }
        let other = self.mobile[j];
        let harmonic = 2. * phi * other / (phi + other);
        (
            g.mobility * (self.pressure[i] - self.pressure[j]) / g.h,
            g.diffusion * harmonic / g.h,
        )
    }

    /// Observe the same conservative face fluxes used in the solve. Boundary
    /// advection and diffusion are booked separately, as on native channels.
    fn observe(&mut self, dt: f64) {
        let area_dt = self.grid.h.powi(2) * dt;
        let mut storage = Sum::default();
        let mut amount = Sum::default();
        for i in 0..self.mobile.len() {
            let c = self.concentration[i];
            storage.add(self.mobile[i]);
            amount.add(self.mobile[i] * c);
            let mut velocity = [0.; 3];
            let mut flux = [0.; 3];
            for d in 0..6 {
                let (q, k) = self.face(i, d);
                let j = self.laplace[i].neighbors[d];
                let neighbor = if i == j {
                    self.grid.concentrations[d % 2]
                } else {
                    self.concentration[j]
                };
                let adv = q * if q >= 0. { c } else { neighbor };
                let diff = k * (c - neighbor);
                let sign = if d % 2 == 0 { -0.5 } else { 0.5 };
                velocity[d / 2] += sign * q;
                flux[d / 2] += sign * (adv + diff);
                if i == j {
                    self.boundary[0].add(area_dt * (-q).max(0.));
                    self.boundary[1].add(area_dt * q.max(0.));
                    self.boundary[2].add(area_dt * ((-adv).max(0.) + (-diff).max(0.)));
                    self.boundary[3].add(area_dt * (adv.max(0.) + diff.max(0.)));
                }
            }
            self.velocity[i] = velocity;
            self.flux[i] = flux;
        }
        let b = &mut self.balance;
        [b.fluid_in, b.fluid_out, b.solute_in, b.solute_out] = self.boundary.map(|sum| sum.total);
        b.fluid_stored = storage.total * self.grid.h.powi(3);
        b.solute_stored = amount.total * self.grid.h.powi(3);
        b.fluid_residual = b.fluid_stored - self.initial.fluid_stored - b.fluid_in + b.fluid_out;
        b.solute_residual =
            b.solute_stored - self.initial.solute_stored - b.solute_in + b.solute_out;
    }

    /// Advance over dt seconds. The mobile volume may increase on debris
    /// clearance and decrease on occupation. No solute follows a tissue label.
    pub fn step(&mut self, dt: f64, mobile: &[f64]) -> Result<(), &'static str> {
        let g = self.grid;
        if !(dt > 0. && dt.is_finite())
            || mobile.len() != g.len()
            || mobile.iter().any(|&v| !(g.porosity..=1.).contains(&v))
        {
            return Err("invalid transport interval or mobile volumes");
        }
        let delta: Vec<_> = self
            .mobile
            .iter()
            .zip(mobile)
            .map(|(old, new)| old - new)
            .collect();
        let changed = delta.iter().any(|&v| v != 0.);
        self.uniform_planes &= !changed;
        let correction = if changed {
            cg(&self.laplace, &delta)?
        } else {
            delta
        };
        self.pressure(&correction, dt);
        if self.uniform_planes {
            // Exact symmetry before the first volume change. Run the same
            // implicit channel step on each transverse line as the native CPU.
            ChannelStep {
                dims: g.dims,
                channel: g.channel,
                conductance: g.diffusion * g.porosity * g.h,
                storage: g.porosity * g.h.powi(3),
                concentrations: g.concentrations,
            }
            .advance(&mut self.concentration, 1, 0, dt)?;
        } else {
            // (phi_new + outgoing advection + diffusion) c_new
            //   - sum(incoming advection + diffusion) c_neighbor
            // = phi_old c_old + reservoir inflow, in units of voxel volume.
            let mut rhs: Vec<_> = self
                .mobile
                .iter()
                .zip(&self.concentration)
                .map(|(v, c)| v * c)
                .collect();
            self.mobile.copy_from_slice(mobile);
            let mut rows = self.laplace.clone();
            let scale = dt / g.h;
            for (i, row) in rows.iter_mut().enumerate() {
                row.diagonal = mobile[i];
                for d in 0..6 {
                    let (q, k) = self.face(i, d);
                    let incoming = scale * (k + (-q).max(0.));
                    row.diagonal += scale * (k + q.max(0.));
                    if row.neighbors[d] == i {
                        rhs[i] += incoming * g.concentrations[d % 2];
                    } else {
                        row.weights[d] = incoming;
                    }
                }
            }
            let max_c = self
                .concentration
                .iter()
                .chain(&g.concentrations)
                .copied()
                .fold(0., f64::max);
            let tol = max_c * (g.len() as f64).sqrt() * 1e-13;
            bicgstab(&rows, &rhs, &mut self.concentration, tol)?;
            for v in &mut self.concentration {
                if !v.is_finite() || *v < -max_c * 1e-10 {
                    return Err("invalid concentration after transport");
                }
                *v = v.max(0.);
            }
        }
        self.observe(dt);
        Ok(())
    }
}
