# Our own mesher in place of Mmg (design)

## Intent

The finite-element engine meshes its domains with `crates/mesher`. Two steps of it call Mmg:

- **2D:** `generate` builds a constrained Delaunay triangulation (`spade`) with the boundary
  already split to the size field. It then remeshes the interior with Mmg through PETSc's
  `DMAdaptMetric` (`adapt.rs`), and `improve.rs` cleans up after Mmg.
- **3D:** `generate_volume` builds a background mesh of the box and adapts it to the size field.
  It then cuts the planes and each level set in turn and optimizes, all through Mmg
  (`mmg.rs`, `crates/mmg-sys`).

Mmg is LGPL-3.0 and statically linked into `voxstrata.wasm`. The release has to ship relinking
material for it (the sources asset of `release.yml`).

On 2026-12-13 the user decided to replace Mmg with our own code: 2D first, then 3D. Mmg stays
behind a switch until our 3D mesher passes the vessel scenes. The reasons:

- **Licence.** Without Mmg, PT-Scotch (replaced separately) and KLU (replaced in sbmlsim-core),
  voxstrata ships no copyleft code. The sources asset and the LGPL notices then go.
- **Speed and scale.** The isosurface stuffing spike (`spike/isosurface-stuffing`; report
  `/datam2/workspaces/slidesim-liver-scale/stuffing-spike.md`) meshed the 3D lobules 12 to 23
  times faster than Mmg. It is single-threaded today, and it can be parallelised by blocks.
  Mmg is single-threaded and caps the vessel sets (set 100 takes days to solve, set 1000 does
  not solve; meshing is part of that).
- **Control.** Our own code is deterministic by construction, debuggable, and the same in the
  native and the browser build.

## Goals

- **2D:** `generate` reaches today's quality bounds without Mmg, on every 2D domain that ships:
  the lobules, the polygons and the real slides. The bounds are those of `tests/mesher.rs` and
  `tests/lobules.rs`: a minimum angle of 20 deg, a minimum SICN of 0.4, and edge ratios of 0.4
  to 2.0 against the size field. After this phase PETSc is built without Mmg in every build
  (native, CUDA, wasi).
- **3D:** `generate_volume` meshes the lobule and vessel domains without Mmg, keeping every
  contract of today's path:
  - the same `VolumeDomain` input and the same `TetMesh` output with its tags;
  - strict face tagging (`tag_faces`) with the tolerances of today, crease allowance included;
  - the quality goal of `tests/volume.rs`: a minimum dihedral angle of at least 5 deg, with at
    least 99.9 % of the dihedral angles at 15 deg or more;
  - graded sizes that follow the size field (the vessel domain's wall size `0.5 r` growing to
    the interior size at `GRADING` 0.3);
  - the terminal and vessel reports of `crates/vessels`.
- **Deterministic:** the same input gives the same mesh bit for bit on one target, as today. It
  uses no hash-map iteration and no randomness, and its parallel parts merge deterministically.
- **Faster than Mmg** on every shipped scene, on one thread. Parallel meshing of blocks is a
  goal of the scale phase.
- **Mmg leaves the code:** `mmg.rs`, `adapt.rs`, `crates/mmg-sys`, the Mmg patches, the
  `--with-mmg-dir` flags, the Mmg hand entry of the notices, and the Mmg part of the sources
  asset. With nothing LGPL left, the sources asset itself goes.

## Non-goals

- Several volume materials, meaning a tagged interface inside a volume. No shipped domain has
  one. The face labels of the stuffing passes leave the way open (lattice cleaving, Bronson et
  al. 2012).
- Anisotropic metrics. The size fields are isotropic.
- Remeshing input meshes. A gmsh `.msh` scene is read as it is.
- Distributed meshing over MPI processes. Process 0 meshes; the partitioner distributes.

## Anti-goals

These would make the work a failure even if it ran:

- FEM results that move beyond the run-to-run spread of two Mmg meshes of neighbouring sizes.
- A mesher that is slower than Mmg on any shipped scene.
- Tagging that silently changes. A face that no surface claims stays an error, as today.
- A switch that lives on with no removal date: Mmg goes in the final phase.

## Approaches

1. **Our own Delaunay refinement in 2D, and isosurface stuffing in 3D with our own improvement
   and grading (chosen).**
   - 2D Delaunay refinement driven by a size field, on a frozen, pre-split boundary, is textbook
     (Ruppert, Shewchuk, Üngör).
   - The spike showed stuffing (Labelle and Shewchuk 2007) with sequential labelled passes in
     Mmg's cut order: it matches Mmg on tags, volume (0.05 %) and FEM outputs (within 1.3 %
     on the lobule), at 12 to 23 times its speed.
   - Its gaps are known and bounded: crease slivers, no grading, whole-box evaluation.
2. **fTetWild (MPL-2.0) through bindings.** It is robust envelope-based tetrahedralization,
   but slow, a large C++ dependency, and it remeshes surfaces we have as exact level sets.
   MPL is file-level copyleft, so the licence goal would only be half met. Rejected.
3. **3D Delaunay refinement in Rust** (TetGen's approach; TetGen and CGAL are AGPL and GPL, so
   only our own code is an option). It needs sliver exudation and protecting balls for sharp
   creases, which is more work and more risk than stuffing for domains defined by level sets.
   Rejected.

## Design

### Phase 1: 2D without Mmg (one PR)

- **Refinement.** `triangulate`'s centroid refinement (`refine_background`) becomes a
  size-driven Delaunay refinement to 1 times the size. It splits a triangle that is too large
  (longest edge over the size at its centroid) or too poor (smallest angle under 25 deg) by
  inserting its off-centre (Üngör), or its circumcentre where that is closer.
  - The boundary and the interfaces are final, because they are already split to the size.
  - An insertion that would encroach a constrained segment is rejected, not split. The triangle
    is then left to `improve`.
- **`improve.rs`** gains edge splits (edge over `sqrt(2)` times the size) and collapses (edge
  under `1/sqrt(2)` times the size). It keeps its rule: apply an operation only if the worst
  element of its star improves or stays within the bounds.
- **Mmg goes from 2D:** `adapt.rs`, `MetricOptions` and `adapt` leave the mesher.
  - PETSc is configured without `--with-mmg-dir` in `build-native.sh`, `build-cuda.sh` and
    `build-wasi.sh`.
  - The `PETSC_HAVE_MMG` checks go, and so does the PETSc patch `petsc-0001-mmg-ptscotch-optional`
    if it then patches nothing in use.
  - `crates/petsc`'s metric API and its tests (`tests/metric.rs`) go if nothing else uses them.
  - Mmg itself stays, built only for `mmg-sys` (3D).
- **Gate:** `tests/mesher.rs` and `tests/lobules.rs` pass with their bounds unchanged, and so do
  the quality sweeps on the real slides `m2_real_slide` and `m3_real_slide`. The PR also reports
  the element counts against Mmg's and the time.

### Phase 2: the 3D stuffing core (one PR)

- `mesher::stuff_volume` from the spike becomes production code:
  - a uniform BCC lattice with exact plane layers;
  - sequential labelled passes in Mmg's cut order;
  - stencils rebuilt from faces, with exact `robust::orient3d`;
  - crease pinning and projection;
  - absorption of near cuts;
  - Steiner points as the last resort.
- **The switch:** `generate_volume` takes the mesher from the domain options.
  - `VolumeMesher::Mmg` stays the default in this phase.
  - `VolumeMesher::Stuffing` is selectable per scene (a `mesher` field of the 3D scene,
    `"mmg"` or `"own"`) and by the environment variable `VOXSTRATA_MESHER=own|mmg` for
    comparisons.
  - The run record names the mesher used.
- Faster cut points: exact for planes, and Brent or Illinois iteration in place of 45 bisection
  steps for level sets.
- The one-pass paper variant is not shipped.
- **Gate:** the tag, crease and determinism tests of `tests/volume.rs` pass with stuffing on
  the lobule domains. Quality is not yet gated.

### Phase 3: 3D improvement (one PR)

- `improve3d.rs`, the 3D counterpart of `improve.rs`. It runs deterministically in index order,
  with frozen surfaces: a vertex on a surface moves only within that surface, and a crease
  vertex only along its crease.
- Operations:
  - edge collapse, also along creases when both ends are on the same crease;
  - 2-3, 3-2 and 4-4 flips;
  - quality-driven smoothing (the optimal position of the worst dihedral in the star).
- An operation is applied only if the worst element of its star improves.
- It runs on every stuffed mesh.
- **Gate:**
  - the dihedral goal (at least 5 deg minimum, at least 99.9 % at 15 deg or more) is asserted
    on `tiny` and `lobule` at the sizes of the shipped studies;
  - on `lobules7`, where Mmg itself misses the goal (4.80 deg), it is reported, and the minimum
    must be at least Mmg's on the same scene.

### Phase 4: grading (one PR)

- The size field drives the lattice: an octree of BCC cells, refined where the size field asks
  for it, with the paper's graded transition stencils (Section 5).
- The builder may instead stuff a uniform lattice near the walls and coarsen the interior with
  quality-preserving collapses, if that meets the gate with less code. The choice is recorded
  in the PR.
- **Gate:** on the lobule domains, with the face (chord) error at most Mmg's `hausd` for the same
  size field (see "Sizes and accuracy" below), the tetrahedron count is at most 1.2 times
  Mmg's, with the phase 3 quality goal. On vessel set 10, the size follows `wall_size(r)` and
  `GRADING`, and the face errors stay within the same bound.

### Phase 5: scale, vessels, and Mmg leaves (one PR)

- **Scale:**
  - a sparse, block-wise lattice that only touches cells near or inside the domain;
  - blocks meshed in parallel (rayon on native, one thread in wasm) and merged in block order,
    so the result does not depend on the thread count;
  - a test runs 1, 4 and 16 threads and compares hashes.
- **Vessels as the acceptance test:**
  - Vessel set 10 meshes with tags and reports as today. Its quality goal is reported, and its
    minimum dihedral angle is at least Mmg's on the same scene, which the PR measures (today
    only a positive angle is checked).
  - Vessel set 100 is a meshing benchmark, not a shipped scene. It is the scene of the
    December run on hu-hpc. It must mesh with tags and reports, faster than a fresh serial
    Mmg run of the same scene, and with a minimum dihedral angle at least Mmg's. Its FEM solve
    is not part of the gate.
  - FEM agreement is defined in "The FEM spread" below.
- **Removal:**
  - Stuffing becomes the only mesher.
  - These go: the switch, `VolumeMesher`, `mmg.rs` and `crates/mmg-sys`; Mmg in `versions.env`,
    `fetch.sh`, `lib.sh` and the build scripts; its patches; its notice hand entry; and the
    sources asset with its job in `release.yml`.
  - `docs/licenses.md` then says that the shipped artifacts carry no copyleft code.
- **Gate:** the full check passes with Mmg absent from the build; the vessel acceptance above;
  and `notices.sh --check` passes with no LGPL entry.

### Sizes and accuracy

- The size field keeps its meaning: the wanted edge length at a point.
- Our mesher must meet Mmg's surface accuracy, not only the tagging tolerance: the face (chord)
  error, measured as in the spike, is at most the `hausd` Mmg gets for the same domain
  (`VolumeDomain::hausdorff_um`). This is why grading (phase 4) is needed, not an optimisation.
- The lattice spacing is whatever meets that bound. The tetrahedron count and the time are
  compared at that accuracy.

### The FEM spread

- **The reference spread:** two Mmg meshes of the same scene, the shipped size field and the
  same with every size times 1.25.
- **Outputs:** each total of the run summary, separately: the total masses, the perfusion
  flows, and what the cells exchange and hold. The difference between our mesh and the shipped
  Mmg mesh must be within the reference spread of that output, plus 0.5 percentage points for
  outputs whose spread is near zero.
- **Scenes:**
  - phase 3 (lobule): `spt_flow`, cut to 600 s;
  - phase 5 (vessels): vessel set 10.
- The measured spreads and differences go in the PR table.

### The vessel domain may change

- `crates/vessels` may restructure its `VolumeDomain` to suit stuffing. For example, it may give
  each capsule or each joint its own labelled surface, so that the concave joints become labelled
  creases that the passes can pin.
- What must stay the same is the output: the tags and their names, and the terminal and vessel
  reports.
- The constants measured on Mmg (`LONGEST_EDGE`, `CREASE_OVER_SIZE`, `MAX_GRADING`, the plane
  tolerance `smallest / 100`) are measured again on our mesher in phase 5. The Mmg-only
  parameters (`hausdorff_um` as an Mmg input, `background_um`) go with Mmg. A refusal rule such
  as `MAX_GRADING` stays only if our mesher needs it.

### Across all phases

- **Same results on every target.** The browser build meshes with the same code (no Mmg in
  wasm after phase 5). The wasm node test of the 3D lobule (`wasm/host/tests/lobule3d.rs`)
  passes on each phase's default mesher.
- **Measurement in each PR:** a table against Mmg of vertices, elements, minimum and maximum
  angle, the angle histogram, face error, volume and time, on the scenes the phase touches.
  The tables go in `docs/results/`. The gates above decide; the other columns inform.
- **Tests on hu-gpu, long runs on hu-hpc,** as everywhere in the project.

## Calls made in writing this design (for the user to check)

- Accuracy: the face error is bounded by Mmg's `hausd`, not only by the tagging tolerance.
- Dihedral goal: asserted where Mmg meets it, and "no worse than Mmg" where Mmg misses it.
- The FEM spread definition above (sizes times 1.25, per output, plus 0.5 points).
- Vessel set 100 as a meshing benchmark only.
- The vessel domain may change its inputs, as long as its outputs stay the same.
- Several volume materials and anisotropic metrics are out of scope.

## Left to the builder

- Data structures: the lattice storage, the half-face or adjacency structure for 3D
  improvement, and the gain or priority queues.
- How the off-centre and encroachment tests are written, if they use exact predicates
  (`robust`).
- The flip and collapse validity checks, if they are exact and deterministic.
- Whether phase 4 uses the octree or the coarsening variant (see phase 4).
- How the spike's diagnostics are kept: as tests or a `--report` output, not as dead code.
- The order of work inside a phase.
