//! Darcy channels with a passive extracellular solute. With no
//! uptake, uniform volumes, initial concentration and face data, all transverse
//! lines are identical. Cells with the same axial coordinate and initial
//! conditions therefore see exactly the same history. Integrate each once,
//! expanding to x-fastest volumes only when the host requests a snapshot.
//! Exclusive dynamics instead integrate every point independently because
//! discrete events change the local storage and fluid movement.

mod exclusive;
use exclusive::ExclusiveRun;

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail, ensure};
use cells::{CellModel, CellSetup, CellSolver, KernelCells, KernelLayout};
use contracts::{Coefficient, Condition, DarcyChannel, MeshSource, Scene, Study, TimeSpec};
use petsc::Petsc;
use voxel_core::multiscale::{self, Compartment, ImageSource, image_weight};
use voxel_core::{ChannelStep, split_end};

/// The most voxels along an axis of a browser grid.
pub(super) const MAX_VOXELS_PER_AXIS: usize = 128;

/// The most voxels of an exclusive grid: 90^3. Its cells are one per voxel, about 2.8 KiB of
/// linear memory each, so 90^3 takes 2.0 GiB of the 4 GiB of wasm32 and 4 s an output step,
/// where 100^3 takes 2.8 GiB and 5 s and 120^3 runs out of memory.
pub(super) const MAX_EXCLUSIVE_VOXELS: usize = 90 * 90 * 90;

pub(super) struct VoxelRun {
    pub time: f64,
    exclusive: Option<ExclusiveRun>,
    resolved: Vec<u8>,
    schedule: TimeSpec,
    next: usize,
    split: f64,
    h: f64,
    dims: [usize; 3],
    // The porosity of the field's phase, every voxel's alike.
    porosity: f64,
    transport: ChannelStep,
    field: String,
    line: Vec<f64>,
    cells: KernelCells,
    outputs: Vec<f64>,
    // Each distinct cell sees the concentration of one point of the line.
    axial: Vec<usize>,
    // Each voxel reads one distinct cell.
    indices: Vec<usize>,
}

impl VoxelRun {
    pub fn new(
        petsc: &Petsc,
        scene: Scene,
        study: Study,
        kernel: KernelLayout,
        sbml: &str,
    ) -> Result<Self> {
        let MeshSource::Avascular {
            bounds_um,
            voxel_um: h,
        } = scene.mesh
        else {
            bail!("expected an avascular scene")
        };
        let dims = contracts::grid_dims(bounds_um, h)?;
        ensure!(
            dims.iter().all(|&n| n <= MAX_VOXELS_PER_AXIS),
            "browser grids support up to {MAX_VOXELS_PER_AXIS} voxels per axis"
        );
        contracts::check_voxels(&study, &scene)?;
        contracts::check_voxel_cells(&study)?;
        let channel = DarcyChannel::from_study(&study, dims, h)?
            .context("browser transport requires a pair of pressure faces")?;
        let [field] = study.fields.as_slice() else {
            bail!("browser channels take a single field")
        };
        let coefficients = contracts::voxel_field(field, None)?;
        let phi = coefficients.porosity;
        let concentrations = channel.tags.map(|tag| {
            field
                .boundaries
                .iter()
                .find_map(|b| match b.condition {
                    Condition::Dirichlet { value } if b.tag == tag => Some(value),
                    _ => None,
                })
                .unwrap_or(0.0)
        });
        let mut line_dims = [1; 3];
        let axis = channel.axis;
        line_dims[axis] = dims[axis];
        let transport = ChannelStep {
            dims: line_dims,
            channel,
            conductance: coefficients.diffusion * phi * h,
            storage: phi * h.powi(3),
            concentrations,
        };
        let resolved = super::json(&study.without_directories())?;
        let options = study.voxel.context("missing voxel options")?;
        ensure!(
            options.images.is_empty()
                && options.movie.is_none()
                && options.image_bits.is_none()
                && options.mri.is_none()
                && options.ct.is_none()
                && options.regions.is_empty()
                && options.curve_dt.is_none(),
            "browser channels expose volume snapshots only"
        );
        ensure!(
            options.neighborhoods.is_empty() && scene.maps.is_empty() && !study.time.adaptive,
            "browser channels need uniform tissue, independent cells and a fixed time step"
        );
        let mut spec = study.cells.context("missing cells")?;
        ensure!(
            spec.species.len() == 1 && spec.areas.is_none(),
            "expected one extracellular link throughout the grid"
        );
        // kernel/2 does not report units. Apply the same restrictions on
        // spatial profiles and output rules as the native voxel engine.
        let doc = roxmltree::Document::parse(sbml)?;
        let model = doc
            .root_element()
            .children()
            .find(|e| e.has_tag_name("model"))
            .context("missing SBML model")?;
        let global = |id: &str| {
            model
                .children()
                .filter(|e| e.has_tag_name("listOfParameters"))
                .flat_map(|e| e.children())
                .find(|p| p.has_tag_name("parameter") && p.attribute("id") == Some(id))
        };
        let dimensionless = |id: &str, rule: &str| {
            global(id).is_some_and(|p| p.attribute("units") == Some("dimensionless"))
                && model
                    .children()
                    .filter(|e| e.has_tag_name("listOfRules"))
                    .flat_map(|e| e.children())
                    .any(|r| r.has_tag_name(rule) && r.attribute("variable") == Some(id))
        };
        let linked = &spec.species[0].species;
        ensure!(
            model.descendants().any(|e| e.has_tag_name("species")
                && e.attribute("id") == Some(linked.as_str())
                && e.attribute("compartment") == Some(spec.volumes.blood.as_str())),
            "linked species must live in the extracellular compartment"
        );
        ensure!(
            !model
                .descendants()
                .any(|e| e.has_tag_name("speciesReference")
                    && e.attribute("species") == Some(linked.as_str())
                    || e.has_tag_name("rateRule")
                        && e.attribute("variable") == Some(linked.as_str())),
            "browser channels require a passive extracellular solute"
        );
        for id in &options.cell_outputs {
            ensure!(
                dimensionless(id, "assignmentRule"),
                "voxel.cell_outputs: '{id}' must name a dimensionless parameter with an assignment rule"
            );
        }
        spec.outputs = options.cell_outputs;
        let mut common = Vec::new();
        for p in &spec.parameters {
            let Coefficient::Constant(value) = p.value else {
                bail!("expected constant cell parameters")
            };
            ensure!(p.replace.is_none(), "cell parameter maps are unsupported");
            ensure!(
                global(&p.id).is_some()
                    && kernel
                        .model
                        .parameters
                        .iter()
                        .any(|e| e.id == p.id && e.settable),
                "cells.parameters: '{}' must be a settable SBML parameter, not a state or compartment",
                p.id
            );
            common.push((p.id.clone(), value));
        }
        // The SBML model uses litres, including its whole voxel compartment.
        let litres = h.powi(3) * 1e-15;
        // Preserve the model's own initial assignments, then check those
        // shares against the transport volume instead of overriding them.
        let mut assigned = Vec::new();
        for (id, share) in [(&spec.volumes.blood, phi), (&spec.volumes.cells, 1.0 - phi)] {
            if model.descendants().any(|e| {
                e.has_tag_name("initialAssignment") && e.attribute("symbol") == Some(id.as_str())
            }) {
                let k = kernel
                    .parameter_ids
                    .iter()
                    .position(|p| p == id)
                    .context("missing phase compartment")?;
                assigned.push((id, k, share));
            } else {
                common.push((id.clone(), share * litres));
            }
        }
        if let Some(id) = &spec.volumes.voxel {
            ensure!(
                id != &spec.volumes.blood
                    && id != &spec.volumes.cells
                    && model
                        .descendants()
                        .any(|e| e.has_tag_name("compartment")
                            && e.attribute("id") == Some(id.as_str()))
                    && kernel
                        .model
                        .parameters
                        .iter()
                        .any(|e| e.id == *id && e.settable),
                "cells.volumes.voxel must name a distinct, independent compartment"
            );
            common.push((id.clone(), litres));
        }
        let exclusive = if let Some(options) = &options.exclusive {
            ensure!(
                dims.iter().product::<usize>() <= MAX_EXCLUSIVE_VOXELS,
                "an exclusive browser grid supports up to {MAX_EXCLUSIVE_VOXELS} voxels in total"
            );
            ensure!(
                !spec.parameters.iter().any(|p| p.id == "state_code"),
                "state_code is managed by the exclusive engine"
            );
            let perfusion = study.perfusion.as_ref().context("missing perfusion")?;
            let Coefficient::Constant(k) = perfusion.k_across else {
                bail!("exclusive channels require constant permeability")
            };
            let grid = voxel_core::exclusive::Grid {
                dims,
                h,
                channel,
                concentrations,
                porosity: phi,
                diffusion: coefficients.diffusion,
                mobility: k / perfusion.viscosity,
            };
            Some(ExclusiveRun::new(
                grid,
                field.initial,
                options,
                bounds_um[0],
                &spec.volumes.blood,
                &kernel,
            )?)
        } else {
            None
        };
        let profiles = options.initial_states;
        for p in &profiles {
            ensure!(
                dimensionless(&p.id, "rateRule")
                    && kernel
                        .model
                        .states
                        .iter()
                        .any(|s| s.id == p.id && s.settable),
                "voxel.initial_states: '{}' must be a dimensionless parameter with a rate rule",
                p.id
            );
        }
        let regions: Vec<_> = profiles.iter().map(|p| p.region()).collect();
        let model = CellModel::from_kernel(&spec, kernel)?;
        let mut distinct = BTreeMap::new();
        let mut parameters = Vec::new();
        let mut axial = Vec::new();
        let mut centroids = Vec::new();
        let mut indices = Vec::new();
        let [nx, ny, nz] = dims;
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let xyz = [x, y, z];
                    let center =
                        std::array::from_fn(|d| bounds_um[0][d] + (xyz[d] as f64 + 0.5) * h);
                    if let Some(run) = &exclusive {
                        let i = indices.len();
                        let mut changes = common.clone();
                        changes.push(("state_code".into(), run.state(i)));
                        centroids.push(center);
                        parameters.push(changes);
                        indices.push(i);
                        axial.push(xyz[axis]);
                        continue;
                    }
                    let inside: Vec<_> = regions.iter().map(|r| r.contains(center)).collect();
                    let key = (xyz[axis], inside);
                    indices.push(*distinct.entry(key).or_insert_with_key(|(i, mask)| {
                        let mut changes = common.clone();
                        changes.extend(profiles.iter().zip(mask).map(|(p, &inside)| {
                            (p.id.clone(), if inside { p.inside } else { p.outside })
                        }));
                        axial.push(*i);
                        centroids.push(center);
                        parameters.push(changes);
                        parameters.len() - 1
                    }));
                }
            }
        }
        let mut setup = CellSetup::from_parameters(&petsc.comm(), parameters)?;
        setup.dim = 3;
        setup.centroids = centroids;
        let cells = KernelCells::with_model(&setup, &spec, &model)?;
        for (id, k, share) in assigned {
            for i in 0..cells.n_cells() {
                let actual = cells.parameter(i, k) / litres;
                ensure!(
                    (actual - share).abs() <= 1e-12,
                    "initial share of {id} ({actual}) disagrees with field porosity ({phi})"
                );
            }
        }
        Ok(Self {
            time: 0.0,
            exclusive,
            resolved,
            schedule: study.time,
            next: 0,
            split: spec.split_step,
            h,
            dims,
            porosity: phi,
            transport,
            field: field.id.clone(),
            line: vec![field.initial; dims[axis]],
            cells,
            outputs: Vec::new(),
            axial,
            indices,
        })
    }

    fn transport_to(&mut self, mut t: f64, end: f64) -> Result<()> {
        while t < end {
            let next = (t + self.schedule.dt).min(end);
            ensure!(next > t, "transport time step is too small");
            self.transport
                .advance(&mut self.line, 1, 0, next - t)
                .map_err(anyhow::Error::msg)?;
            t = next;
        }
        Ok(())
    }

    pub fn next_output(&mut self) -> Result<Option<usize>> {
        let Some(&stop) = self.schedule.outputs.get(self.next) else {
            return Ok(None);
        };
        if let Some(run) = &mut self.exclusive {
            run.advance(&mut self.cells, stop, &mut self.outputs)?;
            self.time = stop;
            self.next += 1;
            return Ok(Some(self.next - 1));
        }
        let mut exchange = vec![0.0; self.axial.len()];
        while self.time < stop {
            let end = split_end(self.time, stop, self.split);
            ensure!(end > self.time, "cell split step is too small");
            let half = self.time + (end - self.time) * 0.5;
            self.transport_to(self.time, half)?;
            let path: Vec<_> = self.axial.iter().map(|&i| [self.line[i], 0.0]).collect();
            self.cells
                .advance_driven(self.time, end, &path, &mut exchange)?;
            ensure!(
                exchange.iter().all(|&amount| amount == 0.0),
                "browser channels require a passive extracellular solute without uptake or release"
            );
            self.transport_to(half, end)?;
            self.time = end;
        }
        let path: Vec<_> = self.axial.iter().map(|&i| [self.line[i], 0.0]).collect();
        self.cells.outputs_at(&path, &mut self.outputs)?;
        ensure!(
            self.outputs.iter().all(|v| v.is_finite()),
            "non-finite cell output"
        );
        self.next += 1;
        Ok(Some(self.next - 1))
    }

    // Positive in the direction of increasing coordinates. Reservoir faces
    // are half a voxel away. A free outlet has no diffusive flux.
    fn flux(&self, face: usize) -> f64 {
        let c = self.transport.channel;
        let n = self.line.len();
        let left = if face == 0 {
            self.transport.concentrations[0]
        } else {
            self.line[face - 1]
        };
        let right = if face == n {
            self.transport.concentrations[1]
        } else {
            self.line[face]
        };
        let weight = if face == 0 || face == n {
            if c.reservoirs[usize::from(face == n)] {
                2.0
            } else {
                0.0
            }
        } else {
            1.0
        };
        self.transport.conductance * weight * (left - right)
            + c.face_flow * if c.face_flow >= 0.0 { left } else { right }
    }

    /// The coarse levels, 1 to the coarsest ([`contracts::level_dims`]), of the image `id` at the
    /// current output time, as the native store writes them: the field's by the blood volume
    /// `porosity * tissue` of each voxel ([`image_weight`], the tissue 1 of an avascular box), a
    /// cell output's plainly. The bytes: the number of levels as a `u32`, then of each level its
    /// voxels along x, y and z as `u32` and its values as `f32`, all little endian; the count 0
    /// for an image that fits a chunk, whatever the model. Errors for an exclusive grid above a
    /// chunk: the native writer has no exclusive adapter to take the weights from.
    pub fn levels(&self, id: &str) -> Result<Vec<u8>> {
        // A cell output is a dimensionless parameter, which lives in no compartment.
        let (name, source) = if id == self.field {
            (format!("fields/{id}"), ImageSource::Field)
        } else {
            (format!("cells/{id}"), ImageSource::Cell(Compartment::Other))
        };
        let weight = source
            .weight()
            .share(self.porosity, 1.0 - self.porosity, 0.0)
            .map(|share| image_weight(share, 1.0));
        let bytes = self.array(&name)?;
        let dims = contracts::level_dims(self.dims);
        if dims.len() < 2 {
            return Ok(0u32.to_le_bytes().to_vec());
        }
        ensure!(
            self.exclusive.is_none(),
            "coarse levels of the exclusive model are not defined: the native writer has no \
             exclusive adapter"
        );
        let values: Vec<f32> = (bytes.as_chunks::<8>().0.iter())
            .map(|b| f64::from_le_bytes(*b) as f32)
            .collect();
        let weights = weight.map(|w| vec![w; values.len()]);
        let coarse = multiscale::coarse_levels(&dims, &values, weights.as_deref(), 1);
        let mut out = Vec::new();
        out.extend((coarse.len() as u32).to_le_bytes());
        for (level, dims) in coarse.iter().zip(&dims[1..]) {
            out.extend(dims.iter().flat_map(|&n| (n as u32).to_le_bytes()));
            out.extend(level.iter().flat_map(|v| v.to_le_bytes()));
        }
        Ok(out)
    }

    pub fn array(&self, name: &str) -> Result<Vec<u8>> {
        if name == "build" {
            return super::json(&voxel_core::engine_record(false));
        }
        if name == "study" {
            return Ok(self.resolved.clone());
        }
        if name == "time" {
            return Ok(super::le(self.schedule.outputs.iter(), f64::to_le_bytes));
        }
        ensure!(
            self.next > 0,
            "step to the first output before reading a snapshot"
        );
        if let Some(run) = &self.exclusive
            && let Some(data) = run.array(name, &self.field)?
        {
            return Ok(data);
        }
        let channel = self.transport.channel;
        let area = self.h.powi(2);
        let value: Box<dyn Fn(usize, usize) -> f64 + '_> = match name {
            "properties/pressure" => Box::new(|_, i| {
                let [lo, hi] = channel.pressure_pa;
                lo + (hi - lo) * (i as f64 + 0.5) / self.line.len() as f64
            }),
            "properties/vx" | "properties/vy" | "properties/vz" => {
                let v = if name.ends_with(['x', 'y', 'z'][channel.axis]) {
                    channel.face_flow / area
                } else {
                    0.0
                };
                Box::new(move |_, _| v)
            }
            _ if name.strip_prefix("fields/") == Some(self.field.as_str()) => {
                Box::new(|_, i| self.line[i])
            }
            _ if name.starts_with("cells/") => {
                let values = self.cells.output_values();
                let k = values
                    .iter()
                    .position(|v| v.id == name[6..])
                    .context("unknown cell output")?;
                Box::new(move |cell, _| self.outputs[cell * values.len() + k])
            }
            _ if name.starts_with("flux/") => {
                let (id, d) = name[5..].split_once('/').context("missing flux axis")?;
                let d = d.parse::<usize>()?;
                ensure!(id == self.field && d < 3, "unknown field or flux axis");
                Box::new(move |_, i| {
                    if d == channel.axis {
                        (self.flux(i) + self.flux(i + 1)) / (2.0 * area)
                    } else {
                        0.0
                    }
                })
            }
            _ => bail!("unknown voxel array '{name}'"),
        };
        Ok(self
            .indices
            .iter()
            .flat_map(|&cell| value(cell, self.axial[cell]).to_le_bytes())
            .collect())
    }
}
