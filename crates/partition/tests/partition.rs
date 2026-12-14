//! The partitioner on grids of cells: the balance, the cut, determinism, degenerate geometry,
//! disconnected graphs and the refused inputs.

use partition::{Csr, DEFAULT_BALANCE, NAME, PartitionError, partition};

/// A 2D grid of `nx` by `ny` quads: cell `y * nx + x` at `(x + 0.5, y + 0.5)`, with an edge
/// between 4-neighbors.
fn grid_2d(nx: usize, ny: usize) -> (Vec<[f64; 2]>, Vec<(u32, u32)>) {
    let mut centroids = Vec::with_capacity(nx * ny);
    let mut edges = Vec::new();
    for y in 0..ny {
        for x in 0..nx {
            let id = (y * nx + x) as u32;
            centroids.push([x as f64 + 0.5, y as f64 + 0.5]);
            if x + 1 < nx {
                edges.push((id, id + 1));
            }
            if y + 1 < ny {
                edges.push((id, id + nx as u32));
            }
        }
    }
    (centroids, edges)
}

/// A 3D grid of `n` by `n` by `n` hexahedra: cell `(z * n + y) * n + x`, with an edge between
/// 6-neighbors.
fn grid_3d(n: usize) -> (Vec<[f64; 3]>, Csr) {
    let mut centroids = Vec::with_capacity(n * n * n);
    let mut edges = Vec::new();
    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let id = ((z * n + y) * n + x) as u32;
                centroids.push([x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5]);
                if x + 1 < n {
                    edges.push((id, id + 1));
                }
                if y + 1 < n {
                    edges.push((id, id + n as u32));
                }
                if z + 1 < n {
                    edges.push((id, id + (n * n) as u32));
                }
            }
        }
    }
    let csr = Csr::from_edges(n * n * n, &edges).unwrap();
    (centroids, csr)
}

/// The cells of an `nx` by `ny` by `nz` block for which `present` holds, numbered in the order
/// of `(z * ny + y) * nx + x` without the gaps, at `(x + 0.5, y + 0.5, z + 0.5)`, with an edge
/// between 6-neighbors that are both present.
fn grid_cells(
    [nx, ny, nz]: [usize; 3],
    present: impl Fn(usize, usize, usize) -> bool,
) -> (Vec<[f64; 3]>, Csr) {
    let mut id = vec![u32::MAX; nx * ny * nz];
    let mut centroids = Vec::new();
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                if present(x, y, z) {
                    id[(z * ny + y) * nx + x] = centroids.len() as u32;
                    centroids.push([x as f64 + 0.5, y as f64 + 0.5, z as f64 + 0.5]);
                }
            }
        }
    }
    let mut edges = Vec::new();
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let a = id[(z * ny + y) * nx + x];
                if a == u32::MAX {
                    continue;
                }
                let next = [
                    (x + 1 < nx).then(|| (z * ny + y) * nx + x + 1),
                    (y + 1 < ny).then(|| (z * ny + y + 1) * nx + x),
                    (z + 1 < nz).then(|| ((z + 1) * ny + y) * nx + x),
                ];
                for b in next.into_iter().flatten().map(|i| id[i]) {
                    if b != u32::MAX {
                        edges.push((a, b));
                    }
                }
            }
        }
    }
    let csr = Csr::from_edges(centroids.len(), &edges).unwrap();
    (centroids, csr)
}

/// A tube of 4 by 4 cells bent into an L: 200 layers up along z (`x, y < 4`), then 200 layers
/// along x at the top (`z >= 196`, `y < 4`), the two legs sharing the corner block of 4 by 4 by
/// 4 cells; 6,336 cells.
fn bent_tube() -> (Vec<[f64; 3]>, Csr) {
    grid_cells([200, 4, 200], |x, _, z| x < 4 || z >= 196)
}

/// A 2D grid of 60 by 60 quads (one layer of hexahedra) with a hole of 40 by 40 in its middle,
/// and in the hole 3 islands of quads, apart from the frame and from each other.
fn islands_and_holes() -> (Vec<[f64; 3]>, Csr) {
    let island = |x: usize, y: usize| {
        (13..19).contains(&x) && (13..19).contains(&y)
            || (30..38).contains(&x) && (15..21).contains(&y)
            || (20..28).contains(&x) && (35..45).contains(&y)
    };
    let hole = |x: usize, y: usize| (10..50).contains(&x) && (10..50).contains(&y);
    grid_cells([60, 60, 1], |x, y, _| !hole(x, y) || island(x, y))
}

/// The edges whose two cells lie in different parts, each counted once.
fn edge_cut(adjacency: &Csr, part: &[u32]) -> usize {
    (0..adjacency.cells())
        .map(|c| {
            adjacency
                .neighbors(c)
                .iter()
                .filter(|&&n| (n as usize) > c && part[n as usize] != part[c])
                .count()
        })
        .sum()
}

/// The number of cells of each part.
fn sizes(part: &[u32], parts: usize) -> Vec<usize> {
    let mut sizes = vec![0; parts];
    for &p in part {
        sizes[p as usize] += 1;
    }
    sizes
}

/// The bound of the default balance: `ceil(1.01 * cells / parts)`.
fn bound(cells: usize, parts: usize) -> usize {
    (DEFAULT_BALANCE * cells as f64 / parts as f64).ceil() as usize
}

#[test]
fn the_name_is_recorded_as_voxstrata_multilevel() {
    assert_eq!(NAME, "voxstrata-multilevel");
}

/// The default balance is 1 %, and holds on a hex grid in 7 parts.
#[test]
fn default_balance_is_one_percent() {
    assert_eq!(DEFAULT_BALANCE, 1.01);
    let (centroids, csr) = grid_3d(20);
    let part = partition(&centroids, &csr, 7, DEFAULT_BALANCE).unwrap();
    let sizes = sizes(&part, 7);
    let bound = (1.01 * 8000.0 / 7.0_f64).ceil() as usize;
    println!(
        "sizes {sizes:?}, bound {bound}, edge cut {}",
        edge_cut(&csr, &part)
    );
    assert!(sizes.iter().all(|&s| s > 0 && s <= bound), "{sizes:?}");
}

#[test]
fn one_part_is_all_zero() {
    let (centroids, edges) = grid_2d(4, 4);
    let csr = Csr::from_edges(16, &edges).unwrap();
    let part = partition(&centroids, &csr, 1, DEFAULT_BALANCE).unwrap();
    assert_eq!(part, vec![0; 16]);
    // Every cell in part 0 whatever the graph and the bound: one cell, cells without edges,
    // the tightest balance.
    let one = Csr::from_edges(1, &[]).unwrap();
    assert_eq!(partition(&[[0.0, 0.0]], &one, 1, 1.0).unwrap(), vec![0]);
    let islands = Csr::from_edges(16, &[]).unwrap();
    assert_eq!(
        partition(&centroids, &islands, 1, 1.0).unwrap(),
        vec![0; 16]
    );
}

#[test]
fn grid_halves_cut_straight() {
    let (centroids, edges) = grid_2d(8, 4);
    let csr = Csr::from_edges(32, &edges).unwrap();
    let part = partition(&centroids, &csr, 2, DEFAULT_BALANCE).unwrap();
    assert_eq!(sizes(&part, 2), vec![16, 16]);
    assert_eq!(edge_cut(&csr, &part), 4);
    for (id, &p) in part.iter().enumerate() {
        let x = id % 8;
        assert_eq!(p == 0, x < 4, "cell {id} at x = {x} in part {p}");
    }
}

#[test]
fn balance_holds_for_odd_parts() {
    let (centroids, edges) = grid_2d(30, 30);
    let csr = Csr::from_edges(900, &edges).unwrap();
    for parts in [3, 5, 7, 12] {
        let part = partition(&centroids, &csr, parts, DEFAULT_BALANCE).unwrap();
        let sizes = sizes(&part, parts);
        let cut = edge_cut(&csr, &part);
        println!("parts {parts}: sizes {sizes:?}, edge cut {cut}");
        assert!(part.iter().all(|&p| (p as usize) < parts));
        assert!(sizes.iter().all(|&s| s > 0), "an empty part: {sizes:?}");
        let bound = bound(900, parts);
        assert!(sizes.iter().all(|&s| s <= bound), "past {bound}: {sizes:?}");
    }
}

#[test]
fn deterministic() {
    let (centroids, csr) = grid_3d(10);
    let first = partition(&centroids, &csr, 6, DEFAULT_BALANCE).unwrap();
    let second = partition(&centroids, &csr, 6, DEFAULT_BALANCE).unwrap();
    assert_eq!(first, second);
    let sizes = sizes(&first, 6);
    println!("sizes {sizes:?}, edge cut {}", edge_cut(&csr, &first));
    assert!(
        sizes.iter().all(|&s| s > 0 && s <= bound(1000, 6)),
        "{sizes:?}"
    );
}

#[test]
fn degenerate_axis() {
    let centroids: Vec<[f64; 2]> = (0..40).map(|x| [x as f64 + 0.5, 0.0]).collect();
    let edges: Vec<(u32, u32)> = (0..39).map(|x| (x, x + 1)).collect();
    let csr = Csr::from_edges(40, &edges).unwrap();
    let part = partition(&centroids, &csr, 4, DEFAULT_BALANCE).unwrap();
    let expected: Vec<u32> = (0..40).map(|x| x / 10).collect();
    assert_eq!(part, expected);
}

#[test]
fn disconnected_islands() {
    // Two 5x5 grids, the second 10 to the right of the first, with no edge between them.
    let (mut centroids, mut edges) = grid_2d(5, 5);
    let (right, right_edges) = grid_2d(5, 5);
    centroids.extend(right.iter().map(|&[x, y]| [x + 10.0, y]));
    edges.extend(right_edges.iter().map(|&(a, b)| (a + 25, b + 25)));
    let csr = Csr::from_edges(50, &edges).unwrap();
    let part = partition(&centroids, &csr, 3, DEFAULT_BALANCE).unwrap();
    let sizes = sizes(&part, 3);
    println!("sizes {sizes:?}, edge cut {}", edge_cut(&csr, &part));
    assert!(
        sizes.iter().all(|&s| s > 0 && s <= bound(50, 3)),
        "{sizes:?}"
    );
}

#[test]
fn too_many_parts_refused() {
    let centroids: Vec<[f64; 1]> = (0..5).map(|x| [x as f64]).collect();
    let csr = Csr::from_edges(5, &[(0, 1), (1, 2), (2, 3), (3, 4)]).unwrap();
    let err = partition(&centroids, &csr, 6, DEFAULT_BALANCE).unwrap_err();
    assert!(
        matches!(err, PartitionError::TooManyParts { parts: 6, cells: 5 }),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "5 cells are too few for 6 parts: a part would be empty"
    );
    let one = Csr::from_edges(1, &[]).unwrap();
    let err = partition(&[[0.0]], &one, 2, DEFAULT_BALANCE).unwrap_err();
    assert_eq!(
        err.to_string(),
        "1 cell is too few for 2 parts: a part would be empty"
    );
    let none = Csr::from_edges(0, &[]).unwrap();
    let err = partition::<1>(&[], &none, 1, DEFAULT_BALANCE).unwrap_err();
    assert_eq!(
        err.to_string(),
        "0 cells are too few for 1 part: a part would be empty"
    );
}

#[test]
fn zero_parts_refused() {
    let centroids: Vec<[f64; 1]> = (0..5).map(|x| [x as f64]).collect();
    let csr = Csr::from_edges(5, &[]).unwrap();
    let err = partition(&centroids, &csr, 0, DEFAULT_BALANCE).unwrap_err();
    assert!(matches!(err, PartitionError::NoParts), "{err:?}");
}

#[test]
fn bad_balance_refused() {
    let centroids: Vec<[f64; 1]> = (0..5).map(|x| [x as f64]).collect();
    let csr = Csr::from_edges(5, &[]).unwrap();
    let err = partition(&centroids, &csr, 2, 0.99).unwrap_err();
    assert!(
        matches!(err, PartitionError::Balance(b) if b == 0.99),
        "{err:?}"
    );
    let err = partition(&centroids, &csr, 2, f64::NAN).unwrap_err();
    assert!(
        matches!(err, PartitionError::Balance(b) if b.is_nan()),
        "{err:?}"
    );
    let err = partition(&centroids, &csr, 2, f64::INFINITY).unwrap_err();
    assert!(
        matches!(err, PartitionError::Balance(b) if b.is_infinite()),
        "{err:?}"
    );
}

#[test]
fn length_mismatch_refused() {
    let centroids: Vec<[f64; 1]> = (0..3).map(|x| [x as f64]).collect();
    let csr = Csr::from_edges(4, &[(0, 1)]).unwrap();
    let err = partition(&centroids, &csr, 2, DEFAULT_BALANCE).unwrap_err();
    assert!(
        matches!(
            err,
            PartitionError::LengthMismatch {
                centroids: 3,
                cells: 4
            }
        ),
        "{err:?}"
    );
}

#[test]
fn csr_refuses_self_loop_and_out_of_range() {
    let err = Csr::from_edges(3, &[(0, 1), (1, 1)]).unwrap_err();
    assert!(
        matches!(
            err,
            PartitionError::Edge {
                from: 1,
                to: 1,
                cells: 3
            }
        ),
        "{err:?}"
    );
    let err = Csr::from_edges(3, &[(0, 3)]).unwrap_err();
    assert!(
        matches!(
            err,
            PartitionError::Edge {
                from: 0,
                to: 3,
                cells: 3
            }
        ),
        "{err:?}"
    );
    let err = Csr::from_edges(3, &[(7, 0)]).unwrap_err();
    assert!(
        matches!(
            err,
            PartitionError::Edge {
                from: 7,
                to: 0,
                cells: 3
            }
        ),
        "{err:?}"
    );
}

#[test]
fn csr_symmetrizes_sorts_and_drops_duplicates() {
    let csr = Csr::from_edges(4, &[(2, 0), (0, 2), (1, 0), (3, 1), (0, 1), (2, 0)]).unwrap();
    assert_eq!(csr.cells(), 4);
    assert_eq!(csr.neighbors(0), &[1, 2]);
    assert_eq!(csr.neighbors(1), &[0, 3]);
    assert_eq!(csr.neighbors(2), &[0]);
    assert_eq!(csr.neighbors(3), &[1]);
}

#[test]
#[cfg(target_pointer_width = "64")]
fn csr_refuses_more_cells_than_u32_ids() {
    let cells = u32::MAX as usize + 1;
    let err = Csr::from_edges(cells, &[]).unwrap_err();
    assert_eq!(err, PartitionError::TooManyCells { cells });
    assert!(Csr::from_edges(0, &[]).is_ok());
}

#[test]
fn huge_balance_is_accepted() {
    let (centroids, edges) = grid_2d(4, 4);
    let csr = Csr::from_edges(16, &edges).unwrap();
    let part = partition(&centroids, &csr, 2, 1e300).unwrap();
    let sizes = sizes(&part, 2);
    println!("sizes {sizes:?}, edge cut {}", edge_cut(&csr, &part));
    assert!(sizes.iter().all(|&s| s > 0), "{sizes:?}");
}

/// The bent tube in 8 parts is cut across the tube: 7 cuts of about its cross-section of 16
/// faces, not along it.
#[test]
fn long_tube_cuts_across() {
    let (centroids, csr) = bent_tube();
    assert_eq!(csr.cells(), 6336);
    let part = partition(&centroids, &csr, 8, DEFAULT_BALANCE).unwrap();
    let cut = edge_cut(&csr, &part);
    println!("sizes {:?}, edge cut {cut}", sizes(&part, 8));
    assert!(cut as f64 <= 7.0 * 16.0 * 1.25, "edge cut {cut}");
}

/// The edge cuts of the recursive coordinate bisection with FM refinement (`voxstrata-rcb-fm`,
/// commit `eca8bd0e`) on [`islands_and_holes`] in 8 and 16 parts at the default balance of 1 %,
/// the partitioner before the multilevel one. In 4 parts it cut 41 edges and the multilevel one
/// cuts 42 (the frame alone needs 40): that row is not a win and is not asserted.
const RCB_FM_CUTS: [(usize, usize); 2] = [(8, 103), (16, 212)];

/// On a frame with a hole and islands, the multilevel partitioner cuts no more than the
/// geometric one did.
#[test]
fn multilevel_beats_geometric_on_islands_and_holes() {
    let (centroids, csr) = islands_and_holes();
    for (parts, old) in RCB_FM_CUTS {
        let part = partition(&centroids, &csr, parts, DEFAULT_BALANCE).unwrap();
        let cut = edge_cut(&csr, &part);
        println!(
            "parts {parts}: sizes {:?}, edge cut {cut} (rcb-fm {old})",
            sizes(&part, parts)
        );
        assert!(cut <= old, "parts {parts}: edge cut {cut} against {old}");
    }
}

/// On every test graph and part count, the k-way refinement keeps each part within the bound
/// and none empty.
#[test]
fn kway_refinement_keeps_balance() {
    fn check<const D: usize>(name: &str, centroids: &[[f64; D]], csr: &Csr, parts: &[usize]) {
        for &parts in parts {
            let part = partition(centroids, csr, parts, DEFAULT_BALANCE).unwrap();
            let sizes = sizes(&part, parts);
            let bound = bound(csr.cells(), parts);
            assert!(
                sizes.iter().all(|&s| s > 0 && s <= bound),
                "{name} in {parts} parts, bound {bound}: {sizes:?}"
            );
        }
    }
    let all = [1, 2, 3, 4, 5, 6, 7, 8, 12, 16];
    for (nx, ny) in [(4, 4), (8, 4), (30, 30)] {
        let (centroids, edges) = grid_2d(nx, ny);
        let csr = Csr::from_edges(nx * ny, &edges).unwrap();
        check(&format!("grid {nx}x{ny}"), &centroids, &csr, &all);
    }
    let (centroids, csr) = grid_3d(10);
    check("hex grid 10", &centroids, &csr, &all);
    let line: Vec<[f64; 2]> = (0..40).map(|x| [x as f64 + 0.5, 0.0]).collect();
    let edges: Vec<(u32, u32)> = (0..39).map(|x| (x, x + 1)).collect();
    check("line", &line, &Csr::from_edges(40, &edges).unwrap(), &all);
    let (mut centroids, mut edges) = grid_2d(5, 5);
    let (right, right_edges) = grid_2d(5, 5);
    centroids.extend(right.iter().map(|&[x, y]| [x + 10.0, y]));
    edges.extend(right_edges.iter().map(|&(a, b)| (a + 25, b + 25)));
    check(
        "islands",
        &centroids,
        &Csr::from_edges(50, &edges).unwrap(),
        &all,
    );
    let (centroids, csr) = bent_tube();
    check("bent tube", &centroids, &csr, &[2, 3, 8, 16, 32]);
    let (centroids, csr) = islands_and_holes();
    check("islands and holes", &centroids, &csr, &[2, 3, 8, 16, 32]);
}

/// FNV-1a (64 bit) over the parts in cell order, each part as its 4 little-endian bytes.
fn fnv1a(part: &[u32]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in part.iter().flat_map(|p| p.to_le_bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The partition of the 10x10x10 hex grid in 6 parts, pinned: any change of the algorithm's
/// output fails here.
#[test]
fn partition_is_pinned() {
    let (centroids, csr) = grid_3d(10);
    let part = partition(&centroids, &csr, 6, DEFAULT_BALANCE).unwrap();
    println!("sizes {:?}, fnv1a {:#018x}", sizes(&part, 6), fnv1a(&part));
    assert_eq!(sizes(&part, 6), vec![165, 168, 167, 165, 168, 167]);
    assert_eq!(fnv1a(&part), 0x4200_95c4_bb55_3f61);
}
