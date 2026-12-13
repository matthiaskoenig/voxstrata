# Own mesher, phase 1: 2D without Mmg - Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `mesher::generate` meets today's 2D quality bounds with our own size-driven Delaunay refinement and local improvement, without Mmg. After this phase, PETSc is built without Mmg in every build.

**Architecture:**
- `triangulate` keeps its frozen, pre-split boundary. Its centroid background refinement becomes a size-driven Delaunay refinement to 1 times the size, using off-centres (Üngör) and rejecting encroaching points.
- `improve` gains length-driven edge splits and collapses next to its quality pass.
- `generate` becomes `triangulate` followed by `improve`, and needs no PETSc.
- A comparison example measures the result against today's Mmg path before `adapt.rs` and PETSc's Mmg configuration are removed.

**Tech Stack:** Rust; `spade` (CDT); `robust` (exact predicates); `rstar`; PETSc (for `to_dm` only after this phase); bash dependency scripts.

**Spec:** `docs/superpowers/specs/2026-12-13-own-mesher-design.md` (section "Phase 1: 2D without Mmg (one PR)", plus "Goals", "Anti-goals" and "Across all phases").

## Global Constraints

- Quality bounds, unchanged: minimum angle 20 deg, minimum SICN 0.4, edge ratios 0.4 to 2.0 against the size field (`tests/mesher.rs`, `tests/lobules.rs`, `slide_field_examples_mesh` in `crates/voxstrata/tests/cli.rs`).
- Refinement target: split a triangle whose longest edge exceeds 1 times the size at its centroid, or whose smallest angle is under 25 deg.
- Improvement thresholds: split an edge over `sqrt(2)` times the size; collapse an edge under `1/sqrt(2)` times the size.
- Acceptance rule of every improvement operation: apply it only if the worst element of its star improves, or stays within the bounds (score at least 1).
- Deterministic: the same input gives the same mesh bit for bit on one target. No hash-map or hash-set iteration, no randomness, and every visiting order is by index.
- The boundary, the interfaces and the tagged edges are final. No step splits, moves or removes them.
- Faster than Mmg on every shipped 2D scene (anti-goal: a mesher slower than Mmg on any shipped scene).
- No backwards compatibility: `generate` loses its `petsc` parameter and every caller moves. Nothing is kept for the removed `adapt`.
- Tests run on hu-gpu: `/datam2/workspaces/slidesim-remote/remote-check.sh <worktree> --fast` per task, and without `--fast` before the PR. Focused tests go by `ssh hu-gpu` in the synced tree (`. ~/.cargo/env` first). Nothing heavy runs on the workstation.
- Plain English in docs, comments and commits. Never the em dash character. No agent attribution anywhere. Use conventional commits. Never hand-edit CHANGELOG.md or generated files.
- Temporary files go in `mktemp -d /datam2/tmp/agent.XXXXXXXX`.

## Review Focus

1. **A boundary corner sharper than 25 deg.** The angle criterion can never be met there. Refinement must end without hitting its vertex limit, and the mesh must keep the corner's own angle as its worst. Test: `sharp_corner_terminates` (Task 1).
2. **Off-centres that fall outside the areas or across a constraint.** This happens at concave notches and holes. Such a point is never inserted, and the areas still cover their polygons exactly. Test: `concave_notch_keeps_the_areas` (Task 1).
3. **Encroachment rejected near short boundary segments.** The rejected triangles must still end within the bounds after `improve`, at the pixel steps and narrow necks. Covered by `pixel_steps_are_resolved` and `narrow_neck_is_resolved`, which now run without Mmg (Task 3).
4. **Split and collapse fighting each other.** One undoes the other, so `improve` never settles. Its rounds are bounded, and two runs give the same hash. Test: `improve_settles` (Task 2).
5. **An area smaller than one element.** A small island or hole inside a coarse size field must still mesh, with its tags. Test: `tiny_island_is_meshed` (Task 1).

---

### Task 1: Size-driven Delaunay refinement in `triangulate`

**Files:**
- Modify: `crates/mesher/src/triangulate.rs`. Replace `refine_background` and the `BACKGROUND` constant. Update the module doc's point 7.
- Test: `crates/mesher/src/triangulate.rs` (unit tests module), `crates/mesher/tests/mesher.rs`

**Interfaces:**
- Consumes: `Size::at`, `Size::min`; the existing `region` / `in_area` flood fill of `triangulate_capped`.
- Produces:
  - `pub fn triangulate(domain: &Domain, size: &Size) -> Result<TaggedMesh, MesherError>`, with the same signature. Its triangles are now refined to the size. The doc no longer mentions `adapt`.
  - `fn refine(cdt: &mut ConstrainedDelaunayTriangulation<Point2<f64>>, region: &mut Vec<usize>, in_area: &dyn Fn(usize) -> bool, size: &Size, limit: usize) -> Result<(), MesherError>`
  - `const MIN_ANGLE_DEG: f64 = 25.0;` and `const LONGEST: f64 = 1.0;` (the longest edge in units of the size at the centroid).

The refinement rules:
- **Queue.** Process a FIFO queue of area triangles in face-index order. New faces are pushed in `out_edges` order.
- **Bad triangle.** A triangle is bad if its longest edge exceeds `LONGEST * size.at(centroid)`, or its smallest angle is under `MIN_ANGLE_DEG`.
- **Candidate point.** The candidate is Üngör's off-centre on the bisector of the shortest edge, chosen so the new triangle on that edge has the angle `MIN_ANGLE_DEG` at the new point. Use the circumcentre instead when it is closer to the shortest edge's midpoint.
- **Locate.** Find the candidate with spade's `locate_with_hint`. Reject it if it is not strictly inside an inner face whose region is an area.
- **Encroachment.** Reject the candidate if it lies inside the diametral circle of a constraint sub-edge of the face it falls in, or of that face's neighbours across its edges. A point `p` lies strictly inside the diametral circle of the sub-edge `ab` when `(a - p) . (b - p) < 0`. A rejected triangle stays as it is and is left to `improve`.
- **Region of new faces.** Every face that a successful insertion creates takes the region of the located face. This holds because no constraint is ever split, so the cavity stays inside one region.
- **Limit.** Keep today's vertex limit: the count of equilateral triangles of `LONGEST` times the smallest size over the areas, times 4 for the angle criterion. Exceeding it is the existing `Triangulation` error.

- [ ] **Step 1: Write the failing tests**
  - In `tests/mesher.rs`, `refined_triangles_resolve_the_size`: for `fixture()`, `triangulate` alone gives every area triangle a longest edge of at most `1.0 * size.at(centroid)`, except triangles that have a constraint edge longer than that. It is red today, because the background refinement stops at 2.0.
  - `sharp_corner_terminates`: an area with one corner of 10 deg (a thin wedge 200 um long, size 10 um) triangulates without error. The smallest angle of the result is at least `10.0 * 0.99` deg, and the mesh hash is the same for two runs.
  - `concave_notch_keeps_the_areas`: a square of 200 um with a rectangular notch 5 um wide and 100 um deep, size 20 um. The total area of the triangles equals the polygon area within `1e-9` relative, and no vertex lies outside the polygon (exact orientation against every ring segment).
  - `tiny_island_is_meshed`: a 4 um square island area inside a 400 um square, size 20 um. Both area tags have triangles, and the island's triangle area equals 16 um² within `1e-12` relative.
  - In the unit tests module, keep `background_refinement_limit_is_an_error` under the new name `refinement_limit_is_an_error`.
- [ ] **Step 2: Run** `cargo nextest run -p mesher -E 'test(refined_triangles_resolve_the_size)'` on hu-gpu. Expected: FAIL. The others may pass already. Note which.
- [ ] **Step 3: Implement** `refine` and wire it in place of `refine_background`.
- [ ] **Step 4: Run** `cargo nextest run -p mesher --no-fail-fast` on hu-gpu.
  - Expected: the new tests pass.
  - Tests that go through `generate` (still with Mmg) may change hashes (`fixture_mesh_is_stable`). Leave the hash red here and re-pin it in Task 3; say so in the report.
  - Every other test passes.
- [ ] **Step 5: Commit** `feat(mesher): size-driven Delaunay refinement with off-centres in triangulate`

### Task 2: Edge splits and collapses in `improve`

**Files:**
- Modify: `crates/mesher/src/improve.rs`
- Test: `crates/mesher/src/improve.rs` (new unit tests module)

**Interfaces:**
- Consumes: Task 1's refined `TaggedMesh`; the existing `Work`, `triangle_score`, `edge_score`, `smooth`, `collapse`, `flip`.
- Produces:
  - `pub(crate) fn improve(mesh: &mut TaggedMesh, size: &Size)`, with the same signature.
  - `const LONG: f64 = std::f64::consts::SQRT_2;` and `const SHORT: f64 = std::f64::consts::FRAC_1_SQRT_2;` (edge length over the size at its midpoint).
  - `const ROUNDS: usize = 8;`

The schedule of `improve`:
- **One round** runs three passes:
  1. a split pass over the free edges in ascending `(min, max)` vertex order. Each edge longer than `LONG` is split at its midpoint, and the new vertex is free;
  2. a collapse pass over the free vertices in index order. A vertex with an incident edge shorter than `SHORT` is collapsed onto the far end of its shortest such edge. Reuse `collapse`'s validity checks: orientation and area tag.
  3. today's quality pass (smoothing, collapse and flip around elements below `GOOD`).
- **Stopping.** Rounds repeat until one changes nothing, at most `ROUNDS` times.
- **Acceptance.** Every operation follows the acceptance rule of the Global Constraints. The new worst score must be at least the old worst score, or at least 1.0.
- **Frozen parts.** Frozen vertices and edges follow today's rule. A free edge between two frozen vertices may be split.
- **Module doc.** Rewrite it. It describes our own refinement, not Mmg.

- [ ] **Step 1: Write the failing tests** in the unit tests module, on hand-built `TaggedMesh`es:
  - `long_free_edge_is_split`: two triangles sharing a free diagonal of length 3 with size 1 (the outer edges frozen as one tagged boundary). After `improve`, no free edge is longer than `LONG`, and the boundary edges are unchanged.
  - `short_free_edge_is_collapsed`: a free interior vertex 0.1 from a neighbour, size 1. After `improve`, the vertex count drops, and no free edge is shorter than `SHORT` unless both ends are frozen.
  - `frozen_edges_are_never_split`: a boundary edge of length 3 with size 1 stays one edge.
  - `improve_settles`: on the Task 1 triangulation of `fixture()`-like input built in the test, two `improve` runs on clones give identical vertices and triangles. The worst score after `improve` is never below the worst score before it.
- [ ] **Step 2: Run** `cargo nextest run -p mesher -E 'test(/improve::/)'` on hu-gpu. Expected: FAIL for split and collapse.
- [ ] **Step 3: Implement** the passes and the round loop.
- [ ] **Step 4: Run** `cargo nextest run -p mesher --no-fail-fast` on hu-gpu. Expected: the new tests pass, and no test is red except the fixture hash parked in Task 1.
- [ ] **Step 5: Commit** `feat(mesher): length-driven edge splits and collapses in improve`

### Task 3: `generate` without Mmg, measured against Mmg (the gate)

**Files:**
- Modify:
  - `crates/mesher/src/lib.rs`: `generate` and its doc, the crate doc;
  - `crates/mesh/src/lib.rs` (the two `mesher::generate` calls, near lines 657 and 952);
  - `crates/mesher/tests/mesher.rs`: calls, `scale`, `FIXTURE_HASH`;
  - `crates/mesher/tests/lobules.rs`: calls;
  - `crates/mesher/src/mmg.rs`: the test near line 859 that calls `crate::adapt`.
- Create: `crates/mesher/examples/mesh2d_compare.rs`, `docs/results/2026-12-13-own-mesher-2d.md`

**Interfaces:**
- Consumes: Task 1's `triangulate`, Task 2's `improve`.
- Produces:
  - `pub fn generate(domain: &Domain, size: &Size) -> Result<(TaggedMesh, Quality), MesherError>`, defined as `triangulate`, then `improve`, then `quality`. It takes no `Petsc` and needs no `Petsc::init`.
  - `adapt` stays public in this task only, for the comparison. Task 4 removes it.
  - `mesh2d_compare`, run as `cargo run --release -p mesher --example mesh2d_compare -- <scene.json>...`. For each 2D scene it builds the domain and the size field the way `crates/mesh` does (reuse its path, do not copy it). It prints one JSON line per mesher (`"own"`: `generate`; `"mmg"`: `triangulate` + `adapt` + `improve` + `quality`) with `{"scene", "mesher", "vertices", "triangles", "min_angle_deg", "min_sicn", "mean_sicn", "edge_ratio", "seconds"}`. `seconds` is the median of 5 runs.

- [ ] **Step 1: Change** `generate` and move every caller, with no shim.
- [ ] **Step 2: Run** `cargo nextest run -p mesher -p mesh --no-fail-fast` on hu-gpu.
  - Expected: every bound test passes unchanged. This includes `quality_bound`, `steep_size_field_is_meshed`, `narrow_neck_is_resolved`, `pixel_steps_are_resolved` and `lobule_meshes`.
  - Re-pin `FIXTURE_HASH` from the failure message.
  - A failing bound is the stop condition below. Never loosen a bound.
- [ ] **Step 3: Run** the heavy sweeps and the real slide fields on hu-gpu:
  - `cargo nextest run --release -p mesher --run-ignored all -E 'test(/quality_sweep/) | test(scale)'`;
  - `cargo nextest run -p voxstrata -E 'test(slide_field_examples_mesh)'`.
  Expected: all pass. `scale` keeps 50k to 200k vertices and its bounds.
- [ ] **Step 4: Measure** on hu-gpu with `mesh2d_compare` on these scenes:
  - `testdata/studies/lobules/scene.json`;
  - `testdata/studies/lobules/ring1.scene.json`;
  - `testdata/studies/lobule_toy/scene.json`;
  - the three `testdata/studies/slide_fields/*/scene.json`;
  - every other 2D polygons or lobules scene under `testdata/studies`.
- [ ] **Step 5: Measure the FEM spread** on the 2D `testdata/studies/lobules/spt_flow.study.json`, cut to 600 s:
  - Run it with Mmg at the shipped sizes, with Mmg at every size times 1.25, and with our mesher at the shipped sizes. Mmg runs from the `main` build in a separate checkout on hu-gpu.
  - For each total of the run summary, the difference between ours and Mmg at the shipped sizes must be within the reference spread of that total. Totals whose spread is near zero get 0.5 percentage points on top.
- [ ] **Step 6: Write** `docs/results/2026-12-13-own-mesher-2d.md`. It records the machine, the commit, the per-scene table (both meshers and every column), the FEM spread table, and the verdict.
  - **Gate:**
    - every bound test of Steps 2 and 3 passes;
    - ours is faster than Mmg on every scene;
    - every FEM total is within its spread.
  - The element counts against Mmg inform; they do not gate.
- [ ] **Step 7: Run** `remote-check.sh /datam2/worktrees/voxstrata-mesher --fast`. Expected: status 0. Re-pin any other test that pins 2D mesh counts or hashes in its own file, with one line in the report for each.
- [ ] **Step 8: Commit**
  - `feat(mesher)!: generate meshes 2D domains with our own refinement, no Mmg`;
  - `docs(results): our 2D mesher against Mmg`.
- **Stop condition:** if the gate fails, commit everything with the verdict "fails" and the failing rows. Report DONE_WITH_CONCERNS and do not start Task 4.

### Task 3b: Mmg's density and shape (added after Task 3)

Added 2026-12-13. Task 3 passed the gate, but our meshes have 20 to 27 % more vertices than `main`'s `generate` (Mmg), and a mean SICN of 0.85 against 0.94 to 0.96. Every 2D run would pay for those extra elements in solve time.

**Files:**
- Modify: `crates/mesher/src/improve.rs`, its unit tests, `crates/mesher/tests/mesher.rs` (`FIXTURE_HASH`), `docs/results/2026-12-13-own-mesher-2d.md`.

**Interfaces:**
- Consumes: Task 3's `generate`, `mesh2d_compare`, and the `main` timing example on hu-gpu.
- Produces: the same `improve(mesh, size)` and `generate(domain, size)`.

**Targets, on every 2D scene of the results doc:**
- vertices at most 1.05 times `main`'s `generate`;
- mean SICN at least 0.92.

Everything else stays as it is:
- every bound test passes unchanged;
- ours stays faster than `main`'s `generate` on every scene;
- every FEM total stays within its spread under Task 3's rule;
- the thresholds `LONG`, `SHORT` and the acceptance rule are kept.

**Levers, in the order to try:**
1. **Collapse order.** The collapse pass takes the shortest edges first instead of by vertex index. Sort the free edges under `SHORT` by length over the size (`total_cmp`), then by `(min, max)` vertex id.
2. **Smoothing every free vertex.** A smoothing pass moves each free vertex in index order, for example towards the size-weighted centroid of its neighbours, or to an ODT-style position. It is accepted under the acceptance rule.
3. **Quality flips everywhere.** A flip pass over all free edges flips an edge if that raises the worse of its two triangles' scores.

**Each round** runs split, collapse, flip, smooth, then the quality pass, at most `ROUNDS` times.

- [ ] **Step 1: Write the failing test** `fixture_density_matches_mmg` in `tests/mesher.rs`. For `fixture()`, `generate` gives at most `1.05 * N` vertices and a mean SICN of at least 0.92, with `N` the vertex count of `main`'s `generate` on the same fixture, pinned as a constant from a hu-gpu run and noted as such. It is red today.
- [ ] **Step 2: Implement** the levers in order, measuring after each one. Stop at the first lever set that meets the targets on every scene.
- [ ] **Step 3: Run** the bound tests, the heavy sweeps and `scale`, `slide_field_examples_mesh`, and the fast check. Expected: all pass. Re-pin `FIXTURE_HASH`.
- [ ] **Step 4: Re-measure** with `mesh2d_compare` against `main`'s `generate`, and repeat the FEM spread runs. Update the results doc: add the new rows as the final mesher, and keep the Task 3 rows as "before".
- [ ] **Step 5: Commit**
  - `perf(mesher): mesh density and shape of Mmg in improve`;
  - `docs(results): the 2D mesher at Mmg's density`.
- **Stop condition:** if no lever set meets both targets, commit the best one that keeps every gate. Report its numbers as DONE_WITH_CONCERNS, and the controller rules.

### Task 4: Mmg leaves 2D and PETSc's build

**Files:**
- Delete:
  - `crates/mesher/src/adapt.rs`;
  - `crates/petsc/src/metric.rs` and `crates/petsc/tests/metric.rs` (first confirm with `rg MetricOptions` that only `adapt.rs` uses them);
  - `scripts/deps/patches/petsc-0001-mmg-ptscotch-optional.patch`.
- Modify:
  - `crates/mesher/src/lib.rs` (`mod adapt`, `pub use adapt::adapt`, the docs);
  - `crates/mesher/Cargo.toml`: the description, "Tagged polygons to a graded triangle mesh (our own Delaunay refinement) and tetrahedra (Mmg)";
  - `crates/petsc/src/lib.rs` (`mod metric`, `MetricOptions`);
  - `crates/mesher/examples/mesh2d_compare.rs`: drop the `"mmg"` line and keep `"own"`, so it stays a 2D report;
  - `scripts/deps/build-native.sh`, `build-cuda.sh` and `build-wasi.sh`: drop `--with-mmg-dir` from PETSc's configure, and drop the `PETSC_HAVE_MMG` checks. In their place, check that `petscconf.h` has no `PETSC_HAVE_MMG`.
    - Mmg itself is still built for `mmg-sys` (`build_mmg`, the wasi link line `-lmmg`).
    - `build-cuda.sh` still copies the Mmg headers for the 3D bindings.
  - `scripts/deps/patches/README.md` (the patch's rows and section);
  - `docs/methods/meshing.md`, `docs/licenses.md` and any doc that says Mmg meshes 2D (`rg -n "Mmg" docs crates/mesher crates/mesh -g '*.md' -g '*.rs'`).
- Keep: `crates/mmg-sys`, `mmg.rs`, Mmg in `versions.env`, `fetch.sh` and `lib.sh`, and the Mmg notice entry. Phase 5 removes them.

**Interfaces:**
- Consumes: Task 3's `generate(domain, size)`.
- Produces: a PETSc without Mmg in native, CUDA and wasi builds. `mesher` exports no `adapt`, and `petsc` exports no `MetricOptions`.

- [ ] **Step 1: Delete and edit** as listed.
- [ ] **Step 2: Rebuild** the native dependencies in the remote check tree on hu-gpu with `scripts/deps/build-native.sh`. Use the tree's own `deps/`, never another tree's. Expected: the new check passes, and `grep PETSC_HAVE_MMG deps/install/*/include/petscconf.h` finds nothing.
- [ ] **Step 3: Run** `remote-check.sh /datam2/worktrees/voxstrata-mesher --fast`. Expected: status 0.
- [ ] **Step 4: Rebuild** the wasi dependencies and the wasm package on hu-gpu: `scripts/deps/build-wasi.sh`, then `scripts/wasm/build.sh`, then `npm test --prefix wasm/js` with Node 24 (`~/slidesim-work/deps-check/opt/node/bin` first on PATH). Also run the wasm host test of the 3D lobule (`wasm/host/tests/lobule3d.rs`, as `scripts/check.sh` runs it). Expected: build exit 0, the wasm/js tests pass, and the 3D lobule test passes.
- [ ] **Step 5: Check** that `rg -n "adapt\(|MetricOptions|with-mmg-dir|PETSC_HAVE_MMG 1" --type rust --type sh` finds nothing except the new absence check.
- [ ] **Step 6: Commit** `build(deps)!: PETSc without Mmg; the 2D metric adaptation leaves the mesher`

**Ordering note:** the partitioner branch (`feat/own-partitioner`) also edits these build scripts and the patch list, to remove PT-Scotch. Rebase this branch onto `main` before Task 4 if that PR has merged by then, and resolve the scripts to "neither PT-Scotch nor Mmg in PETSc".
