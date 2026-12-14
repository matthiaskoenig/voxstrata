//! A uniform grid over the domain from which [`Size::at`] reads the size: per cell, the wall
//! segments of each field and the gap points which can give the size at a point of the cell, in
//! short lists which the first query in the cell builds from the R-trees.
//!
//! The size is a minimum: of the ramps of the fields at the distance to their nearest wall
//! segment, and of the caps of the gap points. A cell leaves out only segments and points which
//! cannot attain that minimum anywhere in the cell, and the size computes each distance and cap
//! as the R-trees' search does, so it is the exact minimum over the candidates of the cell. That
//! equals [`Size::at_exact`] up to rstar's own rounding in its pruning (in a rare tie near a
//! shared vertex its search may return a segment whose computed distance is an ulp above the
//! least); the two were identical on every tested point and give the same meshes on every
//! shipped scene. Points outside the grid (outside the bounding box of the domain) take
//! [`Size::at_exact`].

use std::f64::consts::FRAC_1_SQRT_2;
use std::fmt;
use std::sync::OnceLock;

use lobules::ramp;
use rstar::PointDistance;
use rstar::primitives::Line;

use super::{GRADING, Size, distance, segments};
use crate::Domain;

/// The edge of a cell in units of the smallest `min` of the fields. Larger cells take fewer
/// builds, smaller ones shorter lists.
const CELL: f64 = 2.0;

/// The most cells of a grid (56 bytes each on a 64-bit target before they are built): a larger
/// domain gets larger cells.
const MAX_CELLS: f64 = (1 << 18) as f64;

/// The relative slack of the bounds by which a cell leaves out segments and points, far above
/// the rounding of the distances (about 1e-16 relative).
const SLACK: f64 = 1e-9;

/// The lists of one cell.
#[derive(Clone)]
pub(super) struct Cell {
    /// The wall segments of every field which has walls, in the order of the fields; those of
    /// field `k` end at `ends[k]` (and start at the end of the previous field's).
    walls: Box<[Line<[f64; 2]>]>,
    ends: Box<[u32]>,
    /// The gap points with their caps.
    gaps: Box<[([f64; 2], f64)]>,
}

/// The grid: `nx` by `ny` square cells of edge `cell` from `origin`, row by row.
#[derive(Clone)]
pub(super) struct Grid {
    origin: [f64; 2],
    cell: f64,
    /// The radius around the centre of a cell which holds every point of the cell ([`Grid::disc`]).
    radius: f64,
    nx: usize,
    ny: usize,
    cells: Vec<OnceLock<Cell>>,
}

impl fmt::Debug for Grid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Grid")
            .field("origin", &self.origin)
            .field("cell", &self.cell)
            .field("nx", &self.nx)
            .field("ny", &self.ny)
            .finish_non_exhaustive()
    }
}

impl Grid {
    /// The grid over the bounding box of the rings and chains of `domain`, with cells of `CELL`
    /// times `min` or larger; no cells for an empty domain.
    pub(super) fn new(domain: &Domain, min: f64) -> Grid {
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for p in segments(domain).iter().flatten() {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let width = [hi[0] - lo[0], hi[1] - lo[1]];
        if !(width[0] >= 0.0 && width[1] >= 0.0 && width[0].is_finite() && width[1].is_finite()) {
            return Grid {
                origin: [0.0; 2],
                cell: 1.0,
                radius: 1.0,
                nx: 0,
                ny: 0,
                cells: Vec::new(),
            };
        }
        let mut cell = CELL * min;
        let count =
            |cell: f64| ((width[0] / cell).floor() + 1.0) * ((width[1] / cell).floor() + 1.0);
        if count(cell) > MAX_CELLS {
            cell = (width[0] * width[1] / MAX_CELLS).sqrt().max(cell);
            while count(cell) > MAX_CELLS {
                cell *= 1.1;
            }
        }
        let nx = (width[0] / cell).floor() as usize + 1;
        let ny = (width[1] / cell).floor() as usize + 1;
        // The half diagonal, with a margin for the rounding of the index of a point and of the
        // centre of its cell: each is off by a few ulp of the largest coordinate of the grid, so
        // a point which `index` puts in a cell may lie that far outside it.
        let extent = lo[0].abs().max(lo[1].abs()) + (nx.max(ny) as f64 + 1.0) * cell;
        let radius = FRAC_1_SQRT_2 * cell + 1e-6 * cell + 64.0 * f64::EPSILON * extent;
        Grid {
            origin: lo,
            cell,
            radius,
            nx,
            ny,
            cells: (0..nx * ny).map(|_| OnceLock::new()).collect(),
        }
    }

    /// The index of the cell of `x`, if it lies in the grid.
    fn index(&self, x: [f64; 2]) -> Option<usize> {
        let i = (x[0] - self.origin[0]) / self.cell;
        let j = (x[1] - self.origin[1]) / self.cell;
        // False for NaN too.
        if i >= 0.0 && j >= 0.0 && i < self.nx as f64 && j < self.ny as f64 {
            Some(j as usize * self.nx + i as usize)
        } else {
            None
        }
    }

    /// The centre of the cell `index` and a radius around it which holds every point that
    /// [`Grid::index`] puts in the cell: the half diagonal, with a margin far above the
    /// rounding of the index and the centre.
    fn disc(&self, index: usize) -> ([f64; 2], f64) {
        let (i, j) = (index % self.nx, index / self.nx);
        let centre = [
            self.origin[0] + (i as f64 + 0.5) * self.cell,
            self.origin[1] + (j as f64 + 0.5) * self.cell,
        ];
        (centre, self.radius)
    }
}

impl Size {
    /// The edge length at `x`, from the lists of the cell of the grid in which `x` lies (built
    /// at the first query in the cell): the exact minimum over the candidates of the cell, equal
    /// to the search of the R-trees of the walls and the gap points (`at_exact`, which points
    /// outside the grid take) up to rstar's own rounding in its pruning.
    pub fn at(&self, x: [f64; 2]) -> f64 {
        let Some(index) = self.grid.index(x) else {
            return self.at_exact(x);
        };
        let cell = self.grid.cells[index].get_or_init(|| self.cell(index));
        let mut field = f64::INFINITY;
        let mut start = 0;
        for (f, &end) in self.fields.iter().zip(&cell.ends) {
            let end = end as usize;
            let value = if f.walls.is_some() {
                // No segment in the list: none of the field's walls is nearer than `dist_max`
                // anywhere in the cell, and the ramp is `max` there.
                let d2 = cell.walls[start..end]
                    .iter()
                    .fold(f64::INFINITY, |d2, s| d2.min(s.distance_2(&x)));
                ramp(f.min, f.max, f.dist_min, f.dist_max, d2.sqrt())
            } else {
                f.max
            };
            field = field.min(value);
            start = end;
        }
        // As in `at_exact`: the cap of a gap point only where it can be less than the field.
        let mut best = field;
        if self.gap_min > best * (1.0 + 1e-12) {
            return best;
        }
        for &(p, cap) in &cell.gaps {
            best = best.min(cap + GRADING * distance(x, p));
        }
        best
    }

    /// The lists of the cell `index`.
    ///
    /// Walls: every point of the cell (within `h` of the centre `c`) has a wall segment within
    /// `d_c + h`, `d_c` the distance from `c` to the nearest one; so its nearest segment is
    /// within `reach = min(d_c + h, dist_max)` of it when that one is nearer than `dist_max`,
    /// and within `reach + h` of `c`. When it is farther, every segment is, and any distance
    /// gives the ramp `max`.
    ///
    /// Gaps: the size is Lipschitz with the larger of `GRADING` and the steepest ramp, so it is
    /// at most `u = at_exact(c) + lipschitz h` in the cell; a gap point whose cap is more than
    /// `u` everywhere in the cell (its cap at its nearest point of the disc) cannot attain it.
    fn cell(&self, index: usize) -> Cell {
        let (c, h) = self.grid.disc(index);
        let margin = SLACK * self.grid.cell;
        let mut walls = Vec::new();
        let mut ends = Vec::with_capacity(self.fields.len());
        for f in &self.fields {
            if let Some(tree) = &f.walls {
                let d_c = tree
                    .nearest_neighbor(c)
                    .map_or(f64::INFINITY, |s| s.distance_2(&c).sqrt());
                let reach = (d_c + h).min(f.dist_max);
                let r = (reach + h) * (1.0 + SLACK) + margin;
                walls.extend(tree.locate_within_distance(c, r * r).cloned());
            }
            ends.push(u32::try_from(walls.len()).expect("fewer than 2^32 segments per cell"));
        }
        let mut gaps = Vec::new();
        if let Some(tree) = &self.gaps {
            let lipschitz = self
                .fields
                .iter()
                .map(|f| (f.max - f.min) / (f.dist_max - f.dist_min))
                .fold(GRADING, f64::max);
            let u = (self.at_exact(c) + lipschitz * h) * (1.0 + SLACK) + margin;
            if self.gap_min <= u {
                let r = ((u - self.gap_min) / GRADING + h) * (1.0 + SLACK) + margin;
                for g in tree.locate_within_distance(c, r * r) {
                    let p = *g.geom();
                    let lower = g.data + GRADING * (distance(c, p) - h).max(0.0);
                    if lower <= u {
                        gaps.push((p, g.data));
                    }
                }
            }
        }
        Cell {
            walls: walls.into(),
            ends: ends.into(),
            gaps: gaps.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use contracts::{AreaPolygon, EdgeChain, Polygons, SizeField};
    use contracts::{HoleSpec, LobuleSize, LobuleSpec, ZonationSpec};

    use super::*;
    use crate::{lobule_domain, lobule_size};

    /// `size.at` against `size.at_exact`, bit for bit, on a lattice over the grid and a margin
    /// of a fifth of it beyond each side (outside the grid `at` takes `at_exact`), with steps
    /// which are no multiple of the cell, at every vertex of the domain and the middle of every
    /// segment, and on the borders of the cells. Twice, so that the second pass reads the cells
    /// the first one built.
    fn assert_same(size: &Size, domain: &Domain) {
        let g = &size.grid;
        assert!(g.nx > 1 && g.ny > 1, "a grid of {} by {} cells", g.nx, g.ny);
        let width = [g.nx as f64 * g.cell, g.ny as f64 * g.cell];
        let mut points = Vec::new();
        let n = 200;
        for i in 0..=n {
            for j in 0..=n {
                let t = [
                    i as f64 / n as f64 * 1.4 - 0.2,
                    j as f64 / n as f64 * 1.4 - 0.2,
                ];
                points.push([g.origin[0] + t[0] * width[0], g.origin[1] + t[1] * width[1]]);
            }
        }
        for s in segments(domain) {
            points.push(s[0]);
            points.push([0.5 * (s[0][0] + s[1][0]), 0.5 * (s[0][1] + s[1][1])]);
        }
        // On the borders of the cells and a few ulp to either side, at up to 200 borders in each
        // direction, across the grid.
        let nudged = |x: f64| {
            let (mut down, mut up) = (x, x);
            let mut out = vec![x];
            for _ in 0..3 {
                (down, up) = (down.next_down(), up.next_up());
                out.extend([down, up]);
            }
            out
        };
        let across = |n: usize, k: usize| (k as f64 + 0.37) / 7.0 * n as f64 * g.cell;
        for (axis, n) in [(0, g.nx), (1, g.ny)] {
            let (other, m) = (1 - axis, if axis == 0 { g.ny } else { g.nx });
            for k in (0..=n).step_by(n.div_ceil(200).max(1)) {
                for b in nudged(g.origin[axis] + k as f64 * g.cell) {
                    for j in 0..7 {
                        let mut x = [0.0; 2];
                        x[axis] = b;
                        x[other] = g.origin[other] + across(m, j);
                        points.push(x);
                    }
                }
            }
        }
        for _ in 0..2 {
            for &x in &points {
                let (a, b) = (size.at(x), size.at_exact(x));
                assert_eq!(a.to_bits(), b.to_bits(), "at {x:?}: {a} against {b}");
            }
        }
        assert!(g.cells.iter().any(|c| c.get().is_some()));
    }

    #[test]
    fn grid_gives_the_size_of_the_trees_on_a_lobule_ring() {
        let spec = LobuleSpec {
            lobule_radius_um: 300.0,
            rings: 1,
            jitter: 0.2,
            seed: 7,
            centre: HoleSpec {
                radius_um: 30.0,
                tag: "centre".to_string(),
            },
            corner: HoleSpec {
                radius_um: 25.0,
                tag: "corner".to_string(),
            },
            outer_tag: "outer".to_string(),
            area_tag: "area".to_string(),
            size: LobuleSize {
                wall_um: 5.0,
                interior_um: 20.0,
            },
            zonation: ZonationSpec {
                map: "zonation".to_string(),
            },
            axial: None,
            mesher: None,
        };
        let lobules = lobules::Lobules::new(&spec).unwrap();
        let (domain, size) = (lobule_domain(&lobules), lobule_size(&lobules));
        assert_same(&size, &domain);
    }

    #[test]
    fn grid_gives_the_size_of_the_trees_at_gaps_and_short_segments() {
        // A square of 200 um with a slot 2 um above its lower border (a gap) and a pixel step
        // of 1 um in its upper border (short segments), the size 4 um at the slot to 16 um.
        let outer = vec![
            [0.0, 0.0],
            [200.0, 0.0],
            [200.0, 200.0],
            [100.0, 200.0],
            [100.0, 199.0],
            [0.0, 199.0],
            [0.0, 0.0],
        ];
        let slot = vec![
            [20.0, 2.0],
            [180.0, 2.0],
            [180.0, 40.0],
            [20.0, 40.0],
            [20.0, 2.0],
        ];
        let polygons = Polygons {
            areas: vec![AreaPolygon {
                tag: "tissue".to_string(),
                value: 1,
                rings: vec![outer.clone(), slot.clone()],
            }],
            edges: vec![
                EdgeChain {
                    tag: "border".to_string(),
                    value: 1,
                    points: outer,
                },
                EdgeChain {
                    tag: "slot".to_string(),
                    value: 1,
                    points: slot,
                },
            ],
        };
        let domain = Domain::from_polygons(&polygons).unwrap();
        let spec = SizeField {
            min_um: 4.0,
            max_um: 16.0,
            dist_min_um: 2.0,
            dist_max_um: 60.0,
            walls: vec!["slot".to_string()],
        };
        let size = Size::new(&spec, &domain).unwrap();
        assert!(size.gaps.is_some() && size.gap_min < size.min);
        assert_same(&size, &domain);
    }

    #[test]
    fn grid_gives_the_size_of_the_trees_at_its_cap() {
        // A strip of 12 mm by 100 um with a slot 2 um from both long sides (gaps) and walls on
        // the slot, under sizes from 1 um: 306,000 cells of 2 um, so the grid reaches its cap
        // with larger cells, over a hundred times as many along the strip as across it.
        let outer = vec![
            [0.0, 0.0],
            [12e3, 0.0],
            [12e3, 100.0],
            [0.0, 100.0],
            [0.0, 0.0],
        ];
        let slot = vec![
            [100.0, 2.0],
            [11900.0, 2.0],
            [11900.0, 98.0],
            [100.0, 98.0],
            [100.0, 2.0],
        ];
        let polygons = Polygons {
            areas: vec![AreaPolygon {
                tag: "tissue".to_string(),
                value: 1,
                rings: vec![outer.clone(), slot.clone()],
            }],
            edges: vec![
                EdgeChain {
                    tag: "border".to_string(),
                    value: 1,
                    points: outer,
                },
                EdgeChain {
                    tag: "slot".to_string(),
                    value: 1,
                    points: slot,
                },
            ],
        };
        let domain = Domain::from_polygons(&polygons).unwrap();
        let spec = SizeField {
            min_um: 1.0,
            max_um: 4.0,
            dist_min_um: 0.5,
            dist_max_um: 8.0,
            walls: vec!["slot".to_string()],
        };
        let size = Size::new(&spec, &domain).unwrap();
        let g = &size.grid;
        assert!((g.nx * g.ny) as f64 <= MAX_CELLS, "{} by {}", g.nx, g.ny);
        assert!(g.cell > 2.0 * spec.min_um, "cell {}", g.cell);
        assert!(size.gaps.is_some() && size.gap_min < size.min);
        assert_same(&size, &domain);
    }

    #[test]
    fn grid_of_a_large_domain_is_bounded() {
        // A square of 100 mm under a size of 1 um: 10^10 cells of 2 um, so larger cells.
        let square = vec![[0.0, 0.0], [1e5, 0.0], [1e5, 1e5], [0.0, 1e5], [0.0, 0.0]];
        let domain = Domain {
            tags: vec![crate::MeshTag {
                name: "a".to_string(),
                value: 1,
                dim: 2,
            }],
            areas: vec![(0, vec![square])],
            edges: vec![],
        };
        let grid = Grid::new(&domain, 1.0);
        assert!(
            (grid.nx * grid.ny) as f64 <= MAX_CELLS,
            "{} by {}",
            grid.nx,
            grid.ny
        );
        assert!(grid.nx * grid.ny > (MAX_CELLS / 2.0) as usize);
        assert!(grid.index([1e5, 1e5]).is_some() && grid.index([0.0, 0.0]).is_some());
        assert!(grid.index([-1e-9, 0.0]).is_none() && grid.index([f64::NAN, 0.0]).is_none());
    }
}
