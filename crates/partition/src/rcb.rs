//! The recursive coordinate bisection: each part range splits at the ordered position of its
//! target along the axis of the largest extent, the FM refinement follows, and both sides
//! recurse.

use crate::Csr;
use crate::fm::{Fm, Side};

/// The size bounds of the sides of every split.
pub(crate) struct Limits {
    /// The slack of a side over its target per level: a side holds at most
    /// `ceil(target * eps_level)` cells.
    pub eps_level: f64,
    /// The most cells of a part, `ceil(balance * cells / parts)`: a side of `kx` parts holds at
    /// most `kx * part_cap` cells, which keeps the rounding up of the levels from passing the
    /// final bound.
    pub part_cap: usize,
}

/// The part of each cell: the cells `0..centroids.len()` over the parts `0..parts`.
pub(crate) fn bisect<const D: usize>(
    centroids: &[[f64; D]],
    adjacency: &Csr,
    parts: usize,
    limits: Limits,
) -> Vec<u32> {
    let cells = centroids.len();
    let mut bisection = Bisection {
        centroids,
        adjacency,
        limits,
        fm: Fm::new(cells),
        part: vec![u32::MAX; cells],
    };
    bisection.split((0..cells as u32).collect(), 0, parts);
    debug_assert!(bisection.part.iter().all(|&p| (p as usize) < parts));
    bisection.part
}

/// The bisection of one mesh: its input, the refinement and the part of each cell.
struct Bisection<'a, const D: usize> {
    centroids: &'a [[f64; D]],
    adjacency: &'a Csr,
    limits: Limits,
    fm: Fm,
    part: Vec<u32>,
}

impl<const D: usize> Bisection<'_, D> {
    /// Splits the cells `set` over the parts `[lo, hi)`, writing the parts of its leaves.
    fn split(&mut self, mut set: Vec<u32>, lo: usize, hi: usize) {
        let k = hi - lo;
        debug_assert!(set.len() >= k);
        if k == 1 {
            for &c in &set {
                self.part[c as usize] = lo as u32;
            }
            return;
        }
        let kl = k / 2;
        let kr = k - kl;
        let n = set.len();
        // In u64: `n * kl` may pass a 32-bit usize.
        let target_left = (n as u64 * kl as u64 / k as u64) as usize;
        let target_right = n - target_left;

        order(self.centroids, &mut set);
        let sides = Side {
            target: [target_left, target_right],
            max: [self.max(target_left, kl), self.max(target_right, kr)],
            min: [kl, kr],
        };
        let (left, size) = self.fm.refine(self.adjacency, &set, &sides);

        let mut left_cells = Vec::with_capacity(size[0]);
        let mut right_cells = Vec::with_capacity(size[1]);
        for (&c, &l) in set.iter().zip(&left) {
            if l {
                left_cells.push(c);
            } else {
                right_cells.push(c);
            }
        }
        drop(set);
        self.split(left_cells, lo, lo + kl);
        self.split(right_cells, lo + kl, hi);
    }

    /// The most cells of a side of target `target` and `parts` parts:
    /// `ceil(target * eps_level)`, and at most `parts * part_cap`.
    fn max(&self, target: usize, parts: usize) -> usize {
        let slack = (target as f64 * self.limits.eps_level).ceil() as usize;
        slack.min(parts.saturating_mul(self.limits.part_cap))
    }
}

/// Orders `set` along the axis of the largest extent of its centroids (the lowest axis on a
/// tie), by the coordinate on that axis (`total_cmp`), then by the cell id.
fn order<const D: usize>(centroids: &[[f64; D]], set: &mut [u32]) {
    let Some(axis) = axis(centroids, set) else {
        set.sort_unstable();
        return;
    };
    set.sort_unstable_by(|&a, &b| {
        centroids[a as usize][axis]
            .total_cmp(&centroids[b as usize][axis])
            .then(a.cmp(&b))
    });
}

/// The axis of the largest extent of the centroids of `set`, the lowest on a tie; `None` with
/// no axis (`D == 0`). A NaN coordinate takes no part in an extent. The extents compare with a
/// plain `>`, so a zero extent ties whatever its sign (`f64::min` and `f64::max` may return
/// either zero of a pair `-0.0`, `0.0`).
fn axis<const D: usize>(centroids: &[[f64; D]], set: &[u32]) -> Option<usize> {
    let mut low = [f64::INFINITY; D];
    let mut high = [f64::NEG_INFINITY; D];
    for &c in set {
        let p = &centroids[c as usize];
        for d in 0..D {
            low[d] = low[d].min(p[d]);
            high[d] = high[d].max(p[d]);
        }
    }
    let mut best: Option<(usize, f64)> = None;
    for d in 0..D {
        let extent = high[d] - low[d];
        // Infinite coordinates (inf - inf) give no extent.
        let extent = if extent.is_nan() {
            f64::NEG_INFINITY
        } else {
            extent
        };
        if best.is_none_or(|(_, e)| extent > e) {
            best = Some((d, extent));
        }
    }
    best.map(|(d, _)| d)
}
