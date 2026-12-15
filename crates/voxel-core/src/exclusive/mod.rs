//! One tissue identity per voxel. The host integrates the six SBML hazard
//! clocks under a frozen midpoint exposure. This module owns only transport,
//! spatial availability, the stochastic race, lineage and material accounting.

mod linear;
mod transport;
pub use transport::{Balance, Grid, Transport};

use contracts::{ExclusiveOptions, InitialShape, InitialState};
use serde::Serialize;
use std::collections::VecDeque;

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

/// Breadth-first expansion keeps each sampled region face connected.
/// Vary traversal within a shell to avoid a fixed directional preference.
fn grow(t: &Transport, allowed: &[bool], start: usize, count: usize, seed: u32) -> Vec<usize> {
    let mut visited = vec![false; allowed.len()];
    let mut queue = VecDeque::from([start]);
    visited[start] = true;
    let mut indices = Vec::new();
    while let Some(i) = queue.pop_front() {
        if indices.len() == count {
            break;
        }
        indices.push(i);
        let mut neighbors = t.neighbors(i);
        neighbors.sort_by(|&a, &b| uniform(seed, 0, a, 4).total_cmp(&uniform(seed, 0, b, 4)));
        for j in neighbors {
            if allowed[j] && !visited[j] {
                visited[j] = true;
                queue.push_back(j);
            }
        }
    }
    indices
}

fn initialize(
    t: &Transport,
    options: &ExclusiveOptions,
    min: [f64; 3],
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
    let n = t.grid.len();
    let mut allowed = vec![false; n];
    let mut nearest = None;
    let mut best = f64::INFINITY;
    for (i, accept) in allowed.iter_mut().enumerate() {
        let coords = t.grid.coordinates(i);
        let center = std::array::from_fn(|d| min[d] + (coords[d] as f64 + 0.5) * t.grid.h);
        *accept = region.contains(center);
        let distance: f64 = (0..3)
            .map(|d| (center[d] - options.center_um[d]).powi(2))
            .sum();
        if *accept && distance < best {
            nearest = Some(i);
            best = distance;
        }
    }
    let mut patches: Vec<_> = (0..n)
        .map(|i| Patch {
            cell_id: i as u32 + 1,
            ..Patch::default()
        })
        .collect();
    if options.tumor_fraction == 0. {
        return Ok(patches);
    }
    let count =
        (allowed.iter().filter(|&&b| b).count() as f64 * options.tumor_fraction).round() as usize;
    if count == 0 {
        return Err("no seeded tumor voxels at this grid resolution");
    }
    let start = nearest.ok_or("the seed contains no voxel centers")?;
    let tumor = grow(t, &allowed, start, count, options.seed);
    if tumor.len() != count {
        return Err("the seed is not face connected at this grid resolution");
    }
    allowed.fill(false);
    for &i in &tumor {
        patches[i].state = Sensitive;
        allowed[i] = true;
    }
    let resistant = (count as f64 * options.resistant_fraction).round() as usize;
    let founder = tumor[(uniform(options.seed, 0, start, 5) * count as f64) as usize];
    for i in grow(t, &allowed, founder, resistant, options.seed) {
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

pub struct Exclusive {
    pub patches: Vec<Patch>,
    pub transport: Transport,
    pub events: Vec<Event>,
    pub tick: u64,
    pub step_s: f64,
    seed: u32,
    next_id: u32,
    mobile: Vec<f64>,
}

impl Exclusive {
    pub fn new(
        grid: Grid,
        initial: f64,
        options: &ExclusiveOptions,
        min_um: [f64; 3],
    ) -> Result<Self, &'static str> {
        let transport = Transport::new(grid, initial)?;
        let patches = initialize(&transport, options, min_um)?;
        Ok(Self {
            patches,
            transport,
            events: Vec::new(),
            tick: 0,
            step_s: options.step_s,
            seed: options.seed,
            next_id: grid.len() as u32 + 1,
            mobile: vec![grid.porosity; grid.len()],
        })
    }

    /// Advance the first transport half-step. Expose transport.concentration
    /// and patches to the SBML solver before calling finish_tick.
    pub fn begin_tick(&mut self) -> Result<(), &'static str> {
        self.transport.step(self.step_s / 2., &self.mobile)
    }

    /// Integrated, dimensionless hazard increments in CLOCKS order. Events
    /// are proposed from the old state and applied only after the race.
    pub fn finish_tick(&mut self, integrals: &[[f64; 6]]) -> Result<(), &'static str> {
        if integrals.len() != self.patches.len() {
            return Err("missing voxel hazard clocks");
        }
        let mut proposals = Vec::new();
        for (i, &[s_birth, s_death, s_switch, r_birth, r_death, clear]) in
            integrals.iter().enumerate()
        {
            let state = self.patches[i].state;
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
            let mut targets = self.transport.neighbors(i);
            let mut available = 0;
            for k in 0..6 {
                if matches!(self.patches[targets[k]].state, Liver | Vacant) {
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
        proposals.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let g = self.transport.grid;
        let patch = (1. - g.porosity) * g.h.powi(3);
        for (fraction, source, target, to) in proposals {
            let time = (self.tick as f64 + fraction) * self.step_s;
            let old = self.patches[target];
            let mother = self.patches[source];
            let next = if source != target {
                if !matches!(old.state, Liver | Vacant) {
                    continue;
                } // earlier proposal won
                if old.state == Liver {
                    self.transport.balance.healthy_exported += patch;
                }
                self.transport.balance.biomass_added += patch;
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
                self.transport.balance.debris_cleared += patch;
                Patch {
                    state: Vacant,
                    ..Patch::default()
                }
            } else {
                Patch { state: to, ..old }
            };
            self.patches[target] = next;
            self.mobile[target] = if to == Vacant { 1. } else { g.porosity };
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
        self.transport.step(self.step_s / 2., &self.mobile)?;
        self.tick += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
