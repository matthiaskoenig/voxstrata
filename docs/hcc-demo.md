# HCC in the browser

[Open the HCC simulation](demo/hcc/index.html){ .md-button .md-button--primary }

Run the illustrative HCC lenvatinib study locally in your browser. The simulation runs
in a background worker; no simulation server or uploaded patient data is involved.
Frames appear in the Voxstrata viewer as they are computed, with the same 3D volume,
iso-surface, slice, probe, time-course and vector controls as stored voxel results.

The model and reference studies are maintained in
[voxstrata-models](https://matthiaskoenig.github.io/voxstrata-models/studies/hcc-convection/).
The tumor parameters are an explicitly illustrative use of a thyroid-cancer fit in
an HCC setting. They are not an HCC calibration.

## Settings

| Setting | Meaning |
| --- | --- |
| Grid | 10, 20 or 30 voxels along each side of the 3 mm tissue box. Start with 10. Changing this changes resolution and voxel volume, not the physical box. |
| Tumor axes | Three independent semi-axis lengths in µm. Equal lengths initialize a sphere. Unequal lengths initialize an ellipsoid. |
| Rotation | Right-handed rotations about x, then y, then z, in degrees. |
| Dose | Constant lenvatinib concentration at the supply face in nM. |
| Flow | Matched diffusion or pressure-driven convection. Both use the same solute boundaries. |
| Pressure difference | Pressure drop across the x faces in Pa for convection. |
| Duration | Simulated time in days. |

Open **Resources** before a run to select CPU threads, the main WebAssembly memory
limit, the saved-result array budget and the GPU atlas budget. The default is eight
CPU threads, bounded by the browser's reported count and isolation support. Any
positive thread count up to that reported count can be selected; **All** and
**All but 1** provide shortcuts. Extra threads parallelize the SBML cell groups,
while transport remains on one thread. The GPU renders results. A larger allocation
does not guarantee a shorter run for a small symmetry-reduced model.
Resource changes apply to the next run. An oversized result is rejected before
starting a worker. Browser, compiler and extra kernel-worker memory are additional
to the separate budgets; they are not a cap on the whole browser process.

Parallel cells require cross-origin isolation. The demo's folder-scoped service
worker enables it on static hosts. When unavailable, the controls offer one thread;
the runtime also reports any worker-start failure and the actual thread count.

**Run information** shows start/end times, progress, wall time, output-frame throughput,
measured WebAssembly memory and result-array bytes, requested/active CPU threads,
the number of distinct SBML cell groups and actual pooled calls. It separates
module loading, model preparation, numerical integration and snapshot capture.
Final rendering and ZIP creation are separate. The archive includes the requested
resources and measured execution in `inputs/resources.json` and `inputs/runtime.json`,
and the standard run provenance records the actual CPU thread count and phase times.

The seed is centered in the box. In its rotated coordinates it contains a voxel if
the voxel center satisfies

\[
\left(\frac{x'}{a}\right)^2 +
\left(\frac{y'}{b}\right)^2 +
\left(\frac{z'}{c}\right)^2 \leq 1,
\qquad
\mathbf{x}' = (R_z R_y R_x)^T (\mathbf{x}-\mathbf{x}_0).
\]

The continuous ellipsoid volume is \(4\pi abc/3\). To compare shapes at the same
continuous volume, keep the product of the three semi-axis lengths constant.
Voxel-center sampling introduces resolution-dependent changes in the discretized
seed volume. Use the measured initial tumor volume when comparing runs, and refine
the grid when a thin axis is represented by too few voxels.

Tumor shape anisotropy and transport anisotropy are separate settings. These controls
change the initial shape. This example uses isotropic diffusion and homogeneous
isotropic permeability; rotating the seed does not rotate a diffusion tensor.

## What is simulated

The SBML ODE model governs sensitive, resistant and dead tumor pools. Volumes and
reported fractions refer to the physical voxel compartment, so changing grid
resolution scales the voxel volumes consistently. The extracellular fraction is
0.2; the other fractions are sensitive tumor, resistant tumor, dead tissue and
unresolved background liver. Fractions shown by the viewer are fractions of the
whole voxel.

The x-min face supplies lenvatinib at a fixed concentration. The x-max face is an
ideal drug-free washout reservoir. The four lateral walls are sealed. In convection
mode a pressure difference drives extracellular fluid from x-min to x-max through
Darcy flow. The native example's defaults are permeability 0.001 µm², viscosity
0.001 Pa s and diffusion coefficient 100 µm²/s. There are no resolved vessels.
Choose **Vectors** to show superficial fluid velocity or total solute flux, including
both advection and diffusion.

The two modes have matched boundaries. They differ in pressure-driven transport.
They should be compared with each other, not directly with the older HCC example
that supplies drug through all six faces.

The seeded region remains fixed. Its viable and dead fractions evolve, so viable
tumor volume can grow or shrink inside that region. This model does not yet move
an invasive front into adjacent healthy voxels, deform the grid or create vessels.

## Computation and reproducibility

The browser compiles the supplied SBML using the same pinned sbmlsim-core compiler
as the other browser studies. It uses the voxel transport kernel shared with the
native CPU implementation. The tumor equations are not reimplemented in JavaScript.
The worker can be stopped during a run without freezing the page.

For this uniform channel, the drug concentration depends only on the coordinate
along the flow axis. The browser integrates one cell for each distinct combination
of that coordinate and initial state, then expands its outputs to the full grid.
This is an exact symmetry reduction of independent cells with identical inputs,
not averaging different tissue states. Models with uptake, release, neighborhood
coupling or heterogeneous transport require a different execution path and are
refused here.

The output schedule retains the native study's short early intervals to resolve
initial drug penetration, then daily frames. Saving more frames changes where the
split steps end and should be treated as part of the numerical settings. Compare
results at the same grid, shape, parameters and time schedule. A browser run is not
a substitute for spatial and temporal convergence tests.

The panel reports actual wall time and memory held for result frames. Speed depends
on the browser and device, grid, number of frames and simulated duration. The small
grid choices and a memory limit keep this interactive example bounded. Rendering
uses WebGPU; the numerical worker runs on the CPU through WebAssembly.

### Measured browser speed

On 15 December 2026, Headless Chrome 159 on Linux with an Intel Core i7-12700
completed the 168-day, 4 nM convection study at the following median times over
three runs per grid, using one simulation thread. Each run saved 336 full-volume frames. The seed used semi-axes
600, 400 and 500 µm, rotated 30° about z, in the 3 mm box.

| Grid | Voxels | Median wall time | Result array payload |
| --- | ---: | ---: | ---: |
| 10³ | 1,000 | 0.162 s | 11.6 MiB |
| 20³ | 8,000 | 0.374 s | 92.4 MiB |
| 30³ | 27,000 | 0.857 s | 311.9 MiB |

These are panel times from **Run** to receipt of all frames, including worker
startup, model compilation, simulation and in-memory result collection. Final
GPU rendering, ZIP compression and disk writing are separate. The host was shared;
these measurements are observations, not device-independent performance promises.
The exact symmetry reduction and uncompressed in-memory output make these timings
different from native runs that integrate each voxel and write compressed stores.

The measured initial viable volumes were 0.06912, 0.07992 and 0.08000 mm³,
respectively. This illustrates coarse-grid seed sampling; equal continuous axes
do not guarantee equal discretized tumor volumes at different resolutions.

[Download all timings](results/hcc-browser/benchmark.csv) or
[the settings, build provenance and artifact hashes](results/hcc-browser/benchmark.json).
To repeat the measurement, set **Duration** to 168 days, retain the default seed,
dose and pressure settings, then run each grid three times and record the panel time.

The pinned generated inputs and their hashes are in
[`testdata/studies/hcc_browser`](https://github.com/matthiaskoenig/voxstrata/tree/main/testdata/studies/hcc_browser).
Use the exported settings with the SBML and scene to reproduce a run. Native
production simulations and larger grids remain available through the command line.

To serve a local build:

```bash
scripts/wasm/build.sh --browser
npm ci --prefix viewer
scripts/wasm/bundle.sh /datam2/builds/voxstrata-browser-site
python3 -m http.server --directory /datam2/builds/voxstrata-browser-site 8000
# Open http://localhost:8000/demo/hcc/
```

See also [the lobule browser demo](demo.md),
[the voxel contracts](contracts.md#the-voxel-engine) and
[the viewer controls](viewer.md).
