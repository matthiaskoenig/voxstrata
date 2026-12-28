//! The levels of a multiscale image of the voxel grid: their sizes, and each coarser level from
//! the one before it.
//!
//! Level 0 is the voxel grid; level `k + 1` halves each axis of level `k`, rounding up, so its
//! voxel `(i, j, k)` is the block of the up to 8 voxels `(2i + a, 2j + b, 2k + c)` of level `k`
//! (`a, b, c` 0 or 1) that lie in it. The levels go on until one fits a chunk ([`CHUNK`] voxels
//! per axis).
//!
//! A coarse voxel of an image of values holds the weighted mean of its block's values: each
//! value of level 0 has a weight (the caller's, or 1 for the plain mean), a NaN value has none,
//! and the weight of a coarse voxel is the sum of those of its block. The mean of a coarse voxel
//! is so the weighted mean over the voxels of level 0 in its block, whatever the levels between,
//! and NaN where its weight is 0. The sums run in `f64` over the block in a fixed order (z, then
//! y, then x), so a level is the same bit for bit on any number of threads. A coarse voxel of the
//! image of tags holds the OR of its block's bits ([`or_levels`]).

use contracts::CHUNK;

#[cfg(feature = "parallel")]
use rayon::prelude::*;

/// The most voxels along an axis of a shard of a level: [`SHARD`] / [`CHUNK`] = 4 chunks
/// ([`shard_dims`]).
pub const SHARD: usize = 256;

/// The voxels along x, y and z of a shard of a level of `dims` voxels: [`SHARD`] (4 chunks) per
/// axis, or the whole chunks the level needs where fewer, so a shard never reaches far past its
/// level.
pub fn shard_dims(dims: [usize; 3]) -> [usize; 3] {
    dims.map(|n| SHARD.min(n.div_ceil(CHUNK) * CHUNK))
}

/// A coarse level: its values and their weights, a value per voxel in the order of
/// `x + nx * (y + ny * z)` over the level's dims.
#[derive(Debug, Clone)]
pub struct Level {
    /// The voxels along x, y and z.
    pub dims: [usize; 3],
    /// The weighted mean of each voxel's block, NaN where its weight is 0.
    pub values: Vec<f64>,
    /// The weight of each voxel: the sum of those of its block.
    pub weights: Vec<f64>,
}

/// The level after the one of `dims` voxels whose voxel `n` has the value `value(n)` and the
/// weight `weight(n)` (0 for a voxel left out: a NaN value, or no weight), on the threads of the
/// rayon pool it is called in (with the feature `parallel`, else on one).
pub fn coarsen(
    dims: [usize; 3],
    value: impl Fn(usize) -> f64 + Sync,
    weight: impl Fn(usize) -> f64 + Sync,
) -> Level {
    let [nx, ny, nz] = dims;
    let coarse = dims.map(|n| n.div_ceil(2));
    let [cx, cy, _] = coarse;
    let len = coarse.iter().product();
    let mut values = vec![0.0; len];
    let mut weights = vec![0.0; len];
    for_rows2(&mut values, &mut weights, cx, |row, values, weights| {
        let (j, k) = (row % cy, row / cy);
        for i in 0..cx {
            let (mut sum, mut w) = (0.0, 0.0);
            for kk in 2 * k..(2 * k + 2).min(nz) {
                for jj in 2 * j..(2 * j + 2).min(ny) {
                    for ii in 2 * i..(2 * i + 2).min(nx) {
                        let n = ii + nx * (jj + ny * kk);
                        let wn = weight(n);
                        if wn > 0.0 {
                            sum += wn * value(n);
                            w += wn;
                        }
                    }
                }
            }
            values[i] = if w > 0.0 { sum / w } else { f64::NAN };
            weights[i] = w;
        }
    });
    Level {
        dims: coarse,
        values,
        weights,
    }
}

/// The levels after `level` whose dims are `dims` (finest first, each the one before halved
/// rounding up, the first `level`'s halved), each made from the one before by [`coarsen`] with its
/// means and weights: from the means and weights in double of a level a CUDA device made (the level
/// the device stops at, the coarser ones made on the host), the bits of [`coarse_levels`] of the
/// same level 0. On the threads of the rayon pool it is called in.
pub fn levels_past(level: &Level, dims: &[[usize; 3]]) -> Vec<Level> {
    let mut past: Vec<Level> = Vec::with_capacity(dims.len());
    for want in dims {
        let before = past.last().unwrap_or(level);
        let (values, weights) = (&before.values, &before.weights);
        let next = coarsen(before.dims, |n| values[n], |n| weights[n]);
        debug_assert_eq!(&next.dims, want, "a level of a halving pyramid");
        past.push(next);
    }
    past
}

/// The levels from `first` on of an image of the levels `levels` (their dims, finest first:
/// [`contracts::level_dims`] for a store's) whose level 0 is `values`, as a store writes them:
/// `values` itself where `first` is 0, then the coarse levels ([`coarse_levels`], weighted by
/// `weight` or plain where it is `None`).
pub fn levels_from(
    levels: &[[usize; 3]],
    values: Vec<f32>,
    weight: Option<&[f32]>,
    first: usize,
) -> Vec<Vec<f32>> {
    let coarse = coarse_levels(levels, &values, weight, first);
    let mut all = Vec::with_capacity(coarse.len() + 1);
    if first == 0 {
        all.push(values);
    }
    all.extend(coarse);
    all
}

/// The levels from `first` on, at least from 1, of an image of the levels `levels` (their dims,
/// finest first: [`contracts::level_dims`] for a store's) whose level 0 is `values` (a value per
/// voxel of `levels[0]`, NaN where it has none), each a `f32` per voxel of its level: each
/// coarse level made from the sums of the one before over its blocks, weighted by `weight` (a
/// weight per voxel of level 0, none for a NaN value) or plain where it is `None`, in `f64`, and
/// rounded to `f32` (NaN where its weight is 0) once made. Empty for an image of one level.
pub fn coarse_levels(
    levels: &[[usize; 3]],
    values: &[f32],
    weight: Option<&[f32]>,
    first: usize,
) -> Vec<Vec<f32>> {
    let mut coarse = Vec::new();
    if levels.len() < 2 {
        return coarse;
    }
    let value = |n: usize| f64::from(values[n]);
    let mut level = match weight {
        Some(w) => coarsen(levels[0], value, |n| {
            if values[n].is_nan() {
                0.0
            } else {
                f64::from(w[n])
            }
        }),
        None => coarsen(
            levels[0],
            value,
            |n| {
                if values[n].is_nan() { 0.0 } else { 1.0 }
            },
        ),
    };
    for k in 1..levels.len() {
        debug_assert_eq!(level.dims, levels[k], "level {k} of a halving pyramid");
        if k >= first {
            coarse.push(to_f32(&level.values));
        }
        if k + 1 < levels.len() {
            let (values, weights) = (&level.values, &level.weights);
            level = coarsen(level.dims, |n| values[n], |n| weights[n]);
        }
    }
    coarse
}

/// The bits of a voxel of the image of tags, bit `k` the `k`-th tag: a byte for at most 8 tags,
/// a `u16` for up to [`contracts::MAX_TAGS`].
pub trait TagBits:
    Copy + Default + Send + Sync + std::ops::BitOr<Output = Self> + Into<u16> + 'static
{
}

impl TagBits for u8 {}

impl TagBits for u16 {}

/// The coarse levels, from level 1 to the coarsest ([`contracts::level_dims`]), of the image of
/// tags whose level 0 of `dims` voxels holds the bits `bits` (a value per voxel in the order of `x
/// + nx * (y + ny * z)`, bit `k` the `k`-th tag): each coarse voxel the OR of its block, so a tag
/// set in any voxel of level 0 is set in each voxel of every level that covers it. Empty for an
/// image of one level. On the threads of the rayon pool it is called in (with the feature
/// `parallel`, else on one); the OR does not depend on their order.
pub fn or_levels<T: TagBits>(dims: [usize; 3], bits: &[T]) -> Vec<Vec<T>> {
    let levels = contracts::level_dims(dims);
    let mut coarse: Vec<Vec<T>> = Vec::with_capacity(levels.len() - 1);
    for pair in levels.windows(2) {
        let ([nx, ny, nz], [cx, cy, cz]) = (pair[0], pair[1]);
        let fine = coarse.last().map_or(bits, Vec::as_slice);
        let mut level = vec![T::default(); cx * cy * cz];
        for_rows(&mut level, cx, |row, out| {
            let (j, k) = (row % cy, row / cy);
            for (i, out) in out.iter_mut().enumerate() {
                let mut or = T::default();
                for kk in 2 * k..(2 * k + 2).min(nz) {
                    for jj in 2 * j..(2 * j + 2).min(ny) {
                        let from = nx * (jj + ny * kk);
                        for ii in 2 * i..(2 * i + 2).min(nx) {
                            or = or | fine[from + ii];
                        }
                    }
                }
                *out = or;
            }
        });
        coarse.push(level);
    }
    coarse
}

/// The smallest and the largest finite value of `values`, `None` where none is finite.
pub fn range(values: &[f32]) -> Option<[f32; 2]> {
    const BLOCK: usize = 1 << 16;
    let of_block = |block: &[f32]| {
        // `-0.0` as `0.0`: `min` and `max` of the two may give either, by the order of the
        // blocks' reduction, which depends on the threads.
        (block.iter().filter(|v| v.is_finite()).map(|&v| v + 0.0))
            .fold(None, |r: Option<[f32; 2]>, v| {
                Some(r.map_or([v, v], |[lo, hi]| [lo.min(v), hi.max(v)]))
            })
    };
    let join = |a: Option<[f32; 2]>, b: Option<[f32; 2]>| match (a, b) {
        (Some([a0, a1]), Some([b0, b1])) => Some([a0.min(b0), a1.max(b1)]),
        (a, None) => a,
        (None, b) => b,
    };
    #[cfg(feature = "parallel")]
    return values.par_chunks(BLOCK).map(of_block).reduce(|| None, join);
    #[cfg(not(feature = "parallel"))]
    return values.chunks(BLOCK).map(of_block).fold(None, join);
}

/// How the coarse levels of an image average the voxels of a block ([`coarse_levels`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageWeight {
    /// By each voxel's blood volume `phi t` (`phi` the porosity of the cells' fields): a
    /// concentration in the blood.
    Blood,
    /// By each voxel's cell volume, the hepatocytes' share of the tissue times `t` (the rest
    /// `1 - phi - beta`, `beta` the bile's share, 0 without the study's `bile`, or the share the
    /// cell model states): a concentration in the hepatocytes.
    Cells,
    /// By each voxel's bile volume `beta t`: a concentration in the bile.
    Bile,
    /// Plainly: a signal, or a concentration in a compartment of a fixed size.
    Plain,
}

impl ImageWeight {
    /// The share of the tissue of a voxel a coarse level weighs it by where the blood's share
    /// is `blood`, the hepatocytes' `cells` and the bile's `bile`: `None` for
    /// [`ImageWeight::Plain`].
    pub fn share(self, blood: f64, cells: f64, bile: f64) -> Option<f64> {
        match self {
            ImageWeight::Blood => Some(blood),
            ImageWeight::Cells => Some(cells),
            ImageWeight::Bile => Some(bile),
            ImageWeight::Plain => None,
        }
    }
}

/// The compartment of the cell model a state of a cell image lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compartment {
    /// The voxel's blood.
    Blood,
    /// The voxel's hepatocytes.
    Cells,
    /// The voxel's bile.
    Bile,
    /// A compartment of a fixed size or relative to the voxel's, or none (a parameter).
    Other,
}

/// What an image of the voxel grid shows, which decides how its coarse levels average a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageSource {
    /// The concentration of a field in the blood of each voxel.
    Field,
    /// A state of the cell model of each voxel, in its compartment.
    Cell(Compartment),
}

impl ImageSource {
    /// The weight of the coarse levels of an image of this source: the one choice the native
    /// writer and the browser build make alike. A field is weighed by its blood, a cell image
    /// by the volume of its compartment, and plainly where that has a fixed size or none.
    pub fn weight(self) -> ImageWeight {
        match self {
            ImageSource::Field | ImageSource::Cell(Compartment::Blood) => ImageWeight::Blood,
            ImageSource::Cell(Compartment::Cells) => ImageWeight::Cells,
            ImageSource::Cell(Compartment::Bile) => ImageWeight::Bile,
            ImageSource::Cell(Compartment::Other) => ImageWeight::Plain,
        }
    }
}

/// The weight of a voxel of an image whose coarse levels weigh by the share `share` of the
/// tissue (the blood's, the cells' or the bile's, 1 for the whole of it) in a voxel whose tissue
/// fraction is `tissue` (`1 - lumen`):
/// `share * tissue` in double, rounded to `f32`. The one arithmetic of every image the store
/// writes weighted, on the CPU and in the browser, so their coarse levels are the same bits.
pub fn image_weight(share: f64, tissue: f32) -> f32 {
    (share * f64::from(tissue)) as f32
}

/// A row of `row` values of `level`, the rows by index, each by `f(row index, row)`.
fn for_rows<T: Send>(level: &mut [T], row: usize, f: impl Fn(usize, &mut [T]) + Sync + Send) {
    #[cfg(feature = "parallel")]
    level
        .par_chunks_mut(row)
        .enumerate()
        .for_each(|(n, out)| f(n, out));
    #[cfg(not(feature = "parallel"))]
    level
        .chunks_mut(row)
        .enumerate()
        .for_each(|(n, out)| f(n, out));
}

/// The rows of `values` and of `weights`, of `row` values each, by `f(row index, values,
/// weights)`.
fn for_rows2(
    values: &mut [f64],
    weights: &mut [f64],
    row: usize,
    f: impl Fn(usize, &mut [f64], &mut [f64]) + Sync + Send,
) {
    #[cfg(feature = "parallel")]
    (values.par_chunks_mut(row))
        .zip(weights.par_chunks_mut(row))
        .enumerate()
        .for_each(|(n, (v, w))| f(n, v, w));
    #[cfg(not(feature = "parallel"))]
    (values.chunks_mut(row))
        .zip(weights.chunks_mut(row))
        .enumerate()
        .for_each(|(n, (v, w))| f(n, v, w));
}

/// `values` rounded to `f32`.
fn to_f32(values: &[f64]) -> Vec<f32> {
    #[cfg(feature = "parallel")]
    return values.par_iter().map(|&v| v as f32).collect();
    #[cfg(not(feature = "parallel"))]
    return values.iter().map(|&v| v as f32).collect();
}
