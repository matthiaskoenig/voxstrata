# Our 2D mesher against Mmg

Status: 2026-12-13, voxstrata branch `feat/own-mesher`, phase 1 of the own mesher, tasks 3 and
3b. `mesher::generate` now meshes a 2D domain with our own size-driven Delaunay refinement
(`triangulate`) and local improvement (`improve`), without Mmg. This page measures it against the
Mmg mesher that ships on `main`, before Mmg leaves the 2D mesher.

- **Task 3** (commits `f288f5ed` and `94eb6c63`) took Mmg out of `generate`. Its meshes passed
  every gate, but had 20 to 27 % more vertices than `main`'s and a mean SICN of 0.85. Its rows
  are kept below as "before".
- **Task 3b** (commit `49e4bb7d`, its module split `967920e5` and fix round `07ea4119`) brings
  them to Mmg's density and shape. The `improve` of task 3b collapses the shortest edges first,
  both ends to the midpoint where both are free, and smooths every free vertex. Its rows are the
  final mesher.

Measured on hu-gpu: AMD EPYC 7763, 2 x 64 cores, 2 TB, shared with other users. The load average
was between 1 and 33 during the runs (1 to 3 during the final speed run), against 256 logical
CPUs. Every measurement ran under `nice -n 10`, pinned to the CPUs 64-79 (meshing) or 64-71 (the
FEM runs). PETSc is the shared `native-check` build of `main`, with Mmg 5.8.0, for both meshers.

Verdict: **passes**, with the task 3b targets met on every scene.

- **Bounds.** Every bound test passes with its bounds unchanged:
  - `tests/mesher.rs` and `tests/lobules.rs`, with `quality_bound`,
    `steep_size_field_is_meshed`, `narrow_neck_is_resolved`, `pixel_steps_are_resolved` and
    `lobule_meshes`;
  - the heavy quality sweeps (rings 0 to 4, the radius limits) and `scale`;
  - `slide_field_examples_mesh` on the three real slide fields.
- **Speed.** Ours is faster than the shipped mesher, `main`'s `mesher::generate`, on every 2D
  scene: 0.61 to 0.94 times its time in the final run, 0.61 to 0.95 over three more alternating
  runs. End to end, `voxstrata mesh` is 2 to 7 % faster.
- **FEM.** All 16 totals of the run summary of the 2D lobule `spt_flow`, cut to 600 s, lie
  within the spread of two Mmg meshes of neighbouring sizes plus 0.5 percentage points. Two need
  the 0.5 points, by the call below: P at 600 s, as the field (0.243 % against a spread of
  0.143 %) and as what the cells hold (0.065 % against 0.064 %).
- **Density and shape (task 3b targets).**
  - Our meshes have 0.99 to 1.02 times `main`'s vertices (target: at most 1.05).
  - Their mean SICN is 0.94 to 0.95, against 0.94 to 0.96 for `main` (target: at least 0.92).
  - The smallest angle is 22.6 to 23.9 degrees and the smallest SICN 0.49 to 0.58.

## Calls in this measurement

- **The 0.5 points apply to every total.** The design's rule: "The difference between our mesh
  and the shipped Mmg mesh must be within the reference spread of that output, plus 0.5
  percentage points for outputs whose spread is near zero." Every spread here is at most 0.143 %.
  Against an allowance of 0.5 points, that counts as near zero, so the allowance applies to all
  rows.
  - Task 3's mesh needed it on two rows: P at 300 s, as the field and as what the cells hold.
  - The final mesh needs it on two rows: P at 600 s, as the field and as what the cells hold.
- **Ratios are of the rounded columns.** Every speed and vertex ratio in the tables is the
  quotient of the two numbers as they are printed beside it. The FEM percentages are not: they
  come from the unrounded totals of the run summaries.
- **The speed gate is against `main`'s `generate`.** The design's anti-goal is a mesher "slower
  than Mmg on any shipped scene", so the reference is the mesher that ships: `main`'s
  `mesher::generate`, which is its own boundary-only `triangulate`, then `adapt` (Mmg), then its
  own `improve`. The `mmg` line of `mesh2d_compare` informs only; see below.

## Method

### The meshers

| Name | What runs | Where |
| --- | --- | --- |
| ours | `mesher::generate`: `triangulate`, `improve`, the quality | this branch |
| main | `mesher::generate` of `main` (b548952e): its own `triangulate`, `adapt` (Mmg), its `improve`, the quality | a checkout of `main` |
| mmg line | this branch's `triangulate`, `adapt` (Mmg), this branch's `improve`, the quality | this branch, `mesh2d_compare` |

The meshers differ in their input and their improvement:

- Our `triangulate` refines to 1 times the size.
- `main`'s `triangulate` splits the boundary to the size and refines the background by centroids.
- The `mmg` line is not `main`'s mesher. It hands Mmg our refined `triangulate`, a much finer
  input than `main`'s, and then runs this branch's `improve`. So its meshes differ from
  `main`'s: on `lobules/scene.json` it gives 3003 vertices (3011 with task 3's `improve`), where
  `main` gives 3093. It shows what Mmg does with our input. It was kept for that reason, and
  left with `adapt` in b9c36dc9.

### The meshes and times

- **ours and the `mmg` line:** `cargo run --release -p mesher --example mesh2d_compare --
  <scene.json>...`.
  - It builds the domain and the size field of each scene with `mesh::plane_domain`, the
    function `voxstrata` meshes from.
  - It runs both meshers 5 times each, alternating, in one process.
  - It prints the median of the 5 times, and asserts that the 5 meshes of each are identical.
- **main:** a throwaway example in the checkout of `main`, not committed, kept on hu-gpu as
  `~/slidesim-work/mesher-fem/main_generate_tmp.rs`. It builds the domain and size field as
  `main`'s `mesh_serial` does and gives the median of 5 runs of `main`'s `mesher::generate`.
- **End to end:** `voxstrata mesh <scene> --out <dir>` with each build. This is the median of 5
  wall times, including PETSc's start, the quality and the files written.

The scenes are every 2D scene under `testdata/studies` with a `polygons` or `lobules` source:

- `lobules/scene.json` and `lobules/ring1.scene.json`;
- the three `slide_fields/*/scene.json`;
- `lobules3d/prism2d.scene.json`.

`lobule_toy/scene.json` is a gmsh mesh, which no mesher makes, so it is skipped. The other 2D
scenes (`cells_manufactured`, `cells_toy`, `channel`, `tissue_oxygen`) are gmsh meshes too.

### The FEM spread

The study is `testdata/studies/lobules/spt_flow.study.json`, the 2D lobule with perfusion and the
SPT cells. Its copies on hu-gpu (`~/slidesim-work/mesher-fem/studies/`) differ from it in:

- `time.end`: 600 s (with `time.outputs` 0, 300 and 600 s);
- the path of the cell model, made absolute.

The copy of the scene for the reference spread has every size times 1.25: `wall_um` 6.25 and
`interior_um` 25 in place of 5 and 20.

The runs, each on 8 processes with 1 thread (`mpiexec -n 8 voxstrata run ... --threads 1`):

| Run | Binary | Sizes | Mesh |
| --- | --- | --- | --- |
| Mmg shipped | `main` (b548952e), a separate checkout | 5 / 20 um | 3093 vertices, 5902 triangles |
| Mmg x1.25 | `main` (b548952e) | 6.25 / 25 um | 2400 vertices, 4559 triangles |
| ours, final | this branch | 5 / 20 um | 3145 vertices, 6006 triangles |
| ours, task 3 | this branch at `94eb6c63` | 5 / 20 um | 3857 vertices, 7430 triangles |

`main` differs from this branch's base only in version numbers and the viewer, so the runs differ
in their meshes alone. The two Mmg runs are those of task 3.

For each total of `summary.json` the tables give:

- the spread: |Mmg x1.25 - Mmg shipped| relative to Mmg shipped;
- our difference: |ours - Mmg shipped| relative to Mmg shipped.

A total passes if the difference is at most the spread plus 0.5 percentage points (see "Calls in
this measurement"). The totals are the masses of the fields, the perfusion flows through the
pressure tags, and what the cells exchange and hold, at every output time after 0.

## Speed

The final mesher:

| scene | ours (s) | main (s) | ours / main | mmg line (s) | end to end, ours (s) | end to end, main (s) | end to end, ours / main |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `lobules/scene.json` | 0.1542 | 0.2244 | 0.69 | 0.3665 | 1.1571 | 1.2342 | 0.94 |
| `lobules/ring1.scene.json` | 1.5535 | 1.7424 | 0.89 | 2.8487 | 3.2894 | 3.4608 | 0.95 |
| `slide_fields/000mg_m1/scene.json` | 0.1666 | 0.2381 | 0.70 | 0.3823 | 1.1770 | 1.2638 | 0.93 |
| `slide_fields/281mg_m1/scene.json` | 0.5603 | 0.6328 | 0.89 | 1.2291 | 1.8323 | 1.9188 | 0.95 |
| `slide_fields/500mg_m1/scene.json` | 0.8135 | 0.8672 | 0.94 | 1.6154 | 2.1763 | 2.2291 | 0.98 |
| `lobules3d/prism2d.scene.json` | 0.0268 | 0.0438 | 0.61 | 0.0745 | 0.9406 | 0.9662 | 0.97 |

Before (task 3):

| scene | ours (s) | main (s) | ours / main | mmg line (s) | end to end, ours (s) | end to end, main (s) |
| --- | --- | --- | --- | --- | --- | --- |
| `lobules/scene.json` | 0.158 | 0.234 | 0.68 | 0.419 | 1.196 | 1.354 |
| `lobules/ring1.scene.json` | 1.598 | 1.801 | 0.89 | 2.969 | 3.794 | 3.815 |
| `slide_fields/000mg_m1/scene.json` | 0.155 | 0.242 | 0.64 | 0.393 | 1.228 | 1.307 |
| `slide_fields/281mg_m1/scene.json` | 0.554 | 0.667 | 0.83 | 1.294 | 2.030 | 2.059 |
| `slide_fields/500mg_m1/scene.json` | 0.781 | 0.903 | 0.86 | 1.666 | 2.380 | 2.424 |
| `lobules3d/prism2d.scene.json` | 0.023 | 0.044 | 0.52 | 0.077 | 0.943 | 0.980 |

- **Ours is faster than `main` on every scene, in the mesher and end to end.**
  - The closest scene is `500mg_m1`, at 0.94. Three more alternating runs of both binaries
    (`main` first, load 1 to 3) gave 0.94 to 0.95 there, 0.88 to 0.90 on `ring1` and
    `281mg_m1`, and 0.61 to 0.71 on the others (ratios of the medians as measured).
- **End to end the margin is 2 to 7 %.** A fixed cost of about 0.9 s (PETSc's start, the
  files) dominates.
- **Where the time goes.** On `ring1`, our `triangulate` takes 0.37 s and gives 47,086 vertices.
  `improve` brings them down to 21,462. Most of its time is in its first round, and there in
  the evaluations of the size field at the midpoints of new edges. The later rounds look only at
  what changed and cost little.
- **Task 3b's `improve` does more work than task 3's, yet is faster.** It gained speed in four
  ways:
  - The collapses and the smoothing score the triangles first, and the size field only where
    the triangles pass.
  - A collapse scores the stars it replaces only when its own elements fall outside the bounds.
  - After the first round, each pass scores only the elements with a vertex touched since it
    last ran, and takes the others from the list of its last run. The meshes are exactly those of
    passes which score everything; a test compares them bit for bit.
  - A triangle's smallest angle takes one `atan2`, not three.
- **A cache of the size field.**
  - `improve` keeps the size at the midpoints it has evaluated, keyed by the bits of their
    coordinates. It is emptied when it holds more than 8 points per live vertex, so its memory
    stays proportional to the mesh.
  - `scale` (114,199 vertices) peaks at 199 MB, against 158 MB in task 3. With the cache
    bounded by every vertex ever made, not by the live ones, it peaked at 259 MB.

## The meshes

The final mesher:

| scene | mesher | vertices | triangles | min angle (deg) | min SICN | mean SICN | edge ratio |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `lobules/scene.json` | ours | 3145 | 6006 | 23.02 | 0.572 | 0.953 | 0.565 to 1.414 |
| `lobules/scene.json` | main | 3093 | 5902 | 25.46 | 0.641 | 0.960 | 0.510 to 1.582 |
| `lobules/scene.json` | mmg line | 3003 | 5722 | 26.76 | 0.657 | 0.959 | 0.633 to 1.412 |
| `lobules/ring1.scene.json` | ours | 21462 | 41686 | 23.85 | 0.560 | 0.954 | 0.520 to 1.414 |
| `lobules/ring1.scene.json` | main | 21166 | 41094 | 24.29 | 0.609 | 0.961 | 0.520 to 1.534 |
| `lobules/ring1.scene.json` | mmg line | 20577 | 39916 | 23.58 | 0.608 | 0.960 | 0.552 to 1.414 |
| `slide_fields/000mg_m1/scene.json` | ours | 3273 | 6194 | 23.81 | 0.584 | 0.950 | 0.555 to 1.414 |
| `slide_fields/000mg_m1/scene.json` | main | 3229 | 6106 | 23.24 | 0.547 | 0.955 | 0.463 to 1.533 |
| `slide_fields/000mg_m1/scene.json` | mmg line | 3134 | 5916 | 24.26 | 0.567 | 0.955 | 0.529 to 1.413 |
| `slide_fields/281mg_m1/scene.json` | ours | 7191 | 13757 | 23.16 | 0.490 | 0.945 | 0.426 to 1.539 |
| `slide_fields/281mg_m1/scene.json` | main | 7208 | 13791 | 23.03 | 0.498 | 0.948 | 0.426 to 1.628 |
| `slide_fields/281mg_m1/scene.json` | mmg line | 6994 | 13363 | 23.05 | 0.520 | 0.950 | 0.426 to 1.539 |
| `slide_fields/500mg_m1/scene.json` | ours | 8938 | 17129 | 22.62 | 0.542 | 0.943 | 0.405 to 1.463 |
| `slide_fields/500mg_m1/scene.json` | main | 8961 | 17175 | 22.44 | 0.541 | 0.944 | 0.405 to 1.671 |
| `slide_fields/500mg_m1/scene.json` | mmg line | 8645 | 16543 | 21.96 | 0.524 | 0.946 | 0.405 to 1.463 |
| `lobules3d/prism2d.scene.json` | ours | 668 | 1218 | 23.31 | 0.503 | 0.952 | 0.570 to 1.413 |
| `lobules3d/prism2d.scene.json` | main | 678 | 1238 | 24.73 | 0.649 | 0.956 | 0.494 to 1.485 |
| `lobules3d/prism2d.scene.json` | mmg line | 638 | 1158 | 31.90 | 0.763 | 0.959 | 0.568 to 1.408 |

| scene | vertices ours / main | mean SICN, ours | mean SICN, main |
| --- | --- | --- | --- |
| `lobules/scene.json` | 3145/3093 = 1.02 | 0.953 | 0.960 |
| `lobules/ring1.scene.json` | 21462/21166 = 1.01 | 0.954 | 0.961 |
| `slide_fields/000mg_m1/scene.json` | 3273/3229 = 1.01 | 0.950 | 0.955 |
| `slide_fields/281mg_m1/scene.json` | 7191/7208 = 1.00 | 0.945 | 0.948 |
| `slide_fields/500mg_m1/scene.json` | 8938/8961 = 1.00 | 0.943 | 0.944 |
| `lobules3d/prism2d.scene.json` | 668/678 = 0.99 | 0.952 | 0.956 |

Before (task 3):

| scene | mesher | vertices | triangles | min angle (deg) | min SICN | mean SICN | edge ratio |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `lobules/scene.json` | ours | 3857 | 7430 | 23.02 | 0.473 | 0.847 | 0.478 to 1.630 |
| `lobules/scene.json` | main | 3093 | 5902 | 25.46 | 0.641 | 0.960 | 0.510 to 1.582 |
| `lobules/scene.json` | mmg line | 3011 | 5738 | 26.76 | 0.657 | 0.958 | 0.633 to 1.412 |
| `lobules/ring1.scene.json` | ours | 26731 | 52224 | 23.00 | 0.465 | 0.848 | 0.460 to 1.507 |
| `lobules/ring1.scene.json` | main | 21166 | 41094 | 24.29 | 0.609 | 0.961 | 0.520 to 1.534 |
| `lobules/ring1.scene.json` | mmg line | 20643 | 40048 | 23.58 | 0.609 | 0.958 | 0.524 to 1.414 |
| `slide_fields/000mg_m1/scene.json` | ours | 4085 | 7818 | 23.01 | 0.475 | 0.847 | 0.463 to 1.529 |
| `slide_fields/000mg_m1/scene.json` | main | 3229 | 6106 | 23.24 | 0.547 | 0.955 | 0.463 to 1.533 |
| `slide_fields/000mg_m1/scene.json` | mmg line | 3150 | 5948 | 23.92 | 0.548 | 0.952 | 0.518 to 1.413 |
| `slide_fields/281mg_m1/scene.json` | ours | 8744 | 16863 | 23.00 | 0.464 | 0.851 | 0.426 to 1.539 |
| `slide_fields/281mg_m1/scene.json` | main | 7208 | 13791 | 23.03 | 0.498 | 0.948 | 0.426 to 1.628 |
| `slide_fields/281mg_m1/scene.json` | mmg line | 7045 | 13465 | 23.10 | 0.525 | 0.947 | 0.426 to 1.539 |
| `slide_fields/500mg_m1/scene.json` | ours | 10888 | 21029 | 22.04 | 0.465 | 0.848 | 0.405 to 1.479 |
| `slide_fields/500mg_m1/scene.json` | main | 8961 | 17175 | 22.44 | 0.541 | 0.944 | 0.405 to 1.671 |
| `slide_fields/500mg_m1/scene.json` | mmg line | 8726 | 16705 | 21.96 | 0.520 | 0.942 | 0.405 to 1.463 |
| `lobules3d/prism2d.scene.json` | ours | 816 | 1514 | 23.07 | 0.469 | 0.848 | 0.499 to 1.414 |
| `lobules3d/prism2d.scene.json` | main | 678 | 1238 | 24.73 | 0.649 | 0.956 | 0.494 to 1.485 |
| `lobules3d/prism2d.scene.json` | mmg line | 640 | 1162 | 31.13 | 0.690 | 0.957 | 0.568 to 1.412 |

- **What brought the density.**
  - Task 3's collapses visited the vertices by index and collapsed one end onto the other. A
    collapse whose new edges exceed `sqrt(2)` times the size is refused, so collapses stopped
    as soon as the shortest edges reached `1 / sqrt(2)` times the size. On
    `lobules/scene.json`, with shortest-first collapses and the smoothing but no midpoints, the
    mean edge ratio was 0.97, where the `mmg` line's is 1.03: 1.13 times the vertices.
  - Task 3b collapses the shortest edges first, and moves both ends to the midpoint where both
    are free. That keeps the new edges balanced, so far fewer collapses are refused.
  - The thresholds and the acceptance rule are those of task 3.
  - The measured steps on `lobules/scene.json`: shortest first alone gave 1.16 times `main`'s
    vertices; with the smoothing, 1.09; with the midpoint as well, 0.99 (0.95 to 0.99 on every
    scene). Fix round 1 leaves an edge which an earlier collapse of the pass lengthened to
    `1 / sqrt(2)` times the size or more, as the threshold says; that gives 0.99 to 1.02.
- **What brought the shape.** The smoothing of every free vertex: each moves towards the
  centroid of its neighbours where that raises the mean SICN of its triangles by more than
  0.01. It raised the mean SICN from 0.85 to 0.94 to 0.95.
- **Largest ratios.** Ours stop at 1.41 to 1.54, and `main`'s run up to 1.67.

## The FEM spread

The final mesher:

| total | ours | Mmg shipped | Mmg x1.25 | spread (%) | difference (%) | allowed (%) | pass |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P total_mass, 300 s | 8995.32 | 8994.82 | 9001.97 | 0.079 | 0.006 | 0.579 | yes |
| P total_mass, 600 s | 1058.64 | 1056.08 | 1057.59 | 0.143 | 0.243 | 0.643 | yes |
| S total_mass, 300 s | 161437 | 161437 | 161444 | 0.004 | 0.000 | 0.504 | yes |
| S total_mass, 600 s | 169320 | 169323 | 169335 | 0.007 | 0.002 | 0.507 | yes |
| perfusion flow central_wall | -5931.59 | -5931.38 | -5928.93 | 0.041 | 0.003 | 0.541 | yes |
| perfusion flow portal_wall | 5931.59 | 5931.38 | 5928.93 | 0.041 | 0.003 | 0.541 | yes |
| cells exchanged P, 300 s | 1.43579e+06 | 1.43579e+06 | 1.43587e+06 | 0.005 | 0.000 | 0.505 | yes |
| cells exchanged P, 600 s | 1.65498e+06 | 1.65497e+06 | 1.65508e+06 | 0.007 | 0.001 | 0.507 | yes |
| cells exchanged S, 300 s | -2.39115e+06 | -2.39116e+06 | -2.39131e+06 | 0.006 | 0.000 | 0.506 | yes |
| cells exchanged S, 600 s | -2.60041e+06 | -2.6004e+06 | -2.60058e+06 | 0.007 | 0.000 | 0.507 | yes |
| cells amounts P, 300 s | 52105.6 | 52103 | 52144.2 | 0.079 | 0.005 | 0.579 | yes |
| cells amounts P, 600 s | 8446.56 | 8441.11 | 8446.55 | 0.064 | 0.065 | 0.564 | yes |
| cells amounts S, 300 s | 903256 | 903259 | 903295 | 0.004 | 0.000 | 0.504 | yes |
| cells amounts S, 600 s | 936985 | 936988 | 937054 | 0.007 | 0.000 | 0.507 | yes |
| cells amounts T, 300 s | 1.19195e+06 | 1.19195e+06 | 1.19203e+06 | 0.007 | 0.000 | 0.507 | yes |
| cells amounts T, 600 s | 1.29829e+06 | 1.29828e+06 | 1.29837e+06 | 0.007 | 0.000 | 0.507 | yes |

Before (task 3):

| total | ours | Mmg shipped | Mmg x1.25 | spread (%) | difference (%) | allowed (%) | pass |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P total_mass, 300 s | 9005.67 | 8994.82 | 9001.97 | 0.079 | 0.121 | 0.579 | yes |
| P total_mass, 600 s | 1056.65 | 1056.08 | 1057.59 | 0.143 | 0.054 | 0.643 | yes |
| S total_mass, 300 s | 161426 | 161437 | 161444 | 0.004 | 0.007 | 0.504 | yes |
| S total_mass, 600 s | 169323 | 169323 | 169335 | 0.007 | 0.000 | 0.507 | yes |
| perfusion flow central_wall | -5931.7 | -5931.38 | -5928.93 | 0.041 | 0.005 | 0.541 | yes |
| perfusion flow portal_wall | 5931.7 | 5931.38 | 5928.93 | 0.041 | 0.005 | 0.541 | yes |
| cells exchanged P, 300 s | 1.43573e+06 | 1.43579e+06 | 1.43587e+06 | 0.005 | 0.005 | 0.505 | yes |
| cells exchanged P, 600 s | 1.65498e+06 | 1.65497e+06 | 1.65508e+06 | 0.007 | 0.000 | 0.507 | yes |
| cells exchanged S, 300 s | -2.39109e+06 | -2.39116e+06 | -2.39131e+06 | 0.006 | 0.003 | 0.506 | yes |
| cells exchanged S, 600 s | -2.60039e+06 | -2.6004e+06 | -2.60058e+06 | 0.007 | 0.000 | 0.507 | yes |
| cells amounts P, 300 s | 52159.2 | 52103 | 52144.2 | 0.079 | 0.108 | 0.579 | yes |
| cells amounts P, 600 s | 8445.9 | 8441.11 | 8446.55 | 0.064 | 0.057 | 0.564 | yes |
| cells amounts S, 300 s | 903205 | 903259 | 903295 | 0.004 | 0.006 | 0.504 | yes |
| cells amounts S, 600 s | 936971 | 936988 | 937054 | 0.007 | 0.002 | 0.507 | yes |
| cells amounts T, 300 s | 1.19193e+06 | 1.19195e+06 | 1.19203e+06 | 0.007 | 0.002 | 0.507 | yes |
| cells amounts T, 600 s | 1.29827e+06 | 1.29828e+06 | 1.29837e+06 | 0.007 | 0.001 | 0.507 | yes |

The units are those of `summary.json`: masses in mM um^2, flows in um^2/s, and the cell amounts
as the model reports them.

- **The final mesh: 14 of the 16 differences are within the bare spread.** The other two are
  both P at 600 s, and they exceed the spread by 0.100 and 0.001 points, about 20 % and 0.2 % of
  the 0.5-point allowance:
  - the field: 0.243 % against a spread of 0.143 %;
  - what the cells hold: 0.065 % against a spread of 0.064 %.
- **Task 3's mesh: 14 of the 16 were within the spread alone.** The other two were both P at
  300 s, and they exceeded the spread by 0.042 and 0.029 points, about 8 % and 6 % of the
  0.5-point allowance:
  - the field: 0.121 % against a spread of 0.079 %;
  - what the cells hold: 0.108 % against a spread of 0.079 %.

## Reproduce

On hu-gpu, with the environment of `scripts/check.sh` (`deps/install/native-check/env.sh`):

```bash
cargo run --release -p mesher --example mesh2d_compare -- \
    testdata/studies/lobules/scene.json testdata/studies/lobules/ring1.scene.json \
    testdata/studies/slide_fields/{000mg_m1,281mg_m1,500mg_m1}/scene.json \
    testdata/studies/lobules3d/prism2d.scene.json
```

Since b9c36dc9, which builds PETSc without Mmg and deletes `adapt`, the example prints the `own`
line alone. The `mmg` line needs a checkout of 0312fbfa or earlier.

The other scripts live in `~/slidesim-work/mesher-fem/` on hu-gpu:

- `speed.sh` runs this example, `main`'s `generate` (the throwaway example, built in the checkout
  of `main`) and `voxstrata mesh` with both builds.
- `run.sh` runs the copies of the study with the `main` build and with task 3's build.
- `run-3b1.sh` reruns ours with the final build.

Each run goes through `scripts/lib/proc.sh`'s `run_sim`. The FEM tables come from the
`summary.json` files.
