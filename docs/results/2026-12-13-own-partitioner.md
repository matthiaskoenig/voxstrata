# Our partitioner against PT-Scotch

Status: 2026-12-13, branch `feat/own-partitioner` (spec
`docs/superpowers/specs/2026-12-13-own-partitioner-design.md`, plan
`docs/superpowers/plans/2026-12-13-own-partitioner.md`, Tasks 4, 4b and 4c). Our partitioner
against PT-Scotch on the shipped meshes, before PT-Scotch leaves the build, in three rounds:
- the recursive coordinate bisection refined by Fiduccia-Mattheyses (`voxstrata-rcb-fm`, Task 4,
  "before" at the end);
- the multilevel recursive bisection with heavy-edge coarsening and a k-way refinement
  (`voxstrata-multilevel`, Task 4b, "without tries" below);
- the same with a matching order which does not stall, a two-hop matching, four tries per
  bisection and the balance of 1 % PT-Scotch runs at (`voxstrata-multilevel`, Task 4c, "with
  tries", the current code; the crate doc of `crates/partition` states its rules).

## Verdict

**The gate still fails with tries: 3 of the 20 rows** (11 without tries, 12 with the
coordinate bisection). The gate, unchanged: at every mesh and every P, the halo total of ours is
at most 1.10 times PT-Scotch's, and the owned imbalance of ours is at most PT-Scotch's plus 0.05.
The failing rows:

| Mesh | P | halo total, ours / PT-Scotch | owned imbalance, ours - PT-Scotch | fails on |
|---|---:|---:|---:|---|
| 2D lobule | 8 | 1.157 | +0.002 | halo |
| 3D lobule | 16 | 1.145 | -0.002 | halo |
| 3D lobule | 32 | 1.048 | +0.268 | imbalance |

- **The halo is within 1.10 of PT-Scotch's on 18 of the 20 rows**, and below it on 8. The vessels,
  the worst mesh before, are now at 0.87 to 1.05 (3.03 to 1.38 with the coordinate bisection,
  1.00 to 1.35 without tries). It fails on the 2D lobule on 8 processes (1.157, an edge cut of
  202 against 174) and the 3D lobule on 16 (1.145, 9,301 against 8,175).
- **The owned imbalance fails on one row only: the 3D lobule on 32 processes, 1.603 against
  PT-Scotch's 1.335**, while the cells are balanced better than PT-Scotch's there (the most over
  the mean: 1.007 against 1.010). The owned vertices of a process depend on which process owns
  the vertices it shares (PETSc gives each shared vertex to one of them); the cells are not the
  cause. Everywhere else the owned imbalance of ours is within 0.035 of PT-Scotch's, and the cell
  imbalance of ours is at most 1.014 on every row (PT-Scotch's up to 1.022).
- **The coarsening no longer stalls**: the first bisection coarsens to 38 vertices on the 3D
  lobule (251,069 cells, 13 levels; 12,272 without tries), 43 on the vessels (553,482 cells; 26,055
  before), 41 on the polygons and 61 on the 2D lobule.
- **PT-Scotch varies more than the gate's margin with its random state.** PT-Scotch's columns
  equal those of the earlier rounds because the example resets its generator before each of its
  partitionings. A first run of this round without the reset before the distribution (its
  generator then continued from the partitioning timed alone) gave PT-Scotch edge cuts which
  differ by up to 13 % (the vessels on 2 processes: 737 against 652) and other failing rows: the
  2D lobule on 8 (1.120), the 3D lobule on 16 (1.149) and on 32 (imbalance +0.250) and the
  vessels on 32 (imbalance +0.052).
- **Our partitioning is 15 to 22 times slower than PT-Scotch's** (the partition alone on process
  0): 15.1 to 50.9 s for the vessels against 0.9 to 2.3 s, and 7.2 to 22.8 s for the 3D lobule
  against 0.5 to 1.2 s. Four tries, each a full multilevel bisection with full FM passes at every
  level, at every level of the recursion.
- **The solve time of a short run at 8 processes** is within 5 % of PT-Scotch's on three meshes;
  the vessels are 19 % slower with ours (in the transport, 204 against 162 s), although the halo
  of ours is smaller there (2,047 against 2,190 vertices). Single runs; the cause is not
  measured.

By the stop condition of the plan, PT-Scotch stays (Task 5 does not start), and the results go to
the user.

## Machine and commit

- hu-gpu: 2 AMD EPYC 7763 (2 x 64 cores, 256 threads), 2 TB of memory, Linux 6.8.0, Open MPI
  4.1.6 (`mpiexec --oversubscribe --bind-to none`). Shared with other users; the load was 3 to
  55 during the runs.
- With tries: the code of commit `1c6d7153` (`feat(partition)!: coarsening without stalls, four
  tries per bisection, PT-Scotch's 1 % balance`). Without tries: commit `2f1462f6`. Before: commit
  `5e6e944f`. Release builds, PETSc v3.26.1 with PT-Scotch 7.0.15, the shared native build of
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
- **cell imbalance** (with tries only): the most coarse cells of a process over their mean;
- **partition s** (with tries only): the time process 0 spends computing the partition alone, on
  a fresh copy of the coarse mesh before any distribution, from a barrier on: for ours
  `mesh::partition_cells` (the dual graph and our partitioner), for PT-Scotch
  `petsc::Partitioner::partition` (PETSc's graph of the cells and PT-Scotch). The example resets
  PT-Scotch's random generator before each of its partitionings, so its distribution is the
  same as in a process of its own, and its columns equal those of the earlier rounds;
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

## The multilevel partitioner with tries

### The 2D lobule

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | cell imbalance, ours | cell imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 100 | 96 | 1.042 | 1.011 | 1.014 | -0.003 | 1.004 | 1.001 | 1.000 | 1.000 | 49 | 47 | 0.05 | 0.01 | 0.23 | 0.18 | passes |
| 4 | 230 | 222 | 1.036 | 1.046 | 1.046 | 0.000 | 1.004 | 1.002 | 1.184 | 1.482 | 113 | 109 | 0.07 | 0.02 | 0.18 | 0.13 | passes |
| 8 | 412 | 356 | 1.157 | 1.060 | 1.058 | +0.002 | 1.006 | 1.007 | 2.426 | 1.853 | 202 | 174 | 0.10 | 0.02 | 0.20 | 0.09 | fails |
| 16 | 624 | 620 | 1.006 | 1.124 | 1.118 | +0.005 | 1.003 | 1.008 | 2.311 | 2.208 | 304 | 302 | 0.12 | 0.03 | 0.20 | 0.10 | passes |
| 32 | 998 | 1,024 | 0.975 | 1.208 | 1.205 | +0.003 | 1.014 | 1.003 | 2.179 | 2.122 | 483 | 496 | 0.15 | 0.04 | 0.22 | 0.10 | passes |

### The 3D lobule

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | cell imbalance, ours | cell imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 1,027 | 1,016 | 1.011 | 1.039 | 1.038 | +0.001 | 1.000 | 1.000 | 1.000 | 1.000 | 1,904 | 1,881 | 7.19 | 0.49 | 74.65 | 64.85 | passes |
| 4 | 2,390 | 2,304 | 1.037 | 1.084 | 1.089 | -0.006 | 1.006 | 1.004 | 1.193 | 1.277 | 4,348 | 4,200 | 10.24 | 0.68 | 27.79 | 17.67 | passes |
| 8 | 3,488 | 3,490 | 0.999 | 1.166 | 1.132 | +0.035 | 1.007 | 1.005 | 1.483 | 1.846 | 6,345 | 6,286 | 13.89 | 0.80 | 18.84 | 5.90 | passes |
| 16 | 5,262 | 4,595 | 1.145 | 1.230 | 1.232 | -0.002 | 1.009 | 1.009 | 2.189 | 2.171 | 9,301 | 8,175 | 17.40 | 0.93 | 21.00 | 2.98 | fails |
| 32 | 7,626 | 7,276 | 1.048 | 1.603 | 1.335 | +0.268 | 1.007 | 1.010 | 2.561 | 3.000 | 13,273 | 12,609 | 22.84 | 1.24 | 24.52 | 2.54 | fails |

### The vessels

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | cell imbalance, ours | cell imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 329 | 369 | 0.892 | 1.017 | 1.009 | +0.008 | 1.006 | 1.001 | 1.000 | 1.000 | 575 | 652 | 15.13 | 0.88 | 311.08 | 293.90 | passes |
| 4 | 934 | 1,023 | 0.913 | 1.012 | 1.016 | -0.005 | 1.010 | 1.004 | 2.307 | 2.200 | 1,628 | 1,796 | 24.08 | 1.09 | 104.02 | 78.61 | passes |
| 8 | 2,047 | 2,190 | 0.935 | 1.031 | 1.043 | -0.012 | 1.010 | 1.010 | 2.202 | 1.950 | 3,633 | 3,943 | 31.11 | 1.24 | 53.09 | 22.84 | passes |
| 16 | 4,539 | 4,339 | 1.046 | 1.111 | 1.124 | -0.013 | 1.009 | 1.010 | 3.198 | 2.391 | 8,152 | 7,803 | 45.33 | 1.73 | 53.35 | 9.74 | passes |
| 32 | 7,968 | 9,164 | 0.869 | 1.217 | 1.258 | -0.040 | 1.009 | 1.022 | 5.260 | 9.079 | 14,412 | 16,530 | 50.88 | 2.27 | 54.89 | 6.09 | passes |

### The polygons

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | cell imbalance, ours | cell imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 70 | 66 | 1.061 | 1.006 | 1.001 | +0.006 | 1.001 | 1.000 | 1.000 | 1.000 | 34 | 32 | 0.11 | 0.02 | 0.57 | 0.48 | passes |
| 4 | 214 | 218 | 0.982 | 1.014 | 1.029 | -0.014 | 1.009 | 1.007 | 1.229 | 1.477 | 105 | 107 | 0.16 | 0.03 | 0.42 | 0.27 | passes |
| 8 | 482 | 459 | 1.050 | 1.039 | 1.045 | -0.006 | 1.006 | 1.006 | 1.546 | 1.807 | 237 | 225 | 0.24 | 0.04 | 0.41 | 0.20 | passes |
| 16 | 884 | 891 | 0.992 | 1.080 | 1.095 | -0.015 | 1.007 | 1.006 | 1.936 | 2.273 | 433 | 437 | 0.30 | 0.06 | 0.47 | 0.19 | passes |
| 32 | 1,460 | 1,397 | 1.045 | 1.120 | 1.163 | -0.043 | 1.007 | 1.007 | 2.923 | 2.396 | 713 | 682 | 0.36 | 0.07 | 0.49 | 0.20 | passes |

### Short runs at 8 processes

The same study copies and command as in the earlier rounds (one run of each study on 8 processes
with each partitioner, the phases of `summary.json` in seconds, the solve time
`pressure + transport + exchange + cells`). Single samples on a shared machine (load 5 to 25).

| Study | end (s) | Partitioner | setup | pressure | transport | exchange | cells | solve | solve, ours / PT-Scotch |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 2D lobule | 3,600 | ours | 1.92 | 0.51 | 5.75 | 0.05 | 0.33 | 6.65 | 1.04 |
| | | PT-Scotch | 1.86 | 0.48 | 5.49 | 0.05 | 0.34 | 6.37 | |
| 3D lobule | 600 | ours | 81.11 | 23.19 | 15.11 | 0.25 | 10.33 | 48.88 | 1.01 |
| | | PT-Scotch | 70.84 | 21.57 | 15.96 | 0.28 | 10.45 | 48.27 | |
| vessels | 30 | ours | 118.14 | 59.25 | 204.02 | 0.33 | 1.54 | 265.14 | 1.19 |
| | | PT-Scotch | 89.54 | 59.38 | 162.38 | 0.33 | 1.53 | 223.61 | |
| polygons | 3,600 | ours | 3.07 | 1.08 | 33.52 | 0.43 | 3.58 | 38.61 | 0.95 |
| | | PT-Scotch | 3.01 | 1.19 | 35.43 | 0.47 | 3.57 | 40.66 | |

The setup holds our partitioning on process 0: 28.6 s more than with PT-Scotch on the vessels and
10.3 s on the 3D lobule, about the time of the partition alone above. The vessels' transport is
26 % slower with ours although its halo is smaller (2,047 against 2,190 vertices) and its owned
imbalance lower (1.031 against 1.043); the halo imbalance is higher (2.20 against 1.95). Not
investigated further.

### The coarsening

The first bisection (2 parts) of each mesh with seed 0: the levels and the coarsest graph.

| Mesh | cells | levels | coarsest vertices | without tries (Task 4b) |
|---|---:|---:|---:|---:|
| 2D lobule | 5,902 | 7 | 61 | |
| 3D lobule | 251,069 | 13 | 38 | 12,272 |
| vessels | 553,482 | 14 | 43 | 26,055 |
| polygons | 13,791 | 9 | 41 | 620 |

## The multilevel partitioner without tries

The multilevel partitioner of Task 4b (commit `2f1462f6`, matching in ascending id, one try,
balance 1.03). The verdict of this round: **the gate failed on 11 of the 20 rows** (12 with the
coordinate bisection). The gate: at every mesh and every P, the halo total of ours is at most
1.10 times PT-Scotch's, and the owned imbalance of ours is at most PT-Scotch's plus 0.05. The
failing rows:

| Mesh | P | halo total, ours / PT-Scotch | owned imbalance, ours - PT-Scotch | fails on |
|---|---:|---:|---:|---|
| 2D lobule | 8 | 1.121 | +0.044 | halo |
| 2D lobule | 16 | 1.045 | +0.080 | imbalance |
| 3D lobule | 8 | 1.237 | +0.093 | halo and imbalance |
| 3D lobule | 16 | 1.201 | +0.091 | halo and imbalance |
| 3D lobule | 32 | 1.117 | +0.193 | halo and imbalance |
| vessels | 2 | 1.157 | +0.054 | halo and imbalance |
| vessels | 4 | 1.284 | +0.017 | halo |
| vessels | 8 | 1.354 | +0.060 | halo and imbalance |
| vessels | 16 | 1.218 | +0.052 | halo and imbalance |
| polygons | 4 | 1.128 | +0.008 | halo |
| polygons | 8 | 1.292 | +0.027 | halo |

### The 2D lobule

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 102 | 96 | 1.062 | 1.034 | 1.014 | +0.020 | 1.000 | 1.000 | 50 | 47 | 0.21 | 0.19 | passes |
| 4 | 242 | 222 | 1.090 | 1.054 | 1.046 | +0.008 | 1.086 | 1.482 | 119 | 109 | 0.14 | 0.12 | passes |
| 8 | 399 | 356 | 1.121 | 1.101 | 1.058 | +0.044 | 2.043 | 1.853 | 195 | 174 | 0.12 | 0.10 | fails |
| 16 | 648 | 620 | 1.045 | 1.199 | 1.118 | +0.080 | 2.319 | 2.208 | 316 | 302 | 0.12 | 0.09 | fails |
| 32 | 1,018 | 1,024 | 0.994 | 1.229 | 1.205 | +0.024 | 2.308 | 2.122 | 493 | 496 | 0.13 | 0.10 | passes |

### The 3D lobule

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 1,054 | 1,016 | 1.037 | 1.003 | 1.038 | -0.035 | 1.000 | 1.000 | 1,953 | 1,881 | 68.82 | 63.53 | passes |
| 4 | 2,461 | 2,304 | 1.068 | 1.088 | 1.089 | -0.001 | 1.047 | 1.277 | 4,445 | 4,200 | 22.66 | 17.68 | passes |
| 8 | 4,317 | 3,490 | 1.237 | 1.224 | 1.132 | +0.093 | 1.279 | 1.846 | 7,766 | 6,286 | 10.99 | 5.87 | fails |
| 16 | 5,520 | 4,595 | 1.201 | 1.323 | 1.232 | +0.091 | 2.037 | 2.171 | 9,744 | 8,175 | 8.92 | 3.03 | fails |
| 32 | 8,125 | 7,276 | 1.117 | 1.528 | 1.335 | +0.193 | 2.619 | 3.000 | 14,153 | 12,609 | 9.60 | 2.54 | fails |

### The vessels

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 427 | 369 | 1.157 | 1.064 | 1.009 | +0.054 | 1.000 | 1.000 | 764 | 652 | 315.50 | 297.74 | fails |
| 4 | 1,314 | 1,023 | 1.284 | 1.033 | 1.016 | +0.017 | 1.433 | 2.200 | 2,394 | 1,796 | 96.29 | 77.65 | fails |
| 8 | 2,965 | 2,190 | 1.354 | 1.103 | 1.043 | +0.060 | 2.379 | 1.950 | 5,374 | 3,943 | 43.12 | 24.43 | fails |
| 16 | 5,283 | 4,339 | 1.218 | 1.176 | 1.124 | +0.052 | 4.432 | 2.391 | 9,527 | 7,803 | 25.07 | 9.94 | fails |
| 32 | 9,115 | 9,164 | 0.995 | 1.229 | 1.258 | -0.029 | 6.341 | 9.079 | 16,545 | 16,530 | 25.75 | 6.26 | passes |

### The polygons

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 68 | 66 | 1.030 | 1.003 | 1.001 | +0.003 | 1.000 | 1.000 | 33 | 32 | 0.54 | 0.47 | passes |
| 4 | 246 | 218 | 1.128 | 1.037 | 1.029 | +0.008 | 1.460 | 1.477 | 121 | 107 | 0.36 | 0.28 | fails |
| 8 | 593 | 459 | 1.292 | 1.071 | 1.045 | +0.027 | 2.531 | 1.807 | 291 | 225 | 0.27 | 0.20 | fails |
| 16 | 891 | 891 | 1.000 | 1.094 | 1.095 | -0.001 | 2.134 | 2.273 | 437 | 437 | 0.27 | 0.21 | passes |
| 32 | 1,522 | 1,397 | 1.089 | 1.149 | 1.163 | -0.014 | 3.104 | 2.396 | 744 | 682 | 0.28 | 0.20 | passes |

### Short runs at 8 processes

The same study copies and command as before (below): one run of each study on 8 processes
with each partitioner, `voxstrata run <study> --out <dir> --threads 1 --no-vtu --no-zarr`,
PT-Scotch with `-- -petscpartitioner_type ptscotch`, the phases of `summary.json` in seconds, the
solve time `pressure + transport + exchange + cells`. The summaries record the partitions of the
tables above (the owned imbalances agree to the last digit). Single samples on a shared machine
(load 10 to 30).

| Study | end (s) | Partitioner | setup | pressure | transport | exchange | cells | solve | solve, ours / PT-Scotch |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| 2D lobule | 3,600 | ours | 1.86 | 0.49 | 5.14 | 0.05 | 0.34 | 6.02 | 0.88 |
| | | PT-Scotch | 1.92 | 0.55 | 5.89 | 0.05 | 0.37 | 6.87 | |
| 3D lobule | 600 | ours | 73.87 | 22.70 | 15.55 | 0.30 | 9.93 | 48.48 | 1.02 |
| | | PT-Scotch | 69.09 | 21.45 | 15.69 | 0.23 | 10.26 | 47.63 | |
| vessels | 30 | ours | 100.88 | 63.82 | 191.06 | 0.35 | 1.62 | 256.86 | 1.14 |
| | | PT-Scotch | 88.40 | 59.05 | 165.08 | 0.44 | 1.73 | 226.30 | |
| polygons | 3,600 | ours | 3.14 | 1.45 | 37.50 | 0.54 | 4.01 | 43.49 | 1.08 |
| | | PT-Scotch | 2.80 | 1.08 | 34.87 | 0.53 | 3.63 | 40.11 | |

The vessels are 14 % slower with ours (6 % before), almost all of it in the transport, where the
halo of ours is 1.35 times PT-Scotch's; the 2D lobule is 12 % faster. One run each, so a part of
these differences is the noise of the shared machine.

### Why the cut stayed high

The coarsening of the first bisection (2 parts) of each large mesh, level by level: the vertices,
the single vertices of the level (matched with none) and the heaviest coarse vertex.

| Mesh | level | vertices | single | heaviest (cells) |
|---|---:|---:|---:|---:|
| 3D lobule | 0 | 251,069 | 25,073 | 1 |
| | 2 | 79,583 | 16,395 | 4 |
| | 4 | 30,914 | 12,260 | 16 |
| | 6 | 16,529 | 11,041 | 64 |
| | 7 | 13,785 | 10,759 | 127 |
| | 8 (coarsest) | 12,272 | | 242 |
| vessels | 0 | 553,482 | 53,908 | 1 |
| | 4 | 67,054 | 26,090 | 16 |
| | 7 | 29,381 | 22,729 | 127 |
| | 8 (coarsest) | 26,055 | | 241 |
| polygons | 0 | 13,791 | 1,595 | 1 |
| | 4 | 1,729 | 649 | 16 |
| | 8 (coarsest) | 620 | | 218 |

The next level would shrink the graph by less than 10 % (12,272 to 11,415 vertices on the 3D
lobule), so the coarsening stops there, far above its target of `max(64, 8 k)` vertices. The
unmatched vertices stay between 10,500 and 12,300 from level 4 on, and most of the coarsest graph
is still single cells (8,431 of the 12,272 vertices of the 3D lobule, 17,747 of the 26,055 of the
vessels): each comes after all its neighbors in id, and they match each other over their heavier
edges before it is visited. The same matching with the vertices in another deterministic order (a
fixed permutation, below) coarsens the 3D lobule to 40 vertices in 15 levels.

### Levers measured on the coarse graphs

None of these is in the code: each changes a rule the plan fixes. The edge cut of the coarse level,
ours over PT-Scotch's (the halo total follows it closely: 1.122 against 1.117 on the 3D lobule on
32 processes), from the coarse dual graphs of the four meshes partitioned by a standalone program
on hu-gpu, at P = 2, 4, 8, 16 and 32. "Time" sums the five partitions of the vessels, one thread.

| Variant | 2D lobule | 3D lobule | vessels | polygons | time, vessels |
|---|---|---|---|---|---:|
| `voxstrata-rcb-fm` (before) | 0.98 1.02 1.31 1.03 1.00 | 1.08 1.08 1.33 1.57 1.41 | 3.21 2.49 2.06 1.79 1.41 | 2.09 1.22 1.32 1.08 1.10 | 13.6 s |
| `voxstrata-multilevel` (the code) | 1.06 1.09 1.12 1.05 0.99 | 1.04 1.06 1.24 1.19 1.12 | 1.17 1.33 1.36 1.22 1.00 | 1.03 1.13 1.29 1.00 1.09 | 39.8 s |
| without the k-way pass | 1.06 1.09 1.12 1.05 0.99 | 1.04 1.06 1.24 1.19 1.12 | 1.17 1.33 1.36 1.22 1.00 | 1.03 1.13 1.29 1.00 1.09 | 39.2 s |
| matching order: a fixed permutation (`id * 2654435761 mod n`) | 1.09 0.96 0.95 1.10 0.98 | 1.04 1.03 1.07 1.18 1.07 | 1.10 1.10 1.01 1.15 0.96 | 1.09 1.00 1.09 1.03 1.04 | 33.1 s |
| matching order: ascending degree, then id | 1.02 1.07 1.03 1.05 0.99 | 1.00 1.03 1.09 1.16 1.04 | 0.87 1.09 1.17 0.97 0.97 | 1.19 0.98 1.08 1.00 1.02 | |
| matching order: ascending weight, then id | 1.06 0.98 1.08 1.06 0.98 | 1.04 1.04 1.07 1.16 1.03 | 1.14 1.15 1.10 1.11 0.98 | 1.19 1.07 1.04 1.03 1.06 | |
| a fixed permutation and 16 seeds | 1.09 1.00 0.94 1.09 0.96 | 1.04 1.06 1.10 1.19 1.05 | 1.10 1.52 1.05 1.05 0.96 | 1.09 1.00 1.08 0.98 1.03 | |
| 16 seeds | 1.06 0.99 1.03 1.06 1.00 | 1.04 1.06 1.21 1.19 1.08 | 1.17 1.33 1.28 1.17 1.02 | 1.13 1.13 1.19 0.96 1.05 | 47.4 s |
| FM pass ends 100 moves after its best | 1.06 1.09 1.12 1.03 1.00 | 1.04 1.08 1.21 1.27 1.15 | 2.20 1.45 1.50 1.36 1.13 | 1.91 1.16 1.17 1.03 1.06 | 5.9 s |
| balance 1.01 instead of 1.03 | 1.38 1.07 1.11 1.19 1.08 | 1.04 1.08 1.23 1.43 1.32 | 1.85 1.55 1.25 1.31 1.15 | 1.97 1.19 1.39 1.06 1.09 | |
| coarsening cap of cells / (60 kx) instead of cells / (20 kx) | 1.06 1.01 1.11 1.02 0.97 | 1.04 1.06 1.24 1.19 1.10 | 1.17 1.33 1.36 1.22 1.00 | 1.16 0.97 1.05 0.98 1.04 | |

- A matching order other than ascending id removes the stall and helps most, but no single order
  passes everywhere: each leaves some rows above 1.10, at different meshes and P (the 3D lobule on
  16 processes stays at 1.16 to 1.19 in all of them). The best of the four orders per row is at
  most 1.10 everywhere but there (1.16), so several tries per bisection with the best cut kept, as
  multilevel partitioners do, is the next lever; not measured as one run.
- A coarsening stop of `max(200, 20 k)` or `max(32, 4 k)` vertices changes only the 2D meshes:
  the 3D lobule and the vessels stall before they reach any of them.
- More seeds help little; the k-way pass (positive gains only) does nothing measurable; a k-way
  pass with hill climbing is not measured.
- Ending an FM pass early is 7 times faster, but with the stalled coarsening it loses much of the
  cut (the vessels on 2 processes: 2.20).
- A tighter balance would lower the owned imbalance but costs cut on every mesh.

### Partition time

The time of `partition` alone on the coarse dual graph, one thread on hu-gpu, the standalone
program above (seconds):

| Mesh | cells | P = 2 | 4 | 8 | 16 | 32 | before, P = 32 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 2D lobule | 5,902 | 0.01 | 0.01 | 0.02 | 0.03 | 0.03 | 0.01 |
| 3D lobule | 251,069 | 1.42 | 3.00 | 4.11 | 4.65 | 5.31 | 1.83 |
| vessels | 553,482 | 2.65 | 6.08 | 7.95 | 10.30 | 12.78 | 4.35 |
| polygons | 13,791 | 0.02 | 0.04 | 0.06 | 0.06 | 0.08 | 0.02 |

Each level of the recursion coarsens and refines all cells again, so the time grows with the
number of levels; most of it is the full FM passes, which move vertices until no move is left (an
FM pass that ends early is 7 times faster, above). At liver scale (tens of millions of cells)
this serial step on process 0 would take minutes.

## Before: recursive coordinate bisection with FM (Task 4)

The partitioner `voxstrata-rcb-fm` at commit `5e6e944f`, the same measurement. Its verdict: **the
gate failed on 12 of the 20 rows**:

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

### The 2D lobule

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 94 | 96 | 0.979 | 1.015 | 1.014 | +0.001 | 1.000 | 1.000 | 46 | 47 | 0.20 | 0.19 | passes |
| 4 | 226 | 222 | 1.018 | 1.039 | 1.046 | -0.007 | 1.018 | 1.482 | 111 | 109 | 0.14 | 0.13 | passes |
| 8 | 464 | 356 | 1.303 | 1.066 | 1.058 | +0.008 | 1.381 | 1.853 | 228 | 174 | 0.10 | 0.10 | fails |
| 16 | 636 | 620 | 1.026 | 1.094 | 1.118 | -0.025 | 1.649 | 2.208 | 310 | 302 | 0.11 | 0.10 | passes |
| 32 | 1,026 | 1,024 | 1.002 | 1.174 | 1.205 | -0.030 | 2.098 | 2.122 | 497 | 496 | 0.10 | 0.10 | passes |

### The 3D lobule

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 1,094 | 1,016 | 1.077 | 1.048 | 1.038 | +0.010 | 1.000 | 1.000 | 2,031 | 1,881 | 65.51 | 63.74 | passes |
| 4 | 2,498 | 2,304 | 1.084 | 1.108 | 1.089 | +0.019 | 1.091 | 1.277 | 4,527 | 4,200 | 19.94 | 17.82 | passes |
| 8 | 4,649 | 3,490 | 1.332 | 1.210 | 1.132 | +0.079 | 1.173 | 1.846 | 8,384 | 6,286 | 8.57 | 5.99 | fails |
| 16 | 7,172 | 4,595 | 1.561 | 1.314 | 1.232 | +0.082 | 1.825 | 2.171 | 12,815 | 8,175 | 6.38 | 3.25 | fails |
| 32 | 10,093 | 7,276 | 1.387 | 1.403 | 1.335 | +0.068 | 1.820 | 3.000 | 17,770 | 12,609 | 5.76 | 2.54 | fails |

### The vessels

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 1,119 | 369 | 3.033 | 1.024 | 1.009 | +0.015 | 1.000 | 1.000 | 2,094 | 652 | 300.15 | 295.39 | fails |
| 4 | 2,400 | 1,023 | 2.346 | 1.042 | 1.016 | +0.025 | 1.303 | 2.200 | 4,471 | 1,796 | 83.47 | 77.93 | fails |
| 8 | 4,370 | 2,190 | 1.995 | 1.071 | 1.043 | +0.028 | 3.147 | 1.950 | 8,135 | 3,943 | 30.08 | 23.40 | fails |
| 16 | 7,535 | 4,339 | 1.737 | 1.156 | 1.124 | +0.032 | 4.967 | 2.391 | 13,973 | 7,803 | 17.68 | 9.75 | fails |
| 32 | 12,658 | 9,164 | 1.381 | 1.258 | 1.258 | +0.001 | 6.414 | 9.079 | 23,264 | 16,530 | 15.51 | 6.31 | fails |

### The polygons

| P | halo total, ours | halo total, PT-Scotch | ratio | owned imbalance, ours | owned imbalance, PT-Scotch | difference | halo imbalance, ours | halo imbalance, PT-Scotch | edge cut, ours | edge cut, PT-Scotch | s, ours | s, PT-Scotch | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 136 | 66 | 2.061 | 1.013 | 1.001 | +0.012 | 1.000 | 1.000 | 67 | 32 | 0.53 | 0.48 | fails |
| 4 | 266 | 218 | 1.220 | 1.050 | 1.029 | +0.021 | 1.333 | 1.477 | 131 | 107 | 0.31 | 0.27 | fails |
| 8 | 606 | 459 | 1.320 | 1.044 | 1.045 | 0.000 | 1.813 | 1.807 | 298 | 225 | 0.26 | 0.22 | fails |
| 16 | 967 | 891 | 1.085 | 1.065 | 1.095 | -0.029 | 2.123 | 2.273 | 473 | 437 | 0.21 | 0.19 | passes |
| 32 | 1,536 | 1,397 | 1.099 | 1.106 | 1.163 | -0.056 | 2.569 | 2.396 | 749 | 682 | 0.20 | 0.19 | passes |

### Short runs at 8 processes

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

On hu-gpu, in a tree of commit `1c6d7153` (or `2f1462f6` without tries, `5e6e944f` for
"before") with the native dependencies of `scripts/deps/build-native.sh` (PT-Scotch included):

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
