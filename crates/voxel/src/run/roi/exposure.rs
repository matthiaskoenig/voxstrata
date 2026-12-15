//! Cell-centred, tissue-weighted sampling. The weights and the bounded
//! nearest-tissue fallback are geometry only and stay fixed for every frame.

use super::{Grid, VoxelError, invalid, store};
use contracts::{GridMeta, ImageInfo, VoxelResultMeta, VoxelSpec};
use rayon::prelude::*;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::{path::Path, sync::Arc};
use zarrs::{
    array::{Array, ArraySubset},
    filesystem::FilesystemStore,
    group::Group,
};

pub(super) struct Source {
    pub meta: VoxelResultMeta,
    field: Array<FilesystemStore>,
    pub theta: Vec<f32>,
}

impl Source {
    pub fn open(
        path: &Path,
        spec: &VoxelSpec,
        field: &str,
        times: &[f64],
        ticks: u64,
        step: f64,
    ) -> Result<Self, VoxelError> {
        let storage = Arc::new(FilesystemStore::new(path).map_err(store)?);
        let attributes = |name: &str| {
            let group = Group::open(storage.clone(), name).map_err(store)?;
            group
                .attributes()
                .get("voxstrata")
                .cloned()
                .ok_or_else(|| invalid(format!("missing voxstrata metadata at {name}")))
        };
        let meta: VoxelResultMeta = serde_json::from_value(attributes("/")?).map_err(store)?;
        meta.check()?;
        let expected = GridMeta {
            min_um: spec.bounds_um[0],
            voxel_um: spec.voxel_um,
            dims: spec.dims()?,
        };
        if meta.grid != expected
            || !meta.fields.iter().any(|f| f == field)
            || !meta.properties.iter().any(|p| p == "tissue_fraction")
        {
            return Err(invalid(
                "source grid, field or tissue_fraction does not match the global scene",
            ));
        }
        let info: ImageInfo =
            serde_json::from_value(attributes(&format!("/fields/{field}"))?).map_err(store)?;
        if info.units != "mM" {
            return Err(invalid("source blood concentration must be in mM"));
        }
        let [nx, ny, nz] = meta.grid.dims.map(|n| n as u64);
        if nx.saturating_mul(ny).saturating_mul(nz) >= u64::from(u32::MAX) {
            return Err(invalid("source grid exceeds interpolation index capacity"));
        }
        let array = Array::open(storage.clone(), &format!("/fields/{field}/0")).map_err(store)?;
        let tissue = Array::open(storage, "/properties/tissue_fraction/0").map_err(store)?;
        if array.shape() != [meta.times.len() as u64, nz, ny, nx] || tissue.shape() != [nz, ny, nx]
        {
            return Err(invalid(
                "source arrays must be level zero in time,z,y,x order",
            ));
        }
        let theta: Vec<f32> = tissue
            .retrieve_array_subset(&tissue.subset_all())
            .map_err(store)?;
        if theta.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return Err(invalid("invalid source tissue fraction"));
        }
        let source = Self {
            meta,
            field: array,
            theta,
        };
        for &time in times {
            source.index(time)?;
        }
        for k in 0..ticks {
            source.index((k as f64 + 0.5) * step)?;
        }
        Ok(source)
    }

    fn index(&self, t: f64) -> Result<usize, VoxelError> {
        let index = self
            .meta
            .times
            .binary_search_by(|v| v.total_cmp(&t))
            .map_err(|_| invalid(format!("missing source frame at {t} s")))?;
        if !self
            .field
            .attributes()
            .get("range")
            .and_then(|r| r.get(index))
            .is_some_and(|v| v.is_array())
        {
            return Err(invalid(format!("missing level-zero source frame at {t} s")));
        }
        Ok(index)
    }

    pub fn frame(&self, t: f64) -> Result<Vec<f32>, VoxelError> {
        let k = self.index(t)? as u64;
        let [x, y, z] = self.meta.grid.dims.map(|n| n as u64);
        let subset = ArraySubset::new_with_ranges(&[k..k + 1, 0..z, 0..y, 0..x]);
        let mut values: Vec<f32> = self.field.retrieve_array_subset(&subset).map_err(store)?;
        for (i, (v, &theta)) in values.iter_mut().zip(&self.theta).enumerate() {
            if theta == 0. {
                *v = 0.;
            } else if !v.is_finite() || *v < 0. {
                return Err(invalid(format!(
                    "missing or invalid level-zero concentration in source tissue voxel {i} at {t} s"
                )));
            }
        }
        Ok(values)
    }
}

#[derive(Default)]
struct Stencil {
    index: [u32; 8],
    weight: [f64; 8],
}

pub(super) struct Sampler {
    stencils: Vec<Stencil>,
    pub fallback_voxels: usize,
    pub fallback_max_distance_um: f64,
}

impl Sampler {
    pub fn new(
        coarse: Grid,
        fine: Grid,
        theta: &[f32],
        tissue: &[f32],
    ) -> Result<Self, VoxelError> {
        let count = AtomicUsize::new(0);
        let farthest = AtomicU64::new(0);
        let stencils = (0..fine.len())
            .into_par_iter()
            .map(|i| {
                let mut s = Stencil::default();
                if tissue[i] == 0. {
                    return Ok(s);
                }
                let point = fine.centre_um(fine.ijk(i));
                let x: [f64; 3] =
                    std::array::from_fn(|d| (point[d] - coarse.min_um[d]) / coarse.voxel_um - 0.5);
                let low = x.map(|v| v.floor() as isize);
                let mut sum = 0.;
                for k in 0..8 {
                    let mut weight = 1.;
                    let ijk = std::array::from_fn(|d| {
                        let frac = x[d] - low[d] as f64;
                        let hi = (k >> d) & 1;
                        weight *= if hi == 0 { 1. - frac } else { frac };
                        (low[d] + hi as isize).clamp(0, coarse.dims[d] as isize - 1) as usize
                    });
                    let j = coarse.index(ijk);
                    s.index[k] = j as u32;
                    s.weight[k] = weight * f64::from(theta[j]);
                    sum += s.weight[k];
                }
                if sum > 0. {
                    for w in &mut s.weight {
                        *w /= sum;
                    }
                } else {
                    // A fine vessel boundary can uncover tissue where all eight
                    // coarse centres are in lumen. Never extrapolate farther than
                    // two coarse edges. Tie-break in x-fastest linear order.
                    let range = |d: usize| {
                        (low[d] - 2).max(0) as usize
                            ..=(low[d] + 2).min(coarse.dims[d] as isize - 1) as usize
                    };
                    let mut best = None;
                    let mut distance2 = f64::INFINITY;
                    for z in range(2) {
                        for y in range(1) {
                            for x0 in range(0) {
                                let j = coarse.index([x0, y, z]);
                                if theta[j] == 0. {
                                    continue;
                                }
                                let d2 = (x0 as f64 - x[0]).powi(2)
                                    + (y as f64 - x[1]).powi(2)
                                    + (z as f64 - x[2]).powi(2);
                                if d2 <= 4. && d2 < distance2 {
                                    best = Some(j);
                                    distance2 = d2;
                                }
                            }
                        }
                    }
                    let j = best.ok_or_else(|| {
                        invalid(format!(
                            "no source tissue within two coarse voxel widths at {point:?} um"
                        ))
                    })?;
                    count.fetch_add(1, Ordering::Relaxed);
                    farthest.fetch_max(
                        (distance2.sqrt() * coarse.voxel_um).to_bits(),
                        Ordering::Relaxed,
                    );
                    s.index[0] = j as u32;
                    s.weight[0] = 1.;
                }
                Ok(s)
            })
            .collect::<Result<Vec<_>, VoxelError>>()?;
        Ok(Self {
            stencils,
            fallback_voxels: count.into_inner(),
            fallback_max_distance_um: f64::from_bits(farthest.into_inner()),
        })
    }

    pub fn sample(&self, values: &[f32], out: &mut [f64]) {
        self.stencils
            .par_iter()
            .zip(out.par_iter_mut())
            .for_each(|(s, value)| {
                *value = (0..8)
                    .map(|k| s.weight[k] * f64::from(values[s.index[k] as usize]))
                    .sum();
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affine_coordinates_and_partial_tissue_are_weighted_at_physical_centres() {
        let coarse = Grid::new([[11., 21., 31.], [15., 25., 35.]], 2.).unwrap();
        let fine = Grid::new([[12.5, 22.5, 32.5], [13.5, 23.5, 33.5]], 1.).unwrap();
        let mut output = [0.];
        let field = [0., 1., 2., 3., 4., 5., 6., 7.];
        Sampler::new(coarse, fine, &[1.; 8], &[1.])
            .unwrap()
            .sample(&field, &mut output);
        assert_eq!(output, [3.5]);
        // Only two contributing source voxels. Fine theta determines the
        // blood volume, not the sampled concentration.
        let weights = [0., 0.25, 0., 0., 0., 0., 0., 0.75];
        Sampler::new(coarse, fine, &weights, &[0.5])
            .unwrap()
            .sample(&field, &mut output);
        assert_eq!(output, [5.5]);
    }

    #[test]
    fn nearest_fallback_is_bounded_and_never_used_for_pure_lumen() {
        let coarse = Grid::new([[0.; 3], [5., 1., 1.]], 1.).unwrap();
        let fine = Grid::new([[1., 0., 0.], [3., 1., 1.]], 1.).unwrap();
        let sampler = Sampler::new(coarse, fine, &[1., 0., 0., 1., 0.], &[0.25, 0.]).unwrap();
        let mut out = [0.; 2];
        sampler.sample(&[2., 0., 0., 4., 0.], &mut out);
        assert_eq!(out, [2., 0.]);
        assert_eq!(sampler.fallback_voxels, 1);
        assert_eq!(sampler.fallback_max_distance_um, 1.);
        assert!(Sampler::new(coarse, fine, &[0., 0., 0., 0., 1.], &[0.25, 0.]).is_err());
    }
}
