//! Read-only signals of dimensionless occupancy states on an avascular grid.
//! All voxels have equal volume and all open faces equal area. Their physical weights
//! cancel in the conditional means and in the supported share of the full stencil.

use contracts::{Neighborhood, NeighborhoodOperator};

use super::{CellModel, invalid};
use crate::{Grid, VoxelError};

/// Positive then negative face of each axis. A blocked face clears both contacts.
const FACES: [[i8; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

#[derive(Debug)]
pub(super) struct NeighborhoodPlan {
    /// Offset in a cell row (the adaptive step followed by the stored states).
    source: usize,
    occupancy: String,
    offsets: Vec<[i8; 3]>,
    /// One bit per directed contact, absent for unblocked stencils.
    blocked: Vec<u8>,
    support: bool,
}

impl NeighborhoodPlan {
    pub(super) fn new(n: &Neighborhood, model: &CellModel, grid: Grid) -> Result<Self, VoxelError> {
        let source = model
            .stored
            .iter()
            .position(|&k| model.source.state_ids[k] == n.occupancy && model.dimensionless(k))
            .ok_or_else(|| {
                invalid(format!(
                    "voxel.neighborhoods: '{}' is not a stored occupancy",
                    n.occupancy
                ))
            })?;
        let offsets = match n.operator {
            NeighborhoodOperator::FaceContact => FACES.to_vec(),
            NeighborhoodOperator::RadiusMean => {
                let radius = n.radius_um.expect("validated radius_mean");
                sphere(radius, grid.voxel_um)?
            }
        };
        let mut blocked = Vec::new();
        if !n.blocked_faces.is_empty() {
            blocked.try_reserve_exact(grid.len()).map_err(|e| {
                invalid(format!(
                    "voxel.neighborhoods cannot allocate contact mask: {e}"
                ))
            })?;
            blocked.resize(grid.len(), 0);
            for face in &n.blocked_faces {
                let d = face.axis as usize;
                let mut other = face.voxel;
                other[d] += 1;
                blocked[grid.index(face.voxel)] |= 1 << (2 * d);
                blocked[grid.index(other)] |= 1 << (2 * d + 1);
            }
        }
        Ok(Self {
            source: 1 + source,
            occupancy: n.occupancy.clone(),
            offsets,
            blocked,
            support: n.support_target.is_some(),
        })
    }

    /// The mean over the other supported voxels and optionally the supported share.
    pub(super) fn evaluate(
        &self,
        grid: Grid,
        xyz: [usize; 3],
        states: &[f64],
        width: usize,
        outputs: &mut [f64],
    ) -> Result<usize, VoxelError> {
        let value = |v: usize| states[width * v + self.source];
        let v = grid.index(xyz);
        // Every voxel is checked once, even an isolated one with no neighbours.
        if !(0.0..=1.0).contains(&value(v)) {
            return Err(invalid(format!(
                "voxel.neighborhoods: occupancy '{}' at {xyz:?} must be in [0, 1], got {}",
                self.occupancy,
                value(v)
            )));
        }
        let mask = self.blocked.get(v).copied().unwrap_or_default();
        let mut sum = 0.0;
        let mut count = 0_u32;
        for (i, offset) in self.offsets.iter().enumerate() {
            if mask != 0 && mask & (1 << i) != 0 {
                continue;
            }
            let other = std::array::from_fn(|d| xyz[d].wrapping_add_signed(offset[d] as isize));
            if other.iter().zip(grid.dims).all(|(&j, len)| j < len) {
                sum += value(grid.index(other));
                count += 1;
            }
        }
        outputs[0] = if count == 0 {
            0.0
        } else {
            sum / f64::from(count)
        };
        if self.support {
            outputs[1] = f64::from(count) / self.offsets.len().max(1) as f64;
        }
        Ok(1 + usize::from(self.support))
    }
}

/// One compact list per operator, independent of the number of grid cells.
/// Integer squared distances keep all permutations and signs of an offset together.
fn sphere(radius_um: f64, voxel_um: f64) -> Result<Vec<[i8; 3]>, VoxelError> {
    let r = radius_um / voxel_um;
    if !(0.0..128.0).contains(&r) {
        return Err(invalid(
            "voxel.neighborhoods: invalid radius in voxel widths".into(),
        ));
    }
    // Include a shell at a decimal tie such as 0.3 um over 0.1 um.
    let limit = r * (1.0 + 4.0 * f64::EPSILON);
    let n = (limit.floor() as i32).min(i32::from(i8::MAX));
    // At most 255^3 candidate offsets. Counts fit u32 and the stencil is built
    // once per operator, with no neighbour table per grid cell.
    let mut offsets = Vec::new();
    offsets
        .try_reserve_exact((2 * n as usize + 1).pow(3))
        .map_err(|e| {
            invalid(format!(
                "voxel.neighborhoods cannot allocate radius stencil: {e}"
            ))
        })?;
    for z in -n..=n {
        for y in -n..=n {
            for x in -n..=n {
                let d2 = x * x + y * y + z * z;
                if d2 > 0 && f64::from(d2).sqrt() <= limit {
                    offsets.push([x as i8, y as i8, z as i8]);
                }
            }
        }
    }
    Ok(offsets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_means_preserve_constants_at_box_boundaries() {
        let grid = Grid {
            min_um: [-2.0; 3],
            voxel_um: 2.0,
            dims: [3; 3],
        };
        for offsets in [FACES.to_vec(), sphere(2.0, 2.0).unwrap()] {
            let plan = NeighborhoodPlan {
                source: 0,
                occupancy: "f".into(),
                offsets,
                blocked: vec![],
                support: true,
            };
            for (xyz, supported) in [
                ([1, 1, 1], 6),
                ([0, 1, 1], 5),
                ([0, 0, 1], 4),
                ([0, 0, 0], 3),
            ] {
                let mut out = [0.0; 2];
                plan.evaluate(grid, xyz, &[0.75; 27], 1, &mut out).unwrap();
                assert_eq!(out, [0.75, f64::from(supported) / 6.0]);
            }
        }
    }

    #[test]
    fn physical_sphere_includes_complete_rotated_shells_but_no_self() {
        for h in [0.1, 2.0, 100.0] {
            assert!(sphere(0.99 * h, h).unwrap().is_empty());
            assert_eq!(sphere(h, h).unwrap().len(), 6);
            let edge = sphere(2_f64.sqrt() * h, h).unwrap();
            assert_eq!(edge.len(), 18);
            assert!(!edge.contains(&[0; 3]));
            for &[x, y, z] in &edge {
                assert!(edge.contains(&[-y, x, z]));
                assert!(edge.contains(&[x, -z, y]));
            }
            assert_eq!(sphere(3_f64.sqrt() * h, h).unwrap().len(), 26);
        }
        assert!(sphere(0.3, 0.1).unwrap().contains(&[0, 0, 3]));
        assert!(sphere(128.0, 1.0).is_err());
    }
}
