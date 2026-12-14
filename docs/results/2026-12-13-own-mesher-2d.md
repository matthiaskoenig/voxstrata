# Our 2D mesher against Mmg

Status: 2026-12-14, voxstrata branch `feat/own-mesher`, phase 1 of the own mesher, tasks 3 and 3b,
the final fix wave and task 3c. `mesher::generate` now meshes a 2D domain with our own
size-driven Delaunay refinement (`triangulate`) and local improvement (`improve`), without Mmg.
This page measures it against the Mmg mesher that ships on `main`, before Mmg leaves the 2D
mesher.

- **Task 3** (commits `f288f5ed` and `94eb6c63`) took Mmg out of `generate`. Its meshes passed
  every gate, but had 20 to 27 % more vertices than `main`'s and a mean SICN of 0.85. Its rows
  are kept below as "before".
- **Task 3b** (commit `49e4bb7d`, its module split `967920e5` and fix round `07ea4119`) brings
  them to Mmg's density and shape. The `improve` of task 3b collapses the shortest edges first,
  both ends to the midpoint where both are free, and smooths every free vertex. Its rows are
  kept below as "task 3b".
- **The final fix wave** (commit `9b343e2f`) makes the 2D path independent of the platform's
  libm, so that the browser build meshes as the native build does, bit for bit. glibc and
  wasi-libc round `tan`, `atan2`, `hypot`, `sin` and `cos` differently: the browser build meshed
  the lobule into 6040 triangles where the native build made 6006. The refinement now decides by
  dot products against literal constants, lengths are correctly rounded square roots, and the
  remaining arc tangents, sines and cosines come from the pure Rust `libm` crate. The bounds are
  unchanged and the meshes change slightly. Its rows are the final mesher. The jitter of the
  veins, which the 3D lobules share, keeps the platform's sine and cosine: with the `libm` crate
  there, the 3D mesher failed on the edge spec of seed 1 at a height of 40 um (a boundary face
  10.8 um off the outer surface), which meshes with the platform's values. Every scene measured
  here has no jitter.
- **Task 3c** (commit `fd5a607c`) makes the size field fast: `Size::at` reads the size from short
  lists per cell of a grid over the domain instead of searching R-trees on every call. The sizes
  equal those of the R-tree search up to rstar's own rounding in its pruning (identical on every
  tested point), and the meshes are the same (`mesh.json`, `quality.json` and `mesh.vtu` of every
  scene here are byte for byte those of the fix wave). It also found why the speed after
  the fix wave disagreed with task 3b's (see [Speed](#speed)).

Measured on hu-gpu: AMD EPYC 7763, 2 x 64 cores, 2 TB, shared with other users. The load average was
between 1 and 33 during the runs of tasks 3 and 3b (1 to 3 during their final speed run) and between
2 and 254 during those of the fix wave (2 to 12 during its speed runs), and between 2.0 and 3.4
during the speed run of task 3c, against 256 logical CPUs. Every measurement ran under
`nice -n 10`, pinned to the CPUs 64-79 (meshing; 66-79 in task 3c) or 64-71 (the FEM runs). PETSc
is the shared `native-check` build of `main`, with Mmg 5.8.0, for both meshers, except in task
3c's speed run, where ours runs with this branch's own build (PETSc without Mmg).

Verdict: **passes on density, shape, bounds, the FEM spread and speed**, with the task 3b
targets met on every scene. Ours takes 0.26 to 0.37 times the time of `main`'s `generate` on
every scene, and `voxstrata mesh` end to end 0.70 to 0.94 times `main`'s.

- **Bounds.** Every bound test passes with its bounds unchanged:
  - `tests/mesher.rs` and `tests/lobules.rs`, with `quality_bound`,
    `steep_size_field_is_meshed`, `narrow_neck_is_resolved`, `pixel_steps_are_resolved` and
    `lobule_meshes`;
  - the heavy quality sweeps (rings 0 to 4, the radius limits) and `scale`;
  - `slide_field_examples_mesh` on the three real slide fields.
- **Speed.** Against the shipped mesher, `main`'s `mesher::generate`, in separate processes
  alternating with it, at a load of 2.0 to 3.4: ours takes 0.26 to 0.37 times its time (0.37 on
  `ring1`, the closest scene). End to end, `voxstrata mesh` takes 0.70 to 0.94 times `main`'s;
  the rest of a run (PETSc's start, the domain, the quality and the files written), 0.9 to
  1.8 s depending on the scene, is the same in both. Before task 3c, ours
  took 1.26 to 1.34 times `main`'s time on `ring1` and 0.96 to 1.06 times on `500mg_m1`, and it
  was slower end to end on the three scenes timed (at a load of 24 to 74). Most of its time went
  into evaluations of the size field, whose speed depended on how the compiler split the crate
  into code units. See [Speed](#speed).
- **FEM.** All 16 totals of the run summary of the 2D lobule `spt_flow`, cut to 600 s, lie
  within the spread of two Mmg meshes of neighbouring sizes plus 0.5 percentage points. One
  needs the 0.5 points, by the call below: P at 600 s, as the field (0.212 % against a spread of
  0.143 %).
- **Density and shape (task 3b targets).**
  - Our meshes have 0.99 to 1.02 times `main`'s vertices (target: at most 1.05).
  - Their mean SICN is 0.94 to 0.95, against 0.94 to 0.96 for `main` (target: at least 0.92).
  - The smallest angle is 22.6 to 25.2 degrees and the smallest SICN 0.49 to 0.58.
  - The largest angle is 120.9 to 131.3 degrees, against 101.2 to 130.4 for `main`: our meshes
    have more angles over 90 degrees (the histograms under [The meshes](#the-meshes)).
- **The same meshes in the browser build.** `wasm_meshes_2d_as_native`
  (`wasm/host/tests/agreement.rs`) meshes the lobule and its first ring in `voxstrata.wasm` and
  finds the native meshes, bit for bit, with the same quality.

## Calls in this measurement

- **The 0.5 points apply to every total.** The design's rule: "The difference between our mesh
  and the shipped Mmg mesh must be within the reference spread of that output, plus 0.5
  percentage points for outputs whose spread is near zero." Every spread here is at most 0.143 %.
  Against an allowance of 0.5 points, that counts as near zero, so the allowance applies to all
  rows.
  - Task 3's mesh needed it on two rows: P at 300 s, as the field and as what the cells hold.
  - Task 3b's mesh needed it on two rows: P at 600 s, as the field and as what the cells hold.
  - The final mesh needs it on one row: P at 600 s, as the field.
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
  - It runs each mesher 5 times, alternating, in one process (since b9c36dc9 ours alone).
  - It prints the median of the 5 times, and asserts that the 5 meshes of each are identical.
- **main:** a throwaway example, not committed to either branch, kept on hu-gpu as
  `~/slidesim-work/mesher-fem/main_generate_tmp.rs` and listed in full under
  [main's timing example](#mains-timing-example). It is built as
  `crates/mesher/examples/main_generate_tmp.rs` in a checkout of `main` at b548952e, against the
  shared `native-check` build of `main` (PETSc with Mmg 5.8.0). For each scene it builds the
  domain and the size field as `main`'s `mesh_serial` does (`Domain::from_polygons` and
  `Size::new` for polygons, `lobule_domain` and `lobule_size` for lobules), calls `main`'s
  `mesher::generate(&petsc, &domain, &size)` 5 times and prints the median time, the quality
  `generate` returns, and the largest angle and the angle histogram of the last mesh, computed
  as `mesh2d_compare` computes them.
- **Angles:** `mesh2d_compare` and `main`'s example give the largest angle of the mesh and the
  histogram of all its angles, three per triangle, in bins of 10 degrees.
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
| ours, final | this branch after the fix wave | 5 / 20 um | 3153 vertices, 6022 triangles |
| ours, task 3b | this branch at `07ea4119` | 5 / 20 um | 3145 vertices, 6006 triangles |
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

### Task 3c

Measured at a load of 2.0 to 3.4 with `speed3c.sh` (see [Reproduce](#reproduce)):

- **The mesher.** For each scene, 5 rounds of two separate processes, `main`'s example first,
  then `mesh2d_compare`. Each process meshes the scene 5 times and prints the median; the table
  gives the median of the 5 rounds.
- **End to end.** 5 alternating runs of `voxstrata mesh` with each build, the median of the wall
  times. Both run with `CUDA_VISIBLE_DEVICES` empty, as in the earlier runs: without it, Open
  MPI's hardware probe opens the GPUs of hu-gpu, and every start of either build takes about
  0.3 s longer (0.34 and 0.32 s measured).

| scene | ours (s) | main (s) | ours / main | per round, as measured | end to end, ours (s) | end to end, main (s) | end to end, ours / main |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `lobules/scene.json` | 0.0759 | 0.2258 | 0.34 | 0.32 to 0.34 | 1.0714 | 1.2227 | 0.88 |
| `lobules/ring1.scene.json` | 0.6451 | 1.7437 | 0.37 | 0.37 | 2.4116 | 3.4242 | 0.70 |
| `slide_fields/000mg_m1/scene.json` | 0.0762 | 0.2432 | 0.31 | 0.30 to 0.36 | 1.0761 | 1.2359 | 0.87 |
| `slide_fields/281mg_m1/scene.json` | 0.1768 | 0.6437 | 0.27 | 0.27 to 0.28 | 1.4307 | 1.9020 | 0.75 |
| `slide_fields/500mg_m1/scene.json` | 0.2312 | 0.8780 | 0.26 | 0.26 to 0.29 | 1.5847 | 2.2239 | 0.71 |
| `lobules3d/prism2d.scene.json` | 0.0149 | 0.0453 | 0.33 | 0.31 to 0.33 | 0.8999 | 0.9532 | 0.94 |

- **Ours is 2.7 to 3.8 times faster than `main`'s `generate` on every scene, and faster end to
  end.** End to end the margin is smallest on `prism2d`, whose mesh takes 15 ms of a run of 0.9 s.
- **The meshes did not change.** `voxstrata mesh` writes the same `mesh.json`, `quality.json`
  and `mesh.vtu`, byte for byte, as the build of the fix wave (7f093141) on all six scenes, and
  `FIXTURE_HASH` holds. The meshes, the angles and the FEM rows below stand as they are.
- **Why the measurements after the fix wave disagreed with task 3b's.** Not because task 3b's
  harness alternated ours with the `mmg` line in one process:
  - Task 3b's binary (8ef618e5), with the meshers chosen by an environment variable, takes
    1.57 s on `ring1` with ours alone and the same alternating with the `mmg` line; without
    PETSc's initialization 1.56 s. The build of 7f093141 takes 2.33 s on the same CPUs.
  - Built with one code unit per crate (`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1`), 7f093141
    takes 1.30 s, with fat LTO also 1.30 s, and task 3b's binary 1.34 s. The default release
    profile splits each crate into 16 code units, and deleting `adapt` (b9c36dc9) probably
    changed that split: the mesher code of this path is the same in 8ef618e5 and b9c36dc9, whose
    builds take 1.57 and 2.38 s, and with one code unit 7f093141 takes 1.30 s.
  - In the slow build every phase of `generate` on `ring1` took about twice as long
    (`triangulate` 0.58 against 0.28 s, `improve` 1.61 against 0.95 s, the quality 0.147 against
    0.075 s), and so did `Size::at` (2.3 against 1.25 us per call at the vertices of the mesh):
    the phases spent most of their time in the R-tree searches of the size field.
  - Ruled out by measurement: page faults (38,000 minor faults per run, the same time with
    12,000 when glibc's mmap and trim thresholds are raised), transparent huge pages (none
    used), PETSc's initialization, the placement on the CPUs (the same CPUs, alternating).
    Hardware counters are not open to users on hu-gpu (`perf_event_paranoid` 4); the profiles
    are samples by `SIGPROF` (the `pprof` crate) in a throwaway example.
  - The end-to-end rows of the fix wave were measured under load: at a load of about 8, the
    build of 7f093141 took 1.21 and 1.24 s on `lobules/scene.json`, `main`'s 1.20 and 1.25 s.
- **The fix: the size field from a grid.** `Size::at` reads the size from short lists per cell
  of a uniform grid over the domain: the wall segments of each field and the gap points which
  can give the size somewhere in the cell, built at the first query in the cell. It takes about
  0.13 us per call. The size is a minimum, and a cell leaves out only segments and points which
  cannot attain it anywhere in the cell, so the grid gives the exact minimum over the candidates
  of the cell. That equals the R-tree search up to rstar's own rounding in its pruning (in a rare
  tie near a shared vertex its search may return a segment an ulp farther than the least); the
  two were identical on every point the tests query, cell borders and a grid at its cap of cells
  included, and give the same meshes on all six scenes. With one
  code unit the mesher is now only about 10 % faster (`improve` on `ring1` 0.47 against 0.53 s).
  The grid holds at most 2^18 cells of 56 bytes before they are built, and larger domains get
  larger cells.
- **Memory.** `scale` (114,121 vertices, its grid at the cap of 2^18 cells) peaks at 220 MB,
  against 199 MB with the build of 7f093141, and takes 4.7 s instead of 16.6 s (load about 11).
- **Where the time goes now** (a sampling profile of 5 meshings of `ring1`): `improve` 81 %, of
  which its collapses 37 %, sorting its edge lists 22 %, the hash map of its size cache 11 % and
  `Size::at` (with the builds of the cells) 22 %; `triangulate` 15 %. Ours is well inside the
  speed gate, so these are left as they are. No threshold of the plan changed: `LONGEST` 1.0,
  the smallest angle 25 degrees, `LONG` sqrt(2) and `SHORT` 1 / sqrt(2).

### After the fix wave

Measured at a load of 2 to 12 (late at night; earlier runs at a load of 34 to 254 are left out),
before task 3c:

- **Against task 3b's mesher.** `mesh2d_compare` built at b9c36dc9 (the same mesher code as task
  3b's final one, the base of the fix wave) and after the fix wave, alternating: on `ring1` 2.38
  against 2.33 s, on `500mg_m1` 0.932 against 0.897 s (3 rounds each, every round within 0.01 s).
  The user CPU time over 4 alternating runs per scene, under load, gives 0.950 to 0.978 for the
  fix wave on every scene. The refinement no longer calls `tan` and `atan2`, and lengths no
  longer call `hypot`.
- **Against `main`.** Three alternating rounds of `main`'s example and `mesh2d_compare` (`main`
  first), each the median of 5 runs:

| scene | ours (s) | main (s) | ours / main, rounds 1 to 3 |
| --- | --- | --- | --- |
| `lobules/scene.json` | 0.2381, 0.2223, 0.2217 | 0.2448, 0.2246, 0.2259 | 0.97, 0.99, 0.98 |
| `lobules/ring1.scene.json` | 2.3538, 2.3322, 2.3284 | 1.8628, 1.7389, 1.7616 | 1.26, 1.34, 1.32 |
| `slide_fields/000mg_m1/scene.json` | 0.1960, 0.2038, 0.1963 | 0.2538, 0.2349, 0.2392 | 0.77, 0.87, 0.82 |
| `slide_fields/281mg_m1/scene.json` | 0.6291, 0.6300, 0.6276 | 0.6770, 0.6325, 0.6334 | 0.93, 1.00, 0.99 |
| `slide_fields/500mg_m1/scene.json` | 0.8977, 0.9199, 0.8967 | 0.9373, 0.8682, 0.8658 | 0.96, 1.06, 1.04 |
| `lobules3d/prism2d.scene.json` | 0.0341, 0.0341, 0.0343 | 0.0497, 0.0435, 0.0436 | 0.69, 0.78, 0.79 |

- **Ours is slower than `main` on `ring1` and about as fast on the two larger slide fields.**
  This misses the design's speed gate on `ring1`.
- **The fix wave did not cause it, and task 3b's table below does not hold as measured.** The
  binary of task 3b's measurement (8ef618e5, which meshes each scene alternately with ours and
  the `mmg` line in one process) still takes 1.56 s on `ring1` today, at the same load, and gives
  the same mesh (21,462 vertices) as b9c36dc9, whose `mesh2d_compare` meshes with ours alone and
  takes 2.38 s. `main`'s example takes 1.74 to 1.86 s, as in task 3b's run. Neither PETSc's
  initialization in the process, the PETSc build linked, nor glibc's malloc thresholds explain
  the difference (each tried, each 2.32 to 2.39 s). Task 3c found the cause: the split of the
  crate into code units (see above).
- **End to end** (`voxstrata mesh`, the median of 5, while the load rose from 24 to 74), ours took
  6.23 s on `ring1` against 5.51 s for `main`, 3.10 against 2.80 s on `500mg_m1` and 1.86
  against 1.46 s on `lobules/scene.json`.

### Task 3b and task 3

Task 3b (load 1 to 3):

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

- **Task 3b's mesher is faster than `main` on every scene, in the mesher and end to end.**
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

The final mesher, after the fix wave (load 128 to 174):

| scene | mesher | vertices | triangles | min angle (deg) | max angle (deg) | min SICN | mean SICN | edge ratio |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `lobules/scene.json` | ours | 3153 | 6022 | 25.20 | 123.56 | 0.558 | 0.952 | 0.592 to 1.414 |
| `lobules/scene.json` | main | 3093 | 5902 | 25.46 | 108.19 | 0.641 | 0.960 | 0.510 to 1.582 |
| `lobules/ring1.scene.json` | ours | 21493 | 41748 | 23.60 | 123.65 | 0.560 | 0.953 | 0.520 to 1.414 |
| `lobules/ring1.scene.json` | main | 21166 | 41094 | 24.29 | 111.19 | 0.609 | 0.961 | 0.520 to 1.534 |
| `slide_fields/000mg_m1/scene.json` | ours | 3274 | 6196 | 23.81 | 120.88 | 0.584 | 0.950 | 0.555 to 1.414 |
| `slide_fields/000mg_m1/scene.json` | main | 3229 | 6106 | 23.24 | 125.28 | 0.547 | 0.955 | 0.463 to 1.533 |
| `slide_fields/281mg_m1/scene.json` | ours | 7194 | 13763 | 23.16 | 131.26 | 0.490 | 0.945 | 0.426 to 1.539 |
| `slide_fields/281mg_m1/scene.json` | main | 7208 | 13791 | 23.03 | 130.39 | 0.498 | 0.948 | 0.426 to 1.628 |
| `slide_fields/500mg_m1/scene.json` | ours | 8946 | 17145 | 22.62 | 125.33 | 0.542 | 0.943 | 0.405 to 1.463 |
| `slide_fields/500mg_m1/scene.json` | main | 8961 | 17175 | 22.44 | 125.29 | 0.541 | 0.944 | 0.405 to 1.671 |
| `lobules3d/prism2d.scene.json` | ours | 671 | 1224 | 23.31 | 129.45 | 0.503 | 0.953 | 0.570 to 1.411 |
| `lobules3d/prism2d.scene.json` | main | 678 | 1238 | 24.73 | 101.17 | 0.649 | 0.956 | 0.494 to 1.485 |

| scene | vertices ours / main | mean SICN, ours | mean SICN, main |
| --- | --- | --- | --- |
| `lobules/scene.json` | 3153/3093 = 1.02 | 0.952 | 0.960 |
| `lobules/ring1.scene.json` | 21493/21166 = 1.02 | 0.953 | 0.961 |
| `slide_fields/000mg_m1/scene.json` | 3274/3229 = 1.01 | 0.950 | 0.955 |
| `slide_fields/281mg_m1/scene.json` | 7194/7208 = 1.00 | 0.945 | 0.948 |
| `slide_fields/500mg_m1/scene.json` | 8946/8961 = 1.00 | 0.943 | 0.944 |
| `lobules3d/prism2d.scene.json` | 671/678 = 0.99 | 0.953 | 0.956 |

The angles of the final meshes, three per triangle, counted in bins of 10 degrees (no angle is
under 20 or over 140 degrees):

| scene | mesher | angles | 20-30 | 30-40 | 40-50 | 50-60 | 60-70 | 70-80 | 80-90 | 90-100 | 100-110 | 110-120 | 120-130 | 130-140 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `lobules/scene.json` | ours | 18066 | 16 | 404 | 3012 | 6171 | 5217 | 2328 | 692 | 173 | 44 | 8 | 1 | 0 |
| `lobules/scene.json` | main | 17706 | 8 | 130 | 2919 | 6374 | 5120 | 2612 | 504 | 33 | 6 | 0 | 0 | 0 |
| `lobules/ring1.scene.json` | ours | 125244 | 85 | 2581 | 20855 | 43301 | 35926 | 16330 | 4670 | 1135 | 312 | 47 | 2 | 0 |
| `lobules/ring1.scene.json` | main | 123282 | 16 | 777 | 20313 | 44298 | 36190 | 18108 | 3292 | 270 | 17 | 1 | 0 | 0 |
| `slide_fields/000mg_m1/scene.json` | ours | 18588 | 20 | 456 | 3223 | 6183 | 5272 | 2454 | 714 | 200 | 58 | 6 | 2 | 0 |
| `slide_fields/000mg_m1/scene.json` | main | 18318 | 20 | 268 | 3174 | 6371 | 4978 | 2799 | 588 | 89 | 30 | 0 | 1 | 0 |
| `slide_fields/281mg_m1/scene.json` | ours | 41289 | 97 | 1344 | 7109 | 13547 | 11254 | 5426 | 1763 | 530 | 161 | 48 | 9 | 1 |
| `slide_fields/281mg_m1/scene.json` | main | 41373 | 84 | 1032 | 7250 | 13571 | 11297 | 6007 | 1720 | 330 | 61 | 15 | 5 | 1 |
| `slide_fields/500mg_m1/scene.json` | ours | 51435 | 173 | 1788 | 8834 | 16794 | 13816 | 6729 | 2238 | 750 | 233 | 64 | 16 | 0 |
| `slide_fields/500mg_m1/scene.json` | main | 51525 | 192 | 1549 | 9106 | 16475 | 13712 | 7564 | 2218 | 537 | 138 | 31 | 3 | 0 |
| `lobules3d/prism2d.scene.json` | ours | 3672 | 8 | 75 | 582 | 1296 | 1075 | 459 | 131 | 31 | 9 | 4 | 2 | 0 |
| `lobules3d/prism2d.scene.json` | main | 3714 | 3 | 54 | 620 | 1287 | 1091 | 519 | 116 | 22 | 2 | 0 | 0 | 0 |

- **The fix wave changes the meshes slightly.** The vertices change by at most 0.5 % (668 to 671
  on `prism2d`, 3145 to 3153 on `lobules/scene.json`), the mean SICN by at most 0.001, and every
  target still holds.
- **Our angles spread wider.** Both meshers have 59 to 65 % of their angles between 50 and 70
  degrees. Ours have 1.2 to 3.3 times `main`'s angles between 30 and 40 degrees and 1.5 to 5.8
  times its angles over 90 degrees. Our largest angle is 12 to 28 degrees larger than `main`'s on
  the lobules and the prism; on the real slide fields both meshers reach 120 to 131 degrees.

Task 3b:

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

The final mesher, after the fix wave:

| total | ours | Mmg shipped | Mmg x1.25 | spread (%) | difference (%) | allowed (%) | pass |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P total_mass, 300 s | 8994.4 | 8994.82 | 9001.97 | 0.079 | 0.005 | 0.579 | yes |
| P total_mass, 600 s | 1058.32 | 1056.08 | 1057.59 | 0.143 | 0.212 | 0.643 | yes |
| S total_mass, 300 s | 161437 | 161437 | 161444 | 0.004 | 0.000 | 0.504 | yes |
| S total_mass, 600 s | 169320 | 169323 | 169335 | 0.007 | 0.002 | 0.507 | yes |
| perfusion flow central_wall | -5931.64 | -5931.38 | -5928.93 | 0.041 | 0.004 | 0.541 | yes |
| perfusion flow portal_wall | 5931.64 | 5931.38 | 5928.93 | 0.041 | 0.004 | 0.541 | yes |
| cells exchanged P, 300 s | 1.4358e+06 | 1.43579e+06 | 1.43587e+06 | 0.005 | 0.000 | 0.505 | yes |
| cells exchanged P, 600 s | 1.65498e+06 | 1.65497e+06 | 1.65508e+06 | 0.007 | 0.001 | 0.507 | yes |
| cells exchanged S, 300 s | -2.39116e+06 | -2.39116e+06 | -2.39131e+06 | 0.006 | 0.000 | 0.506 | yes |
| cells exchanged S, 600 s | -2.60041e+06 | -2.6004e+06 | -2.60058e+06 | 0.007 | 0.000 | 0.507 | yes |
| cells amounts P, 300 s | 52100.3 | 52103 | 52144.2 | 0.079 | 0.005 | 0.579 | yes |
| cells amounts P, 600 s | 8445.35 | 8441.11 | 8446.55 | 0.064 | 0.050 | 0.564 | yes |
| cells amounts S, 300 s | 903261 | 903259 | 903295 | 0.004 | 0.000 | 0.504 | yes |
| cells amounts S, 600 s | 936986 | 936988 | 937054 | 0.007 | 0.000 | 0.507 | yes |
| cells amounts T, 300 s | 1.19195e+06 | 1.19195e+06 | 1.19203e+06 | 0.007 | 0.000 | 0.507 | yes |
| cells amounts T, 600 s | 1.29829e+06 | 1.29828e+06 | 1.29837e+06 | 0.007 | 0.001 | 0.507 | yes |

Task 3b:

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

- **The final mesh: 15 of the 16 differences are within the bare spread.** The other is P at
  600 s as the field: 0.212 % against a spread of 0.143 %, 0.069 points over it, about 14 % of
  the 0.5-point allowance.
- **Task 3b's mesh: 14 of the 16 were within the bare spread.** The other two were both P at
  600 s, and they exceeded the spread by 0.100 and 0.001 points, about 20 % and 0.2 % of the
  0.5-point allowance:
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
- `run-3b1.sh` reruns ours with task 3b's build.
- The fix wave: `angles.sh` builds and runs this example and `main`'s (copied into the checkout
  of `main` for the build and removed after it) for the meshes and the angles; `speed-fw.sh`
  alternates the two for the times; `cpu-ab.sh` alternates this example at b9c36dc9 and after
  the fix wave under `/usr/bin/time`; `run-fw.sh` reruns ours in the FEM study with the final
  build, and `fem.py` computes the FEM table from the `summary.json` files.
- Task 3c: `speed3c.sh` alternates `main`'s example and this example, then `voxstrata mesh` with
  both builds (ours from a copy of this branch at fd5a607c with its own `native-check` build),
  and `summ.py` takes the medians; its log is `speed3c-2.log`.

Each run goes through `scripts/lib/proc.sh`'s `run_sim`. The FEM tables come from the
`summary.json` files.

### main's timing example

`crates/mesher/examples/main_generate_tmp.rs` in a checkout of `main` at b548952e, built with
`cargo build --release -p mesher --example main_generate_tmp` against the shared `native-check`
build of `main` and run as `main_generate_tmp <scene.json>...` from the checkout's root:

```rust
//! Throwaway (not committed): main's mesher::generate per 2D scene, the median of 5 times, with
//! the quality, the largest angle and the angle histogram of mesh2d_compare.
use std::time::Instant;

use contracts::{MeshSource, Polygons, Scene};

const BINS: usize = 18;

fn angles(mesh: &mesher::TaggedMesh) -> (f64, [usize; BINS]) {
    let mut max = 0.0_f64;
    let mut histogram = [0; BINS];
    for t in &mesh.triangles {
        let p = t.map(|v| mesh.vertices[v as usize]);
        for i in 0..3 {
            let (a, b, c) = (p[i], p[(i + 1) % 3], p[(i + 2) % 3]);
            let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
            let cross = (u[0] * v[1] - u[1] * v[0]).abs();
            let angle = cross.atan2(u[0] * v[0] + u[1] * v[1]).to_degrees();
            max = max.max(angle);
            histogram[((angle / 10.0) as usize).min(BINS - 1)] += 1;
        }
    }
    (max, histogram)
}

fn main() {
    let petsc = petsc::Petsc::init(&[]).unwrap();
    for path in std::env::args().skip(1) {
        let scene = Scene::load(&path).unwrap();
        let (domain, size) = match &scene.mesh {
            MeshSource::Polygons { path: p, size } if scene.dimension == 2 => {
                let polygons = Polygons::load(p).unwrap();
                let domain = mesher::Domain::from_polygons(&polygons).unwrap();
                let size = mesher::Size::new(size, &domain).unwrap();
                (domain, size)
            }
            MeshSource::Lobules(spec) if scene.dimension == 2 => {
                let l = lobules::Lobules::new(spec).unwrap();
                (mesher::lobule_domain(&l), mesher::lobule_size(&l))
            }
            _ => {
                eprintln!("{path}: skipped");
                continue;
            }
        };
        let mut seconds = Vec::new();
        let mut last = None;
        for _ in 0..5 {
            let t = Instant::now();
            let (mesh, quality) = mesher::generate(&petsc, &domain, &size).unwrap();
            seconds.push(t.elapsed().as_secs_f64());
            last = Some((mesh, quality));
        }
        seconds.sort_by(f64::total_cmp);
        let (mesh, q) = last.unwrap();
        let (max_angle, histogram) = angles(&mesh);
        println!(
            "{{\"scene\":\"{path}\",\"mesher\":\"main\",\"vertices\":{},\"triangles\":{},\
             \"min_angle_deg\":{},\"max_angle_deg\":{},\"angle_histogram\":{:?},\
             \"min_sicn\":{},\"mean_sicn\":{},\"edge_ratio\":{:?},\"seconds\":{}}}",
            q.vertices,
            q.triangles,
            q.min_angle_deg,
            max_angle,
            histogram,
            q.min_sicn,
            q.mean_sicn,
            q.edge_ratio.unwrap(),
            seconds[2]
        );
    }
}
```
