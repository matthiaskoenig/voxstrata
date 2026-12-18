//! Directional backward Euler on a uniform avascular box. Solve sealed transverse
//! diffusion first, then axial upwind advection and diffusion in ONE matrix.
//! With transversely uniform data this is exactly the unsplit implicit step.

use contracts::DarcyChannel;

/// Thomas factors shared by all parallel lines of one lane. Row i of the
/// eliminated system reads u_i = rhs_i + next_i * u_{i+1}.
struct Row {
    previous: f64,
    inverse: f64,
    next: f64,
    source: f64,
}

/// A uniform channel and one solute, with conductance in um^3/s and storage in um^3.
pub struct ChannelStep {
    pub dims: [usize; 3],
    pub channel: DarcyChannel,
    pub conductance: f64,
    pub storage: f64,
    pub concentrations: [f64; 2],
}

impl ChannelStep {
    /// Advance lane k of width interleaved lanes, in x-fastest order.
    pub fn advance(
        &self,
        values: &mut [f64],
        width: usize,
        k: usize,
        dt: f64,
    ) -> Result<(), &'static str> {
        let Self {
            dims,
            channel,
            conductance: g,
            storage,
            concentrations,
        } = *self;
        let axis = channel.axis;
        let scale = dt / storage;
        for d in [(axis + 1) % 3, (axis + 2) % 3, axis] {
            let axial = d == axis;
            let n = dims[d];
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
                    return Err("channel coefficients overflow");
                }
                remaining = reduced / pivot;
                factors.push(Row {
                    previous: left,
                    inverse: pivot.recip(),
                    next: right / pivot,
                    source,
                });
            }
            let stride = width * dims[..d].iter().product::<usize>();
            for block in values.chunks_exact_mut(n * stride) {
                for start in (k..stride).step_by(width) {
                    // Only the exact nullspace of a sealed line may be skipped.
                    if !axial && (1..n).all(|i| block[start + i * stride] == block[start]) {
                        continue;
                    }
                    let mut previous = 0.0;
                    for (i, row) in factors.iter().enumerate() {
                        let value = &mut block[start + i * stride];
                        previous = (*value + row.source + row.previous * previous) * row.inverse;
                        *value = previous;
                    }
                    let mut next = 0.0;
                    for (i, row) in factors.iter().enumerate().rev() {
                        let value = &mut block[start + i * stride];
                        *value += row.next * next;
                        next = *value;
                        if !next.is_finite() {
                            return Err("channel solution overflow");
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// The end of the split step of `split` s from `t` s towards the stop at `stop` s (`t <
/// stop`): the next multiple of `split` after `t`, so that the split steps of a run keep to the
/// multiples of the split step from time 0 whatever stops come between; or the stop where it
/// comes first or within `1e-9 split` of it. A `t` within `1e-9 split` below a multiple counts
/// as that multiple. No sliver of a split step is left before a stop or after a multiple.
pub fn split_end(t: f64, stop: f64, split: f64) -> f64 {
    let next = ((t / split + 1e-9).floor() + 1.0) * split;
    if next >= stop - 1e-9 * split {
        stop
    } else {
        next
    }
}

#[cfg(test)]
mod git;

/// Build metadata for the native (CUDA-capable) or browser voxel engine.
pub fn engine_record(cuda: bool) -> contracts::EngineRecord {
    let commit = Some(env!("VOXEL_COMMIT")).filter(|c| !c.is_empty());
    let dirty = match env!("VOXEL_DIRTY") {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    };
    contracts::EngineRecord {
        version: env!("CARGO_PKG_VERSION").to_string(),
        commit: commit.map(str::to_string),
        dirty,
        profile: env!("VOXEL_PROFILE").to_string(),
        rustc: env!("VOXEL_RUSTC").to_string(),
        cuda,
    }
}

pub mod exclusive;
pub mod multiscale;
