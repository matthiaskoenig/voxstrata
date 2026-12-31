//! Sums over the voxels of a grid that give the same bits on any partition of the grid into
//! slabs, on any number of threads, and on the CPU and the GPU alike.
//!
//! The grid is cut into fixed bricks of [`BRICK`]^3 voxels. A brick's sum has a fixed shape, that
//! of `kernels/reduce.cuh`: the voxels of the brick at the in-brick position
//! `q = x + 16 (y + 16 z)` go to [`LANES`] lanes, lane `j` adding the voxels `q = j, j + 32,
//! j + 64, ...` in ascending order, those inside the grid only, and the lanes are merged in the
//! order 0, 1, .., 31. The bricks' sums, in the order of their ids ([`brick_of`], x fastest),
//! are combined in a fixed tree ([`tree_combine`]). No step depends on how the voxels are split
//! over threads, slabs or devices, so the sum does not either.
//!
//! A pass that takes several sums of every voxel (the dot products of the implicit diffusion)
//! adds them row by row in the same shape ([`RowSums`]): a lane of a brick is one x in the rows
//! of one parity of y.
//!
//! A list that is not cut by a partition (the nodes of the trees, which every card holds) is
//! summed in the same shape ([`list_sum`]): per chunk of [`CHUNK`] items, as many as a brick's
//! voxels, lane `j` adding the items `j, j + 32, ..` of the chunk, the lanes merged in order and
//! the chunks combined in the fixed tree.

use rayon::prelude::*;

use crate::partition;

/// The voxels of a brick along each axis: the partition's [`partition::ALIGN`], so that every
/// cut of a partition falls between bricks and each brick lies whole in one part.
pub const BRICK: usize = partition::ALIGN;

const _: () = assert!(BRICK == partition::ALIGN);

/// The lanes a brick's voxels are dealt to.
pub const LANES: usize = 32;

// A lane is one x of the rows of one parity of y ([`RowSums`]).
const _: () = assert!(LANES == 2 * BRICK);

/// The voxels of a brick.
const BRICK_VOXELS: usize = BRICK * BRICK * BRICK;

/// The items of a chunk of a list ([`chunk_sum`]): as many as a brick's voxels, 4096.
pub const CHUNK: usize = BRICK_VOXELS;

/// A running sum of values that two sums can be merged into, in a fixed order.
pub trait Accumulator: Copy + Default + Send + Sync {
    /// `x` added.
    fn add(&mut self, x: f64);

    /// The sum `other` added. The result depends on the order of adds and merges only.
    fn merge(&mut self, other: Self);

    /// The sum.
    fn value(self) -> f64;
}

/// A plain sum: one rounding per addition.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Plain(pub f64);

impl Accumulator for Plain {
    fn add(&mut self, x: f64) {
        self.0 += x;
    }

    fn merge(&mut self, other: Self) {
        self.0 += other.0;
    }

    fn value(self) -> f64 {
        self.0
    }
}

/// A compensated (Neumaier) sum: the running sum and the rounding errors of its additions,
/// carried apart and added at the end.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Neumaier {
    /// The running sum.
    sum: f64,
    /// The rounding errors of the additions to `sum`.
    compensation: f64,
}

impl Neumaier {
    /// The sum of the running sum `sum` and the rounding errors `compensation` of its additions,
    /// as a device keeps them.
    pub fn from_parts(sum: f64, compensation: f64) -> Neumaier {
        Neumaier { sum, compensation }
    }

    /// The running sum and the rounding errors of its additions ([`Neumaier::from_parts`]).
    pub fn parts(self) -> (f64, f64) {
        (self.sum, self.compensation)
    }
}

impl Accumulator for Neumaier {
    fn add(&mut self, x: f64) {
        let t = self.sum + x;
        self.compensation += if self.sum.abs() >= x.abs() {
            (self.sum - t) + x
        } else {
            (x - t) + self.sum
        };
        self.sum = t;
    }

    /// The running sum of `other` added, then its compensation.
    fn merge(&mut self, other: Self) {
        self.add(other.sum);
        self.add(other.compensation);
    }

    fn value(self) -> f64 {
        self.sum + self.compensation
    }
}

/// The bricks along each axis of a grid of `dims` voxels, the last one cut short by the grid.
pub fn bricks(dims: [usize; 3]) -> [usize; 3] {
    dims.map(|n| n.div_ceil(BRICK))
}

/// The bricks of a grid of `dims` voxels: 0 for a grid with a dimension of 0.
pub fn brick_count(dims: [usize; 3]) -> usize {
    bricks(dims).iter().product()
}

/// The id of the brick holding voxel `ijk` of a grid of `dims` voxels, the bricks numbered x
/// fastest.
pub fn brick_of(dims: [usize; 3], ijk: [usize; 3]) -> u64 {
    let [bx, by, _] = bricks(dims);
    let [i, j, k] = ijk.map(|c| (c / BRICK) as u64);
    i + bx as u64 * (j + by as u64 * k)
}

/// The sum of brick `brick` of a grid of `dims` voxels in the shape of the module: `value` of a
/// voxel by its global index `i + nx (j + ny k)`, `None` adding nothing.
///
/// # Panics
///
/// When `brick` is not a brick of the grid: a grid with a dimension of 0 has none (its
/// [`grid_sum`] is `A::default()`).
pub fn brick_sum<A: Accumulator>(
    dims: [usize; 3],
    brick: u64,
    value: impl Fn(u64) -> Option<f64>,
) -> A {
    let (mut total, mut sum) = (A::default(), A::default());
    brick_shape(dims, brick, |step| match step {
        Shape::At(global) => {
            if let Some(x) = value(global) {
                sum.add(x);
            }
        }
        Shape::End => {
            total.merge(sum);
            sum = A::default();
        }
    });
    total
}

/// The sums of brick `brick` of a grid of `dims` voxels of `sums.len()` values per voxel at once,
/// each value's sum the bits of [`brick_sum`] of it: `add` adds the voxel's values (by its global
/// index) to the running sums it is given, one per value, a voxel without values adding nothing.
/// `sums` is set to the brick's sums; `running`, as long as `sums`, holds the running sums of a
/// lane of the shape (a caller's scratch, so that no sum allocates).
///
/// # Panics
///
/// When `brick` is not a brick of the grid.
pub fn brick_sums<A: Accumulator>(
    dims: [usize; 3],
    brick: u64,
    sums: &mut [A],
    running: &mut [A],
    add: impl Fn(u64, &mut [A]),
) {
    assert_eq!(running.len(), sums.len(), "a running sum per value");
    sums.fill(A::default());
    running.fill(A::default());
    brick_shape(dims, brick, |step| match step {
        Shape::At(global) => add(global, running),
        Shape::End => {
            for (total, sum) in sums.iter_mut().zip(running.iter_mut()) {
                total.merge(std::mem::take(sum));
            }
        }
    });
}

/// A step of the shape of a brick's or a chunk's sum ([`brick_shape`], [`chunk_shape`]).
enum Shape {
    /// The next voxel (by its global index) or item of the lane.
    At(u64),
    /// The lane's end: its sum merged into the total.
    End,
}

/// Calls `step` with the steps of the shape of the sum of brick `brick` of a grid of `dims`
/// voxels: lane `j` of the [`LANES`] taking the voxels of the in-brick positions `j, j + 32, ..`
/// ascending, those inside the grid alone, then ending ([`Shape::End`], also where it took no
/// voxel); the lanes in their order.
///
/// # Panics
///
/// When `brick` is not a brick of the grid.
fn brick_shape(dims: [usize; 3], brick: u64, mut step: impl FnMut(Shape)) {
    let at = brick_origin(dims, brick);
    for lane in 0..LANES {
        for q in (lane..BRICK_VOXELS).step_by(LANES) {
            let ijk = [
                at[0] + q % BRICK,
                at[1] + q / BRICK % BRICK,
                at[2] + q / (BRICK * BRICK),
            ];
            if ijk[0] < dims[0] && ijk[1] < dims[1] && ijk[2] < dims[2] {
                let global = ijk[0] as u64
                    + dims[0] as u64 * (ijk[1] as u64 + dims[1] as u64 * ijk[2] as u64);
                step(Shape::At(global));
            }
        }
        step(Shape::End);
    }
}

/// The global indices of the voxels of brick `brick` of a grid of `dims` voxels, those inside the
/// grid, in ascending in-brick position `x + BRICK (y + BRICK z)`: the order in which the device
/// numbers a brick's cells (`kernels/reduce.cuh`'s `brick_lane_sum_ranked`).
///
/// # Panics
///
/// When `brick` is not a brick of the grid.
pub fn brick_voxels(dims: [usize; 3], brick: u64) -> impl Iterator<Item = u64> {
    let at = brick_origin(dims, brick);
    let end = [0, 1, 2].map(|a| dims[a].min(at[a] + BRICK));
    (at[2]..end[2]).flat_map(move |k| {
        (at[1]..end[1]).flat_map(move |j| {
            (at[0]..end[0])
                .map(move |i| i as u64 + dims[0] as u64 * (j as u64 + dims[1] as u64 * k as u64))
        })
    })
}

/// The voxel at the lowest corner of brick `brick` of a grid of `dims` voxels.
///
/// # Panics
///
/// When `brick` is not a brick of the grid.
fn brick_origin(dims: [usize; 3], brick: u64) -> [usize; 3] {
    let [bx, by, bz] = bricks(dims);
    assert!(
        brick < (bx as u64) * (by as u64) * (bz as u64),
        "a brick of the grid"
    );
    [
        brick % bx as u64,
        (brick / bx as u64) % by as u64,
        brick / (bx as u64 * by as u64),
    ]
    .map(|c| c as usize * BRICK)
}

/// The partial sums combined in a fixed tree: aligned pairs `(0, 1), (2, 3), ..` merged level by
/// level, an odd last one carried up unchanged; `A::default()` for none.
///
/// Level `k` merges into each partial at a multiple of `2^(k + 1)` the one `2^k` after it, where
/// there is one: the pairs of the level before, in place (`kernels/reduce.cuh`'s
/// `block_tree_combine` alike).
pub fn tree_combine<A: Accumulator>(partials: &[A]) -> A {
    let mut values = partials.to_vec();
    let n = values.len();
    let mut stride = 1;
    while stride < n {
        for i in (0..n - stride).step_by(2 * stride) {
            let right = values[i + stride];
            values[i].merge(right);
        }
        stride *= 2;
    }
    values.first().copied().unwrap_or_default()
}

/// The sum over the voxels of a grid of `dims` voxels: every brick's sum on the threads of the
/// rayon pool, combined by [`tree_combine`] over the brick ids.
pub fn grid_sum<A: Accumulator>(dims: [usize; 3], value: impl Fn(u64) -> Option<f64> + Sync) -> A {
    let [bx, by, bz] = bricks(dims);
    let partials: Vec<A> = (0..(bx as u64 * by as u64 * bz as u64))
        .into_par_iter()
        .map(|brick| brick_sum(dims, brick, &value))
        .collect();
    tree_combine(&partials)
}

/// Several sums over the voxels of a grid of `dims` voxels taken row by row, each the bits of
/// [`grid_sum`] of [`Plain`] of its values: a pass over the rows along x of the grid adds each
/// row's values to the running sums of its row of bricks ([`Running`]), which become the bricks'
/// sums ([`Running::merge_into`]), and the bricks' sums are combined in the fixed tree
/// ([`RowSums::totals`]). The bricks' sums are kept from pass to pass, so that no pass allocates
/// them.
///
/// A brick's lane `j` holds the voxels of the in-brick positions `j, j + 32, ..`: those of one x
/// (`j % 16`) in the rows of one parity of y (`j / 16`), by z and then y. So a row adds its value
/// at `x` to the running sum of `x` of its parity, the rows of a brick taken by z and then y, and
/// a brick's sum merges its 32 running sums in the order of the lanes.
#[derive(Debug)]
pub struct RowSums {
    /// The voxels of the grid along x, y and z.
    dims: [usize; 3],
    /// The sums.
    components: usize,
    /// The sums of each brick, `[brick][component]`.
    partials: Vec<f64>,
    /// The sums over the grid.
    totals: Vec<f64>,
}

impl RowSums {
    /// `components` sums over a grid of `dims` voxels.
    pub fn new(dims: [usize; 3], components: usize) -> RowSums {
        RowSums {
            dims,
            components,
            partials: vec![0.0; brick_count(dims) * components],
            totals: vec![0.0; components],
        }
    }

    /// The sums.
    pub fn components(&self) -> usize {
        self.components
    }

    /// The sums of the bricks of each row of bricks along x, `[brick][component]`, the rows by y
    /// and then z: what [`Running::merge_into`] sets of each row of bricks in a pass.
    pub fn brick_rows(&mut self) -> Vec<&mut [f64]> {
        let [bx, by, bz] = bricks(self.dims);
        let mut rest = &mut self.partials[..];
        (0..by * bz)
            .map(|_| {
                let (row, after) = std::mem::take(&mut rest).split_at_mut(bx * self.components);
                rest = after;
                row
            })
            .collect()
    }

    /// The sums over the grid of the bricks' sums of a pass ([`RowSums::brick_rows`]), combined
    /// as [`tree_combine`] combines them; 0 for a grid without voxels. The bricks' sums are
    /// spent: the next pass sets them anew.
    pub fn totals(&mut self) -> &[f64] {
        let c = self.components;
        let n = brick_count(self.dims);
        let mut stride = 1;
        while stride < n {
            for i in (0..n - stride).step_by(2 * stride) {
                let (left, right) = self.partials.split_at_mut((i + stride) * c);
                for (sum, &other) in left[i * c..(i + 1) * c].iter_mut().zip(&right[..c]) {
                    *sum += other;
                }
            }
            stride *= 2;
        }
        match n {
            0 => self.totals.fill(0.0),
            _ => self.totals.copy_from_slice(&self.partials[..c]),
        }
        &self.totals
    }
}

/// The running sums of a row of bricks along x of [`RowSums`]: per parity of y and per sum one
/// running sum for each x of the grid, the lanes of the row's bricks side by side.
#[derive(Debug)]
pub struct Running {
    /// The voxels of the grid along x.
    nx: usize,
    /// The sums.
    components: usize,
    /// The running sums, `[parity of y][component][x]`.
    sums: Vec<f64>,
}

impl Running {
    /// The running sums of `components` sums of a row of bricks of a grid of `nx` voxels along x,
    /// all 0.
    pub fn new(nx: usize, components: usize) -> Running {
        Running {
            nx,
            components,
            sums: vec![0.0; 2 * components * nx],
        }
    }

    /// Sets every running sum to 0, for the next row of bricks.
    pub fn clear(&mut self) {
        self.sums.fill(0.0);
    }

    /// The running sums the row `y` of the grid adds to, `[component][x]`: the row adds the value
    /// of its voxel at `x` of the sum `c` to `c nx + x`, nothing (or a zero) where the voxel has
    /// none. The rows of a row of bricks add in the order of z and then y.
    pub fn row(&mut self, y: usize) -> &mut [f64] {
        let width = self.components * self.nx;
        &mut self.sums[(y % 2) * width..][..width]
    }

    /// Sets `partials`, the sums of the bricks of the row of bricks `[brick][component]`
    /// ([`RowSums::brick_rows`]), from the running sums: each brick's the sum of its 32 lanes in
    /// their order from 0, lane `j` the running sum of the brick's x `j % 16` of the parity
    /// `j / 16`. A lane outside the grid adds nothing, as its 0 would.
    pub fn merge_into(&self, partials: &mut [f64]) {
        let (nx, c) = (self.nx, self.components);
        if c == 0 {
            return;
        }
        for (brick, sums) in partials.chunks_mut(c).enumerate() {
            for (component, sum) in sums.iter_mut().enumerate() {
                let mut total = Plain::default();
                for lane in 0..LANES {
                    let x = brick * BRICK + lane % BRICK;
                    if x < nx {
                        let parity = lane / BRICK;
                        total.merge(Plain(self.sums[(parity * c + component) * nx + x]));
                    }
                }
                *sum = total.0;
            }
        }
    }
}

/// The chunks of [`CHUNK`] items of a list of `len` items, the last one cut short.
pub fn chunks(len: usize) -> usize {
    len.div_ceil(CHUNK)
}

/// The sum of chunk `chunk` of a list of `len` items in the shape of a brick: `value` of each
/// item by its index, lane `j` of the [`LANES`] adding the chunk's items `j, j + 32, ..`
/// ascending (those in the list), the lanes merged in their order.
///
/// # Panics
///
/// When `chunk` is not a chunk of the list.
pub fn chunk_sum<A: Accumulator>(len: usize, chunk: usize, value: impl Fn(usize) -> f64) -> A {
    let (mut total, mut sum) = (A::default(), A::default());
    chunk_shape(len, chunk, |step| match step {
        Shape::At(i) => sum.add(value(i as usize)),
        Shape::End => {
            total.merge(sum);
            sum = A::default();
        }
    });
    total
}

/// The sums of chunk `chunk` of a list of `len` items of `sums.len()` values per item at once,
/// each value's sum the bits of [`chunk_sum`] of it: `add` adds the item's values (by its index)
/// to the running sums it is given, one per value. `sums` is set to the chunk's sums; `running`,
/// as long as `sums`, holds the running sums of a lane of the shape (a caller's scratch).
///
/// # Panics
///
/// When `chunk` is not a chunk of the list.
pub fn chunk_sums<A: Accumulator>(
    len: usize,
    chunk: usize,
    sums: &mut [A],
    running: &mut [A],
    add: impl Fn(usize, &mut [A]),
) {
    assert_eq!(running.len(), sums.len(), "a running sum per value");
    sums.fill(A::default());
    running.fill(A::default());
    chunk_shape(len, chunk, |step| match step {
        Shape::At(i) => add(i as usize, running),
        Shape::End => {
            for (total, sum) in sums.iter_mut().zip(running.iter_mut()) {
                total.merge(std::mem::take(sum));
            }
        }
    });
}

/// Calls `step` with the steps of the shape of the sum of chunk `chunk` of a list of `len` items:
/// lane `j` of the [`LANES`] taking the chunk's items `j, j + 32, ..` ascending (those in the
/// list), then ending; the lanes in their order.
///
/// # Panics
///
/// When `chunk` is not a chunk of the list.
fn chunk_shape(len: usize, chunk: usize, mut step: impl FnMut(Shape)) {
    assert!(chunk < chunks(len), "a chunk of the list");
    let first = chunk * CHUNK;
    let end = len.min(first + CHUNK);
    for lane in 0..LANES {
        for i in (first + lane..end).step_by(LANES) {
            step(Shape::At(i as u64));
        }
        step(Shape::End);
    }
}

/// The sum over a list of `len` items: every chunk's sum ([`chunk_sum`]) on the threads of the
/// rayon pool, combined by [`tree_combine`] over the chunks in their order.
pub fn list_sum<A: Accumulator>(len: usize, value: impl Fn(usize) -> f64 + Sync) -> A {
    let partials: Vec<A> = (0..chunks(len))
        .into_par_iter()
        .map(|chunk| chunk_sum(len, chunk, &value))
        .collect();
    tree_combine(&partials)
}
