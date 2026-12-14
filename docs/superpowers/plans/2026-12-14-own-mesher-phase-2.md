# Own mesher, phase 2: the 3D stuffing core - Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `mesher::stuff_volume` meshes the 3D lobule and vessel domains with isosurface stuffing (no Mmg), selectable per scene and by environment variable, with Mmg still the default.

**Architecture:**
- The spike's `stuffing.rs` (branch `spike/isosurface-stuffing`) becomes a module `crates/mesher/src/stuffing/` of focused files. It keeps the spike's algorithm:
  - a uniform BCC lattice with exact plane layers;
  - sequential labelled passes in Mmg's cut order;
  - stencils rebuilt from faces with exact `robust::orient3d`;
  - crease pinning and projection;
  - absorption of near cuts;
  - Steiner points as the last resort.
- Cut points are exact for planes. For level sets they come from the Illinois method instead of 45 bisection steps.
- `generate_volume` dispatches on a `VolumeMesher` carried by the domain. The scene's `mesher` field and `VOXSTRATA_MESHER` select it, and the run summary records which one ran.

**Tech Stack:** Rust; `robust` (exact predicates); the existing `mesher`, `mesh`, `contracts`, `vessels` and `lobules` crates.

**Spec:** `docs/superpowers/specs/2026-12-13-own-mesher-design.md` (section "Phase 2: the 3D stuffing core", plus "Goals", "Anti-goals", "Sizes and accuracy" and "Across all phases").

**Sources:**
- the spike: `git show spike/isosurface-stuffing:crates/mesher/src/stuffing.rs`, and `crates/mesher/tests/stuffing_spike.rs` on the same branch;
- its report: `/datam2/workspaces/slidesim-liver-scale/stuffing-spike.md`.

## Global Constraints

- Same input, same mesh bit for bit on one target. Also the same in the native and the browser build: no `f64` transcendental from the platform's libm in any decision or coordinate of the stuffing path. Use the pure-Rust `libm` crate already in the workspace, or sqrt-only arithmetic. No hash-map or hash-set iteration, no randomness, every order by index or a total order.
- `VolumeDomain` in, `TetMesh` out, with the tags of today. `tag_faces` is unchanged with its tolerances and crease allowance; a face that no surface claims stays an error (`UntaggedFace`).
- Mmg stays the default (`VolumeMesher::Mmg`) in this phase. Nothing changes for a scene that does not ask for the other mesher.
- The scene field is `mesher`, with the values `"mmg"` and `"own"`. The environment variable is `VOXSTRATA_MESHER=own|mmg` and overrides the scene. The run summary records the mesher that ran as `mmg` or `voxstrata-stuffing`.
- The one-pass paper variant is not shipped. The spike's experiments `snap_creases`, `smooth` and `loose_tags` are not carried over.
- No backwards compatibility paths. Schemas are regenerated with `cargo run -p contracts --example write-schemas`, never hand-edited.
- Tests run on hu-gpu: `/datam2/workspaces/slidesim-remote/remote-check.sh <worktree> --fast` per task, and without `--fast` before the PR. Nothing heavy runs on the workstation.
- Plain English in docs, comments and commits. Never the em dash character. No agent attribution anywhere. Use conventional commits.

## Review Focus

1. **Jittered lobules in the browser build.** The heavy edge spec (rings 1, jitter 0.25, seed 1, height 40) fails in Mmg with musl's `sin`/`cos`. Stuffing must mesh it, or refuse it with a `LobuleError`, in the native and in the wasm build alike. Test: `stuffing_meshes_the_edge_specs_in_wasm` (Task 3).
2. **A cut very close to a lattice vertex or exactly through it.** It is absorbed, or warped, and never makes an inverted or zero-volume tetrahedron. Test: `cut_through_a_lattice_vertex` (Task 1).
3. **Planes exactly on lattice layers and level sets crossing a plane.** These form the crease between the top or bottom and the tubes. Tags stay strict. Test: `straight_lobule_is_a_prism` run with stuffing (Task 3).
4. **The `mesher` field in a 2D scene.** `"own"` is accepted, since 2D is always our own. `"mmg"` in 2D is refused with a message, not ignored. Test: `mmg_in_a_2d_scene_is_refused` (Task 2).
5. **The Illinois cut point against bisection.** For every cut edge of the lobule, the cut point is within 1e-13 of the edge length of the bisection's, and the tags and the mesh hash are unchanged. Test: `illinois_matches_bisection` (Task 1).

---

### Task 1: The stuffing module

**Files:**
- Create: `crates/mesher/src/stuffing/`, holding:
  - `mod.rs`: `stuff_volume`, `StuffOptions`, `StuffReport` and the pass driver;
  - `lattice.rs`: the BCC lattice;
  - `cut.rs`: cut points, exact for planes and Illinois for level sets;
  - `pass.rs`: one labelled pass, warping;
  - `stencil.rs`: polytopes from faces, Steiner fallback;
  - `crease.rs`: surface sets, projection, absorption.
- Modify:
  - `crates/mesher/src/lib.rs` (`mod stuffing; pub use stuffing::{StuffOptions, StuffReport, stuff_volume};`);
  - `crates/mesher/src/tetra.rs` (`dihedral_angles` becomes `pub(crate)`);
  - `crates/mesher/src/volume.rs` (`tag_faces` becomes `pub(crate)`).
- Test: `crates/mesher/src/stuffing/tests.rs` (unit), `crates/mesher/tests/stuffing.rs`.

**Interfaces:**
- Produces:
  - `pub fn stuff_volume(domain: &VolumeDomain, options: &StuffOptions, log: &mut dyn FnMut(&str)) -> Result<(TetMesh, TetQuality, StuffReport), MesherError>`;
  - `StuffOptions::new(h_um: f64)`;
  - `StuffOptions::for_domain(domain: &VolumeDomain) -> StuffOptions`, the lattice spacing that meets the domain's surface accuracy. Use the spike's rule for `h` from `hausdorff_um` and the size field, and document it. Phase 4 replaces this with grading.

- [ ] **Step 1: Port** the spike's algorithm into the files above, without the experiments and the one-pass mode. Each file gets a module doc describing its part of the algorithm and citing Labelle and Shewchuk 2007 where it applies.
- [ ] **Step 2: Cut points.**
  - A plane's cut point comes from the signed distances of the two edge ends, closed form.
  - A level set's comes from the Illinois method to `1e-13` of the edge length, with at most 60 evaluations. If it reaches 60, it takes the bisection result, and that path is counted in `StuffReport`.
- [ ] **Step 3: Write the tests:**
  - `illinois_matches_bisection`: per cut edge of the lobule at h = 20, the cut point is within `1e-13` of the edge length of the bisection's, and both give the same mesh hash.
  - `cut_through_a_lattice_vertex`: a plane through lattice vertices, and a sphere tangent to a lattice edge. Assert that every tetrahedron has positive volume (exact `orient3d`) and that the tags are strict.
  - `stuffing_is_deterministic`: two runs give the same hash.
  - `stuffing_tags_the_lobule`: tags and pieces on `lobule` (rings 0) and on the cylinder of `tests/volume.rs`.
  - `uses_no_platform_transcendental`: a source scan of `crates/mesher/src/stuffing/` that refuses `.sin(`, `.cos(`, `.atan2(`, `.tan(`, `.exp(`, `.ln(`, `.powf(` and `.hypot(`.
- [ ] **Step 4: Run** `cargo nextest run -p mesher` on hu-gpu, then the fast check. Expected: all pass.
- [ ] **Step 5: Commit** `feat(mesher): isosurface stuffing for volume domains`.

### Task 2: The switch

**Files:**
- Modify:
  - `crates/mesher/src/volume.rs`: `VolumeMesher`, the field `mesher` on `VolumeDomain`, and `generate_volume` dispatching on it;
  - `crates/contracts/src/scene.rs`: `mesher` on `LobuleSpec` and `VesselSpec`, `#[serde(default)]`;
  - `crates/contracts/src/summary.rs` and `run.rs`: a `MeshSummary { mesher: String }` beside `partition`;
  - `crates/mesh/src/lib.rs`: read the scene field, apply the environment override, record the mesher;
  - `crates/vessels/src/domain.rs`: the domain carries the mesher;
  - `wasm/js/voxstrata.d.ts`; the schemas (regenerated); `docs/usage.md`, `docs/contracts.md`, `docs/methods/meshing.md`.
- Test: `crates/contracts` tests, `crates/mesh/tests`, `crates/voxstrata/tests/cli.rs`.

**Interfaces:**
- Produces:
  - `pub enum VolumeMesher { Mmg, Stuffing }` (default `Mmg`);
  - the contracts enum `MesherKind { Mmg, Own }`, serialized as `"mmg"` and `"own"`;
  - `generate_volume(domain, log)`, with the same signature, dispatching on `domain.mesher`;
  - `Summary.mesh: MeshSummary`, recorded for every run. In 2D the mesher is always `voxstrata-delaunay`.

- [ ] **Step 1: Write the failing tests:**
  - `scene_mesher_field_round_trips`;
  - `mmg_in_a_2d_scene_is_refused`, with a message that names the field;
  - `environment_overrides_the_scene_mesher`;
  - `summary_records_the_mesher`, which runs the 3D lobule quick study with `VOXSTRATA_MESHER=own` and finds `"voxstrata-stuffing"`, and without it finds `"mmg"`.
- [ ] **Step 2: Implement.** Regenerate the schemas.
- [ ] **Step 3: Run** the contracts, mesh and voxstrata tests on hu-gpu, then the fast check.
- [ ] **Step 4: Commit** `feat(mesh): choose the volume mesher per scene, record it in the summary`.

### Task 3: The phase 2 gate

**Files:**
- Modify: `crates/mesher/tests/volume.rs`, `wasm/host/tests/lobule3d.rs`.
- Create: `crates/mesher/examples/mesh3d_compare.rs`, `docs/results/2026-12-14-own-mesher-3d-core.md`.

- [ ] **Step 1: Run every tag, crease and determinism test of `tests/volume.rs` with both meshers.** These are:
  - `straight_tube_walls_are_the_cylinder`, `straight_lobule_is_a_prism`, `tube_faces_near_the_border_are_the_tubes`;
  - `a_crease_between_two_walls_is_tagged_within_the_crease_tolerance`;
  - `mesh_is_deterministic`, `domain_of_two_pieces_is_an_error`;
  - `ring_1_faces_are_tagged_and_connected`;
  - `edge_specs_mesh_or_refuse_at_height_40` and `..._at_height_20`.
  
  Parametrize them over `VolumeMesher` with one helper, not copies. Tests that are about Mmg itself stay Mmg-only, and their names say so. Quality is not asserted for stuffing.
- [ ] **Step 2: Add the wasm test** `stuffing_meshes_the_edge_specs_in_wasm` in `wasm/host/tests/lobule3d.rs`. The wasm build meshes the heavy edge spec (rings 1, jitter 0.25, seeds 0 to 4, height 40) and the rings 0 lobule with stuffing. Assert that it meshes or refuses like the native build, and that the vertices and tetrahedra are bit for bit the native ones where the jittered vein positions agree. The jitter still uses the platform's `sin`/`cos` until phase 5; say so in the test.
- [ ] **Step 3: Measure** with `mesh3d_compare` (stuffing and Mmg) on `tiny`, `lobule` and `lobules7`, at the h of `StuffOptions::for_domain`. Record vertices, tetrahedra, min and max dihedral, the dihedral histogram, the face error against `hausdorff_um`, the volume and the time (median of 3, standalone processes, alternating). Write the results doc with the machine, the commit and the tables. Quality and counts inform in this phase; tags, crease, determinism and the wasm test gate it.
- [ ] **Step 4: Run** the full check on hu-gpu (without `--fast`). Expected: status 0.
- [ ] **Step 5: Commit**
  - `test(mesher): the volume tests on both meshers, stuffing in the browser build`;
  - `docs(results): the 3D stuffing core against Mmg`.
