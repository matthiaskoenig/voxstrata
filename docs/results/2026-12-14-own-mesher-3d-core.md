# Our 3D stuffing core against Mmg

Status: 2026-12-14, voxstrata branch `feat/own-mesher-3d`, phase 2 of the own mesher (the 3D
stuffing core), task 3, the gate of the phase. `mesher::generate_volume` meshes a 3D domain with
Mmg (the default) or with our own isosurface stuffing (`"mesher": "own"`, `stuff_volume` at the
spacing of `StuffOptions::for_domain`). This page measures the stuffing against Mmg on the 3D
lobule scenes. Every number on this page is of commit `3d4e9d16` (the meshes, the times, the
tests and the browser build).

An earlier measurement of this page, at commit `99395c24`, came before the final review's fix of
the stuffing's labels (`3ac331ca`, narrowed to the boundary faces in `3d4e9d16`): a face which
the warping puts on a surface, in a tetrahedron kept whole, now carries the bit of that surface,
so that a later pass keeps its vertices on it (`a_face_warped_onto_the_surface_carries_the_pass_label`
of `crates/mesher/src/stuffing/tests.rs`; without it a cylinder cut by the plane `x = 27` left a
vertex 1.18 um off the cylinder, an untagged face). Against that measurement, `tiny` and the
fixture hash of the prism are the same, and `lobule` and `lobules7` keep their counts and their
smallest and largest angles; their volumes grow by 9e-6 and 3e-6 of themselves, the face error
of `lobule` from 1.4302 to 1.4303 um, and some dozens of angles move between bins. Two edge specs
at 40 um gain tetrahedra (seed 2: 21, seed 4: 11), and the smallest angle of seed 2 falls from
5.28 to 3.73 degrees.

Measured on hu-gpu: AMD EPYC 7763, 2 x 64 cores, 2 TB, shared with other users, at a load
average of 4 to 29 (over a minute) against 256 logical CPUs during the comparison. The runs were
pinned to the CPUs 96-99 at `nice -n 10`, one mesher at a time. PETSc and Mmg 5.8.0 are this
branch's optimised build (`scripts/deps/build-native.sh opt`: `-O3 -march=native`, PETSc
without debugging), the example a release build.

Verdict: **the gate passes.** In this phase the tags, the creases, the determinism and the
browser build gate the stuffing; the quality, the counts and the time inform.

- **Tags, creases, pieces, determinism.** Every test of `crates/mesher/tests/volume.rs` about
  them runs on both meshers and passes on both, a face no surface claims included
  (`UntaggedFace`), except `mmg_an_untagged_face_reports_the_element_it_was_cut_in`, whose
  bound is the size of Mmg's elements (see [The tests](#the-tests)).
- **The browser build.** `stuffing_meshes_the_edge_specs_in_wasm`
  (`wasm/host/tests/lobule3d.rs`) meshes the heavy edge spec (rings 1, jitter 0.25, height
  40 um, seeds 0 to 4) and the lobule with the stuffing in the browser build
  (`voxstrata-probe.wasm`, `voxstrata.wasm` with the test exports). Every one meshes
  in both builds with the same counts. Where the vessel axes are the same bit for bit (seeds 0
  and 2 and the lobule), the mesh and its quality are the native ones bit for bit.
- **Time.** The stuffing takes 1/11 of Mmg's time on `lobule`, 1/10 on `lobules7` and 1/95 on
  `tiny`.
- **Counts.** It makes 2.9 to 3.0 times Mmg's tetrahedra on `lobule` and `lobules7` (1.04 times
  on `tiny`), at a spacing which meets the face error bound on `tiny` and `lobule` but not on
  `lobules7`.
- **Quality.** Its smallest dihedral angle is 0.14 degrees (`lobule`) and 0.37 degrees
  (`lobules7`), against Mmg's 16.6 and 4.8. These slivers sit at the creases; on both scenes at
  most 2.1e-5 of the tetrahedra have an angle below 15 degrees. Phase 3 (3D improvement) is to
  remove them.

## Results

The spacing `h` of the stuffing is that of `StuffOptions::for_domain`: the smallest size of the
size field divided by `sqrt(2.3)` (the wall size 16 um on `tiny` gives 10 um, the largest
spacing at most 16 / sqrt(2.3) = 10.55 um which divides the height; the wall size 20 um on the
others gives 13.04 um). `hausdorff_um` is the bound Mmg's cut gets for the domain, the smallest
of its level sets'.

| Scene | Mesher | h (um) | Vertices | Tetrahedra | Min dihedral (deg) | Max dihedral (deg) | Share all >= 15 deg | Face error (um) | hausdorff_um (um) | Volume (um^3) | Time (s) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| tiny | stuffing | 10.00 | 1 380 | 3 791 | 9.99 | 146.0 | 0.99921 | 0.640 | 1.280 | 215 721 | 0.039 |
| tiny | Mmg | | 1 023 | 3 659 | 17.66 | 143.7 | 1.00000 | 1.582 | 1.280 | 217 086 | 3.69 |
| lobule | stuffing | 13.04 | 138 249 | 755 871 | 0.14 | 179.7 | 0.99998 | 1.430 | 1.667 | 1.35285e8 | 4.89 |
| lobule | Mmg | | 48 168 | 251 069 | 16.57 | 150.7 | 1.00000 | 1.916 | 1.667 | 1.35378e8 | 54.1 |
| lobules7 | stuffing | 13.04 | 938 832 | 5 289 404 | 0.37 | 179.3 | 0.99999 | 2.083 | 1.667 | 9.57680e8 | 34.6 |
| lobules7 | Mmg | | 339 558 | 1 810 594 | 4.80 | 161.3 | 1.00000 | 2.805 | 1.667 | 9.58534e8 | 346 |

The times are the median of 3 runs, each a process of its own, the meshers alternating:

| Scene | Stuffing, the 3 runs (s) | Mmg, the 3 runs (s) | Mmg / stuffing (medians) |
| --- | --- | --- | --- |
| tiny | 0.040, 0.039, 0.038 | 3.72, 3.69, 3.66 | 95 |
| lobule | 4.70, 4.89, 5.24 | 49.7, 54.1, 56.0 | 11.0 |
| lobules7 | 34.4, 35.2, 34.6 | 349, 346, 343 | 10.0 |

From run to run (the range over the largest of the 3), Mmg's times vary by 1.6 % (`tiny`),
11 % (`lobule`) and 1.6 % (`lobules7`) at this load; the stuffing's by 3.0 %, 10 % and 2.3 %.
The earlier measurement, at a load of 8 to 26 and before the fix, had 1/13 for both large
scenes (Mmg 67.5 and 460 s, the stuffing 5.32 and 35.6 s), with Mmg varying by up to 28 %.

What the stuffing reported (`StuffReport`):

| Scene | Lattice points | Refused warps | Steiner points | Unbracketed cuts | Accuracy met |
| --- | --- | --- | --- | --- | --- |
| tiny | 4 572 | 0 | 0 | 6 | yes |
| lobule | 256 471 | 3 | 1 | 0 | yes |
| lobules7 | 1 551 496 | 3 | 1 | 0 | **no** (2.08 um against 1.67 um) |

### The dihedral angles

The histograms of all dihedral angles, six per tetrahedron, in bins of 10 degrees (the last one
closed):

| Bin (deg) | tiny stuffing | tiny Mmg | lobule stuffing | lobule Mmg | lobules7 stuffing | lobules7 Mmg |
| --- | --- | --- | --- | --- | --- | --- |
| 0-10 | 4 | 0 | 15 | 0 | 54 | 5 |
| 10-20 | 38 | 1 | 710 | 7 | 2 808 | 54 |
| 20-30 | 124 | 272 | 9 444 | 899 | 36 760 | 5 690 |
| 30-40 | 224 | 1 551 | 14 352 | 27 025 | 56 742 | 191 601 |
| 40-50 | 2 146 | 2 885 | 34 754 | 156 731 | 175 586 | 1 125 638 |
| 50-60 | 3 891 | 3 460 | 1 595 917 | 296 369 | 12 088 165 | 2 137 386 |
| 60-70 | 6 457 | 3 491 | 1 312 978 | 322 957 | 8 547 897 | 2 329 620 |
| 70-80 | 481 | 3 091 | 47 964 | 272 562 | 184 585 | 1 968 378 |
| 80-90 | 576 | 2 640 | 503 759 | 197 262 | 3 063 006 | 1 432 804 |
| 90-100 | 8 259 | 1 958 | 977 101 | 128 208 | 7 429 599 | 926 786 |
| 100-110 | 284 | 1 377 | 21 273 | 70 463 | 81 771 | 505 141 |
| 110-120 | 114 | 807 | 9 590 | 27 354 | 40 894 | 195 331 |
| 120-130 | 100 | 339 | 5 592 | 5 877 | 19 783 | 40 602 |
| 130-140 | 44 | 79 | 1 361 | 664 | 6 985 | 4 302 |
| 140-150 | 4 | 3 | 374 | 35 | 1 699 | 210 |
| 150-160 | 0 | 0 | 37 | 1 | 79 | 14 |
| 160-170 | 0 | 0 | 3 | 0 | 5 | 2 |
| 170-180 | 0 | 0 | 2 | 0 | 6 | 0 |

The stuffing's angles cluster where the BCC lattice puts them (60 and 90 degrees); its tails
come from the warped and the cut tetrahedra at the walls and the creases.

## Findings

- **The face error bound is not met on `lobules7` at `for_domain`'s spacing.** The stuffing's
  face error is 2.08 um against `hausdorff_um` 1.67 um, with the same spacing (13.04 um) that
  meets it on `lobule` (1.43 um). `for_domain`'s rule `h <= s / sqrt(2.3)` comes from the
  spike's lobule; somewhere in the ring of `lobules7` the factor 2.3 between the face error and
  `h^2 / (8 r)` does not hold. Where is not measured here. `StuffReport::accuracy_met` says so,
  and the tagging log names it. Meeting the bound everywhere is what grading (phase 4) is for;
  it is not a gate in this phase.
- **Mmg does not meet the bound by this measure either.** Measured the same way (the largest
  `|f|` at the centroid and the edge midpoints of every boundary face), Mmg's face error is 1.15
  to 1.68 times `hausdorff_um` on all three scenes. Mmg's own Hausdorff parameter bounds its
  surface approximation in its own sense, not this pointwise measure. On every scene the
  stuffing's face error is smaller than Mmg's: 0.40, 0.75 and 0.74 times it.
- **Volume.** On `tiny` (no jitter, a prism whose volume is exact: 215 039.9 um^3) the
  stuffing is 0.32 % over and Mmg 0.95 % over. On `lobule` and `lobules7` the two differ by
  0.07 % and 0.09 %.
- **Slivers.** The smallest angles (0.14 and 0.37 degrees) and the largest (179.7 and 179.3)
  are crease slivers, as Task 1 found on the lobule. 15 and 54 dihedral angles lie below 10
  degrees, of 4.5 and 31.7 million. Phase 3's improvement is to remove them; it is gated there.
- **`tiny` takes Mmg 3.7 s** for 3 659 tetrahedra: most of it is Mmg's adaptation of the
  background box, which does not grow with the domain. The stuffing takes 0.039 s.

## The tests

`crates/mesher/tests/volume.rs` runs its tests of the tags, the creases, the pieces and the
determinism on both meshers: each is a function of the mesher, and the macro `on_both_meshers`
makes a module of it with the tests `mmg` and `stuffing`. Quality is asserted for Mmg only. The
tests about Mmg itself run on Mmg alone, their names starting with `mmg_`:
`mmg_bounds_which_cut_the_domain_are_an_error` (Mmg's background box),
`mmg_an_untagged_face_reports_the_element_it_was_cut_in` (Mmg's element sizes),
`mmg_lobule_3d_quality_heavy` and `mmg_cylinder_3d_quality_heavy` (Mmg's quality).

| Test | Mmg | Stuffing |
| --- | --- | --- |
| `straight_tube_walls_are_the_cylinder` | pass | pass |
| `straight_lobule_is_a_prism` (its hash: `FIXTURE_HASH_3D`, `FIXTURE_HASH_3D_STUFFING`) | pass | pass |
| `tube_faces_near_the_border_are_the_tubes` | pass | pass |
| `a_crease_between_two_walls_is_tagged_within_the_crease_tolerance` | pass | pass |
| `mesh_is_deterministic` | pass | pass |
| `domain_of_two_pieces_is_an_error` | pass | pass |
| `untagged_face_is_an_error` (the cylinder without the tube's surface, the prism without the central vein's) | pass | pass |
| `an_untagged_face_names_only_a_surface_whose_box_reaches_it` | pass | pass |
| `ring_1_faces_are_tagged_and_connected` (release) | pass, 34.6 s | pass, 2.2 s |
| `edge_specs_mesh_or_refuse_at_height_40` (release, seeds 0 to 3) | pass, all mesh | pass, all mesh |
| `edge_specs_mesh_or_refuse_at_height_20` (release, seeds 0 to 3) | pass, all mesh | pass, all mesh |

- **The crease.** Mmg's cut strays at the crease of two cylinders, so the chord tolerance alone
  leaves faces there untagged (the test asserts that error for Mmg). The stuffing pins or
  projects its vertices at a crease onto it, so the chord tolerance alone tags every face; the
  test asserts that for the stuffing. Both tag every face with an element of crease tolerance.
- **The edge specs.** No stuffing run ended in `InvalidMesh` or `UntaggedFace`, and none was
  refused: all 8 (two heights, seeds 0 to 3) mesh, in 2.1 to 4.4 s each against Mmg's 34 to
  58 s. The stuffing's smallest angle there is 3.73 to 7.46 degrees, Mmg's 1.60 to 15.1.
- **The browser build.** `stuffing_meshes_the_edge_specs_in_wasm` runs the stuffing in
  `voxstrata-probe.wasm` (the export `voxstrata_mesh_probe`, which meshes a scene as
  `voxstrata mesh` does) and natively (`voxstrata mesh`):

| Scene | Vertices | Tetrahedra | Vessel axes, wasm against native | Mesh and quality |
| --- | --- | --- | --- | --- |
| edge seed 0 | 140 866 | 706 479 | the same bit for bit | the same bit for bit |
| edge seed 1 | 141 035 | 707 678 | apart by up to 2.8e-14 um | the same counts |
| edge seed 2 | 139 232 | 698 348 | the same bit for bit | the same bit for bit |
| edge seed 3 | 136 668 | 685 473 | apart by up to 1.4e-14 um | the same counts |
| edge seed 4 | 137 769 | 690 909 | apart by up to 7.1e-15 um | the same counts |
| lobule | 138 249 | 755 871 | the same bit for bit | the same bit for bit |

The jitter of the vessels still takes the platform's `sin` and `cos` (glibc natively,
wasi-libc in the browser) until phase 5, so the axes of a jittered spec can differ in their
last bits; the test compares the meshes bit for bit only where the axes agree. Seed 1, which Mmg
cannot mesh with wasi-libc's values, meshes with the stuffing in both builds.

## Method

- **The comparison:** `cargo run --release -p mesher --example mesh3d_compare -- --runs 3
  testdata/studies/lobules3d/{tiny,lobule,lobules7}.scene.json`, with the optimised PETSc
  (`deps/install/native-opt`), under `taskset -c 96-99 nice -n 10`. For each scene the example
  builds the domain with `lobule_volume_domain`, as `voxstrata` does, and runs each mesher 3
  times, each run a process of its own, alternating (stuffing, Mmg, stuffing, Mmg, ...). The
  clock covers `StuffOptions::for_domain` and `stuff_volume` for the stuffing (what
  `generate_volume` runs for it) and `generate_volume` for Mmg, not the domain. It checks that
  the 3 meshes of a mesher are the same bit for bit, and that its own face error of the
  stuffing's mesh is the stuffing's `StuffReport::face_error_um`, bit for bit.
- **Face error:** the largest `|f|` at the centroid and the edge midpoints of every boundary
  face, `f` the smallest of the level sets and the distances to the planes (as the isosurface
  stuffing spike measured it), for both meshers. It is the value of the level set at points of
  the faces, not a Euclidean distance to the surface: the two agree only where the level set
  is a signed distance.
- **Angles:** the dihedral angles by `libm`'s `atan2`, as the mesher's quality measures them.
- **The tests:** the debug suite of `mesher` (`cargo nextest run -p mesher`) and the release
  sweeps (`--run-ignored only`) on hu-gpu; the host tests of the browser build after
  `scripts/wasm/build.sh`.
