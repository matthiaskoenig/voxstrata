# Own Partitioner Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace PT-Scotch with a deterministic Rust partitioner (recursive coordinate bisection plus Fiduccia-Mattheyses refinement) that PETSc distributes by through its shell partitioner, then drop PT-Scotch from the build.

**Architecture:** A new PETSc-free crate `crates/partition` computes a part per coarse cell from the cell centroids and the facet dual graph. `crates/mesh` builds those on process 0 before `DMPlexDistribute` and hands the result to `PetscPartitionerShellSetPartition`. A measurement against PT-Scotch on the shipped meshes gates the removal of PT-Scotch.

**Tech Stack:** Rust (workspace crates), PETSc DMPlex through `crates/petsc` and `crates/petsc-sys`, MPI tests through `test-support`'s `Mpiexec`, bash dependency scripts.

**Spec:** `docs/superpowers/specs/2026-12-13-own-partitioner-design.md`

## Global Constraints

- `crates/partition` depends on nothing outside the workspace's existing dependencies, and on no PETSc crate.
- Deterministic: the same mesh and the same `parts` give the same partition bit for bit on every target. No hash-map iteration order, no randomness, every sort total (`f64::total_cmp`) with the cell id breaking ties.
- Balance bound default `1.01`: no part holds more than `ceil(1.01 * cells / parts)` cells (amended by Task 4c, which moved the default from 1.03 to PT-Scotch's 1 %).
- The recorded partitioner name is `voxstrata-multilevel` (amended by Task 4b; it was `voxstrata-rcb-fm`) (the run summary's `partition.partitioner`). `-petscpartitioner_type` still overrides it, and then the summary records that type.
- Partitioning runs on process 0 only; every process takes part in the collective calls.
- No compatibility path: old summaries keep the `ptscotch` they record, and nothing maps names.
- Tests run on hu-gpu: `/datam2/workspaces/slidesim-remote/remote-check.sh <worktree> --fast` per task, and without `--fast` before the PR. Focused tests by `ssh hu-gpu` in the synced tree (`. ~/.cargo/env`). Nothing heavy on the workstation.
- Plain English in docs, comments and commits; never the em dash character; no agent attribution anywhere. Conventional commits. Never hand-edit CHANGELOG.md or generated files: schemas via `cargo run -p contracts --example write-schemas`, `Cargo.lock` via `cargo update --workspace`.
- Temporary files via `mktemp -d /datam2/tmp/agent.XXXXXXXX`.

## Review Focus

- **One part** (`parts == 1`, every single-process run and the browser): every cell gets part 0, with no bisection and no refinement.
- **Degenerate geometry:** centroids that are all equal along one or more axes (a thin strip, a flat 3D slab). The split must still balance, by the cell id tie-break, and must never loop or produce an empty part.
- **Disconnected meshes** (`testdata/meshes/island.msh`, several islands): FM must not leave a part empty, and every process must own cells.
- **More parts than cells:** refused with an error naming both numbers, on every process, before any PETSc call.
- **The override:** `-petscpartitioner_type simple` (or `ptscotch` while it exists) still takes effect, and the summary records that type.

---

### Task 1: The crate `partition`

**Files:**
- Create: `crates/partition/Cargo.toml`, `crates/partition/src/lib.rs`, `crates/partition/src/rcb.rs`, `crates/partition/src/fm.rs`, `crates/partition/tests/partition.rs`
- Modify: `Cargo.lock` (via `cargo update --workspace`)

**Interfaces:**
- Produces:
  - `pub struct Csr { offsets: Vec<usize>, neighbors: Vec<u32> }`. The dual graph of the cells: the neighbors of cell `i` are `neighbors[offsets[i]..offsets[i + 1]]`, sorted and unique, and the graph is symmetric. It has `pub fn from_edges(cells: usize, edges: &[(u32, u32)]) -> Result<Csr, PartitionError>`, which symmetrizes, sorts, drops duplicates and refuses a self-loop or an id `>= cells`. It also has `pub fn cells(&self) -> usize` and `pub fn neighbors(&self, cell: usize) -> &[u32]`.
  - `pub fn partition<const D: usize>(centroids: &[[f64; D]], adjacency: &Csr, parts: usize, balance: f64) -> Result<Vec<u32>, PartitionError>`, which returns a part in `0..parts` per cell.
  - `pub const DEFAULT_BALANCE: f64 = 1.03;`
  - `pub const NAME: &str = "voxstrata-rcb-fm";`
  - `pub enum PartitionError { NoParts, TooManyParts { parts: usize, cells: usize }, LengthMismatch { centroids: usize, cells: usize }, Balance(f64), Edge { from: u32, to: u32, cells: usize }, TooManyCells { cells: usize } }`, with `Display` and `std::error::Error`. `Balance` is for a value that is not finite or is below 1.
- Algorithm (fixed here, so that the result is the same everywhere):
  - **Recursive bisection.** A part range `[lo, hi)` of `k = hi - lo` parts over a cell set `S` splits into `kl = k / 2` and `kr = k - kl` parts. The cell targets are `|S| * kl / k` (integer floor) for the left side and the rest for the right side.
  - **The split.** Take the axis of the largest extent of the centroids of `S`; ties go to the lowest axis index. Order `S` by (coordinate on that axis, `total_cmp`; then cell id). The first target cells go left.
  - **The refinement.** A 2-way FM pass on the subgraph induced by `S` follows each split. Only edges inside `S` count. A move must keep each side within `ceil(target * eps_level)` cells, with `eps_level = 1 + (balance - 1) / levels` (basic IEEE operations only, no `powf`) and `levels = ceil(log2(parts))`. A side of `kx` parts also never holds more than `kx * ceil(balance * cells / parts)` cells nor fewer than `kx` cells, which keeps the final bound and every part non-empty (Rulings P-b, P-c). Gain buckets have ties broken by the lowest cell id; locked moves and rollback to the best prefix are standard. Run passes until one improves nothing, at most 8. A move that would empty a side is never taken.
  - **Recursion.** Recurse into both sides. A range of one part assigns `lo` to its cells.

- [ ] **Step 1: Write the failing tests** in `crates/partition/tests/partition.rs`:
  - `one_part_is_all_zero`: a 4x4 grid with `parts = 1` gives 16 zeros.
  - `grid_halves_cut_straight`: a 2D grid of 8x4 quads (cell id `y * 8 + x`, centroid `(x + 0.5, y + 0.5)`, 4-neighbor edges) with `parts = 2` gives parts of 16 cells each, an edge cut of exactly 4, and all `x < 4` cells in part 0.
  - `balance_holds_for_odd_parts`: a 30x30 grid with parts 3, 5, 7 and 12 keeps every part within `ceil(1.03 * 900 / parts)` cells and none empty.
  - `deterministic`: two calls on a 3D 10x10x10 hex grid (6-neighbor) with `parts = 6` are equal.
  - `degenerate_axis`: a 1x40 strip of cells, every centroid with `y = 0.0`, with `parts = 4` gives four contiguous blocks of 10.
  - `disconnected_islands`: two 5x5 grids with no edges between them, with `parts = 3`, leaves no part empty and keeps the balance bound.
  - `too_many_parts_refused`: 5 cells with `parts = 6` gives `TooManyParts { parts: 6, cells: 5 }`.
  - `zero_parts_refused`, `bad_balance_refused` (0.99 and NaN), `length_mismatch_refused`, and `csr_refuses_self_loop_and_out_of_range`.
- [ ] **Step 2: Run** `ssh hu-gpu 'cd <synced tree> && . ~/.cargo/env && cargo nextest run -p partition'`. Expected: FAIL (the crate is empty).
- [ ] **Step 3: Implement** `Csr`, `partition`, `rcb.rs` (the splits) and `fm.rs` (the 2-way refinement), as fixed above. Add doc comments on the public items, with the algorithm in the crate docs.
- [ ] **Step 4: Run** the same command. Expected: PASS. Then run the fast tier: `remote-check.sh <worktree> --fast`, expecting `all checks passed`.
- [ ] **Step 5: Commit** `feat(partition): recursive coordinate bisection with Fiduccia-Mattheyses refinement`.

### Task 2: The shell partitioner in `crates/petsc`

**Files:**
- Modify: `crates/petsc/src/dm.rs` (`Partitioner`), `crates/petsc/tests/dm.rs`

**Interfaces:**
- Consumes: the bindgen bindings of `petscpartitioner.h`, already allowlisted by `petsc-sys/build.rs` (`allowlist_file(r".*/petsc[^/]*\.h")`). If `PetscPartitionerShellSetPartition` is not generated, add it to the allowlist; do not hand-write a binding.
- Produces: `impl Partitioner<'_> { pub fn set_shell_partition(&self, sizes: &[usize], points: &[Point]) -> Result<()> }`. It sets the type `shell`, then calls `PetscPartitionerShellSetPartition(part, sizes.len(), sizes, points)`. `sizes[r]` is the number of cells for process `r`, and `points` lists the local cell points, grouped by process in order. A process with no cells passes all-zero sizes and no points. `sizes.len()` must equal the communicator size, and `points.len()` must equal the sum of `sizes`, or the call returns an error. Collective.

- [ ] **Step 1: Write the failing test** `shell_partition_distributes_as_given` in `crates/petsc/tests/dm.rs`. It runs on 2 processes with the file's existing MPI pattern. Process 0 holds a box mesh of 8 cells and gives cells `0..4` to process 1 and `4..8` to process 0. After `distribute`, process 0 owns 4 cells, process 1 owns 4, and the cells process 1 owns are those numbered `0..4` before the distribution (by the migration numbering the mesh crate uses, `distribute_with_migration`).
- [ ] **Step 2: Run** the test on hu-gpu. Expected: FAIL (no method).
- [ ] **Step 3: Implement** `set_shell_partition`, with a doc comment on the meaning of `sizes` and `points`.
- [ ] **Step 4: Run** the test and the `petsc` crate's tests on hu-gpu. Expected: PASS.
- [ ] **Step 5: Commit** `feat(petsc): the shell partitioner, a partition given by the caller`.

### Task 3: The mesh distributes by `partition`

**Files:**
- Create: `crates/mesh/src/graph.rs` (centroids and dual graph of the coarse cells)
- Modify: `crates/mesh/Cargo.toml` (adds `partition`), `crates/mesh/src/lib.rs` (`PARTITIONER`, `FALLBACK_PARTITIONER`, `select_partitioner`, the module docs, `Mesh::from_dm`), `crates/mesh/tests/mesh.rs`, `crates/contracts/src/summary.rs` (doc comments naming the partitioner), `schemas/` (regenerated), `docs/usage.md`, `docs/contracts.md`, `wasm/js/voxstrata.d.ts` (the comment on `partitioner`)

**Interfaces:**
- Consumes:
  - `partition::{partition, Csr, DEFAULT_BALANCE, NAME}` from Task 1;
  - `Partitioner::set_shell_partition` from Task 2.
- Produces:
  - `pub const PARTITIONER: &str = partition::NAME;`
  - `fn coarse_graph(dm: &Dm, dim: usize) -> petsc::Result<(Vec<[f64; 3]>, Csr)>` in `graph.rs`. It covers the local cells, `height_stratum(0)`. A cell's centroid is the mean of the coordinates of the vertices in its closure. Two cells are adjacent when they share a face: a point of height 1 whose `support` holds two cells. On a process with no cells it returns empty results.
  - `partition<const D>` is called with `D = 2` or `D = 3` by the dimension, from the first `dim` coordinates.
  - The new `select_partitioner(petsc: &Petsc, dm: &Dm, dim: usize) -> Result<String, MeshError>`:
    1. Read whether `-petscpartitioner_type` is set, with the options query `Petsc` already has. If it has none, add `Petsc::option_value(name) -> Result<Option<String>>` (`PetscOptionsGetString`) with a test.
    2. If it is set, apply the options as today and return the type.
    3. Otherwise, process 0 computes the partition for `comm.size()` parts with `DEFAULT_BALANCE`, and every process calls `set_shell_partition`. Return `PARTITIONER`.
    4. A `PartitionError` (for example more processes than cells) becomes a new `MeshError::Partition(String)` on every process, broadcast from process 0, so that no process hangs in a collective.
  - `FALLBACK_PARTITIONER`, the PT-Scotch reset call and the PT-Scotch text in the docs go from `crates/mesh`.
  - `Petsc::reset_partitioner_random` stays until Task 5.

- [ ] **Step 1: Write the failing tests** in `crates/mesh/tests/mesh.rs`, using its MPI pattern:
  - `partition_is_compact` stays as it is and must keep passing.
  - `default_partitioner_is_ours`: `mesh.partitioner() == "voxstrata-rcb-fm"` on 1 and on 3 processes.
  - `option_overrides_partitioner`: with `-petscpartitioner_type simple`, `mesh.partitioner() == "simple"`.
  - `partition_is_reproducible`: loading `tissue_small.msh` twice on 3 processes gives equal `element_ids` per process. Extend the existing reproducibility test if there is one.
  - `islands_partition_owns_cells`: `island.msh` on 3 processes, and every process owns cells.
  - `more_processes_than_cells_refused`: `unit_tetrahedron.msh`, which has 1 cell, on 2 processes gives `MeshError::Partition` on both processes, and the message names both numbers.
- [ ] **Step 2: Run** the mesh tests on hu-gpu. Expected: the new tests fail.
- [ ] **Step 3: Implement** `graph.rs`, the new `select_partitioner`, `MeshError::Partition`, and the doc updates. Then regenerate the schemas with `write-schemas`, so that their descriptions name `voxstrata-rcb-fm`.
- [ ] **Step 4: Run** the mesh and simulation tests on hu-gpu, then the fast tier. Expected: PASS. The wasm build compiles with `scripts/wasm/build.sh` on hu-gpu, and its node test passes. In the browser there is one process, so `parts = 1`.
- [ ] **Step 5: Commit** `feat(mesh)!: our own partitioner distributes the mesh, PT-Scotch only on request`.

### Task 4: The measurement against PT-Scotch (the gate)

**Files:**
- Create: `crates/mesh/examples/partition_compare.rs`, `docs/results/2026-12-13-own-partitioner.md`

**Interfaces:**
- Consumes: Task 3's `Mesh::load` with the override option.
- Produces:
  - `partition_compare <study.json>`, run under `mpiexec -n P`. It loads the study's scene mesh at the study's refinements twice, once with the default and once with `-petscpartitioner_type ptscotch`. It prints one line per partitioner as JSON: `{"partitioner", "ranks", "owned_imbalance", "halo_imbalance", "halo_total", "edge_cut", "seconds"}`.
    - `halo_total` is the sum over the processes of the finest level's ghost vertices.
    - `seconds` is the time of the distribution, as process 0 measures it.
  - The results doc, with one table per mesh.

- [ ] **Step 1: Write** the example. Reuse the imbalance computation of `Mesh::partition`; do not copy it.
- [ ] **Step 2: Run** it on hu-gpu for each mesh at P = 2, 4, 8, 16 and 32 (a mesh with fewer cells than P is skipped and noted). The meshes:
  - the 2D lobule: `testdata/studies/lobules`;
  - the 3D lobule: `testdata/studies/lobules3d`;
  - the vessels: the study `vessels_10_ged` under `testdata/studies/vessels`;
  - the polygons: a polygons study of `testdata/studies`. Pick the one the docs' example uses.

  Then run one short run of each study at 8 processes with each partitioner (`voxstrata run` with the option, end time shortened by the study's existing short form or `--end`) and record the solve time from the summaries.
- [ ] **Step 3: Write** `docs/results/2026-12-13-own-partitioner.md`: the tables, the machine, the commit, and the verdict against the gate.
  - **Gate:** at every mesh and every P, `halo_total` is at most 1.10 times PT-Scotch's, and `owned_imbalance` is at most PT-Scotch's plus 0.05. The cells per part are within the balance bound by construction; the example asserts it.
  - **Stop condition:** if the gate fails, report DONE_WITH_CONCERNS with the failing rows. Do not start Task 5. The controller rules on adding a multilevel coarsening step to the refinement.
- [ ] **Step 4: Commit** `docs(results): our partitioner against PT-Scotch on the shipped meshes`.

### Task 4b: Multilevel bisection and k-way refinement (the gate failed)

Added 2026-12-13 after Task 4's gate failed on 12 of 20 rows. The spec mandates this step for that case: "If it is not, add a multilevel coarsening step to the FM."

**Files:**
- Create: `crates/partition/src/coarsen.rs`, `crates/partition/src/kway.rs`
- Modify:
  - `crates/partition/src/lib.rs` (crate doc, `NAME`, `partition`);
  - `crates/partition/src/rcb.rs` (the split becomes the multilevel bisection, renamed `bisect.rs`);
  - `crates/partition/src/fm.rs` (vertex and edge weights);
  - `crates/partition/tests/partition.rs`.
  - Every place that names `voxstrata-rcb-fm`: `rg -l voxstrata-rcb-fm`, including the schemas regenerated by `cargo run -p contracts --example write-schemas`, the docs, `wasm/js/voxstrata.d.ts` and the mesh and voxstrata tests.
  - `docs/results/2026-12-13-own-partitioner.md`.

**Interfaces:**
- Consumes: Task 1's `Csr` and the signature of `partition`; Task 4's `partition_compare`.
- Produces:
  - `partition<const D: usize>(centroids: &[[f64; D]], adjacency: &Csr, parts: usize, balance: f64) -> Result<Vec<u32>, PartitionError>`. The signature and the errors are unchanged.
  - `pub const NAME: &str = "voxstrata-multilevel";` This is the name the plan fixes, which the spec allows ("or a name the plan fixes").

The algorithm:
- **Recursive bisection.** The structure, the targets, `eps_level`, the side cap and the side minimum stay exactly as the crate doc states them today. These quantities now count vertex weights (cells), not vertices.
- **Coarsening.** Each bisection coarsens the induced subgraph by heavy-edge matching:
  - Visit vertices in ascending id. An unmatched vertex matches its unmatched neighbour with the heaviest connecting edge weight; the lowest id breaks ties. A vertex with no unmatched neighbour stays single.
  - A coarse vertex sums the vertex weights, its centroid is the weight-averaged centroid, and parallel edges sum their weights. Coarse ids follow the order of the lowest fine id.
  - A match is skipped if the combined weight would exceed `max(1, total / (20 * kx))`, with `kx` the smaller side's part count, so balance stays reachable.
  - Stop when the graph has at most `max(64, 8 * k)` vertices, or a level shrinks it by less than 10 %.
- **Initial bisection on the coarsest graph.** Use the best of the following candidates, each refined by the weighted 2-way FM:
  - the geometric split of today (longest axis, weighted median);
  - greedy graph growing from 4 seeds: the vertex of lowest id, then each time the vertex farthest by BFS hops from the seeds so far (lowest id on ties).
  - "Best" means the smallest cut within the side caps; the earlier candidate wins a tie.
- **Uncoarsening.** Project level by level to the finer graph and run the weighted 2-way FM at each level (8 passes at most, unchanged rules otherwise).
- **K-way refinement.** After all bisections, run a k-way boundary FM over all parts:
  - Visit cells in ascending id. Move a boundary cell to the neighbouring part of the largest positive gain (cut edges removed), lowest part id on a tie, if the destination stays within `ceil(balance * cells / parts)` and the source keeps at least one cell.
  - Passes repeat until one moves nothing, at most 8.
  - This runs on the fine graph only.
- Every rule keeps the Global Constraints: total orders only, no hash maps, the same on every target.

- [ ] **Step 1: Write the failing tests** in `crates/partition/tests/partition.rs`:
  - `the_name_is_recorded_as_voxstrata_multilevel` (it replaces the old name test).
  - `long_tube_cuts_across`: a 3D grid of 4 x 4 x 400 cells bent into an L. Make it 4 x 4 x 200 along z, then 200 x 4 x 4 along x, sharing the corner block, with centroids on the bent path. In 8 parts the edge cut is at most `7 * 16 * 1.25`. The report says whether the RCB+FM code at BASE already met this bound (the test then stays as a guard).
  - `multilevel_beats_geometric_on_islands_and_holes`: a 2D grid of 60 x 60 with a 40 x 40 hole and 3 islands. The cut at 4, 8 and 16 parts is at most the old RCB+FM cut, pinned from the current code at BASE in the test as constants.
  - `kway_refinement_keeps_balance`: on every existing test graph, every part stays within `bound(cells, parts)` and none is empty.
  - Re-pin `partition_is_pinned` (new FNV and sizes), with the reason in the commit message.
- [ ] **Step 2: Run** `cargo nextest run -p partition` on hu-gpu. Expected: FAIL for the new tests.
- [ ] **Step 3: Implement** the coarsening, the weighted FM, the initial bisection, the uncoarsening and the k-way pass, and rewrite the crate doc to describe them.
- [ ] **Step 4: Run** `cargo nextest run -p partition -p mesh -p petsc` on hu-gpu, then `remote-check.sh /datam2/worktrees/voxstrata-partition --fast`. Expected: all pass, with the name moved everywhere.
- [ ] **Step 5: Re-run** Task 4's measurement: `partition_compare` on the four meshes at P = 2, 4, 8, 16 and 32, and the short runs at 8 processes. Update `docs/results/2026-12-13-own-partitioner.md`: keep the RCB+FM table as "before", and add the multilevel table and the verdict against the same gate.
- [ ] **Step 6: Commit**
  - `feat(partition)!: multilevel bisection with heavy-edge coarsening and k-way refinement`;
  - `docs(results): the multilevel partitioner against PT-Scotch`.
- **Stop condition:** if the gate still fails, commit everything with the failing rows, report DONE_WITH_CONCERNS, and do not start Task 5.

### Task 4c: Coarsening that does not stall, several tries, PT-Scotch's balance (the gate failed again)

Added 2026-12-13 after Task 4b failed on 11 of 20 rows. Task 4b measured three causes:
- Matching in ascending id stalls the coarsening. The 3D lobule stops at 12,272 of 251,069 vertices, and the vessels at 26,055 of 553,482. That leaves the FM working on large "coarsest" graphs, which is also why partitioning got 3 times slower.
- The best of several matching orders brings every row to 1.10 or below except one.
- The owned imbalance comes from the 3 % slack the refinement uses up, while PT-Scotch runs at PETSc's default of 1 %.

**Files:**
- Modify: `crates/partition/src/coarsen.rs`, `crates/partition/src/bisect.rs`, `crates/partition/src/lib.rs` (crate doc, `DEFAULT_BALANCE`), `crates/partition/tests/partition.rs`, `docs/results/2026-12-13-own-partitioner.md`. Also modify every doc or schema description that states the 3 % default (`rg -n "1.03|3 %" docs crates/partition crates/mesh schemas`; regenerate the schemas with `write-schemas`).

**Interfaces:**
- Consumes: Task 4b's multilevel bisection.
- Produces: the same `partition` signature and errors. `DEFAULT_BALANCE = 1.01`, and the name stays `voxstrata-multilevel`.

The changes:
- **Matching order.** Visit vertices in ascending `mix(id ^ seed)`, where `mix` is a fixed bijection of `u32` made of integer operations only: the murmur3 32-bit finalizer (`x ^= x >> 16; x *= 0x85eb_ca6b; x ^= x >> 13; x *= 0xc2b2_ae35; x ^= x >> 16`, wrapping). The order is total because `mix` is a bijection. The matching rule is unchanged otherwise: heaviest edge, lowest id on a tie, and the weight cap.
- **Two-hop matching.** After the matching pass, the vertices still single are visited in the same order. Each one matches the first other single vertex it reaches through one shared neighbour, taking neighbours in ascending id, then their neighbours in ascending id. The weight cap still applies. Coarse vertices joined this way share no edge.
- **Tries.** Each bisection runs the whole multilevel scheme (coarsening, initial bisection, uncoarsening) for the seeds `0, 1, 2, 3`. It keeps the result with the fewest cells outside the side caps, then the smallest cut. The lower seed wins a tie.
- **Balance.** `DEFAULT_BALANCE` becomes `1.01`, the imbalance PT-Scotch is run at through PETSc's default, so the comparison is like for like. Global constraint 3 now reads `ceil(1.01 * cells / parts)`. Every rule built on the balance (`eps_level`, the side caps and the k-way cap) follows from the constant.

- [ ] **Step 1: Write the failing tests:**
  - `coarsening_reaches_the_floor`: on the 3D grid of 40 x 40 x 40 cells, the coarsest graph of the first bisection has at most `max(64, 8 * k)` times 2 vertices. Expose the level count or coarsest size through a crate-private test hook, not the public API. This test is red today, because the coarsening stalls.
  - `default_balance_is_one_percent`: `DEFAULT_BALANCE == 1.01`, and every part of `partition(grid_3d(20), 7, DEFAULT_BALANCE)` is within `ceil(1.01 * cells / 7)`.
  - Re-pin `partition_is_pinned` and the islands pins, with the reason in the commit message.
- [ ] **Step 2: Run** `cargo nextest run -p partition` on hu-gpu. Expected: the new tests FAIL.
- [ ] **Step 3: Implement** the matching order, the two-hop matching, the tries and the new default, and update the crate doc.
- [ ] **Step 4: Run** `cargo nextest run -p partition -p mesh -p petsc`, then `remote-check.sh ... --fast`. Expected: all pass.
- [ ] **Step 5: Re-run** the measurement: the four meshes at P = 2, 4, 8, 16 and 32, and the short runs at 8 processes. Add a table "multilevel, tries" next to the earlier ones, with the partition time on process 0. Report the cell imbalance (most cells over the mean) of ours and of PT-Scotch on each row as an extra column. Give the verdict against the unchanged gate.
- [ ] **Step 6: Commit**
  - `feat(partition)!: coarsening without stalls, four tries per bisection, PT-Scotch's 1 % balance`;
  - `docs(results): the multilevel partitioner with tries against PT-Scotch`.
- **Stop condition:** if the gate still fails, commit everything with the failing rows, report DONE_WITH_CONCERNS, and do not start Task 5. The controller then takes the results to the user, and does not start another algorithm round on its own. Also report the partition time if it is more than 2 times PT-Scotch's on the largest mesh.

### Task 4d: The gate on solve time, shared-point balance, and speed (user decision)

Added 2026-12-13 after Task 4c failed on 3 of 20 rows. The user approved a new gate (the spec's "Amended 2026-12-13" paragraph under "Measuring before switching").

**Files:**
- Modify:
  - `crates/mesh/src/lib.rs` (shared-point balance on the distribution);
  - `crates/partition/src/{bisect,fm,coarsen,lib}.rs` (speed);
  - `crates/partition/tests/partition.rs`;
  - `crates/mesh/examples/partition_compare.rs`;
  - `docs/results/2026-12-13-own-partitioner.md`;
  - docs that describe the distribution.

**Interfaces:**
- Consumes: Task 4c's partitioner and measurement.
- Produces: the same `partition` signature, with `DEFAULT_BALANCE` 1.01 and the name `voxstrata-multilevel`.

The changes:
- **Shared points.** The mesh distribution balances the ownership of shared points with `DMPlexSetPartitionBalance(dm, PETSC_TRUE)` (bind it in `crates/petsc` if it is missing), set before every distribution whatever the partitioner. Measure the owned imbalance with it, for ours and PT-Scotch.
- **Speed.** Two changes:
  - An FM pass ends after `max(25, n / 100)` consecutive moves that do not lower the best cut of the pass, with `n` the vertices of the level, and rolls back to its best prefix as today.
  - The four tries run only while the set to bisect has more than `max(2000, cells / 64)` cells. Smaller sets take seed 0 only.
  - Target: the partition time on process 0 is at most 3 times PT-Scotch's on every mesh at every P. The gate reports it and does not decide on it.
- **The vessels' slower solve.** Task 4c's single run had ours 19 % slower on the vessels at 8 processes. Repeat the short runs 3 times each, with the median, to separate noise from a real cost. If the cost is real, find its cause before Task 5: halo imbalance, the shared points, or the ordering of a process's cells. Fix it in the partitioner or the distribution, and report it.
- **PT-Scotch's range.** Measure PT-Scotch over 5 random states per mesh and P: 5 consecutive partitionings in one process without the reset, from the same starting state each time the example runs. Record the smallest and the largest halo total.

**The gate, on all four meshes:**
- the short-run solve time at 8 processes, the median of 3, is at most 1.05 times PT-Scotch's median;
- the halo total at every P is at most PT-Scotch's largest over its 5 states;
- the cells per part stay within `ceil(1.01 * cells / parts)`.

Report every other column.

- [ ] **Step 1: Write the failing tests:**
  - `distribution_balances_shared_points` (mesh, on 3 processes): the partition-balance flag is set on the DM before distribution. Use a `Mesh` accessor or a PETSc query to check it.
  - `fm_pass_ends_early` (partition, a crate-private test hook): on the 40^3 grid, a pass makes at most `max(25, n / 100)` moves past its best.
  - Re-pin the partition pins, with the reason in the commit message.
- [ ] **Step 2: Implement** the three changes. Run `cargo nextest run -p partition -p mesh -p petsc` and the fast check on hu-gpu. Expected: all pass.
- [ ] **Step 3: Measure** the four meshes at P = 2, 4, 8, 16 and 32 with PT-Scotch's range and the partition times. Then run the short runs, 3 each per partitioner at 8 processes. Investigate the vessels if their median is still slower.
- [ ] **Step 4: Update** `docs/results/2026-12-13-own-partitioner.md` with the final table, the gate verdict under the new gate, and the earlier rounds as history.
- [ ] **Step 5: Commit** by topic: the balance, the speed, the measurement, the docs.
- **Stop condition:** if the gate fails, commit everything with the failing rows, report DONE_WITH_CONCERNS, and do not start Task 5.

### Task 4e: The cut of Task 4c with less time (user decision)

Added 2026-12-14 after Task 4d failed the amended gate. Task 4d's two speed changes both cost cut:
- the size threshold for the tries hurt the 2D meshes, whose sets are almost all small and cheap;
- the FM stall at `max(25, n / 100)` moves hurt the 3D meshes.

The user approved the gate of the spec's "Amended again 2026-12-14" paragraph.

**Files:** `crates/partition/src/{bisect,fm,lib}.rs`, `crates/partition/tests/partition.rs`, `docs/results/2026-12-13-own-partitioner.md`.

The changes:
- **Tries.** The four tries run on every bisection again, as in Task 4c. Small sets are cheap to retry.
- **FM stall.** An FM pass ends after `max(200, n / 10)` consecutive moves that do not lower the best cut of the pass, with `n` the vertices of the level. Before choosing that rule, measure the cut and the time of the stall rules `max(100, n / 20)`, `max(200, n / 10)` and none on the vessels and the 3D lobule at P = 8 and 32. Take the cheapest rule whose halo total is within 2 % of "none" on both meshes, and record the measurement.
- **Shared points.** Keep Task 4d's shared-point balance.

**The gate, on all four meshes:**
- the short-run solve time at 8 processes, the median of 3 calm runs (load checked before and after each run), is at most 1.05 times PT-Scotch's median;
- cells per part stay within `ceil(1.01 * cells / parts)`.

Report the halo total, PT-Scotch's range, the imbalances and the partition times, without gating on them.

- [ ] **Step 1: Update the tests.** Re-pin the partition pins. The bent-tube bound goes back to Task 4c's 140. The FM stall test asserts the chosen rule.
- [ ] **Step 2: Implement and run** `cargo nextest run -p partition -p mesh -p petsc` and the fast check on hu-gpu.
- [ ] **Step 3: Measure** the four meshes at P = 2, 4, 8, 16 and 32, then the short runs, 3 calm runs each per partitioner at 8 processes.
- [ ] **Step 4: Update** the results doc with the final table and the verdict under the gate, keeping the earlier rounds as history.
- [ ] **Step 5: Commit** by topic.
- **Stop condition:** if the gate fails, commit everything with the failing rows, report DONE_WITH_CONCERNS, and do not start Task 5.

### Task 5: PT-Scotch leaves the build

**Files:**
- Modify:
  - dependency scripts: `scripts/deps/build-native.sh` (drop `--download-ptscotch*`, the flex build and the bison and flex notes), `deps/versions.env` (drop `PTSCOTCH_*`, `BISON_*`, `FLEX_*`), `scripts/deps/fetch.sh` (drop their `check_petsc_package` and `fetch_tarball` lines);
  - `crates/petsc-sys`: `build.rs` (drop `PTSCOTCH` from the package list), `shim.c` and `wrapper.h` (drop `petsc_sys_ptscotch_random_reset`);
  - `crates/petsc/src/lib.rs`: drop `reset_partitioner_random`, and `has_external_package` if nothing else uses it;
  - `crates/voxstrata/build.rs`: drop the PT-Scotch rpath;
  - docs: `docs/installation.md`, `docs/licenses.md`, `docs/development.md`, `docs/usage.md`, and any other doc `rg -i 'scotch|bison|flex'` finds;
  - `crates/mesh/tests/mesh.rs`: drop the ptscotch override cases, if any were added outside Task 4's example;
  - `crates/mesh/examples/partition_compare.rs`: it now compares against `simple` only, and its doc says the PT-Scotch measurement is recorded in the results doc.
- Delete: `crates/petsc-sys/tests/ptscotch.rs`. Keep the generic petscvariables parsing tests in `crates/petsc-sys/tests/petscvariables.rs`, rewritten with a neutral package name where they named PTSCOTCH only as an example.

**Interfaces:**
- Consumes: the Task 4 gate passed.
- Produces: a native build without PT-Scotch. `rg -i 'scotch|bison'` finds only `docs/results/**`, `docs/superpowers/**` and the CHANGELOG.

- [ ] **Step 1: Rebase** onto the current `origin/main`, which includes PR #100 and its `fetch.sh mmg` mode. Run `git rebase origin/main` and resolve the conflicts.
- [ ] **Step 2: Remove** PT-Scotch as listed above.
- [ ] **Step 3: Run** on hu-gpu:
  1. the native dependency build from scratch into a fresh prefix: `DEPS_MODE=check scripts/deps/build-native.sh`, or the CI's equivalent. Expected: it completes, and PETSc's `petscvariables` has no `PTSCOTCH`.
  2. the full check, `remote-check.sh <worktree>` with no `--fast`, against that prefix. Expected: `all checks passed`.
  3. `actionlint`, if workflows changed.
- [ ] **Step 4: Commit** `build(deps)!: PT-Scotch, bison and flex leave the native build`.
