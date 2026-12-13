# Our partitioner against PT-Scotch

Status: 2026-12-13, branch `feat/own-partitioner` (spec
`docs/superpowers/specs/2026-12-13-own-partitioner-design.md`, plan
`docs/superpowers/plans/2026-12-13-own-partitioner.md`, Task 4). Our partitioner
(`voxstrata-rcb-fm`: recursive coordinate bisection of the cell centroids, refined by
Fiduccia-Mattheyses on the dual graph) against PT-Scotch on the shipped meshes, before PT-Scotch
leaves the build.

## Verdict

**The gate fails: 12 of the 20 rows.** The gate: at every mesh and every P, the halo total of
ours is at most 1.10 times PT-Scotch's, and the owned imbalance of ours is at most PT-Scotch's
plus 0.05. The failing rows:

| Mesh | P | halo total, ours / PT-Scotch | owned imbalance, ours - PT-Scotch | fails on |
|---|---:|---:|---:|---|
| 2D lobule | 8 | 1.303 | +0.008 | halo |
| 3D lobule | 8 | 1.332 | +0.079 | halo and imbalance |
| 3D lobule | 16 | 1.561 | +0.082 | halo and imbalance |
| 3D lobule | 32 | 1.387 | +0.068 | halo and imbalance |
| vessels | 2 | 3.033 | +0.015 | halo |
| vessels | 4 | 2.346 | +0.025 | halo |
| vessels | 8 | 1.995 | +0.028 | halo |
| vessels | 16 | 1.737 | +0.032 | halo |
| vessels | 32 | 1.381 | +0.001 | halo |
| polygons | 2 | 2.061 | +0.012 | halo |
| polygons | 4 | 1.220 | +0.021 | halo |
| polygons | 8 | 1.320 | 0.000 | halo |

- **The halo is the problem, the balance is not.** The owned imbalance fails only on the 3D lobule
  at 8 to 32 processes; everywhere else it is within 0.05 of PT-Scotch's, and below it on the 2D
  meshes at 16 and 32 processes. The halo total follows the edge cut: ours cuts 1.2 to 3.2 times
  as many coarse faces where it fails.
- **The vessels are the worst case**: 3.0 times PT-Scotch's halo on 2 processes, 1.4 times on 32.
  The likely reason, not measured here: a straight cut through the block of tissue around four
  branching trees crosses many thin tubes of fine elements, and FM, moving single cells at the
  cut, cannot move it far; PT-Scotch's multilevel scheme moves whole coarsened regions.
- **The 2D lobule passes except at 8 processes**, where ours cuts 228 coarse faces against 174.
- **No mesh was skipped**: every mesh has more cells than 32.
- **The cells per process of ours are within `ceil(1.03 cells / P)` on every row**, which the
  example asserts.
- **The solve time of a short run at 8 processes does not tell the partitioners apart**: within
  6 % either way (below), at the noise of the shared machine.

By the stop condition of the plan, PT-Scotch stays (Task 5 does not start), and the decision on
a multilevel coarsening step for the refinement is the controller's.

## Machine and commit

- hu-gpu: 2 AMD EPYC 7763 (2 x 64 cores, 256 threads), 2 TB of memory, Linux 6.8.0, Open MPI
  4.1.6 (`mpiexec --oversubscribe --bind-to none`). Shared with other users; the load was 0 to
  20 during the runs.
- The code of commit `5e6e944f` (`feat(mesh): partition_compare measures our partitioner against
  PT-Scotch`), release build. PETSc v3.26.1 with PT-Scotch 7.0.15, the shared native build of
  `slidesim-work/deps-check`.

## The measurement

`crates/mesh/examples/partition_compare.rs`, run as

```bash
cargo build --release -p mesh --example partition_compare
mpiexec --oversubscribe --bind-to none -n $P \
    target/release/examples/partition_compare testdata/studies/<study>.study.json
```

for P = 2, 4, 8, 16 and 32. Process 0 meshes the study's scene once; the coarse mesh is then
distributed and refined at the study's refinements twice (`Mesh::from_dm`), by our partitioner
and with `-petscpartitioner_type ptscotch`. Per partitioner:

- **halo total**: the ghost vertices of the finest level, summed over the processes
  (`Partition::ghost_vertices`), the communication volume of a scatter;
- **owned imbalance** and **halo imbalance**: `Partition::imbalance`, the most over the fewest
  owned vertices and halo vertices of the finest level of a process, as the run summary records
  them;
- **edge cut**: the faces of the coarse level between cells of two processes
  (`Partition::edge_cut`), what the partitioners minimize;
- **s**: the time process 0 spends in `Mesh::from_dm` from a barrier on: partitioning,
  distributing and refining. Distributing dominates it on the large meshes, for both
  partitioners alike (300 s for the vessels on 2 processes, 6 s on 32); the difference between
  the two columns is roughly the time of our serial partitioning on process 0, up to 9 s for the
  553,482 cells of the vessels.

The meshes, the studies of the docs' examples for the lobules and the polygons:

| Mesh | Study | Coarse cells | Refinements |
|---|---|---:|---:|
| 2D lobule | `lobules/spt_batched.study.json` | 5,902 triangles | 1 |
| 3D lobule | `lobules3d/spt_capacity.study.json` | 251,069 tetrahedra | 0 |
| vessels | `vessels/vessels_10_ged.study.json` | 553,482 tetrahedra | 0 |
| polygons | `slide_fields/281mg_m1/spt_batched.study.json` | 13,791 triangles | 1 |

## The 2D lobule

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 94 | 96 | 0.979 | 1.015 | 1.014 | +0.001 | 1.000 | 1.000 | 46 | 47 | 0.20 | 0.19 | passes |
| 4 | 226 | 222 | 1.018 | 1.039 | 1.046 | -0.007 | 1.018 | 1.482 | 111 | 109 | 0.14 | 0.13 | passes |
| 8 | 464 | 356 | 1.303 | 1.066 | 1.058 | +0.008 | 1.381 | 1.853 | 228 | 174 | 0.10 | 0.10 | fails |
| 16 | 636 | 620 | 1.026 | 1.094 | 1.118 | -0.025 | 1.649 | 2.208 | 310 | 302 | 0.11 | 0.10 | passes |
| 32 | 1,026 | 1,024 | 1.002 | 1.174 | 1.205 | -0.030 | 2.098 | 2.122 | 497 | 496 | 0.10 | 0.10 | passes |

## The 3D lobule

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 1,094 | 1,016 | 1.077 | 1.048 | 1.038 | +0.010 | 1.000 | 1.000 | 2,031 | 1,881 | 65.51 | 63.74 | passes |
| 4 | 2,498 | 2,304 | 1.084 | 1.108 | 1.089 | +0.019 | 1.091 | 1.277 | 4,527 | 4,200 | 19.94 | 17.82 | passes |
| 8 | 4,649 | 3,490 | 1.332 | 1.210 | 1.132 | +0.079 | 1.173 | 1.846 | 8,384 | 6,286 | 8.57 | 5.99 | fails |
| 16 | 7,172 | 4,595 | 1.561 | 1.314 | 1.232 | +0.082 | 1.825 | 2.171 | 12,815 | 8,175 | 6.38 | 3.25 | fails |
| 32 | 10,093 | 7,276 | 1.387 | 1.403 | 1.335 | +0.068 | 1.820 | 3.000 | 17,770 | 12,609 | 5.76 | 2.54 | fails |

## The vessels

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 1,119 | 369 | 3.033 | 1.024 | 1.009 | +0.015 | 1.000 | 1.000 | 2,094 | 652 | 300.15 | 295.39 | fails |
| 4 | 2,400 | 1,023 | 2.346 | 1.042 | 1.016 | +0.025 | 1.303 | 2.200 | 4,471 | 1,796 | 83.47 | 77.93 | fails |
| 8 | 4,370 | 2,190 | 1.995 | 1.071 | 1.043 | +0.028 | 3.147 | 1.950 | 8,135 | 3,943 | 30.08 | 23.40 | fails |
| 16 | 7,535 | 4,339 | 1.737 | 1.156 | 1.124 | +0.032 | 4.967 | 2.391 | 13,973 | 7,803 | 17.68 | 9.75 | fails |
| 32 | 12,658 | 9,164 | 1.381 | 1.258 | 1.258 | +0.001 | 6.414 | 9.079 | 23,264 | 16,530 | 15.51 | 6.31 | fails |

## The polygons

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 136 | 66 | 2.061 | 1.013 | 1.001 | +0.012 | 1.000 | 1.000 | 67 | 32 | 0.53 | 0.48 | fails |
| 4 | 266 | 218 | 1.220 | 1.050 | 1.029 | +0.021 | 1.333 | 1.477 | 131 | 107 | 0.31 | 0.27 | fails |
| 8 | 606 | 459 | 1.320 | 1.044 | 1.045 | 0.000 | 1.813 | 1.807 | 298 | 225 | 0.26 | 0.22 | fails |
| 16 | 967 | 891 | 1.085 | 1.065 | 1.095 | -0.029 | 2.123 | 2.273 | 473 | 437 | 0.21 | 0.19 | passes |
| 32 | 1,536 | 1,397 | 1.099 | 1.106 | 1.163 | -0.056 | 2.569 | 2.396 | 749 | 682 | 0.20 | 0.19 | passes |

## Short runs at 8 processes

One run of each study on 8 processes with each partitioner, `voxstrata run <study> --out <dir>
--threads 1 --no-vtu --no-zarr`, PT-Scotch with `-- -petscpartitioner_type ptscotch`.
`voxstrata run` has no `--end`, so each study ran from a copy with a shorter `time.end` and the
outputs `[0, end]`, nothing else changed (the scene and the cell model by absolute path). The
phases are those of `summary.json`, in seconds; the solve time is `pressure + transport +
exchange + cells`. The summaries record the same partitions as the tables above (the imbalances
agree to the last digit). The runs shared the machine with the measurement above and with other
users (load 5 to 20), so a difference of a few per cent is noise.

| Study | end (s) | Partitioner | setup | pressure | transport | exchange | cells | solve | solve, ours / PT-Scotch |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 2D lobule | 3,600 | ours | 1.82 | 0.48 | 5.55 | 0.05 | 0.34 | 6.42 | 0.97 |
| | | PT-Scotch | 1.80 | 0.49 | 5.77 | 0.05 | 0.34 | 6.65 | |
| 3D lobule | 600 | ours | 71.79 | 21.76 | 15.65 | 0.27 | 9.77 | 47.45 | 1.00 |
| | | PT-Scotch | 68.18 | 21.56 | 15.47 | 0.27 | 10.31 | 47.62 | |
| vessels | 30 | ours | 94.41 | 72.64 | 182.13 | 0.35 | 1.56 | 256.68 | 1.06 |
| | | PT-Scotch | 92.68 | 66.81 | 173.58 | 0.55 | 1.72 | 242.67 | |
| polygons | 3,600 | ours | 2.90 | 1.11 | 34.64 | 0.44 | 3.67 | 39.86 | 1.06 |
| | | PT-Scotch | 2.80 | 1.10 | 32.45 | 0.43 | 3.66 | 37.63 | |

## Reproduce

On hu-gpu, in a tree of commit `5e6e944f` with the native dependencies of
`scripts/deps/build-native.sh` (PT-Scotch included):

```bash
cargo build --release -p mesh --example partition_compare
cargo build --release -p voxstrata
for study in lobules/spt_batched lobules3d/spt_capacity vessels/vessels_10_ged \
    slide_fields/281mg_m1/spt_batched; do
  for p in 2 4 8 16 32; do
    timeout 1800 mpiexec --oversubscribe --bind-to none -n $p \
        target/release/examples/partition_compare testdata/studies/$study.study.json
  done
done
```

The meshing of the vessels and of the 3D lobule takes about a minute each on process 0 per run;
the whole loop took 31 minutes.
