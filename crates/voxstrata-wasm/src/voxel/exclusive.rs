//! Adapter between the SBML kernel's integrated hazards and the event engine.

use anyhow::{Context, Result, bail, ensure};
use cells::{CellSolver, KernelCells, KernelLayout};
use contracts::ExclusiveOptions;
use voxel_core::exclusive::{CLOCKS, Exclusive, Grid, State};

pub(super) struct ExclusiveRun {
    engine: Exclusive,
    identity: usize,
    mobile_volume: usize,
    clocks: [usize; 6],
}

impl ExclusiveRun {
    pub fn new(
        grid: Grid,
        initial: f64,
        options: &ExclusiveOptions,
        min: [f64; 3],
        blood: &str,
        kernel: &KernelLayout,
    ) -> Result<Self> {
        let identity = kernel
            .parameter_ids
            .iter()
            .position(|s| s == "state_code")
            .context("exclusive model needs state_code")?;
        ensure!(
            kernel.model.parameters[identity].settable,
            "exclusive model must allow state_code changes"
        );
        let mobile_volume = kernel
            .parameter_ids
            .iter()
            .position(|id| id == blood)
            .context("missing mobile compartment")?;
        let mut clocks = [0; 6];
        for (k, name) in CLOCKS.iter().enumerate() {
            clocks[k] = kernel
                .state_ids
                .iter()
                .position(|id| id == name)
                .with_context(|| format!("missing exclusive SBML clock {name}"))?;
        }
        let engine = Exclusive::new(grid, initial, options, min).map_err(anyhow::Error::msg)?;
        Ok(Self {
            engine,
            identity,
            mobile_volume,
            clocks,
        })
    }

    pub fn state(&self, i: usize) -> f64 {
        self.engine.patches[i].state as u8 as f64
    }

    pub fn advance(
        &mut self,
        cells: &mut KernelCells,
        stop: f64,
        outputs: &mut Vec<f64>,
    ) -> Result<()> {
        let engine = &mut self.engine;
        engine.events.clear();
        let end = (stop / engine.step_s).round() as u64;
        let n = cells.n_cells();
        let width = cells.state_ids().len();
        let mut paths = vec![[0.; 2]; n];
        let mut exchange = vec![0.; n];
        let mut increments = vec![[0.; 6]; n];
        while engine.tick < end {
            engine.begin_tick().map_err(anyhow::Error::msg)?;
            for i in 0..n {
                paths[i][0] = engine.transport.concentration[i];
                increments[i] = self.clocks.map(|k| cells.states()[i * width + k]);
            }
            let t = engine.tick as f64 * engine.step_s;
            cells.advance_driven(
                t,
                (engine.tick + 1) as f64 * engine.step_s,
                &paths,
                &mut exchange,
            )?;
            ensure!(
                exchange.iter().all(|&x| x == 0.),
                "exclusive channels require passive solute"
            );
            for (i, row) in increments.iter_mut().enumerate() {
                for (value, &k) in row.iter_mut().zip(&self.clocks) {
                    *value = cells.states()[i * width + k] - *value;
                }
            }
            let cursor = engine.events.len();
            engine
                .finish_tick(&increments)
                .map_err(anyhow::Error::msg)?;
            for event in &engine.events[cursor..] {
                cells.set_parameter(event.target, self.identity, event.to as f64);
                // Keep the linked SBML compartment equal to the mobile volume.
                // The conserved drug amount belongs to the field, never to the label.
                let grid = engine.transport.grid;
                let fraction = if event.to == State::Vacant as u8 {
                    1.
                } else {
                    grid.porosity
                };
                cells.set_parameter(
                    event.target,
                    self.mobile_volume,
                    fraction * grid.h.powi(3) * 1e-15,
                );
            }
        }
        for (path, &c) in paths.iter_mut().zip(&engine.transport.concentration) {
            path[0] = c;
        }
        cells.outputs_at(&paths, outputs)?;
        ensure!(
            outputs.iter().all(|x| x.is_finite()),
            "non-finite exclusive SBML output"
        );
        Ok(())
    }

    pub fn array(&self, name: &str, field: &str) -> Result<Option<Vec<u8>>> {
        let engine = &self.engine;
        let t = &engine.transport;
        let share = 1. - t.grid.porosity;
        let values: Box<dyn Fn(usize) -> f64 + '_> = match name {
            "events" => return super::super::json(&engine.events).map(Some),
            "balance" => return super::super::json(&t.balance).map(Some),
            "properties/pressure" => Box::new(|i| t.pressure[i]),
            "properties/vx" | "properties/vy" | "properties/vz" => {
                let d = match name.as_bytes().last() {
                    Some(b'x') => 0,
                    Some(b'y') => 1,
                    _ => 2,
                };
                Box::new(move |i| t.velocity[i][d])
            }
            "cells/state" => Box::new(|i| self.state(i)),
            "cells/clone" => Box::new(|i| engine.patches[i].clone_id as f64),
            "cells/parent" => Box::new(|i| engine.patches[i].parent as f64),
            "cells/cell_id" => Box::new(|i| engine.patches[i].cell_id as f64),
            "cells/birth_s" => Box::new(|i| engine.patches[i].birth_s),
            "cells/phi_cells" => Box::new(|i| {
                if matches!(engine.patches[i].state, State::Dead | State::Vacant) {
                    0.
                } else {
                    share
                }
            }),
            "cells/phi_debris" => Box::new(|i| {
                if engine.patches[i].state == State::Dead {
                    share
                } else {
                    0.
                }
            }),
            _ if name.strip_prefix("fields/") == Some(field) => Box::new(|i| t.concentration[i]),
            _ if name.starts_with("flux/") => {
                let (id, axis) = name[5..].split_once('/').context("missing flux axis")?;
                let d = axis.parse::<usize>()?;
                ensure!(id == field && d < 3, "unknown field or flux axis");
                Box::new(move |i| t.flux[i][d])
            }
            _ if name.starts_with("cells/") => return Ok(None),
            _ => bail!("unknown exclusive voxel array '{name}'"),
        };
        Ok(Some(
            (0..engine.patches.len())
                .flat_map(|i| values(i).to_le_bytes())
                .collect(),
        ))
    }
}
