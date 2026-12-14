# Our own mesh partitioner in place of PT-Scotch (design)

## Intent

The finite-element engine distributes its mesh over the MPI processes with PETSc's
`DMPlexDistribute`. Today PT-Scotch decides which process owns which cell (`crates/mesh`,
`PARTITIONER = "ptscotch"`). In the WebAssembly build, which has no PT-Scotch, PETSc's `simple`
partitioner decides instead.

The user decided on 2026-12-13 to replace PT-Scotch with our own partitioning in Rust. The reasons:

- **Licence.** PT-Scotch is under CeCILL-C, a copyleft licence. Without it, and with Mmg and KLU
  replaced elsewhere, voxstrata ships no copyleft code.
- **One dependency fewer.** PT-Scotch is a C dependency that needs bison and flex to build.
- **The same partition on every target.** Native and WebAssembly builds use the same partitioner.

## Goals

- A pure Rust partitioner, with no dependency beyond the workspace's. It splits the cells of the
  coarse mesh into `p` parts, and PETSc distributes by that split through its shell partitioner
  (`PetscPartitionerShellSetPartition`).
- **Deterministic.** The same mesh and the same `p` give the same partition, bit for bit, on
  every target. No hash-map iteration and no randomness.
- **Quality no worse than PT-Scotch's** on the shipped meshes: the 2D and 3D lobules, the vessel
  scenes and the polygons. The measure is what the run summary already records: the imbalance of
  the owned vertices and of the halo (`partition.imbalance`). The finest level's halo size is the
  communication cost.
- PT-Scotch leaves the native build. The run summary's `partitioner` names the new one.

## Non-goals

- Parallel partitioning. Process 0 holds the whole mesh before the distribution anyway
  (`Mesh::load`), so partitioning runs on process 0 alone.
- Repartitioning during a run, and weights other than the cell count.
- The voxel engine, which does not use this partitioner.

## Approaches

1. **Our own geometric partitioner plus refinement (chosen).** Recursive coordinate bisection
   (RCB) on the cell centroids splits the cells into `p` balanced parts. Each split is along the
   longest axis of the current part, at the weighted median, which handles `p` that are not powers
   of two. A Fiduccia-Mattheyses (FM) pass then refines the cut on the cell dual graph (cells
   sharing a facet) under a balance bound. This is simple, fast (`O(n log n)`), deterministic, and
   suits our compact meshes.
2. **The coupe crate** (MIT or Apache-2.0). It offers the same algorithms ready-made, but its
   crates.io release is old (0.1.0, 2022). The user chose our own code.
3. **METIS (Apache-2.0) through bindings.** Better cuts on irregular graphs, but it is a C
   dependency again. Rejected for the same reason as PT-Scotch.

## Design

- **A new crate, `crates/partition`,** free of PETSc. Its entry point is
  `partition(centroids: &[[f64; D]], adjacency: &Csr, parts: usize, balance: f64) -> Vec<u32>`,
  which returns a part per cell. It takes integer weights later if needed (not now).
  - Every sort is total and stable: `total_cmp`, with the cell id breaking ties.
  - The FM refinement moves boundary cells by gain, with ties broken by cell id. It runs a fixed
    number of passes and is bounded by `balance` (default 1.01, the most over the mean of the cells
    per part; amended by Task 4c of the plan from 1.03 to PT-Scotch's 1 %).
- **`crates/mesh`:**
  - Process 0 computes the centroids and the facet adjacency of the coarse cells from the DMPlex
    before the distribution.
  - It calls `partition` and gives the result to a shell partitioner.
  - Every process takes part in the shell partitioner's collective call; only process 0 has cells.
  - `-petscpartitioner_type` still overrides it, for comparisons.
  - The type the summary records is `voxstrata-rcb-fm`, or a name the plan fixes.
- **Builds.** `scripts/deps/build-native.sh` drops `--download-ptscotch`. `deps/versions.env`,
  `scripts/deps/fetch.sh`, docs/installation.md and docs/licenses.md drop PT-Scotch, and the
  bison and flex notes go too.
- **No compatibility path** (project rule). Old run summaries keep the `ptscotch` they record.

## Measuring before switching

Compare PT-Scotch and the new partitioner on the lobule 2D, lobule 3D, vessels and polygons
meshes, at 2, 4, 8, 16 and 32 parts. Measure:

- the owned and halo imbalance, and the total halo vertices;
- the time to partition;
- the solve time of one short run per mesh at 8 processes.

Put the table in the PR. The switch lands if the halo total is within 10 % of PT-Scotch's and
the imbalance within its bound. If it is not, add a multilevel coarsening step to the FM.

**Amended 2026-12-13 (user decision, after three rounds).** PT-Scotch's own halo total varies by
up to 13 % with its random state, more than the 10 % margin, and the owned imbalance depends on
which process PETSc gives each shared vertex, not on the cells. The switch now lands if, on all
four meshes:

- the solve time of the short run at 8 processes (median of 3 runs each) is within 5 % of
  PT-Scotch's;
- the halo total at 2, 4, 8, 16 and 32 parts is within PT-Scotch's own range: at most the largest
  halo total of PT-Scotch over several of its random states;
- the cells per part stay within the balance bound.

The owned and halo imbalance and the time to partition are reported, not gated.

**Amended again 2026-12-14 (user decision, after the fourth round).** On the 2D meshes at 2 and
4 parts PT-Scotch's random states give only one or two distinct partitions, so the halo range in
effect asked to match its best partition. The switch now lands if, on all four meshes, the solve
time of the short run at 8 processes (median of 3 runs each) is within 5 % of PT-Scotch's and the
cells per part stay within the balance bound. The halo total, the imbalances and the time to
partition are reported, not gated.

## Left to the builder

- The FM pass count and the gain bucket structure.
- How centroids and adjacency are read from the DMPlex: the cone and support of the cells.
- The tests:
  - determinism (twice, bit for bit);
  - balance;
  - parts that are not powers of two;
  - `p` larger than the cell count refused;
  - a disconnected mesh;
  - 2D and 3D.
