# HCC in the browser

[Open the HCC simulation](demo/hcc/index.html){ .md-button .md-button--primary }

Run the illustrative HCC lenvatinib study locally in your browser. The simulation runs
in a background worker; no simulation server or uploaded patient data is involved.
Frames appear in the Voxstrata viewer as they are computed, with the same 3D volume,
iso-surface, slice, probe, time-course and vector controls as stored voxel results.

The default is the **exclusive HCC** model: each voxel carries one cellular
state, with separate physical material volumes. **Continuous reference** retains
the original population-fraction equations for comparison. Models are maintained in
[voxstrata-models](https://matthiaskoenig.github.io/voxstrata-models/studies/hcc-convection/).
The tumor parameters are an explicitly illustrative use of a thyroid-cancer fit in
an HCC setting. They are not an HCC calibration.

## Settings

| Setting | Meaning |
| --- | --- |
| Model | Exclusive HCC by default, or the original continuous reference. |
| Grid | 10, 20, 30, 40 or 60 voxels along each side of the 3 mm tissue box (300, 150, 100, 75 or 50 µm); the exclusive default is 20. The continuous reference supports up to 30. The WebAssembly engine accepts up to 128 voxels per axis, and an exclusive grid up to 90 per axis (729,000 voxels). This changes resolution and voxel volume, not the physical box. |
| Tumor axes | Three independent semi-axis lengths in µm. Equal lengths initialize a sphere. Unequal lengths initialize an ellipsoid. |
| Rotation | Right-handed rotations about x, then y, then z, in degrees. |
| Dose | Slider for constant lenvatinib concentration at the supply face, from 0 to 40 nM in 0.1 nM steps. The current value appears above the slider. |
| Flow | Matched diffusion or pressure-driven convection. Both use the same solute boundaries. |
| Pressure difference | Pressure drop across the x faces in Pa for convection. |
| Duration | Simulated time in days. |
| Random seed | Reproducible exclusive-state realization, independent of CPU allocation. |
| Event interval | Fixed physical event clock in minutes, independent of the saved output schedule. Smaller intervals improve the splitting approximation. |
| Initialization | Preserve tumor burden with connected clones, or fill the ellipsoid densely. Dense initialization has a larger tumor volume. |

One **CPU threads** field selects the worker count, with the available logical CPU
count displayed below it. The default is eight
CPU threads, bounded by the browser's reported count and isolation support. Any
positive thread count up to that reported count can be selected. Extra threads parallelize the SBML cell groups,
while transport remains on one thread. The GPU renders results. The exclusive
model stores independent cellular histories; only the continuous reference uses
the axial symmetry reduction. A larger allocation does not guarantee a shorter run.
Resource changes apply to the next run. An oversized result is rejected before
starting a worker. Browser, compiler and extra kernel-worker memory are additional
to the separate budgets; they are not a cap on the whole browser process.
Open **Memory limits** to adjust the main WebAssembly, saved-result and GPU atlas
budgets. Selecting 60³ automatically raises the main and result budgets to 1 GiB
each. The default 28-day exclusive run saves about 742 MiB of arrays on that grid;
longer browser runs may require a shorter duration or a smaller grid. The 60³ option contains
216,000 independent tissue patches and resolves the initial boundary more finely.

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

Exclusive initialization fills sites outward from the center in ellipsoidal
distance, keeping the seed face connected. Preserving burden gives a smaller
rounded ellipsoid with the same axis proportions and rotation. Dense initialization
fills the specified extent. Resistant patches occupy the central core and sensitive
patches form the surrounding shell in both cases. Geometry is independent of the
random seed; that seed controls subsequent stochastic events. Boundaries remain
voxelized, so finer grids represent curved edges more accurately.
Each exclusive site is a representative tissue patch. Refinement changes its
event volume, noise and the distance advanced by a division. Use the same grid
for dose comparisons; spatial growth requires calibration at the chosen patch scale.

Tumor shape anisotropy and transport anisotropy are separate settings. These controls
change the initial shape. This example uses isotropic diffusion and homogeneous
isotropic permeability; rotating the seed does not rotate a diffusion tensor.

## Exclusive cellular states and physical phases

Each voxel is a representative tissue patch, with one state: healthy liver,
sensitive tumor, resistant tumor, retained dead tumor or cleared. State codes
use a categorical palette and nearest-neighbor sampling; the probe reports the
state label. Healthy and cleared patches are hidden in the default 3D view so
the sensitive, resistant and dead regions are visible. Material readouts remain
fractions of the physical `Vvoxel` compartment.

The baseline interstitial fluid occupies 0.2 of each voxel. The replaceable
0.8 is cellular material in healthy or viable tumor patches, retained debris in
dead patches, and additional mobile fluid in cleared patches. Death transfers
material into debris. Clearance removes debris and draws replacement fluid
through the pressure boundaries. A cleared patch does not regenerate healthy
liver automatically.

The new SBML model computes lenvatinib inhibition and six hazard integrals.
The engine applies sensitive death, resistant death, clearance, division and
optional sensitive-to-resistant switching. Division targets accessible healthy
or cleared face neighbors. The daughter inherits its parent's clone; displaced
healthy material is exported and new biomass supplied by an explicitly recorded
external reservoir. Mechanical displacement and nutrient limitations are outside
this first open-system example. Resistant regression now produces retained dead
material, which is a new biological assumption relative to the reference fit.
Resistance switching has its own configurable rate, zero by default.

The default 20³ seed contains 148 eligible voxels, with 30 tumor patches:
19 sensitive and 11 resistant. Its initial viable tumor volume is 0.081 mm³.
Filling all 148 sites densely would give 0.3996 mm³. Changing resolution changes
the realized patch count; compare measured initial volumes and refine the grid.

The x-min face supplies lenvatinib at a fixed concentration. The x-max face is an
ideal drug-free washout reservoir. The four lateral walls are sealed. In convection
mode a pressure difference drives extracellular fluid from x-min to x-max through
Darcy flow. The native example's defaults are permeability 0.001 µm², viscosity
0.001 Pa s and diffusion coefficient 100 µm²/s. There are no resolved vessels.
Choose **Vectors** to show superficial fluid velocity or total solute flux, including
both advection and diffusion.

The two modes have matched boundaries. They differ in the imposed pressure drop.
Both include the fluid movement needed to fill or empty a cleared patch.
Porosity and fluid storage therefore vary in space and time. A three-dimensional
Darcy solve balances the phase-volume change; implicit conservative transport
updates drug amounts before converting back to concentrations. Pressure,
velocity and total solute flux are saved at every output, reflecting the final
transport half-step of that event interval.
They should be compared with each other, not directly with the older HCC example
that supplies drug through all six faces.

The exclusive lesion can expand into neighboring healthy or cleared patches and
shrink through death and clearance. It has no grid deformation or angiogenesis.
The continuous reference still evolves fractions within its fixed original seed.

### Reproduced exclusive run

For seed 42, the default 20³, 28-day, 4 nM convection run starts with 30
viable tumor patches (0.081 mm³). It ends with 1 sensitive, 10 resistant,
10 retained-dead and 11 cleared patches after 34 accepted events. Viable tumor
volume is 0.0297 mm³; retained dead volume is 0.027 mm³. This is one
illustrative stochastic realization, not a population prediction.

![Exclusive HCC tissue volume time courses](results/hcc-exclusive/timecourses.svg)

[Time courses](results/hcc-exclusive/timecourses.csv) and
[full inputs, hashes, events and balance checks](results/hcc-exclusive/reference.json)
were produced by the actual SBML/WebAssembly engine. The default browser run
uses eight threads where available; the archived numerical reference uses one.
Reproduce the reference after building the browser engine:

```bash
node scripts/examples/hcc_exclusive_report.mjs testdata/studies/hcc_browser_exclusive /datam2/builds/hcc-exclusive-report
uv run --no-project --with matplotlib python scripts/examples/hcc_exclusive_plot.py /datam2/builds/hcc-exclusive-report
```

### 50 µm browser verification

A complete 28-day exclusive run at 60³ (216,000 voxels) finished in **723.9 s**
(12.1 min) on an Intel Core i7-12700, with eight workers out of 20 available logical
CPUs. This single local measurement used seed 42, the one-hour event interval,
4 nM convection and burden-preserving initialization. Simulator memory peaked at
622.3 MiB; 30 saved frames occupied 741.6 MiB of arrays. Numerical simulation took
721.8 s, with loading, setup and capture accounting for the rest. Final GPU rendering
and ZIP creation are excluded. The serial 3D transport solve dominates after clearance.

The run accepted 818 events and reduced viable tumor volume from 0.0809 to
0.0270 mm³. Its final fluid and drug residuals were 3.662e-4 µm³ and
-9.479e-7 mM µm³. Browser execution reported no errors.
[Inputs, hardware, runtime and balance measurements](results/hcc-exclusive/benchmark-50um.json)
are archived. To repeat this measurement, select 60³ and keep the remaining default
settings, including eight CPU threads. Different hardware and browser loads affect runtime.

## Computation and reproducibility

The browser compiles the supplied SBML using the same pinned sbmlsim-core compiler
as the other browser studies. It uses the voxel transport kernel shared with the
native CPU implementation. The tumor equations are not reimplemented in JavaScript.
The worker can be stopped during a run without freezing the page.

In the continuous reference, the drug concentration depends only on the coordinate
along the flow axis. The browser integrates one cell for each distinct combination
of that coordinate and initial state, then expands its outputs to the full grid.
This is an exact symmetry reduction of independent cells with identical inputs,
not averaging different tissue states. Models with uptake, release, neighborhood
coupling or heterogeneous transport require a different execution path and are
refused here.

The reference output schedule retains the native study's short early intervals to resolve
initial drug penetration, then daily frames. Saving more frames changes where the
split steps end and should be treated as part of the numerical settings. Compare
results at the same grid, shape, parameters and time schedule. A browser run is not
a substitute for spatial and temporal convergence tests.

Exclusive events use a seeded counter-based random stream and deterministic
target-conflict resolution. Competing event times are proposed within a physical
interval, committed synchronously and visible at its end. The event log stores
both proposed times and `appliedS` tick-end times. The operator splitting is an
approximation; test convergence by reducing the event interval. The output
schedule does not choose the event clock or random stream.

The ZIP stores state images, exact uint32 lineage arrays, per-output event logs,
state counts and fluid/solute balance checks under `diagnostics/`. Float32 lineage
images are display previews; use the exact diagnostic arrays and event records
for ancestry. The browser's shared Rust engine is tested natively, but the
ordinary native CLI currently refuses `exclusive/1` studies explicitly.

The panel reports actual wall time and memory held for result frames. Speed depends
on the browser and device, grid, number of frames and simulated duration. The small
grid choices and a memory limit keep this interactive example bounded. Rendering
uses WebGPU; the numerical worker runs on the CPU through WebAssembly.

### Archived continuous-reference benchmark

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
To repeat the measurement, choose **Continuous reference**, set **Duration** to 168 days, retain the default seed,
dose and pressure settings, then run each grid three times and record the panel time.

The pinned generated inputs and their hashes are in
[`testdata/studies/hcc_browser`](https://github.com/matthiaskoenig/voxstrata/tree/main/testdata/studies/hcc_browser).
Use the exported settings with the SBML and scene to reproduce a run. Native
production simulations and larger grids remain available through the command line.

To serve a local build:

```bash
npm ci --prefix viewer                       # @voxstrata/wasm among the viewer's packages
scripts/wasm/bundle.sh /datam2/builds/voxstrata-browser-site
python3 -m http.server --directory /datam2/builds/voxstrata-browser-site 8000
# Open http://localhost:8000/demo/hcc/
```

See also [the lobule browser demo](demo.md),
[the voxel contracts](contracts.md#the-voxel-engine) and
[the viewer controls](viewer.md).
