//! The batches of a study's fields: the fields that share one sweep operator and step together
//! (`docs/superpowers/specs/2026-12-12-voxel-batched-transport-design.md`, "Grouping"), and the
//! constants of each of a batch's lanes.
//!
//! A batch is the fields of the same phase (the same flows, order, slots, wells and volume
//! source), the same advection (advected, or not) and the same coupling (linked to the cells, or
//! free) ([`batches`]). Within a batch the lanes may differ in every per-lane constant: the
//! porosity, the diffusion coefficient, the initial value and the inflow tables ([`Lane`]). Its
//! lanes are ordered by their diffusion class, the bits of their porosity and diffusion
//! coefficient, so that a class's lanes lie side by side; a comparison maps a lane to its field
//! by the lane's id, never by its position.
//!
//! The batch's operator is the plan of its phase ([`super::PhasePlan`]), shared by every batch
//! of the phase; its lanes' constants are [`Lanes`]. The lanes that diffuse form the batch's
//! diffusion set, grouped into classes of one operator ([`diffusion_set`]), each solved in tiles
//! of its lanes ([`tiles`]).

use std::ops::Range;
use std::sync::{PoisonError, RwLock};

use contracts::{Coefficient, ContractError, FieldSpec, Phase, VoxelOptions};
use rayon::prelude::*;

use super::PhasePlan;
use super::plan::{Boundary, TissueCoefficients, boundaries_of, check_dt, field_coefficients};
use crate::{PerfusionProblem, VoxelError};

/// How the fields of a batch are stepped beside the cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Coupling {
    /// Linked to the cells: stepped by the split steps (Strang's halves).
    Cells,
    /// Not linked to the cells: stepped from stop to stop.
    Free,
}

/// A batch of a study's fields: those of one phase, advection and coupling ([`batches`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchSpec {
    /// The phase of its fields.
    pub phase: Phase,
    /// Whether its fields are advected.
    pub advection: bool,
    /// How its fields are stepped beside the cells.
    pub coupling: Coupling,
    /// The indices of its fields in the study's fields, in the order of its lanes.
    pub fields: Vec<usize>,
}

/// The key of a field's diffusion class: the bits of its porosity and of its diffusion
/// coefficient, a table over a map (which the voxel engine refuses) the bits of NaN. Taken of the
/// study's `FieldSpec`, not of its resolved [`Lane`] (a field of the bile phase takes the bile's
/// fraction as its porosity there), and by the bits: a `Constant(NaN)` and a table share a key,
/// and `0.0` and `-0.0` differ. Neither changes a result, only which lanes share a class.
fn class_key(field: &FieldSpec) -> (u64, u64) {
    let bits = |c: &Coefficient| match c {
        Coefficient::Constant(value) => value.to_bits(),
        Coefficient::Table(_) => f64::NAN.to_bits(),
    };
    (bits(&field.porosity), bits(&field.diffusion))
}

/// The batches of `fields`, a study's fields, of which those of the indices `linked` are linked
/// to the cells: a batch per phase, advection and coupling ([`Coupling`]) in the order of their
/// first field; its lanes grouped by their diffusion class (the bits of their porosity and
/// diffusion coefficient) in the order of each class's first field, in the study's order within
/// a class; each batch cut in order into batches of at most `max_lanes` lanes.
///
/// # Panics
///
/// Where `max_lanes` is 0.
pub fn batches(fields: &[FieldSpec], linked: &[usize], max_lanes: usize) -> Vec<BatchSpec> {
    assert!(max_lanes > 0, "a batch holds at least one lane");
    let coupling = |i: usize| match linked.contains(&i) {
        true => Coupling::Cells,
        false => Coupling::Free,
    };
    // The batches in the order of their first field, each with its fields in the study's order.
    let mut specs: Vec<BatchSpec> = Vec::new();
    for (i, field) in fields.iter().enumerate() {
        let (phase, advection, coupling) = (field.phase, field.advection, coupling(i));
        let same =
            |b: &&mut BatchSpec| (b.phase, b.advection, b.coupling) == (phase, advection, coupling);
        match specs.iter_mut().find(same) {
            Some(spec) => spec.fields.push(i),
            None => specs.push(BatchSpec {
                phase,
                advection,
                coupling,
                fields: vec![i],
            }),
        }
    }
    let mut batches = Vec::new();
    for spec in specs {
        // The classes in the order of their first field, each class's fields in order.
        let mut classes: Vec<(u64, u64)> = Vec::new();
        for &i in &spec.fields {
            let key = class_key(&fields[i]);
            if !classes.contains(&key) {
                classes.push(key);
            }
        }
        let lanes: Vec<usize> = (classes.iter())
            .flat_map(|&key| {
                (spec.fields.iter().copied()).filter(move |&i| class_key(&fields[i]) == key)
            })
            .collect();
        for chunk in lanes.chunks(max_lanes) {
            batches.push(BatchSpec {
                fields: chunk.to_vec(),
                ..spec.clone()
            });
        }
    }
    batches
}

/// The constants of one lane of a batch: what may differ between the fields of a batch.
#[derive(Debug, Clone, PartialEq)]
pub struct Lane {
    /// The id of the field.
    pub field: String,
    /// The share of the tissue the field lives in: the blood's porosity, or the bile's fraction
    /// for a field of the bile phase.
    pub porosity: f64,
    /// The diffusion coefficient in um^2/s.
    pub diffusion: f64,
    /// The concentration of every cell at time 0, in mM.
    pub initial: f64,
    /// The boundaries, in the order of the phase's ([`super::PhasePlan::boundary_tags`]), each
    /// with the field's inflow table.
    pub boundaries: Vec<Boundary>,
}

impl Lane {
    /// The lane of `field` through `problem`, the problem of its phase, with its inflow tables
    /// from `options`: its coefficients ([`contracts::voxel_field`]) and its boundaries' inflow
    /// tables (the table of each tag and the field in `options.inflow`, else the field's
    /// `dirichlet` boundary on the tag, else 0).
    ///
    /// Errors: [`VoxelError::Contract`] naming the field, for a field the voxel transport does
    /// not take (a coefficient by map, a decay or a source, a flux boundary, a porosity outside
    /// `(0, 1]`) or of another phase than `problem`'s ([`PerfusionProblem::phase`]), and for an
    /// inflow table that is no table.
    pub(crate) fn of(
        problem: &PerfusionProblem,
        field: &FieldSpec,
        options: &VoxelOptions,
    ) -> Result<Lane, VoxelError> {
        let coefficients = field_coefficients(problem, field)?;
        Ok(Lane {
            field: field.id.clone(),
            porosity: coefficients.porosity,
            diffusion: coefficients.diffusion,
            initial: field.initial,
            boundaries: boundaries_of(problem, field, options)?,
        })
    }
}

/// The lanes of a batch: each lane's constants, the batch's step, its advection and its phase.
#[derive(Debug, Clone, PartialEq)]
pub struct Lanes {
    /// The lanes, in the batch's order ([`BatchSpec::fields`]).
    pub lanes: Vec<Lane>,
    /// The step in s.
    pub dt: f64,
    /// Whether the lanes' fields are advected.
    pub advection: bool,
    /// The phase of the lanes' fields.
    pub phase: Phase,
}

impl Lanes {
    /// The lanes of `fields` through `problem`, the problem of their phase, with the inflow
    /// tables of `options` and the step `dt` s: each field's lane ([`Lane`]) in their order.
    ///
    /// Errors: [`VoxelError::Contract`] for no field; for fields of different phases or
    /// advections, naming the first field and the first that differs from it; and per lane,
    /// naming its field, for a field the voxel transport does not take or of another phase than
    /// `problem`'s, an inflow table that is no table and a step that is not finite and positive.
    pub fn of(
        problem: &PerfusionProblem,
        fields: &[&FieldSpec],
        options: &VoxelOptions,
        dt: f64,
    ) -> Result<Lanes, VoxelError> {
        let Some(first) = fields.first() else {
            return Err(invalid(
                "a batch of no field: a batch holds at least one".into(),
            ));
        };
        let advected = |field: &FieldSpec| match field.advection {
            true => "advected",
            false => "not advected",
        };
        for field in &fields[1..] {
            if (field.phase, field.advection) != (first.phase, first.advection) {
                return Err(invalid(format!(
                    "field '{}' ({} phase, {}) in a batch with field '{}' ({} phase, {}): the \
                     fields of a batch share their phase and their advection",
                    field.id,
                    field.phase.name(),
                    advected(field),
                    first.id,
                    first.phase.name(),
                    advected(first),
                )));
            }
        }
        let mut lanes = Vec::with_capacity(fields.len());
        for field in fields {
            let lane = Lane::of(problem, field, options)?;
            check_dt(&field.id, dt)?;
            lanes.push(lane);
        }
        Ok(Lanes {
            lanes,
            dt,
            advection: first.advection,
            phase: first.phase,
        })
    }
}

/// A class of a batch's diffusion set ([`diffusion_set`]): its lanes of one porosity and one
/// diffusion coefficient (to the bit), which share one operator of the implicit diffusion, `S /
/// dt + sum D` (the faces' conductances, the storages over the step and whatever a method
/// precomputes of them).
#[derive(Debug, Clone, PartialEq)]
pub struct DiffusionClass {
    /// The porosity of its lanes.
    pub porosity: f64,
    /// The diffusion coefficient of its lanes in um^2/s.
    pub diffusion: f64,
    /// Its lanes, by their positions in the batch: consecutive lanes of the batch's order.
    pub lanes: Range<usize>,
}

/// The lanes of a batch that diffuse and their classes ([`diffusion_set`]).
#[derive(Debug, Clone, PartialEq)]
pub struct DiffusionSet {
    /// The lanes that diffuse, by their positions in the batch, in its order: those of a
    /// diffusion coefficient above 0 where a cell has a diffusive face. A lane outside the set
    /// skips the diffusion and keeps the sweep's values.
    pub lanes: Vec<usize>,
    /// The classes of the set's lanes, in the order of their lanes; a class's range holds only
    /// lanes of the set.
    pub classes: Vec<DiffusionClass>,
}

/// The diffusion set of the batch of `lanes` over `plan`, the plan of their phase: the lanes of
/// a diffusion coefficient above 0 where a tissue face or a held link of `plan` has a diffusive
/// conductance above 0 (a lane's `open` times the face's weight,
/// `TissueCoefficients::of_lane`), grouped into classes of the bits of their porosity and
/// diffusion coefficient: each class the longest run of consecutive lanes of the set of one
/// porosity and diffusion, so that a batch in the order of [`batches`] holds one class per
/// porosity and diffusion. Built on the threads of the rayon pool it is called in.
pub fn diffusion_set(plan: &PhasePlan, lanes: &Lanes) -> DiffusionSet {
    let set: Vec<usize> = (lanes.lanes.iter().enumerate())
        .filter(|(_, lane)| lane_diffuses(plan, lane))
        .map(|(k, _)| k)
        .collect();
    let bits = |k: usize| {
        let lane = &lanes.lanes[k];
        (lane.porosity.to_bits(), lane.diffusion.to_bits())
    };
    let mut classes: Vec<DiffusionClass> = Vec::new();
    for &k in &set {
        match classes.last_mut() {
            Some(class) if class.lanes.end == k && bits(class.lanes.start) == bits(k) => {
                class.lanes.end = k + 1;
            }
            _ => classes.push(DiffusionClass {
                porosity: lanes.lanes[k].porosity,
                diffusion: lanes.lanes[k].diffusion,
                lanes: k..k + 1,
            }),
        }
    }
    DiffusionSet {
        lanes: set,
        classes,
    }
}

/// Whether the lane `lane` over `plan` diffuses: a diffusion coefficient above 0, and a tissue
/// face or a held link of `plan` of a diffusive conductance above 0 (the lane's `open` times the
/// face's weight, `TissueCoefficients::of_lane`). The one test of the diffusion set
/// ([`diffusion_set`]) and of a lane's diffusion alone (`super::Diffusion::new`). On the threads of
/// the rayon pool it is called in.
pub(crate) fn lane_diffuses(plan: &PhasePlan, lane: &Lane) -> bool {
    let open = TissueCoefficients::of_lane(&plan.grid, lane.porosity, lane.diffusion).open;
    let tissue_faces = &plan.faces[..plan.tissue_faces];
    lane.diffusion > 0.0
        && (tissue_faces.par_iter().any(|f| open * f.weight > 0.0)
            || plan.boundary_faces.iter().any(|f| open * f.weight > 0.0))
}

/// A tile of a batch's diffusion: consecutive lanes of one class ([`tiles`]), solved together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    /// The class, by its index in [`DiffusionSet::classes`].
    pub class: usize,
    /// Its lanes, by their positions in the batch.
    pub lanes: Range<usize>,
}

/// The tiles of the diffusion set `set` of at most `kd` lanes: each class's lanes in order, cut
/// into tiles of `kd` lanes and the rest; a class's tiles share its operator.
///
/// # Panics
///
/// Where `kd` is 0.
pub fn tiles(set: &DiffusionSet, kd: usize) -> Vec<Tile> {
    assert!(kd > 0, "a tile of the diffusion holds at least one lane");
    (set.classes.iter().enumerate())
        .flat_map(|(class, c)| {
            (c.lanes.clone().step_by(kd)).map(move |start| Tile {
                class,
                lanes: start..(start + kd).min(c.lanes.end),
            })
        })
        .collect()
}

/// A [`VoxelError::Contract`] error with `message`.
fn invalid(message: String) -> VoxelError {
    VoxelError::Contract(ContractError::Invalid(message))
}

/// The limits of a batch's tiles, for the tests and the benchmarks: the lanes of a tile of the
/// sweep and of a tile of the diffusion, `None` for the engine's own choice. They follow from the
/// study and the device and change no result, so no key of the study sets them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BatchLimits {
    /// The lanes of a tile of the sweep (KT). Reserved for the device's tiles of the sweep (the
    /// plan's Task 8): the CPU sweeps a batch as one tile and reads none.
    pub tile: Option<usize>,
    /// The lanes of a tile of the diffusion (KD).
    pub diffusion_tile: Option<usize>,
}

/// The limits [`set_batch_limits`] holds.
static LIMITS: RwLock<BatchLimits> = RwLock::new(BatchLimits {
    tile: None,
    diffusion_tile: None,
});

/// The batch limits in force ([`set_batch_limits`]), the engine's own choice by default.
#[doc(hidden)]
pub fn batch_limits() -> BatchLimits {
    *LIMITS.read().unwrap_or_else(PoisonError::into_inner)
}

/// Sets the batch limits of the process to `limits` until the guard it gives is dropped, which
/// restores the limits it found: for the tests and the benchmarks, which hold the guard over the
/// transports they build. Guards nest only in the order of a stack (the innermost dropped first,
/// on one thread): each restores what it found, so another order or a guard on another thread
/// at once leaves the limits of the wrong guard.
#[doc(hidden)]
pub fn set_batch_limits(limits: BatchLimits) -> BatchLimitsGuard {
    let mut held = LIMITS.write().unwrap_or_else(PoisonError::into_inner);
    let before = std::mem::replace(&mut *held, limits);
    BatchLimitsGuard { before }
}

/// The guard of [`set_batch_limits`]: restores the limits it found when it is dropped.
#[doc(hidden)]
#[must_use = "the limits are restored when the guard is dropped"]
#[derive(Debug)]
pub struct BatchLimitsGuard {
    /// The limits in force before.
    before: BatchLimits,
}

impl Drop for BatchLimitsGuard {
    fn drop(&mut self) {
        *LIMITS.write().unwrap_or_else(PoisonError::into_inner) = self.before;
    }
}
