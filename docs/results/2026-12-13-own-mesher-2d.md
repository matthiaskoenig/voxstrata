# Our 2D mesher against Mmg

Status: 2026-12-13, voxstrata branch `feat/own-mesher`, commit `f288f5ed` (phase 1 of the own
mesher, task 3). `mesher::generate` now meshes a 2D domain with our own size-driven Delaunay
refinement (`triangulate`) and local improvement (`improve`), without Mmg. This page measures it
against Mmg before Mmg leaves the 2D mesher.

Measured on hu-gpu: AMD EPYC 7763, 2 x 64 cores, 2 TB, shared with other users. The load average
was 11.9 at the start of the per-scene run and 6.3 at its end, against 256 logical CPUs. Every
measurement ran under `nice -n 10`, pinned to the CPUs 64-79 (meshing) or 64-71 (the FEM runs).
PETSc is the shared `native-check` build of `main`, with Mmg 5.8.0.

Verdict: **passes**.

- **Bounds.** Every bound test passes with its bounds unchanged: `tests/mesher.rs`,
  `tests/lobules.rs` (with `quality_bound`, `steep_size_field_is_meshed`,
  `narrow_neck_is_resolved`, `pixel_steps_are_resolved` and `lobule_meshes`), the heavy quality
  sweeps (rings 0 to 4, the radius limits), `scale` and `slide_field_examples_mesh` on the three
  real slide fields.
- **Speed.** Ours is faster than Mmg on every 2D scene, at 0.31 to 0.53 times its time.
- **FEM.** All 16 totals of the run summary of the 2D lobule `spt_flow`, cut to 600 s, lie
  within the spread of two Mmg meshes of neighbouring sizes plus 0.5 percentage points.
- **Counts (inform, do not gate).** Our meshes have 24 to 30 % more vertices than Mmg's, and a
  lower mean SICN (0.85 against 0.94 to 0.96). Both stay well inside the bounds: the smallest
  angle is 22.0 to 23.1 degrees and the smallest SICN 0.46 to 0.47 on every scene.

## Method

### The meshes

`cargo run --release -p mesher --example mesh2d_compare -- <scene.json>...` builds the domain and
the size field of each scene with `mesh::plane_domain`, the function `voxstrata` meshes from. It
then runs two meshers on them, 5 times each, alternating, in one process:

- `own`: `mesher::generate`, which is `triangulate`, then `improve`, then the quality;
- `mmg`: `triangulate`, then `adapt` (Mmg through PETSc's `DMAdaptMetric`), then `improve`, then
  the quality.

`seconds` is the median of the 5 runs. The example asserts that the 5 meshes of each mesher are
identical.

The scenes are every 2D scene under `testdata/studies` with a `polygons` or `lobules` source:

- `lobules/scene.json` and `lobules/ring1.scene.json`;
- the three `slide_fields/*/scene.json`;
- `lobules3d/prism2d.scene.json`.

`lobule_toy/scene.json` is a gmsh mesh, which neither mesher makes, so it is skipped. The other
2D scenes (`cells_manufactured`, `cells_toy`, `channel`, `tissue_oxygen`) are gmsh meshes too.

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

A total passes if the difference is at most the spread plus 0.5 percentage points. The totals are
the masses of the fields, the perfusion flows through the pressure tags, and what the cells
exchange and hold, at every output time after 0.

## The meshes

| scene | mesher | vertices | triangles | min angle (deg) | min SICN | mean SICN | edge ratio | seconds |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `lobules/scene.json` | own | 3857 | 7430 | 23.02 | 0.473 | 0.847 | 0.478 to 1.630 | 0.139 |
| `lobules/scene.json` | mmg | 3011 | 5738 | 26.76 | 0.657 | 0.958 | 0.633 to 1.412 | 0.368 |
| `lobules/ring1.scene.json` | own | 26731 | 52224 | 23.00 | 0.465 | 0.848 | 0.460 to 1.507 | 1.520 |
| `lobules/ring1.scene.json` | mmg | 20643 | 40048 | 23.58 | 0.609 | 0.958 | 0.524 to 1.414 | 2.878 |
| `slide_fields/000mg_m1/scene.json` | own | 4085 | 7818 | 23.01 | 0.475 | 0.847 | 0.463 to 1.529 | 0.150 |
| `slide_fields/000mg_m1/scene.json` | mmg | 3150 | 5948 | 23.92 | 0.548 | 0.952 | 0.518 to 1.413 | 0.383 |
| `slide_fields/281mg_m1/scene.json` | own | 8744 | 16863 | 23.00 | 0.464 | 0.851 | 0.426 to 1.539 | 0.533 |
| `slide_fields/281mg_m1/scene.json` | mmg | 7045 | 13465 | 23.10 | 0.525 | 0.947 | 0.426 to 1.539 | 1.235 |
| `slide_fields/500mg_m1/scene.json` | own | 10888 | 21029 | 22.04 | 0.465 | 0.848 | 0.405 to 1.479 | 0.751 |
| `slide_fields/500mg_m1/scene.json` | mmg | 8726 | 16705 | 21.96 | 0.520 | 0.942 | 0.405 to 1.463 | 1.617 |
| `lobules3d/prism2d.scene.json` | own | 816 | 1514 | 23.07 | 0.469 | 0.848 | 0.499 to 1.414 | 0.023 |
| `lobules3d/prism2d.scene.json` | mmg | 640 | 1162 | 31.13 | 0.690 | 0.957 | 0.568 to 1.412 | 0.075 |

| scene | seconds own / mmg | vertices own / mmg | own faster |
| --- | --- | --- | --- |
| `lobules/scene.json` | 0.38 | 1.28 | yes |
| `lobules/ring1.scene.json` | 0.53 | 1.29 | yes |
| `slide_fields/000mg_m1/scene.json` | 0.39 | 1.30 | yes |
| `slide_fields/281mg_m1/scene.json` | 0.43 | 1.24 | yes |
| `slide_fields/500mg_m1/scene.json` | 0.46 | 1.25 | yes |
| `lobules3d/prism2d.scene.json` | 0.31 | 1.27 | yes |

- **Where the time goes.** On `ring1`, `triangulate` takes 0.37 s and gives 47,086 vertices.
  `improve` then takes 1.05 s to bring them down to 26,731. On the Mmg path, `adapt` takes
  2.25 s and `improve` 0.15 s after it.
- **A cache of the size field.** `improve` first took 4.27 s on `ring1`, which made ours slower
  than Mmg on `ring1` and on two of the slide fields (by 1.17 to 1.42 times). Most of that time
  was spent evaluating the size field at the midpoints of the same edges again and again: one
  evaluation searches the walls and the gap caps of the domain. `improve` now keeps the size at
  every midpoint it has evaluated, keyed by the bits of its coordinates. The meshes are bit for
  bit the same: the fixture's hash did not change.
- **The counts.** `triangulate` refines to 1 times the size. `improve` collapses edges shorter
  than `1 / sqrt(2)` times the size, but only where the collapse creates no edge longer than
  `sqrt(2)` times it. Mmg's meshes end coarser: their smallest edge ratios are 0.52 to 0.63 on
  the four scenes where the boundary does not set them, against 0.46 to 0.50 for ours. On
  `281mg_m1` and `500mg_m1` both meshers share the smallest ratio (0.426, 0.405), which a frozen
  boundary edge sets.
- **End to end.** `voxstrata mesh` on the same scenes (the median of 5 runs, which includes
  PETSc's start, the quality and the files written) takes 0.94 to 3.41 s with ours against 0.97
  to 3.46 s with `main`. That is 1 to 6 % less. A fixed cost of about 0.9 s dominates, and ours
  writes about 25 % more elements.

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

The units are those of `summary.json` (masses in mM um^2, flows in um^2/s, cell amounts as the
model reports them).

- 14 of the 16 differences are within the spread alone. The other two are P at 300 s, the field
  (0.121 % against a spread of 0.079 %) and the amount the cells hold (0.108 % against 0.064 %).
  Both use the 0.5 points, at a quarter of them.
- The largest difference is 0.121 %. A mesh of 25 % more vertices moves no total by more than
  the coarser Mmg mesh does, apart from those two.

## Reproduce

On hu-gpu, with the environment of `scripts/check.sh` (`deps/install/native-check/env.sh`):

```bash
cargo run --release -p mesher --example mesh2d_compare -- \
    testdata/studies/lobules/scene.json testdata/studies/lobules/ring1.scene.json \
    testdata/studies/slide_fields/{000mg_m1,281mg_m1,500mg_m1}/scene.json \
    testdata/studies/lobules3d/prism2d.scene.json
```

The FEM runs: `~/slidesim-work/mesher-fem/run.sh` on hu-gpu, which runs the copies of the study
with the `main` build and with this branch's build, each through `scripts/lib/proc.sh`'s
`run_sim`. The table comes from the three `summary.json` files.
