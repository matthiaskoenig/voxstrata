# Results

Each milestone ends with runs on real slides or vessel trees, recorded with every number, table
and figure in one document per run. The pages of this section are those documents: they live in
`docs/results/` of the repository, their figures in a folder of the same name beside them, and the
scripts that made them are named in their "Reproduce" sections. The slides are not in the
repository, so these runs are not part of CI. For what voxstrata does today, start with the
[overview](../index.md), the [methods](../methods/index.md) and
[Voxstrata Studio](https://matthiaskoenig.github.io/voxstrata-studio/).

<figure markdown="span">
  ![Sucrose at 1, 3 and 10 s](2026-11-m2-real-slide/sucrose.png)
  <figcaption>Sucrose entering a real field at the portal walls, at 1, 3 and 10 s (milestone 2).</figcaption>
</figure>

## The milestones at a glance

| Milestone | What it brought | Results |
| --- | --- | --- |
| 0 | Spike: PETSc and libCEED driven from Rust in `wasm32-wasip1`, a 2D Poisson problem in wasmtime and Node, within 3.3e-16 of the native run | |
| 1 | Diffusion-reaction on slideviz meshes, P1 on DMPlex, libCEED operators, BDF2, geometric multigrid, MPI | |
| 2 | Maps in the scene, coefficients as tables over maps, anisotropic Darcy perfusion, advection with SUPG, mass balance | [Perfusion on a real slide](2026-11-m2-real-slide.md) |
| 3 | Conservative Darcy velocity, SBML cell models on every element (engine and batched libCEED paths), Strang coupling, performance | [Wall classes](2026-11-m3-wall-classes.md), [performance](2026-11-m3-performance.md) |
| 4 | Meshing in Rust (tagged polygons and parametric lobules), faster transport solves, the `result/1` output, the browser build in WebAssembly | [Meshing real slides](2026-11-m4-meshing.md), [transport solves](2026-11-m4-performance.md), [split step](2026-11-m4-split-step.md) |
| Driven coupling | The cells driven by their blood, positivity-preserving transport, the regimes of uptake | [Regimes and split steps](2026-11-driven-coupling.md) |
| Browser on all cores | The cells of the browser build on a pool of kernel workers, bitwise as one thread | [The browser on all cores](2026-11-browser-multicore.md) |
| Viewer v1 | The web viewer (WebGPU; retired since, Voxstrata Studio replaces it): the fields and cell values of a `result/1` store (`result/4` since the 3D lobules) or a live run on the mesh over time, the slide under it; then on this site with an example result and as the lobule demo | [Studio](https://matthiaskoenig.github.io/voxstrata-studio/), its [lobule demo](https://matthiaskoenig.github.io/voxstrata-studio/?scene=lobule2d) |
| Native threads | The transport and the cells on the threads of a process beside MPI, bit for bit on every thread count | [The transport and the cells in parallel](2026-11-parallel.md) |
| Lobules in 3D | Tetrahedral meshes whose vessel walls Mmg's level-set mode cuts, the solvers of 2D on tetrahedra, the `result/4` store of 2D and 3D, the viewer's slice of a 3D result, native 3D examples, the 3D example then on this site and 3D slabs in the lobule demo | [Meshes](2026-11-lobule-3d-meshing.md), [solvers](2026-12-lobule-3d-solvers.md), [examples](2026-12-lobule-3d-examples.md), [renderer](2026-12-viewer-3d-benchmark.md), [viewer and browser](2026-12-lobule-3d-viewer.md) |
| Vessel trees | The liver block meshed in tetrahedra around four vascular trees pruned at a radius, the terminals as carved beads or as points, the unmeshed lumina as a porosity field, the trees and their terminals written beside the mesh | [Meshing vessel trees](../methods/meshing.md#vessel-trees) |

Later milestones bring GPUs (libCEED's CUDA and HIP backends) and 3D meshes from stacks of serial
sections, by the route of the 3D lobules; the cell models on the dosed slides, calibrated to their
necrosis, wait for larger hardware ([deferred](m3-dosed-slides.md)).

## Applications

Studies on the voxel engine with a tumor model, run on GPUs.

- **[A tumor lit up by gadoxetate on the set 100 vessel trees](2026-12-16-showcase-set100.md)**:
  the hepatobiliary gadoxetate run, the 28-day lenvatinib response and a combined run on one
  geometry, where viable tumor takes up three times the gadoxetate of healthy liver and is
  bright in the image, with the clinical direction and a 200 um grid beside it.
- **[Vessel-tree HCC and lenvatinib](hcc-tree.md)**: CUDA simulations on hu-gpu
  coupling resolved vessel delivery to exclusive tumor states, with a five-minute
  loading transient and matched 28-day untreated and 4 nM courses.
- **[Daily PK and a 50 µm tumor](hcc-pk-tree.md)**: the 1,000-terminal vessel trees at 500 um
  coupled to a 50 µm cellular tumor region of 44 million voxels, daily lenvatinib inputs from a
  PBPK/PD model.

## Milestones

The runs that closed milestones 2 to 4 and the driven coupling.

- **[M2: perfusion on a real slide](2026-11-m2-real-slide.md)**: the chain from a slide pair to
  slidesim without manual steps, Darcy flow from 5 portal to 13 central wall pieces of a 1500 um
  field, interstitial velocities against the literature, a sucrose front, the mass balance and
  the non-conservation of the primal velocity.
- **[M3: wall classes on dosed slides](2026-11-m3-wall-classes.md)**: whether the portal and
  central classification of the lumina from CYP2E1 holds on the dosed slides, and the scenes with
  the `cyp2e1` and `necrosis` maps.
- **[M3: performance](2026-11-m3-performance.md)**: profiles of the transport and the changes
  that made a step 29 times faster, the setup and output phases, and the coupled 24 h baseline of
  cells and fields on both paths.
- **[M4: meshing real slides](2026-11-m4-meshing.md)**: slidesim's mesher on slideviz's tagged
  polygons of real slides against slideviz's gmsh meshes (passing, after a cap of the size at
  short boundary segments; slideviz retires its gmsh step), and three real fields as example
  scenes.
- **[M4: transport solves](2026-11-m4-performance.md)**: the linear solves of the transport
  with 5.8 times fewer flops on the generated lobule (coarse solve, initial guess, the linear
  tolerance `solver.linear_rtol` of the studies), measured on small problems.
- **[M4: split step of the coupled SPT runs](2026-11-m4-split-step.md)**: the Strang
  splitting of cells and transport at split steps from 120 to 10 s against a reference at 5 s,
  on the generated lobule and the 7 lobules: first order, 30 s the largest split step within
  1 % of the uptake and 0.01 of the necrosis, at 1.7 times the cost of 60 s.
- **[Driven coupling: regimes and split steps](2026-11-driven-coupling.md)**: the driven
  coupling of the cells to their blood against a reference at 5 s in three regimes of SPT uptake
  (`f_metabolism` 1, 10, 100) on the generated lobule and a coarse lobule: every goal met at
  120 s for `f_metabolism` 1 and 10, 15 s for 100 (30 s at the edge), 60 s on 7 lobules; at 120 s
  3.1, 1.5 and 1.27 times faster than the Strang splitting at 30 s (2.3 times slower at 15 s);
  nothing negative.
- **[Cells on dosed slides (deferred)](m3-dosed-slides.md)**: the SPT cell model for 24 h on
  dosed slides, the simulated necrosis against the measured one; deferred to later, larger
  hardware, not part of milestone 3.

## 3D lobules

Meshing, solving and viewing lobules in tetrahedra.

- **[The meshes of 3D lobules](2026-11-lobule-3d-meshing.md)**: `slidesim mesh` of one lobule
  and of seven at the heights of the 3D examples, without the 12-segment floor of the wall size
  in 3D (the user's decision) and with a final optimisation pass of Mmg: at `wall_um` 20 and
  `interior_um` 50 every example meets its cap of tetrahedra, the three of one lobule the goal of
  the dihedral angles (at least 16.1 degrees), the seven lobules (1.8 x 10^6 tetrahedra, 10 min)
  all but 2 tetrahedra at a portal wall (4.80 degrees, accepted); the bound of `wall_um` at 0.8
  times the vessel radius; and the tags at the creases of the portal tracts with the border,
  fixed after these runs found them wrong at large `interior_um`.
- **[The solvers in 3D](2026-12-lobule-3d-solvers.md)**: Darcy, the transport and the driven
  coupling on tetrahedra by the code path of 2D: the first 3D runs and their costs (the small
  lobule, the prism and part A's slab of 6.4 x 10^4 tetrahedra: the Krylov iterations per Newton
  step do not grow, on one process the direct coarse solve is most of the time); the prism, a
  straight 3D lobule against the 2D lobule: pressure, flows, the outlet of a tracer and the S uptake
  of SPT within 1 % (0.06 to 0.72 of the bounds), the velocity within 1 % as a norm and missed
  pointwise (0.29 of the largest speed, the O(h) of the lowest-order velocity on two unrelated
  meshes); BDF2 above the inflow value by 9.6 % on a steep 3D front; 2D within rounding of `main`
  (up to 6.0e-9 after 120 s of SPT, every transport count unchanged).
- **[The native 3D examples](2026-12-lobule-3d-examples.md)**: the first 3D runs at the sizes of
  the examples: the viewer's example (one lobule of 300 um height, S and P with the SPT cells for
  30 min) within its caps, a store of 157 MB in 2.2 min on 2 processes; the capacity- and the
  flow-limited regime on one lobule of 600 um height for 12 h and 3 h (cut from 24 h to the cap of
  1 h on 10 CPUs), with pericentral necrosis from 3 h, and the flow-limited uptake of the first
  minutes; nothing negative, the balances closed; a tracer through seven lobules of 150 um height
  (451,779 tetrahedra, 12.4 GB), cut from 600 um since a 3D run takes 27 kB per tetrahedron (most
  in libCEED's vectors) and part A's 1.8 x 10^6 would take 49 GB, the Krylov iterations per Newton
  step 1.04 times those of one lobule; on one process the LU of the whole mesh makes the transport
  up to 6 times slower than algebraic multigrid on two.
- **[The 3D renderer benchmark](2026-12-viewer-3d-benchmark.md)**:
  the slice of 2 x 10^6 tetrahedra computed and drawn by the viewer's own WebGPU passes (on the CPU
  in a worker, or in a compute shader) against vtk.js: a slider move in 4.9 ms with the compute
  shader on an integrated GPU, 18.3 ms with the CPU slicer, 31.8 ms with vtk.js, which cannot slice
  tetrahedra itself; the compute shader is taken, every candidate under 100 ms at 10^6 tetrahedra.
- **[The 3D viewer and the browser slab](2026-12-lobule-3d-viewer.md)**: the
  viewer's slice of 10^6 tetrahedra in its page within 16.6 to 24.4 ms on an integrated GPU (the
  spec's 100 ms); the browser build meshing a 3D lobule bit for bit as natively; the demo's slabs at
  about 24 kB per tetrahedron and field, 1804 MiB on the 75 um slab (the default, within 2 GiB) and
  3658 MiB on the 150 um slab (within the 4 GiB of wasm32) in wasmtime, Node, Chromium and Firefox;
  the first frame of the default slab in 10 to 12 s (the spec's 60 s).

## Performance

Where the time goes, and the changes that made the runs faster.

- **[The browser on all cores](2026-11-browser-multicore.md)**: the kernel pool of the browser
  build on 1, 7 and 19 lobules in Node and the demo in Chromium: the cells about 3 times faster
  with 4 kernel workers, bitwise as one thread; the run 1.25 to 1.4 times, near the bound of the
  serial transport.
- **[The optimizations of the browser build](2026-12-17-wasm-optimizations.md)**: the five
  optimizations of issue #6 checked against the build (compiler options, SIMD of the C libraries,
  the kernel pool, one crossing per output) and the two open ones measured on 7 lobules: SIMD for
  the Rust code and a `wasm-opt` pass change the run time by nothing beyond the noise, so neither
  is adopted; a parallel transport is the gain left.
- **[The transport and the cells in parallel](2026-11-parallel.md)**: where the fifth of the
  transport in `KSPSetUp` comes from: one Chebyshev eigenvalue estimate per Newton iteration, as
  `PCMG` gives the finest smoother the Newton Jacobian, not the rebuilds of the multigrid (0.4 to
  3.9 % of the estimates); the estimate replaced by a Gershgorin bound of the Jacobian, the
  transport 17 to 20 % faster at unchanged accuracy, the goal of phase 1 met; the flux
  correction, the values of the Jacobian, the mat-vecs and the vector ops on the threads of a
  process, bit for bit the numbers of one thread; the reductions of the vector ops in fixed blocks,
  more accurate than PETSc's serial sums, move the goals by at most 1.9e-10 of a tenth of their
  margins; on several processes the work is balanced (PT-Scotch, owned rows within 1 %), the
  scatter imbalance of 9.3 that of 4 processes on 3 cores, and the insertion of the Jacobian on
  3 threads 47 % faster, bit for bit `MatSetValuesCOO`; the stand-in acceptance: on 5 threads
  the cells 4.7 times faster, the transport 1.75 and the stepping time 2.18 times (PETSc's serial
  half of the transport bounds one process near 2), bit for bit on every thread count.
- **[What the gadoxetate run costs, and where the cost is](2026-12-vessels-ged-runtime.md)**:
  the coupled run of the vessel trees, 553,482 tetrahedra with a liver cell model in every
  element. The transport is 83 % of it, and it costs a fixed start of 178 s plus 1.661 s per
  simulated second; the start is a transient, over once the field has spread from the inflow
  terminals. One pair of terminals 2484 um apart, whose vessels overlap by 513 um, carries 7
  times the fastest flow more than 2 mm away and every element of the mesh above a Courant rate
  of 1,000 /s. 16 processes, `linear_rtol` 1e-4 and a step of 0.5 s together took the start from
  424 to 181 s at 0.08 % in the mass of the field; of what is left, 85 % of the preconditioner's
  arithmetic is the triangular solve on its coarse grid, which a coarser `gamg` limit cuts by a
  factor of 9.6. The size of the elements is not a lever, and on a shared machine a single
  timing is worth little. The study also found two defects, both fixed here: an option in
  `solver.petsc_options` which carried the field's prefix was dropped in silence, and the mass
  balance's reconstruction of a step followed BDF2 only, so any study with cells died under
  backward Euler.
- **[Native CPU and GPU performance](2026-12-performance.md)**: shared geometry and assembly
  storage, smaller cell buffers, coarse-solver experiments, and paired CPU/CUDA benchmarks with full
  field and cell result comparisons on `hu-gpu`.
- **[Device transport, coarse solvers and quadrature](2026-12-performance-followup.md)**:
  current 3D and vessel controls, device AFC, incomplete coarse factorizations, lower-quadrature
  memory measurements, and the reusable model initializer.
- **[The compartment equations of the vascular trees](2026-12-28-vascular-ode.md)**: the
  Radau sweep of `crates/vascular` against CVODES, and its two rounds of rewriting: 18 times
  faster on one core for the coupling by time steps, and the trees and terminals as one system
  without the error of an exchange (set 10000, 16 min: 0.059 s at an error of 5e-6), with exact
  amounts and several substances.
- **[Our partitioner against PT-Scotch](2026-12-13-own-partitioner.md)**: our partitioner
  against PT-Scotch on the 2D and 3D lobules, the vessels and the polygons at 2 to 32 processes,
  in five rounds, from the coordinate bisection refined by FM to the multilevel bisection with
  four tries per bisection, FM passes run to their end and the ownership of shared points
  balanced. The final round passes the gate on the solve time and the balance: the median solve
  of a short run at 8 processes is 0.98 to 1.05 times PT-Scotch's (the vessels 1.048, within
  the 14 % spread of PT-Scotch's own runs), and every part holds within 1 % of the mean. The
  halo and the imbalances are reported (the halo at most 1.06 times PT-Scotch's largest of 5
  random states); our partitioning takes 24 to 49 times PT-Scotch's time on the 3D meshes. The
  switch lands. The timings of the final round ran against an optimized PETSc; the earlier
  rounds' distribution times measure the debug build's checks.
- **[Our 2D mesher against Mmg](2026-12-13-own-mesher-2d.md)**: `mesher::generate` without Mmg,
  by our own Delaunay refinement and local improvement: every quality bound unchanged, Mmg's
  density and shape (0.99 to 1.02 times the vertices of `main`'s Mmg mesher, a mean SICN of 0.94
  to 0.95), 0.61 to 0.94 times its time on every 2D scene, and all 16 totals of the 2D lobule
  `spt_flow` (600 s) within the spread of two Mmg meshes of neighbouring sizes plus 0.5
  percentage points for spreads near zero (two rows need the allowance).
- **[Our 3D stuffing core against Mmg](2026-12-14-own-mesher-3d-core.md)**: the volume
  mesher's isosurface stuffing beside Mmg: the tag, crease and determinism tests pass on both,
  the browser build meshes the edge specs and the lobule as natively, the stuffing takes 1/11 to
  1/10 of Mmg's time with about 3 times its tetrahedra, and its crease slivers are left to
  phase 3.

The [perfusion parameters](../parameters/m2-perfusion-mouse.md) of the mouse liver lobule, from
the literature, are the parameters of these runs.
