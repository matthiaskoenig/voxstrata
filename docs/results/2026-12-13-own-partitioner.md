# Our partitioner against PT-Scotch

Status: 2026-12-14, branch `feat/own-partitioner` (spec
`docs/superpowers/specs/2026-12-13-own-partitioner-design.md`, plan
`docs/superpowers/plans/2026-12-13-own-partitioner.md`, Tasks 4, 4b, 4c, 4d and 4e). Our
partitioner against PT-Scotch on the shipped meshes, before PT-Scotch leaves the build, in five
rounds:
- the recursive coordinate bisection refined by Fiduccia-Mattheyses (`voxstrata-rcb-fm`, Task 4,
  "before" at the end);
- the multilevel recursive bisection with heavy-edge coarsening and a k-way refinement
  (`voxstrata-multilevel`, Task 4b, "without tries" below);
- the same with a matching order which does not stall, a two-hop matching, four tries per
  bisection and the balance of 1 % PT-Scotch runs at (`voxstrata-multilevel`, Task 4c, "with
  tries" below);
- the same with FM passes which end on a stall, the four tries on large sets only, and the
  distribution balancing the ownership of shared points for every partitioner (Task 4d,
  measured against the amended gate);
- Task 4c's partitioner again (four tries on every set, FM passes to their end) with Task 4d's
  shared-point balance (Task 4e, the current code, measured against the gate of 2026-12-14 with
  an optimized PETSc; the crate doc of `crates/partition` states its rules).

## Verdict

**The gate of 2026-12-14 passes on all four meshes.** The gate (the spec's "Measuring before
switching", amended again 2026-12-14), on all four meshes:

- the short-run solve time at 8 processes, the median of 3 calm runs, is at most 1.05 times
  PT-Scotch's median;
- the cells per part stay within `ceil(1.01 * cells / parts)`.

| Study | median solve, ours (s) | median solve, PT-Scotch (s) | ours / PT-Scotch | gate |
|---|---:|---:|---:|---|
| 2D lobule | 2.63 | 2.69 | 0.978 | passes |
| 3D lobule | 28.80 | 28.92 | 0.996 | passes |
| vessels | 190.79 | 182.08 | 1.048 | passes |
| polygons | 22.52 | 22.68 | 0.993 | passes |

- **The cells per part hold on every row** of the 20 (the most cells of a part of ours against
  the bound, in the tables of Task 4e; the example asserts it): the closest are the 2D lobule
  at 32 (187 of 187) and the polygons at 4 (3,480 of 3,483).
- **The vessels pass by a hair** (1.048): PT-Scotch's own three runs span 14 %, so the ratio is
  within the noise of this shared machine.
- **The partitioner is Task 4c's** (four tries on every bisection, every FM pass to its end), with
  Task 4d's shared-point balance. Neither FM stall rule the plan named kept the halo within 2 %
  of no stall (up to 7.1 % more on the vessels, 7.5 % on the 3D lobule), so none is used.
- **Reported, not gated.** The halo total of ours is at most PT-Scotch's largest of 5 states on
  10 of the 20 rows (all five of the vessels, 0.61 to 0.96 times it) and at most 1.061 times it
  on the others (the polygons at 2: 70 against 66). The owned imbalance of ours is within 0.03
  of PT-Scotch's largest on every row but the 3D lobule at 32 (1.331 against 1.218 to 1.266).
  Our partitioning takes 24 to 49 times PT-Scotch's time on the 3D meshes (5 to 48 s against
  0.2 to 1.5 s), the target of 3 times missed on every row.
- **The gate's timings ran against an optimized PETSc.** The earlier rounds measured against the
  debug build, whose checks in the distribution dominate their `s` columns and part of their short
  runs (see "Machine and commit").

By the plan, the switch lands: Task 5 (PT-Scotch leaves the build) may start.

## Machine and commit

- hu-gpu: 2 AMD EPYC 7763 (2 x 64 cores, 256 threads), 2 TB of memory, Linux 6.8.0, Open MPI 4.1.6
  (`mpiexec --oversubscribe --bind-to none`). Shared with other users: the load was 15 to 35 in Task
  4e's short runs and 10 to 90 during its partition measurements (other tests), 100 to 275
  during the Task 4d partition measurement and 12 to 25 during its short runs, 3 to 55 in the
  earlier rounds.
- Task 4e: the code of commit `e2d40d74` (`fix(partition): four tries on every set and FM passes
  to their end again`). Task 4d: commit `1d500f55` (`feat(mesh): partition_compare measures
  PT-Scotch over five random states`). With tries (Task 4c): commit `1c6d7153`. Without tries:
  commit `2f1462f6`. Before: commit `5e6e944f`. Release builds of our code, PETSc v3.26.1 with
  PT-Scotch 7.0.15.
- **The PETSc build.** Task 4e measures against the opt build of `scripts/deps/build-native.sh
  opt` (`-O3 -march=native`, no debugging), built for the commit's tree; only the stall rules'
  partition seconds ran against the `native-check` build. Tasks 4 to 4d measured against the
  `native-check` build of `slidesim-work/deps-check` (`-O2` with PETSc's debugging), whose debug
  checks are costly: `DMPlexDistributeLabels` and `DMPlexDistributeOverlap` look points up with
  `ISLocate`, which in a debug build checks the sortedness of the index set again at each lookup,
  a cost that grows with the square of the points per process. A separate investigation measured:
  the vessels on 2 processes spend 298 s in the distribution and 605 s in the two overlap
  distributions of a run with the debug build, 2.1 s and 2.2 s with the opt build. **The `s`
  columns of Tasks 4 to 4d (the 300 s of `Mesh::from_dm` for the vessels on 2 processes, the 65 s
  for the 3D lobule on 2) measure this check, not the distribution**, and so do the setup and,
  through the overlap, part of the solve times of their short runs; as the cost depends on the
  points per process, it depends on the partition. Their halo, imbalance and cut columns are
  unaffected.

## The measurement

`crates/mesh/examples/partition_compare.rs`, run as

```bash
cargo build --release -p mesh --example partition_compare
mpiexec --oversubscribe --bind-to none -n $P \
    target/release/examples/partition_compare testdata/studies/<study>.study.json
```

for P = 2, 4, 8, 16 and 32. Process 0 meshes the study's scene once; the coarse mesh is then
distributed and refined at the study's refinements (`Mesh::from_dm`) by our partitioner, and with
`-petscpartitioner_type ptscotch`. Since Task 4d PT-Scotch distributes 5 times in a row: its
random generator, global to the process, is reset once before the first, so the first (state 0)
partitions as in a process of its own and each later one from the state the one before left,
the same 5 states in every run. Up to Task 4c the generator was reset before each of its
partitionings: PT-Scotch's columns of the earlier rounds are its state 0. Per distribution:

- **halo total**: the ghost vertices of the finest level, summed over the processes
  (`Partition::ghost_vertices`), the communication volume of a scatter;
- **owned imbalance** and **halo imbalance**: `Partition::imbalance`, the most over the fewest
  owned vertices and halo vertices of the finest level of a process, as the run summary records
  them (since Task 4d with the shared points balanced, for both partitioners);
- **edge cut**: the faces of the coarse level between cells of two processes
  (`Partition::edge_cut`), what the partitioners minimize;
- **cell imbalance** (since Task 4c): the most coarse cells of a process over their mean;
- **partition s** (since Task 4c): the time process 0 spends computing the partition alone, on
  a fresh copy of the coarse mesh before any distribution, from a barrier on: for ours
  `mesh::partition_cells` (the dual graph and our partitioner), for PT-Scotch
  `petsc::Partitioner::partition` (PETSc's graph of the cells and PT-Scotch, from its reset
  generator);
- **s**: the time process 0 spends in `Mesh::from_dm` from a barrier on: partitioning,
  distributing and refining. With the opt PETSc of Task 4e it is mostly our serial partitioning
  on process 0 (the vessels: 13 s on 2 processes, 48 s on 32, against 2 to 3 s with
  PT-Scotch). In Tasks 4 to 4d, against the debug PETSc, PETSc's debug checks in the
  distribution dominated it (300 s for the vessels on 2 processes, 6 s on 32; see "Machine and
  commit"), not the distribution itself.

The meshes, the studies of the docs' examples for the lobules and the polygons:

| Mesh | Study | Coarse cells | Refinements |
|---|---|---:|---:|
| 2D lobule | `lobules/spt_batched.study.json` | 5,902 triangles | 1 |
| 3D lobule | `lobules3d/spt_capacity.study.json` | 251,069 tetrahedra | 0 |
| vessels | `vessels/vessels_10_ged.study.json` | 553,482 tetrahedra | 0 |
| polygons | `slide_fields/281mg_m1/spt_batched.study.json` | 13,791 triangles | 1 |

## Task 4e: Task 4c's cut with the shared points balanced

The partitioner of commit `e2d40d74` (`fix(partition): four tries on every set and FM passes to
their end again`), measured against the gate of 2026-12-14. Against Task 4d:

- **Tries.** The four tries run on every bisection again, as in Task 4c.
- **FM stall.** None: a pass runs until no move is left, as in Task 4c (the measurement below).
- **Shared points.** Task 4d's `DMPlexSetPartitionBalance` stays.

The partitioner is thus Task 4c's again: every edge cut of the 20 rows equals Task 4c's (the
2D lobule at 8: 202, the vessels at 8: 3,633), and so do the test pins (the 10 x 10 x 10 grid in
6 parts, the bent tube's 136 faces). The halo totals equal Task 4c's too (which process owns a
shared point does not change how many processes see it); the owned and halo imbalances differ
by the shared-point balance.

All timings of this round, the stall rules' partition seconds excepted, ran against the opt
PETSc (`scripts/deps/build-native.sh opt`: `-O3 -march=native`, no debugging), see "Machine and
commit".

### The stall rule

The plan named `max(200, n / 10)` moves past the best cut of the pass (`n` the vertices of the
level) and asked to measure it, `max(100, n / 20)` and no stall first, and to take the cheapest
rule whose halo total is within 2 % of no stall on both the vessels and the 3D lobule at 8 and
32 processes. Four tries on every set in all three; `partition_compare` of scratch builds (the
debug `native-check` PETSc, and other tests loaded the machine to 30 to 90, so the seconds are
rough; the halo and the cut depend on neither):

| Mesh | P | stall rule | halo total | / none | edge cut | partition s | / none |
|---|---:|---|---:|---:|---:|---:|---:|
| vessels | 8 | none | 2,047 | 1.000 | 3,633 | 35.34 | 1.00 |
| vessels | 8 | `max(200, n / 10)` | 2,112 | 1.032 | 3,751 | 11.67 | 0.33 |
| vessels | 8 | `max(100, n / 20)` | 2,112 | 1.032 | 3,751 | 10.15 | 0.29 |
| vessels | 32 | none | 7,968 | 1.000 | 14,412 | 50.52 | 1.00 |
| vessels | 32 | `max(200, n / 10)` | 8,530 | 1.071 | 15,331 | 16.20 | 0.32 |
| vessels | 32 | `max(100, n / 20)` | 8,538 | 1.072 | 15,346 | 14.27 | 0.28 |
| 3D lobule | 8 | none | 3,488 | 1.000 | 6,345 | 15.43 | 1.00 |
| 3D lobule | 8 | `max(200, n / 10)` | 3,751 | 1.075 | 6,732 | 5.40 | 0.35 |
| 3D lobule | 8 | `max(100, n / 20)` | 3,751 | 1.075 | 6,732 | 4.83 | 0.31 |
| 3D lobule | 32 | none | 7,626 | 1.000 | 13,273 | 22.99 | 1.00 |
| 3D lobule | 32 | `max(200, n / 10)` | 7,743 | 1.015 | 13,470 | 7.12 | 0.31 |
| 3D lobule | 32 | `max(100, n / 20)` | 7,739 | 1.015 | 13,464 | 6.26 | 0.27 |

**Neither stall rule qualifies**: both raise the halo of the vessels at 8 by 3.2 % and at 32 by
7.1 %, and of the 3D lobule at 8 by 7.5 % (at 32 by 1.5 %). The two rules cut alike: a pass
which stalls stalls long before either bound. So no stall rule: the FM passes run to their end,
and our partitioning takes 3 times as long as with a stall.

### The 2D lobule

| P | halo total, ours | halo total, PT-Scotch (5 states) | ours / PT-Scotch's largest | owned imbalance, ours | owned imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch (state 0) | cell imbalance, ours | cell imbalance, PT-Scotch (state 0) | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | ours / PT-Scotch | s, ours | s, PT-Scotch (state 0) | most cells of a part, ours (bound) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 100 | 100 to 100 | 1.000 | 1.006 | 1.001 to 1.001 | 1.000 | 1.000 | 1.004 | 1.001 | 49 | 49 to 49 | 0.03 | 0.00 | 7.35 | 0.07 | 0.04 | 2,962 (2,981) |
| 4 | 230 | 218 to 218 | 1.055 | 1.028 | 1.010 to 1.010 | 1.184 | 1.483 | 1.004 | 1.002 | 113 | 107 to 107 | 0.06 | 0.01 | 7.50 | 0.08 | 0.03 | 1,482 (1,491) |
| 8 | 412 | 344 to 400 | 1.030 | 1.028 | 1.027 to 1.047 | 2.426 | 2.108 | 1.006 | 1.006 | 202 | 168 to 196 | 0.08 | 0.01 | 7.43 | 0.10 | 0.03 | 742 (746) |
| 16 | 624 | 610 to 624 | 1.000 | 1.078 | 1.073 to 1.122 | 2.239 | 1.982 | 1.003 | 1.006 | 304 | 297 to 304 | 0.11 | 0.02 | 6.13 | 0.13 | 0.04 | 370 (373) |
| 32 | 998 | 999 to 1,022 | 0.977 | 1.197 | 1.159 to 1.226 | 2.179 | 2.308 | 1.014 | 1.008 | 483 | 483 to 495 | 0.13 | 0.02 | 5.51 | 0.15 | 0.04 | 187 (187) |

### The 3D lobule

| P | halo total, ours | halo total, PT-Scotch (5 states) | ours / PT-Scotch's largest | owned imbalance, ours | owned imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch (state 0) | cell imbalance, ours | cell imbalance, PT-Scotch (state 0) | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | ours / PT-Scotch | s, ours | s, PT-Scotch (state 0) | most cells of a part, ours (bound) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 1,027 | 1,013 to 1,018 | 1.009 | 1.005 | 1.005 to 1.006 | 1.000 | 1.000 | 1.000 | 1.000 | 1,904 | 1,876 to 1,886 | 5.42 | 0.22 | 24.47 | 6.13 | 0.95 | 125,535 (126,790) |
| 4 | 2,390 | 2,225 to 2,335 | 1.024 | 1.015 | 1.005 to 1.021 | 1.221 | 1.153 | 1.006 | 1.004 | 4,348 | 4,092 to 4,283 | 8.45 | 0.35 | 23.85 | 9.00 | 0.93 | 63,128 (63,395) |
| 8 | 3,488 | 3,461 to 3,567 | 0.978 | 1.068 | 1.038 to 1.042 | 1.607 | 1.526 | 1.007 | 1.010 | 6,345 | 6,243 to 6,419 | 13.38 | 0.50 | 26.52 | 14.01 | 1.08 | 31,612 (31,698) |
| 16 | 5,262 | 4,848 to 5,029 | 1.046 | 1.099 | 1.091 to 1.111 | 2.159 | 2.237 | 1.009 | 1.010 | 9,301 | 8,558 to 8,877 | 17.49 | 0.64 | 27.30 | 18.07 | 1.14 | 15,829 (15,849) |
| 32 | 7,626 | 7,240 to 7,296 | 1.045 | 1.331 | 1.218 to 1.266 | 2.570 | 3.333 | 1.007 | 1.010 | 13,273 | 12,545 to 12,676 | 20.80 | 0.76 | 27.32 | 21.28 | 1.24 | 7,903 (7,925) |

### The vessels

| P | halo total, ours | halo total, PT-Scotch (5 states) | ours / PT-Scotch's largest | owned imbalance, ours | owned imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch (state 0) | cell imbalance, ours | cell imbalance, PT-Scotch (state 0) | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | ours / PT-Scotch | s, ours | s, PT-Scotch (state 0) | most cells of a part, ours (bound) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 329 | 372 to 541 | 0.608 | 1.010 | 1.000 to 1.006 | 1.000 | 1.000 | 1.006 | 1.001 | 575 | 653 to 959 | 11.33 | 0.33 | 34.42 | 12.96 | 2.19 | 278,265 (279,509) |
| 4 | 934 | 1,031 to 1,192 | 0.784 | 1.025 | 1.008 to 1.017 | 2.322 | 2.259 | 1.010 | 1.003 | 1,628 | 1,812 to 2,115 | 20.22 | 0.43 | 46.68 | 21.65 | 1.75 | 139,709 (139,755) |
| 8 | 2,047 | 2,193 to 2,193 | 0.933 | 1.041 | 1.029 to 1.041 | 2.183 | 1.982 | 1.010 | 1.010 | 3,633 | 3,944 to 3,944 | 27.38 | 0.61 | 45.22 | 29.59 | 1.90 | 69,853 (69,878) |
| 16 | 4,539 | 4,423 to 4,728 | 0.960 | 1.098 | 1.065 to 1.098 | 3.152 | 2.610 | 1.009 | 1.010 | 8,152 | 7,913 to 8,522 | 44.69 | 0.95 | 46.91 | 42.24 | 2.14 | 34,901 (34,939) |
| 32 | 7,968 | 7,840 to 8,392 | 0.949 | 1.199 | 1.183 to 1.253 | 5.240 | 5.806 | 1.009 | 1.010 | 14,412 | 14,126 to 15,190 | 45.70 | 1.37 | 33.47 | 47.99 | 2.69 | 17,446 (17,470) |

### The polygons

| P | halo total, ours | halo total, PT-Scotch (5 states) | ours / PT-Scotch's largest | owned imbalance, ours | owned imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch (state 0) | cell imbalance, ours | cell imbalance, PT-Scotch (state 0) | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | ours / PT-Scotch | s, ours | s, PT-Scotch (state 0) | most cells of a part, ours (bound) |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 70 | 66 to 66 | 1.061 | 1.002 | 1.004 to 1.004 | 1.000 | 1.000 | 1.001 | 1.000 | 34 | 32 to 32 | 0.07 | 0.01 | 10.99 | 0.16 | 0.09 | 6,900 (6,965) |
| 4 | 214 | 214 to 214 | 1.000 | 1.010 | 1.024 to 1.024 | 1.229 | 1.432 | 1.009 | 1.005 | 105 | 105 to 105 | 0.13 | 0.01 | 11.11 | 0.19 | 0.06 | 3,480 (3,483) |
| 8 | 482 | 465 to 467 | 1.032 | 1.036 | 1.031 to 1.040 | 1.589 | 1.800 | 1.006 | 1.006 | 237 | 228 to 229 | 0.23 | 0.02 | 12.75 | 0.26 | 0.06 | 1,735 (1,742) |
| 16 | 884 | 846 to 883 | 1.001 | 1.061 | 1.036 to 1.067 | 1.949 | 2.475 | 1.007 | 1.008 | 433 | 415 to 433 | 0.30 | 0.03 | 9.82 | 0.34 | 0.07 | 868 (871) |
| 32 | 1,460 | 1,383 to 1,433 | 1.019 | 1.107 | 1.097 to 1.124 | 2.849 | 2.569 | 1.007 | 1.007 | 713 | 675 to 700 | 0.32 | 0.04 | 7.97 | 0.37 | 0.08 | 434 (436) |

PT-Scotch's partitions with the opt PETSc are not those of the `native-check` build of the
earlier rounds, though both are PT-Scotch 7.0.15 from the same random states (the 2D lobule at
2: halo 100 against 96), presumably from the compiler flags (`-O3 -march=native` against `-O2`).
Ours are the same in both builds (our partitioner is deterministic and reads only the mesh).

### Partition time

The partition alone on process 0, seconds, against the opt PETSc, at commit `e2d40d74` (at 8 and
32 processes again after the review's change in "Review fixes" below). Not gated; the target of
the plan, at most 3 times PT-Scotch's, is missed on every row:

| Mesh | ours | PT-Scotch | ours / PT-Scotch |
|---|---|---|---|
| 3D lobule | 5.42 to 20.80 | 0.22 to 0.76 | 24 to 27 |
| vessels | 11.33 to 45.70 | 0.33 to 1.37 | 33 to 47 |
| 2D lobule | 0.03 to 0.13 | 0.00 to 0.02 | 6 to 8 |
| polygons | 0.07 to 0.32 | 0.01 to 0.04 | 8 to 13 |

With the opt PETSc PT-Scotch partitions about twice as fast as in Task 4c (the 3D lobule:
0.22 to 0.76 s against 0.49 to 1.24 s), while ours, almost all in our own code, takes about
Task 4c's time (the 3D lobule 7.2 to 22.8 s there, the vessels 15.1 to 50.9 s), with every FM
pass run to its end. On the vessels it is the most of the `s` column: from 13 s at 2 processes
to 48 s at 32, against 2 to 3 s for PT-Scotch.

### Review fixes

The review of Tasks 4 to 4e changed the FM's search for the first move that fits the room
(commit `83de375d`). It walked a side's boundary vertices in order of gain and passed over every
one too heavy for the room; near a side's bound on a coarse level the room is often one cell,
and with every pass run to its end that can cost the moves times the boundary. Now each side
keeps one set per weight class (`floor(log2(weight))`), and the search passes over too heavy
vertices of the class of the room only. It finds the same vertex, so every partition is
unchanged bit for bit (the pins, and the halo, cut and imbalances of the rows below).

Entries passed over, the vessels at 8 parts (our partition alone, one process, scratch counters):

| | moves | entries passed over | the most in one pass |
|---|---:|---:|---:|
| one set per side (before) | 45,951,523 | 202,440,203 (111,506,764 at a room of one cell) | 3,623,382 (75,680 vertices) |
| one set per weight class | 45,951,523 | 8,507,646 (none at a room of one cell) | 65,879 (9,827 vertices) |

The time does not drop: the passed-over entries were cheap steps through a set, and the sets per
class cost more than they save at these sizes. The partition alone, alternating the two builds
twice on one process (seconds): the vessels 27.2 to 27.3 before and 28.0 to 28.9 after at 8
parts, 40.7 to 41.3 and 42.0 to 43.1 at 32; the 3D lobule 11.9 to 12.5 and 12.2 to 12.6 at 8,
18.4 to 19.5 and 19.1 to 19.6 at 32. The change bounds the worst case for larger meshes at 2 to
4 % now. (A variant which also kept the first entry of each class beside it was slower still,
up to 5 %.)

The partition times of `partition_compare` at 8 and 32 processes again, the final code, the opt
PETSc (`partition s`, seconds; the polygons ran at a load of 50):

| Mesh | P | ours, before | ours, after | PT-Scotch | ours / PT-Scotch |
|---|---:|---:|---:|---:|---:|
| 2D lobule | 8 | 0.08 | 0.09 | 0.01 | 8 |
| 2D lobule | 32 | 0.13 | 0.14 | 0.02 | 6 |
| 3D lobule | 8 | 13.38 | 12.48 | 0.44 | 28 |
| 3D lobule | 32 | 20.80 | 21.89 | 0.78 | 28 |
| vessels | 8 | 27.38 | 28.41 | 0.58 | 49 |
| vessels | 32 | 45.70 | 48.23 | 1.49 | 32 |
| polygons | 8 | 0.23 | 0.25 | 0.02 | 13 |
| polygons | 32 | 0.32 | 0.34 | 0.04 | 8 |

A follow-up for liver-scale meshes, not done here: the graph of a set's cells (level 0 of the
coarsening) holds a copy of the cells' centroids (24 bytes per cell in 3D) and an edge weight
of one per edge (about 16 bytes per cell), both duplicates of what the input already says.
Dropping them needs level 0 to read the input's centroids through the set and the edges
without weights, a change to the graph type and its hot loops, so it waits for a measurement at
that scale.

### Short runs at 8 processes

The study copies and command of the earlier rounds (see "Reproduce"), built against the opt
PETSc, 3 calm runs per study and partitioner, ours and PT-Scotch alternating: a run started at a
1-minute load below 32 and counted only if the 1- and 5-minute loads at its end were below 48
(our 8 processes included); all 24 runs met that at the first attempt (the load at the start
was 14 to 32, at the end at most 35). The phases of `summary.json` in seconds, the solve time
`pressure + transport + exchange + cells`:

| Study | end (s) | Partitioner | run | load at start | setup | pressure | transport | exchange | cells | solve |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 2D lobule | 3,600 | ours | 1 | 25 | 1.42 | 0.13 | 1.93 | 0.03 | 0.35 | 2.45 |
| | | ours | 2 | 23 | 1.48 | 0.14 | 2.14 | 0.03 | 0.34 | 2.65 |
| | | ours | 3 | 20 | 1.50 | 0.13 | 2.14 | 0.03 | 0.34 | 2.63 |
| | | PT-Scotch | 1 | 24 | 1.41 | 0.14 | 2.16 | 0.03 | 0.36 | 2.69 |
| | | PT-Scotch | 2 | 21 | 1.42 | 0.13 | 2.29 | 0.03 | 0.34 | 2.80 |
| | | PT-Scotch | 3 | 18 | 1.39 | 0.13 | 2.13 | 0.03 | 0.34 | 2.64 |
| 3D lobule | 600 | ours | 1 | 22 | 77.50 | 2.74 | 15.72 | 0.52 | 11.47 | 30.44 |
| | | ours | 2 | 20 | 68.66 | 2.42 | 14.67 | 0.52 | 11.18 | 28.80 |
| | | ours | 3 | 28 | 76.26 | 2.72 | 13.37 | 0.32 | 11.73 | 28.14 |
| | | PT-Scotch | 1 | 25 | 65.24 | 2.84 | 15.07 | 0.38 | 10.82 | 29.11 |
| | | PT-Scotch | 2 | 23 | 62.24 | 2.77 | 14.08 | 0.41 | 11.66 | 28.92 |
| | | PT-Scotch | 3 | 32 | 62.12 | 2.68 | 13.84 | 0.43 | 11.71 | 28.66 |
| vessels | 30 | ours | 1 | 32 | 88.04 | 5.70 | 176.19 | 0.67 | 1.69 | 184.24 |
| | | ours | 2 | 29 | 90.82 | 6.39 | 181.98 | 0.62 | 1.80 | 190.79 |
| | | ours | 3 | 22 | 90.33 | 6.10 | 183.08 | 0.36 | 1.69 | 191.24 |
| | | PT-Scotch | 1 | 15 | 70.78 | 6.62 | 177.45 | 0.70 | 1.87 | 186.64 |
| | | PT-Scotch | 2 | 23 | 54.13 | 6.15 | 173.61 | 0.59 | 1.73 | 182.08 |
| | | PT-Scotch | 3 | 25 | 56.42 | 5.90 | 156.08 | 0.34 | 1.53 | 163.86 |
| polygons | 3,600 | ours | 1 | 16 | 2.06 | 0.29 | 18.95 | 0.47 | 3.79 | 23.51 |
| | | ours | 2 | 15 | 1.98 | 0.27 | 18.08 | 0.45 | 3.71 | 22.52 |
| | | ours | 3 | 22 | 1.95 | 0.28 | 16.89 | 0.34 | 3.65 | 21.15 |
| | | PT-Scotch | 1 | 16 | 1.89 | 0.27 | 18.08 | 0.38 | 3.65 | 22.38 |
| | | PT-Scotch | 2 | 14 | 1.89 | 0.27 | 20.58 | 0.58 | 3.91 | 25.34 |
| | | PT-Scotch | 3 | 25 | 1.84 | 0.27 | 18.41 | 0.35 | 3.65 | 22.68 |

The gate on the medians:

| Study | median solve, ours | median solve, PT-Scotch | ours / PT-Scotch | gate (at most 1.05) |
|---|---:|---:|---:|---|
| 2D lobule | 2.63 | 2.69 | 0.978 | passes |
| 3D lobule | 28.80 | 28.92 | 0.996 | passes |
| vessels | 190.79 | 182.08 | 1.048 | passes |
| polygons | 22.52 | 22.68 | 0.993 | passes |

- **Every mesh passes**, the vessels by a hair: 1.048, where PT-Scotch's own three runs span
  163.9 to 186.6 s (14 %) and ours 184.2 to 191.2 s. On this shared machine the same work varies
  by more than the 5 % of the gate on the vessels (see "The vessels' solve" in Task 4d), so the
  vessels' ratio is within the noise either way.
- **The opt PETSc changes the picture of the earlier rounds**: the 2D lobule solves in 2.6 s
  against 6.5 s with the debug build, the 3D lobule in 29 s against 51 s, the vessels in 185 s
  against 250 s, the pressure solve of the vessels in 6 s against 70 s. The setup holds the
  meshing (most of it on the 3D meshes) and our partitioning on process 0: 6 to 14 s more than
  with PT-Scotch on the 3D lobule, 18 to 36 s on the vessels.

## Task 4d: shared points balanced, faster partitioning

The partitioner and distribution of commit `1d500f55`, three changes against Task 4c:

- **Shared points.** Every distribution, ours or PT-Scotch's, sets `DMPlexSetPartitionBalance`:
  PETSc spreads the points two processes share over them instead of giving each to the process
  of the higher rank. The owned imbalance follows the cells closer (the 3D lobule at 32
  processes: 1.370 for ours, 1.203 to 1.253 for PT-Scotch; 1.603 and 1.335 in Task 4c).
- **FM passes end on a stall**: after `max(25, n / 100)` moves in a row which do not lower the
  best cut of the pass (`n` the vertices of the level), then the roll back to the best prefix.
- **Four tries on large sets only**: a set of more than `max(2000, cells / 64)` cells takes the
  four seeds, a smaller one seed 0 alone.

PT-Scotch is measured over 5 random states per mesh and P (see "The measurement"); its columns
give the smallest to the largest of the five, except where a state is named (state 0, the state
of a process of its own, the PT-Scotch of the earlier rounds).

### Verdict under the amended gate

**The amended gate fails: on 15 of the 20 halo rows, and on the solve time of one mesh of
four, the 2D lobule.**
The gate, as the user amended it after Task 4c (the spec's "Measuring before switching"), on all
four meshes:

- the solve time of the short run at 8 processes, the median of 3 runs, is at most 1.05 times
  PT-Scotch's median;
- the halo total at every P is at most PT-Scotch's largest over 5 of its random states;
- the cells per part stay within `ceil(1.01 * cells / parts)`.

- **Solve time: 3 of the 4 meshes pass, the 2D lobule fails by a hair** (the medians of 3 runs
  at 8 processes, ours over PT-Scotch): the 2D lobule 1.052, the 3D lobule 0.999, the vessels
  0.963 (0.882 in a first, partly loaded set), the polygons 0.973. On the 2D lobule every run of ours is slower than every run
  of PT-Scotch; its halo at 8 processes is 1.37 times PT-Scotch's (488 against 356).

The failing halo rows (the 5 others pass: the 3D lobule at 16, the vessels at 2, 4, 16 and 32):

| Mesh | P | halo total, ours | PT-Scotch's largest (5 states) | ours / largest | gate |
|---|---:|---:|---:|---:|---|
| 2D lobule | 2 | 100 | 96 | 1.042 | fails |
| 2D lobule | 4 | 232 | 228 | 1.018 | fails |
| 2D lobule | 8 | 488 | 370 | 1.319 | fails |
| 2D lobule | 16 | 721 | 654 | 1.102 | fails |
| 2D lobule | 32 | 1,060 | 1,032 | 1.027 | fails |
| 3D lobule | 2 | 1,038 | 1,016 | 1.022 | fails |
| 3D lobule | 4 | 2,400 | 2,304 | 1.042 | fails |
| 3D lobule | 8 | 3,751 | 3,648 | 1.028 | fails |
| 3D lobule | 32 | 7,753 | 7,276 | 1.066 | fails |
| vessels | 8 | 2,581 | 2,190 | 1.179 | fails |
| polygons | 2 | 70 | 66 | 1.061 | fails |
| polygons | 4 | 227 | 218 | 1.041 | fails |
| polygons | 8 | 492 | 465 | 1.058 | fails |
| polygons | 16 | 919 | 891 | 1.031 | fails |
| polygons | 32 | 1,715 | 1,397 | 1.228 | fails |

- **The cells per part hold on every row** (the example asserts the bound; the most over the mean
  is at most 1.014 for ours, up to 1.022 for PT-Scotch).
- **The halo misses on 15 rows, and the two speed changes are the reason on most of them.** On
  the 2D meshes (5,902 and 13,791 coarse cells), almost every set of the recursion has fewer
  than the 2,000 cells which take four tries, and a single try cuts more (the 2D lobule at 8
  processes: 239 cut faces against 202 in Task 4c and PT-Scotch's 174 to 181). On the 3D
  meshes the tries still run (a set there has more than `cells / 64` cells down to the last
  bisection), and the cut grows from the FM passes ending on a stall (the vessels at 8
  processes: 4,619 against 3,633 in Task 4c and PT-Scotch's 3,943). The two levers alone and
  together are in "The two speed changes, one at a time" below.
- **Task 4c's partitioner would not have passed the halo part of this gate either**: against
  the same PT-Scotch largest it fails 10 rows (the 2D lobule at 2, 4 and 8, the 3D lobule at 2,
  4, 16 and 32, the polygons at 2, 8 and 32), and passes all five of the vessels. PT-Scotch's states hardly vary on the 2D meshes at 2 and
  4 processes (one or two distinct partitions), so there the gate asks to match PT-Scotch's best.
- **The shared-point balance works.** With `DMPlexSetPartitionBalance` the owned imbalance of
  the 3D lobule at 32 processes is 1.370 for ours and 1.203 to 1.253 for PT-Scotch (1.603 and
  1.335 before, without the balance); it is no longer gated.
- **The partitioning is 2 to 4 times faster than in Task 4c, but not within 3 times
  PT-Scotch's** (target, not gated): the vessels take 6.8 to 13.0 s against 15.1 to 50.9 s in
  Task 4c, PT-Scotch 1.4 to 2.8 s (4.4 to 8.3 times); the 3D lobule 5.1 to 15.9 s against 7.2
  to 22.8 s, PT-Scotch 1.2 to 2.2 s (2.8 to 7.1 times). The machine was loaded by other users
  (load 100 to 275) during this measurement, and PT-Scotch's own times are up to 3 times those
  of Task 4c, so the ratios are rough.
- **The vessels' slower solve of Task 4c does not come back**: 0.963 times PT-Scotch on a calm
  machine, 0.882 in a first set. The numerical work of a run is identical in every repeat with the
  same partitioner, yet its time varies by a third between runs on this shared machine; with
  `-log_view`, ours needs 7 % fewer Krylov iterations than PT-Scotch there. See "The vessels'
  solve".

By the stop condition of the plan, PT-Scotch stayed (Task 5 did not start), and the results went
to the user, who replaced the halo rule by the solve time (the spec's "Amended again
2026-12-14") and asked for Task 4e.

### The 2D lobule

| P | halo total, ours | halo total, PT-Scotch (5 states) | ours / PT-Scotch's largest | owned imbalance, ours | owned imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch (state 0) | cell imbalance, ours | cell imbalance, PT-Scotch (state 0) | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | ours / PT-Scotch | s, ours | s, PT-Scotch (state 0) | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 100 | 96 to 96 | 1.042 | 1.006 | 1.004 to 1.004 | 1.000 | 1.000 | 1.004 | 1.001 | 49 | 47 to 47 | 0.07 | 0.01 | 5.21 | 0.69 | 0.56 | fails |
| 4 | 232 | 222 to 228 | 1.018 | 1.033 | 1.005 to 1.021 | 1.300 | 1.494 | 1.007 | 1.002 | 114 | 109 to 112 | 0.05 | 0.02 | 2.20 | 0.46 | 0.23 | fails |
| 8 | 488 | 356 to 370 | 1.319 | 1.057 | 1.028 to 1.040 | 1.890 | 1.838 | 1.007 | 1.007 | 239 | 174 to 181 | 0.06 | 0.03 | 2.21 | 0.50 | 0.28 | fails |
| 16 | 721 | 620 to 654 | 1.102 | 1.083 | 1.087 to 1.123 | 2.957 | 2.148 | 1.011 | 1.008 | 352 | 302 to 319 | 0.13 | 0.04 | 3.34 | 0.38 | 0.36 | fails |
| 32 | 1,060 | 1,002 to 1,032 | 1.027 | 1.156 | 1.177 to 1.200 | 2.615 | 2.098 | 1.014 | 1.003 | 512 | 485 to 500 | 0.05 | 0.07 | 0.77 | 0.36 | 0.25 | fails |

### The 3D lobule

| P | halo total, ours | halo total, PT-Scotch (5 states) | ours / PT-Scotch's largest | owned imbalance, ours | owned imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch (state 0) | cell imbalance, ours | cell imbalance, PT-Scotch (state 0) | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | ours / PT-Scotch | s, ours | s, PT-Scotch (state 0) | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 1,038 | 1,016 to 1,016 | 1.022 | 1.011 | 1.004 to 1.005 | 1.000 | 1.000 | 1.008 | 1.000 | 1,926 | 1,881 to 1,883 | 7.96 | 1.56 | 5.10 | 109.28 | 111.68 | fails |
| 4 | 2,400 | 2,294 to 2,304 | 1.042 | 1.044 | 1.021 to 1.037 | 1.068 | 1.212 | 1.006 | 1.004 | 4,354 | 4,149 to 4,218 | 6.50 | 1.23 | 5.29 | 47.48 | 43.03 | fails |
| 8 | 3,751 | 3,490 to 3,648 | 1.028 | 1.095 | 1.022 to 1.037 | 1.483 | 1.696 | 1.007 | 1.005 | 6,742 | 6,286 to 6,541 | 5.52 | 1.95 | 2.84 | 22.86 | 13.94 | fails |
| 16 | 5,057 | 4,581 to 5,079 | 0.996 | 1.180 | 1.076 to 1.114 | 1.956 | 1.886 | 1.006 | 1.009 | 8,970 | 8,156 to 8,989 | 5.05 | 1.65 | 3.06 | 9.15 | 4.87 | passes |
| 32 | 7,753 | 7,154 to 7,276 | 1.066 | 1.370 | 1.203 to 1.253 | 2.500 | 2.902 | 1.006 | 1.010 | 13,489 | 12,399 to 12,609 | 15.93 | 2.24 | 7.10 | 14.39 | 4.09 | fails |

### The vessels

| P | halo total, ours | halo total, PT-Scotch (5 states) | ours / PT-Scotch's largest | owned imbalance, ours | owned imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch (state 0) | cell imbalance, ours | cell imbalance, PT-Scotch (state 0) | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | ours / PT-Scotch | s, ours | s, PT-Scotch (state 0) | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 419 | 369 to 551 | 0.760 | 1.003 | 1.001 to 1.006 | 1.000 | 1.000 | 1.003 | 1.001 | 753 | 652 to 983 | 6.75 | 1.53 | 4.42 | 589.96 | 535.65 | passes |
| 4 | 939 | 1,023 to 1,175 | 0.799 | 1.024 | 1.010 to 1.017 | 2.320 | 2.207 | 1.010 | 1.004 | 1,639 | 1,796 to 2,081 | 12.18 | 2.76 | 4.41 | 103.64 | 102.98 | passes |
| 8 | 2,581 | 2,190 to 2,190 | 1.179 | 1.034 | 1.031 to 1.042 | 2.251 | 1.967 | 1.007 | 1.010 | 4,619 | 3,943 to 3,943 | 11.54 | 1.39 | 8.33 | 32.75 | 24.19 | fails |
| 16 | 4,552 | 4,339 to 4,663 | 0.976 | 1.096 | 1.082 to 1.104 | 3.470 | 2.407 | 1.009 | 1.010 | 8,182 | 7,803 to 8,381 | 11.44 | 1.75 | 6.55 | 19.23 | 9.75 | passes |
| 32 | 8,975 | 7,995 to 9,164 | 0.979 | 1.215 | 1.144 to 1.232 | 3.887 | 8.618 | 1.010 | 1.022 | 16,221 | 14,389 to 16,530 | 12.96 | 2.27 | 5.72 | 16.66 | 6.15 | passes |

### The polygons

| P | halo total, ours | halo total, PT-Scotch (5 states) | ours / PT-Scotch's largest | owned imbalance, ours | owned imbalance, PT-Scotch | halo imbalance, ours | halo imbalance, PT-Scotch (state 0) | cell imbalance, ours | cell imbalance, PT-Scotch (state 0) | edge cut, ours | edge cut, PT-Scotch | partition s, ours | partition s, PT-Scotch | ours / PT-Scotch | s, ours | s, PT-Scotch (state 0) | gate |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 2 | 70 | 66 to 66 | 1.061 | 1.002 | 1.004 to 1.004 | 1.000 | 1.000 | 1.001 | 1.000 | 34 | 32 to 32 | 0.06 | 0.02 | 3.47 | 0.55 | 0.48 | fails |
| 4 | 227 | 218 to 218 | 1.041 | 1.016 | 1.020 to 1.020 | 1.316 | 1.477 | 1.006 | 1.007 | 111 | 107 to 107 | 0.07 | 0.03 | 2.76 | 0.35 | 0.29 | fails |
| 8 | 492 | 459 to 465 | 1.058 | 1.036 | 1.031 to 1.034 | 1.480 | 1.774 | 1.006 | 1.006 | 242 | 225 to 228 | 0.09 | 0.04 | 2.17 | 0.28 | 0.22 | fails |
| 16 | 919 | 875 to 891 | 1.031 | 1.055 | 1.048 to 1.068 | 2.219 | 2.273 | 1.008 | 1.006 | 450 | 429 to 437 | 0.11 | 0.06 | 1.93 | 0.26 | 0.19 | fails |
| 32 | 1,715 | 1,359 to 1,397 | 1.228 | 1.138 | 1.112 to 1.151 | 2.738 | 2.396 | 1.007 | 1.007 | 837 | 663 to 682 | 0.12 | 0.07 | 1.75 | 0.26 | 0.19 | fails |

### Partition time

The partition alone on process 0, seconds (the `partition s` columns). The target of the plan,
at most 3 times PT-Scotch's on every mesh at every P, is met on 8 of the 20 rows (the 2D lobule
at 4, 8 and 32, the polygons at 4 to 32, the 3D lobule at 8) and missed on the others, the
vessels on every P:

| Mesh | ours, Task 4d | ours, Task 4c | PT-Scotch, Task 4d | ours / PT-Scotch, Task 4d |
|---|---|---|---|---|
| 3D lobule | 5.1 to 15.9 | 7.2 to 22.8 | 1.2 to 2.2 | 2.8 to 7.1 |
| vessels | 6.8 to 13.0 | 15.1 to 50.9 | 1.4 to 2.8 | 4.4 to 8.3 |
| 2D lobule | 0.05 to 0.13 | 0.05 to 0.15 | 0.01 to 0.07 | 0.8 to 5.2 |
| polygons | 0.06 to 0.12 | 0.11 to 0.36 | 0.02 to 0.07 | 1.8 to 3.5 |

The measurement ran while other users loaded the machine (load 100 to 275 on 256 threads):
PT-Scotch's own times are up to 3 times those of Task 4c (the 3D lobule on 2 processes: 1.56
against 0.49 s), and single rows jump (ours on the 3D lobule at 32: 15.9 s, at 16: 5.1 s). The
ratios are therefore rough; the vessels' partition is 2 to 4 times faster than in Task 4c on
every P.

### The two speed changes, one at a time

To tell which change costs the cut, the partitioner was built with each lever alone: "stall
only" keeps four tries on every set, "tries only" runs every FM pass to its end. "Neither" is the
partitioner of Task 4c (it reproduces Task 4c's cuts exactly). Edge cuts of the coarse level
(for the 2D meshes from the distribution of `partition_compare`, for the 3D meshes from the
partition alone with a scratch program, the same count):

| Mesh | P | both (Task 4d) | stall only | tries only | neither (Task 4c) | PT-Scotch |
|---|---:|---:|---:|---:|---:|---|
| 2D lobule | 2 | 49 | 49 | 49 | 49 | 47 |
| 2D lobule | 4 | 114 | 114 | 113 | 113 | 109 to 112 |
| 2D lobule | 8 | 239 | 206 | 238 | 202 | 174 to 181 |
| 2D lobule | 16 | 352 | 312 | 341 | 304 | 302 to 319 |
| 2D lobule | 32 | 512 | 486 | 528 | 483 | 485 to 500 |
| polygons | 2 | 34 | 34 | 34 | 34 | 32 |
| polygons | 4 | 111 | 111 | 105 | 105 | 107 |
| polygons | 8 | 242 | 242 | 237 | 237 | 225 to 228 |
| polygons | 16 | 450 | 430 | 468 | 433 | 429 to 437 |
| polygons | 32 | 837 | 694 | 763 | 713 | 663 to 682 |
| 3D lobule | 2 | 1,926 | 1,926 | 1,904 | 1,904 | 1,881 to 1,883 |
| 3D lobule | 4 | 4,354 | 4,354 | 4,348 | 4,348 | 4,149 to 4,218 |
| 3D lobule | 8 | 6,742 | 6,742 | 6,345 | 6,345 | 6,286 to 6,541 |
| 3D lobule | 16 | 8,970 | 8,970 | 9,301 | 9,301 | 8,156 to 8,989 |
| 3D lobule | 32 | 13,489 | 13,489 | 13,273 | 13,273 | 12,399 to 12,609 |
| vessels | 2 | 753 | 753 | 575 | 575 | 652 to 983 |
| vessels | 4 | 1,639 | 1,639 | 1,628 | 1,628 | 1,796 to 2,081 |
| vessels | 8 | 4,619 | 4,619 | 3,633 | 3,633 | 3,943 |
| vessels | 16 | 8,182 | 8,182 | 8,152 | 8,152 | 7,803 to 8,381 |
| vessels | 32 | 16,221 | 16,221 | 14,412 | 14,412 | 14,389 to 16,530 |

- On the 3D meshes the tries rule changes nothing (every set of the recursion has more than
  `cells / 64` cells), and the stall alone moves the cut: up 27 % on the vessels at 8, 31 % at 2,
  6 % on the 3D lobule at 8, down 4 % on the 3D lobule at 16.
- On the 2D meshes the single try on the small sets costs most (the 2D lobule at 8: 238 with
  the tries rule alone, 206 with the stall alone), and the two together cost more than either.
- No lever alone brings the halo within PT-Scotch's largest on every row: Task 4c ("neither")
  fails 10 of the 20 rows already (see the verdict).

### Short runs at 8 processes

The study copies and command of the earlier rounds (see "Reproduce"), 3 runs per study and
partitioner, ours and PT-Scotch alternating, the phases of `summary.json` in seconds, the solve
time `pressure + transport + exchange + cells`. The load at the start of each run was 12 to 25
for the lobules and 52 to 55 for the polygons; for the vessels see below.

| Study | end (s) | Partitioner | run | load at start | setup | pressure | transport | exchange | cells | solve |
|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 2D lobule | 3,600 | ours | 1 | 25 | 1.92 | 0.53 | 5.88 | 0.06 | 0.37 | 6.84 |
| | | ours | 2 | 21 | 1.88 | 0.53 | 6.07 | 0.06 | 0.36 | 7.02 |
| | | ours | 3 | 20 | 1.91 | 0.55 | 5.79 | 0.06 | 0.37 | 6.77 |
| | | PT-Scotch | 1 | 22 | 1.79 | 0.50 | 5.71 | 0.05 | 0.35 | 6.62 |
| | | PT-Scotch | 2 | 20 | 1.92 | 0.52 | 5.51 | 0.08 | 0.38 | 6.48 |
| | | PT-Scotch | 3 | 20 | 1.84 | 0.53 | 5.55 | 0.06 | 0.36 | 6.50 |
| 3D lobule | 600 | ours | 1 | 19 | 77.00 | 23.23 | 16.30 | 0.28 | 11.15 | 50.95 |
| | | ours | 2 | 13 | 74.79 | 24.13 | 16.29 | 0.31 | 10.45 | 51.18 |
| | | ours | 3 | 17 | 77.69 | 23.46 | 15.14 | 0.29 | 10.43 | 49.33 |
| | | PT-Scotch | 1 | 14 | 72.96 | 22.55 | 16.65 | 0.25 | 10.97 | 50.42 |
| | | PT-Scotch | 2 | 13 | 71.08 | 23.26 | 16.96 | 0.36 | 10.95 | 51.53 |
| | | PT-Scotch | 3 | 13 | 71.11 | 22.12 | 17.25 | 0.35 | 11.30 | 51.02 |
| vessels | 30 | ours | 1 | 16 | 100.41 | 63.85 | 150.23 | 0.36 | 1.67 | 216.11 |
| | | ours | 2 | 182 | 301.55 | 73.04 | 171.34 | 0.60 | 1.89 | 246.87 |
| | | ours | 3 | 49 | 115.03 | 72.71 | 168.56 | 0.50 | 1.79 | 243.56 |
| | | PT-Scotch | 1 | 12 | 102.74 | 73.87 | 887.00 | 2.72 | 3.96 | 967.54 |
| | | PT-Scotch | 2 | 37 | 109.27 | 75.23 | 198.06 | 0.83 | 2.01 | 276.13 |
| | | PT-Scotch | 3 | 54 | 111.01 | 69.92 | 192.77 | 0.47 | 1.76 | 264.92 |
| polygons | 3,600 | ours | 1 | 54 | 3.57 | 1.35 | 35.80 | 0.65 | 4.09 | 41.90 |
| | | ours | 2 | 52 | 3.27 | 1.43 | 36.98 | 0.72 | 4.13 | 43.25 |
| | | ours | 3 | 52 | 3.15 | 1.28 | 33.94 | 0.68 | 4.07 | 39.98 |
| | | PT-Scotch | 1 | 52 | 3.44 | 1.31 | 36.98 | 0.68 | 4.11 | 43.07 |
| | | PT-Scotch | 2 | 55 | 3.14 | 1.30 | 37.39 | 0.66 | 4.11 | 43.45 |
| | | PT-Scotch | 3 | 52 | 3.16 | 1.30 | 34.96 | 0.66 | 4.08 | 41.00 |

The gate on the medians:

| Study | median solve, ours | median solve, PT-Scotch | ours / PT-Scotch | gate (at most 1.05) |
|---|---:|---:|---:|---|
| 2D lobule | 6.84 | 6.50 | 1.052 | fails |
| 3D lobule | 50.95 | 51.02 | 0.999 | passes |
| vessels | 243.56 | 276.13 | 0.882 | passes |
| polygons | 41.90 | 43.07 | 0.973 | passes |

- **The 2D lobule fails by a hair, and the cost is real**: every run of ours is slower than
  every run of PT-Scotch (6.77 to 7.02 s against 6.48 to 6.62 s), in the transport. Its halo at 8
  processes is 488 vertices against PT-Scotch's 356 (1.37 times), from the single try on its
  small sets (above).
- The 3D lobule and the polygons are within 1 % and 3 % of PT-Scotch.
- The setup holds our partitioning on process 0: 2 to 7 s more than with PT-Scotch on the 3D
  lobule (about the partition alone), against 10 s in Task 4c.

### The vessels' solve

Task 4c's single pair of runs had ours 19 % slower on the vessels (solve 265 against 224 s, the
transport 204 against 162 s). In Task 4d the vessels ran 3 times per partitioner twice, and twice
more with `-log_view`:

- **The first set** (the table above) ran into other users' jobs: the load rose to about 180
  during PT-Scotch's first run (its transport took 887 s) and at the start of our second (its
  setup 302 s). The median still counts the other two runs: ours 0.882 times PT-Scotch.
- **The second set** waited for a 1-minute load below 64 before each run and kept a run only if
  the 5-minute load at its end was below 72 (our 8 processes included). One run of PT-Scotch was
  loaded (transport 672 s) and ran again.

| Partitioner | run | load at start | setup | pressure | transport | exchange | cells | solve |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| ours | 1 | 56 | 113.06 | 77.05 | 191.40 | 0.57 | 1.87 | 270.88 |
| ours | 2 | 47 | 136.08 | 74.82 | 174.76 | 0.52 | 1.85 | 251.94 |
| ours | 3 | 52 | 118.86 | 71.24 | 173.56 | 0.49 | 1.87 | 247.15 |
| PT-Scotch | 1 | 45 | 101.60 | 72.99 | 187.71 | 0.47 | 1.74 | 262.91 |
| PT-Scotch | 2 | 47 | 108.32 | 68.37 | 191.16 | 0.47 | 1.73 | 261.73 |
| PT-Scotch | 3 | 53 | 95.41 | 64.90 | 179.92 | 0.41 | 1.67 | 246.90 |
| ours, `-log_view` | 1 | 21 | 101.92 | 64.26 | 203.33 | 0.64 | 1.89 | 270.12 |
| PT-Scotch, `-log_view` | 1 | 22 | 93.83 | 61.12 | 227.77 | 0.40 | 1.63 | 290.93 |

The medians of the second set: ours 251.94 s, PT-Scotch 261.73 s, **0.963**. The gate takes this
set (both pass).

**Finding: the slower solve of Task 4c is not a cost of our partitioner; it does not come back.**
- The work of a run is the same in every repeat with the same partitioner, bit for bit: the
  transport's preconditioner builds (13), recovered steps (ours 11, PT-Scotch 14), shortened
  attempts (15 and 16) and the cells' steps are identical in all of its runs. Yet the transport
  of ours took 150 to 203 s over 7 runs and PT-Scotch's 180 to 228 s over 6 (without the two
  loaded ones). Run to run, the same work varies by a third on this shared machine, more than
  the 19 % of Task 4c's single pair.
- `-log_view` of the pair on a quiet machine (load 21): ours took 34,959 applications of the
  preconditioner against 37,386 (7 % fewer Krylov iterations), 186,685 matrix products against
  198,950, and 0.99 against 1.08 Tflop in all. It sent 17 % more messages (7.9 against 6.8
  million, 8 % more bytes): its halo at 8 processes is larger (2,581 against 2,190 vertices) and
  less even (halo imbalance 2.25 against 1.97). The transport time follows the iterations, not
  the halo.
- The iterations depend on the partition: the solver adapts its steps and rebuilds its
  multigrid (PETSc's GAMG on the vessels' single level) from what it sees, and that changes with
  the distributed matrix. In Task 4c ours took 17 preconditioner builds and 20 shortened attempts
  against PT-Scotch's 11 and 12; with Task 4d's partition and the shared points balanced, both
  take 13 builds, and ours fewer recovered steps and shortened attempts. So part of Task 4c's gap
  was the solver's path on that partition, the rest the noise above.
- Not the cause: the halo (ours is larger now and solves faster), the shared points (balanced
  for both now; the owned imbalance is 1.034 against 1.031), the order of a process's cells
  (both partitioners hand PETSc the cells of a part in ascending number, so the local order
  follows the mesh's numbering alike).

Nothing in the partitioner or the distribution was changed for the vessels.

## Task 4c: the multilevel partitioner with tries

The partitioner of commit `1c6d7153`, measured against the first gate of the spec, before the
amendment.

### Verdict under the first gate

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

By the stop condition of the plan, PT-Scotch stayed, and the user amended the gate (Task 4d).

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

## Task 4b: the multilevel partitioner without tries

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

On hu-gpu, in a tree of commit `e2d40d74` (Task 4e; `1d500f55` for Task 4d, `1c6d7153` with
tries, `2f1462f6` without tries, `5e6e944f` for "before") with the native dependencies of
`scripts/deps/build-native.sh` (PT-Scotch included; for timings the opt build, Task 4e):

```bash
scripts/deps/build-native.sh opt && . deps/install/native-opt/env.sh
cargo build --release -p mesh --example partition_compare
cargo build --release -p voxstrata
for study in lobules/spt_batched lobules3d/spt_capacity vessels/vessels_10_ged \
    slide_fields/281mg_m1/spt_batched; do
  for p in 2 4 8 16 32; do
    timeout 5400 mpiexec --oversubscribe --bind-to none -n $p \
        target/release/examples/partition_compare testdata/studies/$study.study.json
  done
done
```

The meshing of the vessels and of the 3D lobule takes about a minute each on process 0 per run.
The loop took 31 minutes in Task 4c and 2 hours 7 minutes in Task 4d (5 distributions by
PT-Scotch instead of one, on a loaded machine, against the debug PETSc: the vessels on 2
processes alone took an hour), 21 minutes in Task 4e (the opt PETSc).

The short runs: `voxstrata run <study copy> --out <dir> --threads 1 --no-vtu --no-zarr` under
`mpiexec --oversubscribe --bind-to none -n 8`, with `-- -petscpartitioner_type ptscotch` for
PT-Scotch, on copies of the studies whose `time.end` is shortened (2D lobule and polygons
3,600 s, 3D lobule 600 s, vessels 30 s) and whose scene and model are given by absolute path.
In Task 4d each study ran 3 times per partitioner, ours and PT-Scotch alternating. In Task 4e
too, against the opt PETSc, each run starting at a 1-minute load below 32 and counted only if
the 1- and 5-minute loads at its end were below 48 (our 8 processes included); a run outside
that ran again.
