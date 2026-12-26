# Vessel-tree HCC and lenvatinib

This example transports lenvatinib through the supplied liver vessel tree and
uses the local blood concentration to drive an exclusive HCC tissue model.
It ran on **hu-gpu**, using RTX 4090 GPUs in double precision. The parameters
transfer a thyroid tumor fit as an illustrative HCC application; they are not
an HCC calibration.

## Geometry and coupling

The set 10 geometry spans 100 × 100 × 20 mm. A 1 mm grid contains 200,000
voxels. The initial tumor is an ellipsoid centered at (50, 50, 10) mm with
semiaxes (10, 8, 6) mm. Resistant tissue forms its central core, with sensitive
tumor around it and healthy liver outside. Pure vessel lumen is excluded from
seeding. Partial voxels use their actual tissue volume.

Arterial and portal roots supply constant lenvatinib at either 0 or 4 nM.
The venous tree drains the tissue. The outer box walls are sealed, and the
existing calibrated perfusion parameters are retained.

This first vascular variant keeps vascular blood volume and perfusion fixed.
Tumor growth, resistance, death and clearance change tissue identity, while
resolved vessel lumen and perfused blood remain separate physical phases.
Clearance-created interstitial fluid does not participate in drug transport
or pressure feedback. The local blood exposure drives the SBML hazards without
an additional binding or distribution model. Vascular remodeling and angiogenesis
are outside this example.

The [vascular SBML model](https://github.com/matthiaskoenig/voxstrata-models/tree/feat/tree-hcc/src/voxstrata_models/hcc_vascular)
and [study generator](https://github.com/matthiaskoenig/voxstrata-models/blob/feat/tree-hcc/src/voxstrata_models/studies/hcc_vascular.py)
define the phase readouts and the same configurable tumor kinetics as the
[browser example](https://matthiaskoenig.github.io/voxstrata-studio/?scene=hcc). One voxel
represents a tissue patch, rather than an individual biological cell. Grid changes alter patch noise
and the distance advanced by a division; use the same grid for dose comparisons.

## Twenty-eight-day response

The two cases use seed 42, hourly event intervals and half-hour transport steps.
They save the initial state, 1 h, 6 h and each day. These coarse steps describe
the chronic response under sustained exposure. The separate short run below
resolves initial delivery.

| Volume at day 28 | 0 nM | 4 nM |
| --- | ---: | ---: |
| Initial viable tumor | 1,395.96 mm³ | 1,395.96 mm³ |
| Viable tumor | 1,403.66 mm³ | 471.51 mm³ |
| Sensitive tumor | 911.08 mm³ | 4.19 mm³ |
| Resistant tumor | 492.59 mm³ | 467.33 mm³ |
| Retained dead tissue | 0 mm³ | 448.46 mm³ |
| Cleared interstitial volume | 0 mm³ | 476.86 mm³ |

Viable volume decreases by 66.2% with 4 nM. Retained lesion material includes
viable and dead tissue: it is 919.98 mm³ in that case, a 34.1% decrease from
the initial volume. The untreated viable volume increases by 0.55%.
These are individual stochastic realizations.

![Vascular HCC dose comparison](hcc-tree/comparison.svg)

Download the [comparison CSV](hcc-tree/comparison.csv),
[untreated time course](hcc-tree/0nM-timecourse.csv),
[treated time course](hcc-tree/4nM-timecourse.csv) and
[verification record](hcc-tree/verification.json).

## Initial loading

The separate 4 nM loading run covers 300 s with 0.25 s transport steps and
0.5 s event intervals. It starts from the same initial tumor and resolves
entry through the roots, tree transport and perfusion into tissue blood.
Its blood-volume-weighted tissue mean reaches 0.67 nM at 5 s, 1.61 nM at
10 s, 3.90 nM at 60 s and essentially 4 nM at 300 s. One sensitive patch
dies during this short realization. This run is not a checkpoint continuation
of either chronic course.

![Initial lenvatinib delivery](hcc-tree/loading.svg)

The slices show tissue blood concentrations at z = 10.5 mm, with resolved
lumen masked. The [loading CSV](hcc-tree/loading-timecourse.csv)
records every saved frame. Concentrations in the native store use mM;
the plots convert them to nM.

## Runtime and validation

| Run | End-to-end wall time | GPU | Host threads |
| --- | ---: | --- | ---: |
| Untreated, 28 days | 88.11 s | RTX 4090, card 3 | 32 |
| 4 nM, 28 days | 87.71 s | RTX 4090, card 4 | 32 |
| 4 nM loading, 300 s | 59.19 s | RTX 4090, card 3 | 32 |

These measurements include setup, model compilation, event handling and store
output. The chronic cases ran concurrently on a shared host. They are full-run
measurements, rather than timings of the GPU kernels alone.

CPU and CUDA agree on the initial two-hour state and lineage test. All 72 saved
snapshots passed event replay and exact lineage checks. Physical fractions sum
to one within 2.98e-8 after Float32 export. The treated chronic drug balance
residual is 3.74e-16; the loading run residual is 1.90e-15.

The verification JSON records the engine commit, binary hash, model revision,
geometry, runtime, solver residuals and numerical results. The source and raw
runs remain in `/data/slidesim/hcc-tree.Pgd9oYxN` on hu-gpu.

## Reproduce and inspect

Build the native executable as described in [Development](../development.md), then
select an available CUDA card and run the checked-in studies:

```bash
voxstrata run testdata/studies/hcc_tree/0nM.study.json --out out/0nM --threads 32 --device cuda
voxstrata run testdata/studies/hcc_tree/4nM.study.json --out out/4nM --threads 32 --device cuda
voxstrata run testdata/studies/hcc_tree/4nM-loading.study.json --out out/loading --threads 32 --device cuda
```

Derive viewer fields and scientific reports from the actual output, into the page's directory
outside this repository, `../hcc-tree-review`:

```bash
page=../hcc-tree-review
uv run scripts/examples/hcc_tree_report.py out/0nM "$page/reports/0nM"
uv run scripts/examples/hcc_tree_report.py out/4nM "$page/reports/4nM"
uv run scripts/examples/hcc_tree_report.py out/loading "$page/reports/loading"
uv run scripts/examples/hcc_tree_fluxes.py "$page/reports/0nM"
uv run scripts/examples/hcc_tree_fluxes.py "$page/reports/4nM"
uv run scripts/examples/hcc_tree_fluxes.py "$page/reports/loading"
uv run scripts/examples/hcc_tree_comparison.py "$page/reports" "$page/reports/comparison" --loading
```

The enriched `result.zarr` stores load directly in the voxel viewer. They preserve
the native vessel concentrations, pressure, fluid velocity and provenance, and add
categorical tissue states, relative phase volumes and exact integer lineage data.
Use **Vectors** to display fluid velocity or total lenvatinib flux, and the timeline
to inspect delivery or response. Tissue solute flux is reconstructed from saved
pressure and concentration with the finite-volume face laws. It is an instantaneous
end-frame diagnostic, excluding terminal-well exchange and resolved lumen flow.
Its provenance is in `result.zarr/hcc-fluxes.json`; the native transport and balance
records remain unchanged.
No tumor kinetics are recomputed by the report scripts.

The comparison page (`scripts/examples/hcc_tree_viewer.html`) uses the element of the retired
viewer, voxstrata-viewer, built from its archived repository; it is not converted to the
`<voxstrata-studio>` element of Voxstrata Studio, which replaces the viewer. To assemble the page
after building the viewer in a checkout of its repository
beside this one, `../voxstrata-viewer` (`npm ci && npm run build` there):

```bash
page=../hcc-tree-review
cp scripts/examples/hcc_tree_viewer.html "$page/index.html"
cp -R ../voxstrata-viewer/dist "$page/viewer"
mkdir -p "$page/assets/brand"
cp -R docs/assets/brand/voxstrata-viewer "$page/assets/brand/"
python scripts/serve_zarr.py "$page" 18891
```
