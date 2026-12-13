# Our 2D mesher against Mmg

Status: 2026-12-13, voxstrata branch `feat/own-mesher`, phase 1 of the own mesher, task 3. The
code is at commit `f288f5ed` and its fix round `94eb6c63`. `mesher::generate` now meshes a 2D domain
with our own size-driven Delaunay refinement (`triangulate`) and local improvement (`improve`),
without Mmg. This page measures it against the Mmg mesher that ships on `main` before Mmg leaves
the 2D mesher.

Measured on hu-gpu: AMD EPYC 7763, 2 x 64 cores, 2 TB, shared with other users. The load average
was between 6 and 33 during the runs (19 to 31 during the speed runs), against 256 logical
CPUs. Every
measurement ran under `nice -n 10`, pinned to the CPUs 64-79 (meshing) or 64-71 (the FEM runs).
PETSc is the shared `native-check` build of `main`, with Mmg 5.8.0, for both meshers.

Verdict: **passes**.

- **Bounds.** Every bound test passes with its bounds unchanged:
  - `tests/mesher.rs` and `tests/lobules.rs`, with `quality_bound`,
    `steep_size_field_is_meshed`, `narrow_neck_is_resolved`, `pixel_steps_are_resolved` and
    `lobule_meshes`;
  - the heavy quality sweeps (rings 0 to 4, the radius limits) and `scale`;
  - `slide_field_examples_mesh` on the three real slide fields.
- **Speed.** Ours is faster than the shipped mesher, `main`'s `mesher::generate`, on every 2D
  scene: 0.53 to 0.89 times its time. End to end, `voxstrata mesh` is faster on every scene too,
  though by only 0.5 to 12 %.
- **FEM.** All 16 totals of the run summary of the 2D lobule `spt_flow`, cut to 600 s, lie
  within the spread of two Mmg meshes of neighbouring sizes plus 0.5 percentage points. The
  0.5 points apply to every row by the call below; two rows need them.
- **Counts (inform, do not gate).**
  - Our meshes have 20 to 27 % more vertices than `main`'s.
  - Their mean SICN is lower: 0.85, against 0.94 to 0.96.
  - Both stay well inside the bounds on every scene: the smallest angle is 22.0 to 23.1 degrees
    and the smallest SICN 0.46 to 0.47.

## Calls in this measurement

- **The 0.5 points apply to every total.** The design's rule: "The difference between our mesh
  and the shipped Mmg mesh must be within the reference spread of that output, plus 0.5
  percentage points for outputs whose spread is near zero." Every spread here is at most 0.143 %.
  Against an allowance of 0.5 points, that counts as near zero, so the allowance applies to all
  rows. Two rows pass only with it: P at 300 s, as the field and as what the cells hold.
- **The speed gate is against `main`'s `generate`.** The design's anti-goal is a mesher "slower
  than Mmg on any shipped scene", so the reference is the mesher that ships: `main`'s
  `mesher::generate`, which is its own boundary-only `triangulate`, then `adapt` (Mmg), then its
  own `improve`. The `mmg` line of `mesh2d_compare` informs only; see below.

## Method

### The meshers

| Name | What runs | Where |
| --- | --- | --- |
| ours | `mesher::generate`: `triangulate` (refined to 1 times the size), `improve`, the quality | this branch |
| main | `mesher::generate` of `main` (b548952e): its `triangulate` (the boundary split to the size, a centroid refinement of the background), `adapt` (Mmg), its `improve`, the quality | a separate checkout of `main` |
| mmg line | this branch's `triangulate`, then `adapt` (Mmg), then this branch's `improve`, the quality | this branch, `mesh2d_compare` |

The `mmg` line is not `main`'s mesher. It hands Mmg our refined `triangulate` (refined to 1 times
the size), a much finer input than `main`'s, and then runs this branch's `improve` with its edge
splits and collapses. So its meshes differ from `main`'s: on `lobules/scene.json` it gives 3011
vertices, where `main` gives 3093. It shows what Mmg does with our input. It is kept for that
reason, and leaves with `adapt` in task 4.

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

Three runs, each on 8 processes with 1 thread (`mpiexec -n 8 voxstrata run ... --threads 1`):

| Run | Binary | Sizes | Mesh |
| --- | --- | --- | --- |
| Mmg shipped | `main` (b548952e), a separate checkout | 5 / 20 um | 3093 vertices, 5902 triangles |
| Mmg x1.25 | `main` (b548952e) | 6.25 / 25 um | 2400 vertices, 4559 triangles |
| ours | this branch | 5 / 20 um | 3857 vertices, 7430 triangles |

`main` differs from this branch's base only in version numbers and the viewer, so the runs differ
in their meshes alone.

For each total of `summary.json` the table gives:

- the spread: |Mmg x1.25 - Mmg shipped| relative to Mmg shipped;
- our difference: |ours - Mmg shipped| relative to Mmg shipped.

A total passes if the difference is at most the spread plus 0.5 percentage points (see "Calls in
this measurement"). The totals are the masses of the fields, the perfusion flows through the
pressure tags, and what the cells exchange and hold, at every output time after 0.

## Speed

| scene | ours (s) | main (s) | ours / main | mmg line (s) | end to end, ours (s) | end to end, main (s) |
| --- | --- | --- | --- | --- | --- | --- |
| `lobules/scene.json` | 0.158 | 0.234 | 0.68 | 0.419 | 1.196 | 1.354 |
| `lobules/ring1.scene.json` | 1.598 | 1.801 | 0.89 | 2.969 | 3.794 | 3.815 |
| `slide_fields/000mg_m1/scene.json` | 0.155 | 0.242 | 0.64 | 0.393 | 1.228 | 1.307 |
| `slide_fields/281mg_m1/scene.json` | 0.554 | 0.667 | 0.83 | 1.294 | 2.030 | 2.059 |
| `slide_fields/500mg_m1/scene.json` | 0.781 | 0.903 | 0.86 | 1.666 | 2.380 | 2.424 |
| `lobules3d/prism2d.scene.json` | 0.023 | 0.044 | 0.53 | 0.077 | 0.943 | 0.980 |

- **Ours is faster than `main` on every scene, in the mesher and end to end.**
  - The closest scene is `ring1`, at 0.89. Two more alternating runs of both binaries, `main`
    first, gave 0.88 and 0.87 there and 0.52 to 0.86 on the other scenes, so the verdict does
    not rest on one run.
- **End to end the margin is 0.5 to 12 %** (0.5 % on `ring1`). A fixed cost of about 0.9 s (PETSc's start, the files)
  dominates, and ours writes about 25 % more elements.
- **Where the time goes.** On `ring1`, our `triangulate` takes 0.37 s and gives 47,086 vertices.
  `improve` then takes 1.05 s to bring them down to 26,731. On the `mmg` line, `adapt` takes
  2.25 s on that same fine input, which is why the `mmg` line is slower than `main`.
- **A cache of the size field.** `improve` first took 4.27 s on `ring1`, which made ours slower
  than Mmg there. Most of that time was spent evaluating the size field at the midpoints of the
  same edges again and again: one evaluation searches the walls and the gap caps of the domain.
  - `improve` now keeps the size at the midpoints it has evaluated, keyed by the bits of their
    coordinates.
  - The cache is emptied when it holds more than 8 points per vertex, so its memory stays
    proportional to the mesh.
  - The meshes are bit for bit the same: the fixture's hash did not change.

## The meshes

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

- **Counts.** Ours has 1.20 to 1.27 times `main`'s vertices.
  - `triangulate` refines to 1 times the size.
  - `improve` collapses edges shorter than `1 / sqrt(2)` times the size, but only where the
    collapse creates no edge longer than `sqrt(2)` times it.
  - `main`'s largest edge ratios run up to 1.67, where ours stop at 1.63.
- **Smallest ratios.** On `281mg_m1` and `500mg_m1` all three meshers share the smallest edge
  ratio (0.426, 0.405), which a frozen boundary edge sets.

## The FEM spread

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

- **14 of the 16 differences are within the spread alone.**
- **The other two are both P at 300 s**, and they exceed the spread by 0.042 and 0.029 points,
  about 8 % and 6 % of the 0.5-point allowance:
  - the field: 0.121 % against a spread of 0.079 %;
  - what the cells hold: 0.108 % against a spread of 0.079 %.
- **The largest difference is 0.121 %.**

## Reproduce

On hu-gpu, with the environment of `scripts/check.sh` (`deps/install/native-check/env.sh`):

```bash
cargo run --release -p mesher --example mesh2d_compare -- \
    testdata/studies/lobules/scene.json testdata/studies/lobules/ring1.scene.json \
    testdata/studies/slide_fields/{000mg_m1,281mg_m1,500mg_m1}/scene.json \
    testdata/studies/lobules3d/prism2d.scene.json
```

Two more scripts in `~/slidesim-work/mesher-fem/` on hu-gpu make the rest:

- `speed.sh` runs this example, `main`'s `generate` (the throwaway example, built in the checkout
  of `main`) and `voxstrata mesh` with both builds.
- `run.sh` runs the copies of the study with the `main` build and with this branch's build, each
  through `scripts/lib/proc.sh`'s `run_sim`. The FEM table comes from the three `summary.json`
  files.
