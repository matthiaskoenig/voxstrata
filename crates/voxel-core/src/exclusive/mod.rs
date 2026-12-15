//! One tissue identity per voxel. The host integrates the six SBML hazard
//! clocks under a frozen midpoint exposure. This module owns only transport,
//! spatial availability, the stochastic race, lineage and material accounting.

mod linear;
mod transport;
pub use transport::{Balance, Grid, Transport};

use contracts::{ExclusiveOptions, InitialShape, InitialState};
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

pub const CLOCKS: [&str; 6] = [
    "integral_hazard_sensitive_divide",
    "integral_hazard_sensitive_death",
    "integral_hazard_sensitive_resistance",
    "integral_hazard_resistant_divide",
    "integral_hazard_resistant_death",
    "integral_hazard_clear_dead",
];

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum State {
    #[default]
    Liver = 0,
    Sensitive = 1,
    Resistant = 2,
    Dead = 3,
    Vacant = 4,
}
use State::*;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Patch {
    pub state: State,
    pub clone_id: u32,
    pub cell_id: u32,
    pub parent: u32,
    pub birth_s: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// Sampled time within the tick, used to resolve competing proposals.
    pub time: f64,
    /// End of the synchronous tick at which the state change is effective.
    pub applied_s: f64,
    pub source: usize,
    pub target: usize,
    pub from: u8,
    pub to: u8,
    pub clone: u32,
    pub cell_id: u32,
    pub previous_id: u32,
    pub parent_id: u32,
}

/// A counter-based random stream. The three lanes of a race draw its
/// exponential waiting time, cause and face independently of traversal.
fn uniform(seed: u32, tick: u64, source: usize, lane: u64) -> f64 {
    fn mix(mut v: u64) -> u64 {
        v = (v ^ (v >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        v = (v ^ (v >> 27)).wrapping_mul(0x94d049bb133111eb);
        v ^ (v >> 31)
    }
    let stream = mix((u64::from(seed) << 32) | tick);
    let bits = mix(stream
        .wrapping_add(((source as u64) << 3) | lane)
        .wrapping_add(0x9e3779b97f4a7c15));
    ((bits >> 12) as f64 + 0.5) / ((1u64 << 52) as f64)
}

/// A regular lattice, indexed x fastest. A missing face points back to its
/// source so it contributes no available target to a division race.
struct Lattice {
    dims: [usize; 3],
    h: f64,
    tissue: Vec<bool>,
}

impl Lattice {
    fn coordinates(&self, i: usize) -> [usize; 3] {
        let [nx, ny, _] = self.dims;
        [i % nx, i / nx % ny, i / (nx * ny)]
    }

    fn neighbors(&self, i: usize) -> [usize; 6] {
        let [nx, ny, _] = self.dims;
        let strides = [1, nx, nx * ny];
        let at = self.coordinates(i);
        std::array::from_fn(|d| {
            let axis = d / 2;
            if d % 2 == 0 {
                if at[axis] == 0 {
                    return i;
                }
                i - strides[axis]
            } else {
                if at[axis] + 1 == self.dims[axis] {
                    return i;
                }
                i + strides[axis]
            }
        })
    }
}

/// Expand in ellipsoidal distance, keeping every prefix face connected.
/// Positive finite radius bits have the same ordering as the radii themselves.
fn grow(t: &Lattice, allowed: &[bool], radii: &[f64], start: usize, count: usize) -> Vec<usize> {
    let mut visited = vec![false; allowed.len()];
    let mut queue = BinaryHeap::from([Reverse((radii[start].to_bits(), start))]);
    visited[start] = true;
    let mut indices = Vec::new();
    while let Some(Reverse((_, i))) = queue.pop() {
        if indices.len() == count {
            break;
        }
        indices.push(i);
        for j in t.neighbors(i) {
            if allowed[j] && !visited[j] {
                visited[j] = true;
                queue.push(Reverse((radii[j].to_bits(), j)));
            }
        }
    }
    indices
}

/// Geometry of the tissue component selected for a regional seed. Counts
/// refer to candidate voxel centres inside the analytic ellipsoid, before
/// applying the study's tumor and resistant fractions.
#[derive(Debug, Default, Serialize)]
pub struct RegionSeed {
    pub anchor_ijk: Option<[usize; 3]>,
    pub component_voxels: usize,
    pub excluded_components: usize,
    pub excluded_voxels: usize,
    pub excluded_tissue_um3: f64,
}

impl RegionSeed {
    /// Flood only through eligible faces. Other components stay ordinary
    /// liver tissue, and the lattice used for later divisions is untouched.
    fn select(&mut self, t: &Lattice, allowed: &mut [bool], start: usize, tissue: &[f32]) {
        self.anchor_ijk = Some(t.coordinates(start));
        let mut remaining = allowed.to_vec();
        let mut queue = VecDeque::new();
        // Visit the anchor first, then count any remaining islands once.
        for seed in std::iter::once(start).chain(0..allowed.len()) {
            if !remaining[seed] {
                continue;
            }
            let keep = seed == start;
            if !keep {
                self.excluded_components += 1;
            }
            remaining[seed] = false;
            queue.push_back(seed);
            while let Some(i) = queue.pop_front() {
                if keep {
                    self.component_voxels += 1;
                } else {
                    allowed[i] = false;
                    self.excluded_voxels += 1;
                    self.excluded_tissue_um3 += f64::from(tissue[i]) * t.h.powi(3);
                }
                for j in t.neighbors(i) {
                    if remaining[j] {
                        remaining[j] = false;
                        queue.push_back(j);
                    }
                }
            }
        }
    }
}

fn initialize(
    t: &Lattice,
    options: &ExclusiveOptions,
    min: [f64; 3],
    region_seed: Option<(&[f32], &mut RegionSeed)>,
) -> Result<Vec<Patch>, &'static str> {
    let region = InitialState {
        id: String::new(),
        center_um: options.center_um,
        inside: 1.,
        outside: 0.,
        shape: InitialShape::Ellipsoid {
            semiaxes_um: options.semiaxes_um,
            rotation_deg: Some(options.rotation_deg),
        },
    }
    .region();
    let n = t.tissue.len();
    let mut allowed = vec![false; n];
    let mut radii = vec![0.; n];
    let mut nearest = None;
    let mut best = f64::INFINITY;
    for (i, accept) in allowed.iter_mut().enumerate() {
        let coords = t.coordinates(i);
        let center = std::array::from_fn(|d| min[d] + (coords[d] as f64 + 0.5) * t.h);
        let distance = region.normalized_radius(center);
        radii[i] = distance;
        *accept = t.tissue[i] && distance <= 1.;
        if *accept && distance < best {
            nearest = Some(i);
            best = distance;
        }
    }
    let mut patches: Vec<_> = (0..n)
        .map(|i| Patch {
            cell_id: if t.tissue[i] { i as u32 + 1 } else { 0 },
            ..Patch::default()
        })
        .collect();
    if options.tumor_fraction == 0. {
        return Ok(patches);
    }
    let start = nearest.ok_or("the seed contains no voxel centers")?;
    let connected = region_seed.is_some();
    let eligible = if let Some((tissue, selection)) = region_seed {
        selection.select(t, &mut allowed, start, tissue);
        selection.component_voxels
    } else {
        allowed.iter().filter(|&&b| b).count()
    };
    let count = (eligible as f64 * options.tumor_fraction).round() as usize;
    if count == 0 {
        return Err("no seeded tumor voxels at this grid resolution");
    }
    // A fully occupied component is already face connected by construction.
    if !connected || count != eligible {
        let tumor = grow(t, &allowed, &radii, start, count);
        if tumor.len() != count {
            return Err("the seed is not face connected at this grid resolution");
        }
        allowed.fill(false);
        for i in tumor {
            allowed[i] = true;
        }
    }
    for (patch, &seeded) in patches.iter_mut().zip(&allowed) {
        if seeded {
            patch.state = Sensitive;
        }
    }
    let resistant = (count as f64 * options.resistant_fraction).round() as usize;
    for i in grow(t, &allowed, &radii, start, resistant) {
        patches[i].state = Resistant;
    }
    // A founder clone is a connected component of one initial phenotype.
    for i in 0..n {
        if !allowed[i] || patches[i].clone_id != 0 {
            continue;
        }
        let clone_id = i as u32 + 1;
        let mut queue = VecDeque::from([i]);
        patches[i].clone_id = clone_id;
        while let Some(k) = queue.pop_front() {
            for j in t.neighbors(k) {
                if patches[j].state == patches[k].state && patches[j].clone_id == 0 {
                    patches[j].clone_id = clone_id;
                    queue.push_back(j);
                }
            }
        }
    }
    Ok(patches)
}

/// Synchronous patch dynamics shared by the channel and vessel-tree solvers.
/// Pure lumen voxels are masked out of seeding, division and lineage.
pub struct Scheduler {
    pub patches: Vec<Patch>,
    pub events: Vec<Event>,
    pub tick: u64,
    pub step_s: f64,
    lattice: Lattice,
    seed: u32,
    next_id: u32,
}

// Arrival fraction, source, target and new state. Each source proposes at most once.
type Proposal = (f64, usize, usize, State);

impl Scheduler {
    pub fn new(
        dims: [usize; 3],
        h: f64,
        tissue: Vec<bool>,
        options: &ExclusiveOptions,
        min_um: [f64; 3],
    ) -> Result<Self, &'static str> {
        Self::build(dims, h, tissue, options, min_um, None)
    }

    /// Initialize on the tissue component containing the nearest eligible
    /// centre by normalized ellipsoidal radius. Ties use x-fastest order.
    /// Both initial fractions refer to this connected region.
    pub fn new_in_region(
        dims: [usize; 3],
        h: f64,
        tissue: &[f32],
        options: &ExclusiveOptions,
        min_um: [f64; 3],
    ) -> Result<(Self, RegionSeed), &'static str> {
        if tissue.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return Err("invalid tissue fraction");
        }
        let mut selection = RegionSeed::default();
        let mask = tissue.iter().map(|&v| v > 0.).collect();
        let scheduler = Self::build(
            dims,
            h,
            mask,
            options,
            min_um,
            Some((tissue, &mut selection)),
        )?;
        Ok((scheduler, selection))
    }

    fn build(
        dims: [usize; 3],
        h: f64,
        tissue: Vec<bool>,
        options: &ExclusiveOptions,
        min_um: [f64; 3],
        region_seed: Option<(&[f32], &mut RegionSeed)>,
    ) -> Result<Self, &'static str> {
        let n = tissue.len();
        if n == 0
            || n >= u32::MAX as usize
            || dims.into_iter().try_fold(1usize, usize::checked_mul) != Some(n)
        {
            return Err("invalid exclusive tissue grid size");
        }
        let lattice = Lattice { dims, h, tissue };
        Ok(Self {
            patches: initialize(&lattice, options, min_um, region_seed)?,
            lattice,
            events: Vec::new(),
            tick: 0,
            step_s: options.step_s,
            seed: options.seed,
            next_id: n as u32 + 1,
        })
    }

    /// Integrated, dimensionless hazard increments in CLOCKS order. Events
    /// are proposed from the old state and applied only after the race.
    pub fn finish_tick(&mut self, integrals: &[[f64; 6]]) -> Result<(), &'static str> {
        if integrals.len() != self.patches.len() {
            return Err("missing voxel hazard clocks");
        }
        self.finish_tick_with(|i| integrals[i])
    }

    /// Read increments directly from the solver's arrays. Liver, vacancy
    /// and lumen slots have no races and need no clock reads here.
    pub fn finish_tick_with(
        &mut self,
        increments: impl Fn(usize) -> [f64; 6],
    ) -> Result<(), &'static str> {
        let proposals = self.propose(0, &self.patches, &increments)?;
        self.apply(proposals)
    }

    /// The native solver can propose independently on each chunk of the
    /// frozen lattice. Draws use global indices. Only the serial commit
    /// chooses the winners and assigns new cell identifiers.
    #[cfg(feature = "parallel")]
    pub fn finish_tick_parallel(
        &mut self,
        increments: impl Fn(usize) -> [f64; 6] + Sync,
    ) -> Result<(), &'static str> {
        use rayon::prelude::*;
        const CHUNK: usize = 16384;
        if self.patches.len() <= CHUNK || rayon::current_num_threads() == 1 {
            return self.finish_tick_with(increments);
        }
        let chunks = self
            .patches
            .par_chunks(CHUNK)
            .enumerate()
            .map(|(block, patches)| self.propose(block * CHUNK, patches, &increments))
            .collect::<Result<Vec<_>, _>>()?;
        self.apply(chunks.into_iter().flatten().collect())
    }

    fn propose(
        &self,
        start: usize,
        patches: &[Patch],
        increments: &impl Fn(usize) -> [f64; 6],
    ) -> Result<Vec<Proposal>, &'static str> {
        let mut proposals = Vec::new();
        for (offset, patch) in patches.iter().enumerate() {
            let i = start + offset;
            let state = patch.state;
            if matches!(state, Liver | Vacant) {
                continue;
            }
            let [s_birth, s_death, s_switch, r_birth, r_death, clear] = increments(i);
            let (division, death, switch) = match state {
                Sensitive => (s_birth, s_death, s_switch),
                Resistant => (r_birth, r_death, 0.),
                Dead => (0., clear, 0.),
                Liver | Vacant => continue,
            };
            if ![division, death, switch]
                .iter()
                .all(|v| v.is_finite() && *v >= 0.)
            {
                return Err("invalid SBML hazard increment");
            }
            let mut targets = self.lattice.neighbors(i);
            let mut available = 0;
            for k in 0..6 {
                if self.lattice.tissue[targets[k]]
                    && matches!(self.patches[targets[k]].state, Liver | Vacant)
                {
                    targets.swap(k, available);
                    available += 1;
                }
            }
            // Each eligible face gets one sixth of the unimpeded hazard.
            let birth = division * available as f64 / 6.;
            let total = birth + death + switch;
            if total == 0. {
                continue;
            }
            let draw = |lane| uniform(self.seed, self.tick, i, lane);
            let fraction = -libm::log(draw(0)) / total;
            if fraction >= 1. {
                continue;
            }
            let cause = draw(1) * total;
            let (target, to) = if cause < birth {
                (targets[(draw(2) * available as f64) as usize], state)
            } else if cause < birth + death {
                (i, if state == Dead { Vacant } else { Dead })
            } else {
                (i, Resistant)
            };
            proposals.push((fraction, i, target, to));
        }
        Ok(proposals)
    }

    fn apply(&mut self, mut proposals: Vec<Proposal>) -> Result<(), &'static str> {
        proposals.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (fraction, source, target, to) in proposals {
            let time = (self.tick as f64 + fraction) * self.step_s;
            let old = self.patches[target];
            let mother = self.patches[source];
            let next = if source != target {
                if !matches!(old.state, Liver | Vacant) {
                    continue;
                } // earlier proposal won
                let id = self.next_id;
                self.next_id = id.checked_add(1).ok_or("cell ID overflow")?;
                Patch {
                    state: to,
                    clone_id: mother.clone_id,
                    cell_id: id,
                    parent: mother.cell_id,
                    birth_s: time,
                }
            } else if to == Vacant {
                Patch {
                    state: Vacant,
                    ..Patch::default()
                }
            } else {
                Patch { state: to, ..old }
            };
            self.patches[target] = next;
            self.events.push(Event {
                time,
                applied_s: (self.tick + 1) as f64 * self.step_s,
                source,
                target,
                from: old.state as u8,
                to: to as u8,
                clone: mother.clone_id,
                cell_id: next.cell_id,
                previous_id: old.cell_id,
                parent_id: next.parent,
            });
        }
        self.tick += 1;
        Ok(())
    }
}

pub struct Exclusive {
    pub transport: Transport,
    scheduler: Scheduler,
    mobile: Vec<f64>,
}

impl std::ops::Deref for Exclusive {
    type Target = Scheduler;
    fn deref(&self) -> &Scheduler {
        &self.scheduler
    }
}

impl std::ops::DerefMut for Exclusive {
    fn deref_mut(&mut self) -> &mut Scheduler {
        &mut self.scheduler
    }
}

impl Exclusive {
    pub fn new(
        grid: Grid,
        initial: f64,
        options: &ExclusiveOptions,
        min_um: [f64; 3],
    ) -> Result<Self, &'static str> {
        Ok(Self {
            transport: Transport::new(grid, initial)?,
            scheduler: Scheduler::new(grid.dims, grid.h, vec![true; grid.len()], options, min_um)?,
            mobile: vec![grid.porosity; grid.len()],
        })
    }

    /// Advance the first transport half-step before integrating the SBML clocks.
    pub fn begin_tick(&mut self) -> Result<(), &'static str> {
        self.transport
            .step(self.scheduler.step_s / 2., &self.mobile)
    }

    pub fn finish_tick(&mut self, integrals: &[[f64; 6]]) -> Result<(), &'static str> {
        let cursor = self.scheduler.events.len();
        self.scheduler.finish_tick(integrals)?;
        let g = self.transport.grid;
        let patch = (1. - g.porosity) * g.h.powi(3);
        for event in &self.scheduler.events[cursor..] {
            if event.source != event.target {
                if event.from == Liver as u8 {
                    self.transport.balance.healthy_exported += patch;
                }
                self.transport.balance.biomass_added += patch;
            } else if event.to == Vacant as u8 {
                self.transport.balance.debris_cleared += patch;
            }
            self.mobile[event.target] = if event.to == Vacant as u8 {
                1.
            } else {
                g.porosity
            };
        }
        self.transport
            .step(self.scheduler.step_s / 2., &self.mobile)
    }
}

#[cfg(test)]
mod tests;
