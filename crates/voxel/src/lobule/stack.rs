//! The Voronoi cells of the face-centred cubic lattice, viewed along `[111]`.
//! Each site has six neighbours in its own layer and three in each adjacent
//! layer. The twelve bisectors bound a rhombic dodecahedron. Its midplane is
//! a regular hexagon of circumradius R. The A, B and C offsets repeat.
//! A displacement changes the Voronoi neighbours. Include the next shell
//! of ghost sites too so all the new faces are shared on the same lattice.

use std::collections::BTreeSet;

use contracts::LobuleSpec;
use lobules::Vessel;
use lobules::vector::{cross, dot, sub};

type Point = [f64; 3];

/// In units of (sqrt(3) R / 2, R / 2, sqrt(2) R). Integer coordinates
/// identify shared portal segments exactly, including on the outer row.
const CORNERS: [[i32; 2]; 6] = [[0, 2], [1, 1], [1, -1], [0, -2], [-1, -1], [-1, 1]];
const NEIGHBOURS: [[i32; 3]; 12] = [
    [2, 0, 0],
    [1, 3, 0],
    [-1, 3, 0],
    [-2, 0, 0],
    [-1, -3, 0],
    [1, -3, 0],
    [0, 2, 1],
    [1, -1, 1],
    [-1, -1, 1],
    [0, -2, -1],
    [-1, 1, -1],
    [1, 1, -1],
];

pub(super) struct Stack {
    centres: Vec<Point>,
    portals: Vec<Point>,
    centre_index: SiteIndex,
    portal_index: SiteIndex,
    ghosts: SiteIndex,
    central_radius: f64,
    portal_radius: f64,
    half_length: f64,
    bounds: [Point; 2],
}

/// Order points once as a balanced k-d tree. Leaves scan a contiguous set of sites.
/// Each sample queries both the point distances for the Voronoi border and
/// distances to vertical segments for perfusion and zonation.
struct SiteIndex(Vec<(Point, usize)>);

impl SiteIndex {
    const LEAF: usize = 12;

    fn new(points: &[Point]) -> Self {
        fn split(sites: &mut [(Point, usize)], axis: usize) {
            if sites.len() <= SiteIndex::LEAF {
                return;
            }
            let (left, _, right) = sites.select_nth_unstable_by(sites.len() / 2, |a, b| {
                a.0[axis].total_cmp(&b.0[axis]).then(a.1.cmp(&b.1))
            });
            split(left, (axis + 1) % 3);
            split(right, (axis + 1) % 3);
        }
        let mut sites: Vec<_> = points.iter().copied().zip(0..).collect();
        split(&mut sites, 0);
        Self(sites)
    }

    fn nearest(&self, p: Point, h: f64) -> (f64, usize) {
        let mut best = (f64::INFINITY, usize::MAX);
        Self::search(&self.0, p, h, 0, &mut best);
        (best.0.sqrt(), best.1)
    }

    fn search(sites: &[(Point, usize)], p: Point, h: f64, axis: usize, best: &mut (f64, usize)) {
        let mut measure = |(centre, id): &(Point, usize)| {
            let [x, y, z] = sub(p, *centre);
            let dz = (z.abs() - h).max(0.0);
            let candidate = (x * x + y * y + dz * dz, *id);
            if candidate < *best {
                *best = candidate;
            }
        };
        if sites.len() <= Self::LEAF {
            sites.iter().for_each(measure);
            return;
        }
        let (left, tail) = sites.split_at(sites.len() / 2);
        let (mid, right) = tail.split_first().unwrap();
        measure(mid);
        let delta = p[axis] - mid.0[axis];
        let (near, far) = if delta < 0.0 {
            (left, right)
        } else {
            (right, left)
        };
        let next = (axis + 1) % 3;
        Self::search(near, p, h, next, best);
        let bound = if axis == 2 {
            (delta.abs() - h).max(0.)
        } else {
            delta.abs()
        };
        if bound * bound <= best.0 {
            Self::search(far, p, h, next, best);
        }
    }
}

/// The point common to the three shifted centres' perpendicular bisectors
/// in their own plane. All copies of a portal have exactly the same neighbours.
fn portal([x, y, k]: [i32; 3], at: impl Fn([i32; 3]) -> Point) -> Point {
    let mut triangle = CORNERS.into_iter().filter_map(|[dx, dy]| {
        let [a, b] = [x - dx, y - dy];
        // At layer k, the ABC translation along y is 2*k modulo 3.
        // On this sublattice a and b have equal parity.
        ((b - 2 * k).rem_euclid(3) == 0 && (a - b).rem_euclid(2) == 0).then(|| at([a, b, k]))
    });
    let [a, b, c] = std::array::from_fn(|_| triangle.next().expect("three sites at a portal"));
    debug_assert!(triangle.next().is_none());
    let u = sub(b, a);
    let v = sub(c, a);
    let n = cross(u, v);
    let (a1, a2) = (cross(v, n), cross(n, u));
    std::array::from_fn(|i| a[i] + (dot(u, u) * a1[i] + dot(v, v) * a2[i]) / (2.0 * dot(n, n)))
}

impl Stack {
    pub(super) fn new(spec: &LobuleSpec, layers: u32) -> Self {
        let r = spec.lobule_radius_um;
        let pitch = std::f64::consts::SQRT_2 * r;
        let sx = 3.0_f64.sqrt() * r / 2.0;
        let base = |[x, y, k]: [i32; 3]| {
            [
                f64::from(x) * sx,
                f64::from(y) * r / 2.0,
                (f64::from(k) + 0.75) * pitch,
            ]
        };
        let shift = spec.jitter * r;
        let at = |key| {
            let p = base(key);
            if shift == 0.0 {
                return p;
            }
            let offset = lobules::stack_offset(spec.seed, key);
            std::array::from_fn(|i| p[i] + shift * offset[i])
        };
        let n = spec.rings as i32;
        let mut sites = BTreeSet::new();
        for k in 0..layers as i32 {
            let [a, b] = [[0, 0], [0, 2], [1, 1]][k as usize % 3];
            for i in -n..=n {
                for j in -n..=n {
                    if (i + j).abs() <= n {
                        sites.insert([2 * i + j + a, 3 * j + b, k]);
                    }
                }
            }
        }
        let mut ghosts = BTreeSet::new();
        let mut portals = BTreeSet::new();
        for &[x, y, k] in &sites {
            for [dx, dy] in CORNERS {
                portals.insert([x + dx, y + dy, k]);
            }
            for [dx, dy, dz] in NEIGHBOURS {
                let other = [x + dx, y + dy, k + dz];
                if !sites.contains(&other) {
                    ghosts.insert(other);
                }
            }
        }
        // The unperturbed FCC covering radius is sqrt(1.5) R. A nominal
        // site can win only within sqrt(1.5) R + 2 shift of its location.
        // Hence only sites at squared distance < 12 R² can share a face
        // (2 sqrt(1.5) + 4*0.25 < sqrt(12)). All are within two hops.
        if shift > 0.0 {
            for [x, y, k] in ghosts.clone() {
                for [dx, dy, dz] in NEIGHBOURS {
                    let other = [x + dx, y + dy, k + dz];
                    if !sites.contains(&other) {
                        ghosts.insert(other);
                    }
                }
            }
        }
        let centres: Vec<_> = sites.into_iter().map(at).collect();
        let portals: Vec<_> = portals
            .into_iter()
            .map(|key| {
                if shift == 0.0 {
                    base(key)
                } else {
                    portal(key, at)
                }
            })
            .collect();
        let ghosts: Vec<_> = ghosts.into_iter().map(at).collect();
        // Padding keeps the nominal layer pitch and clears the displaced
        // exterior, including both tapered caps of the 3D cluster.
        let padding = 3.0 * shift;
        let dx = f64::from(2 * n + 1) * sx;
        let dy = f64::from(3 * n + 2) * r / 2.0;
        let height = (f64::from(layers) + 0.5) * pitch;
        Self {
            centre_index: SiteIndex::new(&centres),
            portal_index: SiteIndex::new(&portals),
            ghosts: SiteIndex::new(&ghosts),
            centres,
            portals,
            central_radius: spec.centre.radius_um,
            portal_radius: spec.corner.radius_um,
            // The common straight part of all six vertical edges, with
            // rounded vessel ends and tissue between consecutive layers.
            half_length: pitch / 4.0,
            bounds: [
                [-dx - padding, -dy - padding, -padding],
                [
                    dx + padding + if layers >= 3 { sx } else { 0.0 },
                    dy + padding + if layers >= 2 { r } else { 0.0 },
                    height + padding,
                ],
            ],
        }
    }

    pub(super) fn bounds(&self) -> [Point; 2] {
        self.bounds
    }
    pub(super) fn top(&self) -> f64 {
        self.bounds[1][2]
    }

    // Only missing neighbours bound the cluster. Shared faces between
    // retained sites stay inside the tissue, even at exact distance ties.
    // The half difference of two distance fields is 1-Lipschitz.
    pub(super) fn border(&self, p: Point) -> f64 {
        (self.ghosts.nearest(p, 0.0).0 - self.centre_index.nearest(p, 0.0).0) / 2.0
    }

    fn distances(&self, p: Point) -> [(f64, Vessel); 2] {
        let (dc, c) = self.centre_index.nearest(p, self.half_length);
        let (dp, i) = self.portal_index.nearest(p, self.half_length);
        [
            (dc - self.central_radius, Vessel::Central(c)),
            (dp - self.portal_radius, Vessel::Portal(i)),
        ]
    }

    pub(super) fn vessel(&self, p: Point) -> (f64, Vessel) {
        let [central, portal] = self.distances(p);
        if central.0 <= portal.0 {
            central
        } else {
            portal
        }
    }

    pub(super) fn position(&self, p: Point) -> f64 {
        let [(c, _), (q, _)] = self.distances(p);
        let (dc, dp) = (c.max(0.0), q.max(0.0));
        dp / (dp + dc)
    }

    pub(super) fn level_set(&self, p: Point) -> f64 {
        self.border(p).min(self.vessel(p).0)
    }

    pub(super) fn veins(&self) -> Vec<(Vessel, Vec<f64>)> {
        self.centres
            .iter()
            .enumerate()
            .map(|(i, p)| (Vessel::Central(i), p.to_vec()))
            .chain(
                self.portals
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (Vessel::Portal(i), p.to_vec())),
            )
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::{MeshSource, Scene};
    use std::path::Path;

    fn spec(rings: u32, radius: f64, jitter: f64, seed: u64) -> LobuleSpec {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/studies/lobules3d/slab_h75.scene.json");
        let MeshSource::Lobules(mut spec) = Scene::load(path).unwrap().mesh else {
            unreachable!()
        };
        spec.lobule_radius_um = radius;
        spec.jitter = jitter;
        spec.rings = rings;
        spec.seed = seed;
        spec
    }

    fn stack(rings: u32, layers: u32) -> Stack {
        Stack::new(&spec(rings, 300.0, 0.0, 0), layers)
    }

    #[test]
    fn seeded_sites_and_shared_portals_match_the_preview() {
        let stack = Stack::new(&spec(1, 200.0, 0.12, 42), 3);
        let centre = [11.595114181047519, -16.324301141907835, 201.50488860821093];
        let corner = [-341.11761618088485, 205.91941295135658, 220.8317591384206];
        let [lo, hi] = stack.bounds();
        assert_eq!(
            sub(hi, lo).map(|d| (d / 25.0).ceil() as usize),
            [55, 54, 46]
        );
        assert_eq!(stack.centres.len(), 21);
        assert_eq!(stack.portals.len(), 72);
        assert!(stack.centre_index.nearest(centre, 0.0).0 < 1e-10);
        assert!(stack.portal_index.nearest(corner, 0.0).0 < 1e-10);
        let more = Stack::new(&spec(2, 200.0, 0.12, 42), 4);
        for p in &stack.centres {
            assert_eq!(more.centre_index.nearest(*p, 0.0).0, 0.0);
        }
        for p in &stack.portals {
            assert_eq!(more.portal_index.nearest(*p, 0.0).0, 0.0);
        }
        let other = Stack::new(&spec(1, 200.0, 0.12, 43), 3);
        assert_ne!(stack.centres, other.centres);
        assert_ne!(stack.portals, other.portals);
        assert_ne!(stack.ghosts.0, other.ghosts.0);
    }

    #[test]
    fn indexed_distances_match_a_complete_scan() {
        let stack = Stack::new(&spec(4, 200.0, 0.25, 521), 8);
        let [lo, hi] = stack.bounds();
        for n in 0..96 {
            let random = lobules::stack_offset(n, [0, 0, 0]);
            let p = std::array::from_fn(|i| (lo[i] + hi[i] + random[i] * (hi[i] - lo[i])) / 2.0);
            for (index, h) in [
                (&stack.centre_index, 0.0),
                (&stack.ghosts, 0.0),
                (&stack.centre_index, stack.half_length),
                (&stack.portal_index, stack.half_length),
            ] {
                let mut expected = (f64::INFINITY, usize::MAX);
                for &(centre, i) in &index.0 {
                    let [x, y, z] = sub(p, centre);
                    let dz = (z.abs() - h).max(0.0);
                    let result = ((x * x + y * y + dz * dz).sqrt(), i);
                    if result < expected {
                        expected = result;
                    }
                }
                assert_eq!(index.nearest(p, h), expected);
            }
        }
    }

    #[test]
    fn hexagonal_equator_and_tapered_caps() {
        let cell = stack(0, 1);
        let r = 300.0;
        let z = cell.top() / 2.0;
        for [a, b] in CORNERS {
            let x = f64::from(a) * 3.0_f64.sqrt() * r / 2.0;
            let y = f64::from(b) * r / 2.0;
            assert!(cell.border([x, y, z]).abs() < 1e-10);
            assert!(cell.border([0.99 * x, 0.99 * y, z]) > 0.0);
            assert!(cell.border([1.01 * x, 1.01 * y, z]) < 0.0);
            assert_eq!(cell.position([x, y, z]), 0.0);
        }
        assert_eq!(cell.position([0.0, 0.0, z]), 1.0);
        assert!(cell.border([0.0, 0.0, cell.top()]).abs() < 1e-10);
        assert!(cell.border([0.0, r * 0.8, z * 1.9]) < 0.0);
    }

    #[test]
    fn shared_faces_are_tissue_in_all_twelve_directions() {
        let s = stack(1, 3);
        assert_eq!(s.centres.len(), 21);
        assert_eq!(s.portals.len(), 3 * 24);
        let r = 300.0;
        let pitch = std::f64::consts::SQRT_2 * r;
        let mut neighbours = 0;
        for &[x, y, z] in &s.centres {
            let centre = 1.75 * pitch;
            let d2 = x * x + (y - r) * (y - r) + (z - centre) * (z - centre);
            if (d2 - 3.0 * r * r).abs() < 1e-8 {
                neighbours += 1;
                let mid = [x / 2.0, (y + r) / 2.0, (z + centre) / 2.0];
                assert!(s.level_set(mid) > 0.0);
                assert!((0.0..1.0).contains(&s.position(mid)));
            }
        }
        assert_eq!(neighbours, 12);
    }
}
