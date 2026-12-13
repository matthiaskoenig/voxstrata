# Our partitioner against PT-Scotch

Status: 2026-12-13, branch `feat/own-partitioner` (spec
`docs/superpowers/specs/2026-12-13-own-partitioner-design.md`, plan
`docs/superpowers/plans/2026-12-13-own-partitioner.md`, Tasks 4 and 4b). Our partitioner against
PT-Scotch on the shipped meshes, before PT-Scotch leaves the build: first the recursive coordinate
bisection refined by Fiduccia-Mattheyses (`voxstrata-rcb-fm`, Task 4, below as "before"), then,
after its gate failed, the multilevel recursive bisection with heavy-edge coarsening and a k-way
refinement (`voxstrata-multilevel`, Task 4b, the crate doc of `crates/partition` states its
rules).

## Verdict

**The gate still fails with the multilevel partitioner: 11 of the 20 rows** (12 before). The
gate: at every mesh and every P, the halo total of ours is at most 1.10 times PT-Scotch's, and the
owned imbalance of ours is at most PT-Scotch's plus 0.05. The failing rows:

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

- **The halo fell on every mesh where it failed most**: the vessels from 3.03 to 1.16 times
  PT-Scotch's on 2 processes, 2.35 to 1.28 on 4, 2.00 to 1.35 on 8; the polygons from 2.06 to
  1.03 on 2; the 3D lobule from 1.56 to 1.20 on 16. It still fails on 10 rows (12 before), worst the vessels on
  8 processes (1.35) and the polygons on 8 (1.29). Where the coordinate bisection was already
  close, the multilevel one is sometimes worse but passes: the 2D lobule on 2 processes, 0.98 to
  1.06.
- **The owned imbalance now fails on 7 rows** (3 before): the 3D lobule from 8 processes on (up to
  0.19 above PT-Scotch's on 32), the vessels on 2, 8 and 16 processes, and the 2D lobule on 16.
  The refinement uses the slack of the balance bound to lower the cut, so the cells of a part
  spread over the whole of `ceil(1.03 cells / P)`, where the coordinate bisection kept them within
  about 1.5 % (the 3D lobule on 32 processes: 7,642 to 8,032 cells, against 7,790 to 7,909 before).
  PT-Scotch partitions to an imbalance of 1 % (PETSc's default), so its owned imbalance stays low,
  and the gate allows only 0.05 above it.
- **The cause of the remaining cut: the coarsening stalls.** Heavy-edge matching in ascending id
  leaves the vertices whose neighbors all come first unmatched: the neighbors match each other
  over their heavier edges, and those vertices never choose. They stay single from level to level
  until a level shrinks the graph by less than 10 % and the coarsening stops. The first bisection
  of the 3D lobule stops at 12,272 vertices (from 251,069), of which 8,431 are single cells; the
  vessels at 26,055 (from 553,482), of which 17,747 are single cells; the polygons at 620 (from
  13,791). The initial bisection then works on a graph which is still large and mostly fine, so
  the multilevel step sees little of the global shape (below, "Why the cut stays high").
- **The k-way refinement changes almost nothing**: without it the edge cut differs by at most 0.2 %
  on every row (measured on the coarse graphs, below).
- **The cells per process of ours are within `ceil(1.03 cells / P)` on every row**, which the
  example asserts.
- **The solve time of a short run at 8 processes** is from 12 % below to 8 % above PT-Scotch's on
  three meshes; the vessels are 14 % slower with ours, in the transport (below; single runs).
- **Our partitioning takes about three times as long**: 12.8 s for the vessels on 32 processes,
  against 4.4 s with the coordinate bisection (below).

By the stop condition of the plan, PT-Scotch stays (Task 5 does not start), and the next step is
the controller's: the levers measured below, a deterministic matching order other than ascending
id first among them.

## Machine and commit

- hu-gpu: 2 AMD EPYC 7763 (2 x 64 cores, 256 threads), 2 TB of memory, Linux 6.8.0, Open MPI
  4.1.6 (`mpiexec --oversubscribe --bind-to none`). Shared with other users; the load was 3 to
  55 during the runs.
- Multilevel: the code of commit `2f1462f6` (`feat(partition)!: multilevel bisection with
  heavy-edge coarsening and k-way refinement`). Before: commit `5e6e944f`. Release builds, PETSc
  v3.26.1 with PT-Scotch 7.0.15, the shared native build of `slidesim-work/deps-check`.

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

## The multilevel partitioner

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

## Why the cut stays high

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

## Levers measured on the coarse graphs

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

## Partition time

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
FM pass that ends early is 7 times faster, above). At liver scale (tens of millions of cells) this serial step on
process 0 would take minutes.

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

On hu-gpu, in a tree of commit `2f1462f6` (or `5e6e944f` for "before") with the native
dependencies of `scripts/deps/build-native.sh` (PT-Scotch included):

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
