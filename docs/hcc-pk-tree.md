# Daily lenvatinib with a fine tumor region

This example couples the full 1,000-terminal liver vessel dataset to a 50 µm
cellular tumor region. An independent lenvatinib PBPK/PD model supplies daily
arterial and portal input concentrations. The voxel simulation does not feed
its venous outflow back into that model.

## Geometry and exposure

The whole 100 × 100 × 20 mm box uses 500 µm vascular transport, with
200 × 200 × 40 voxels. Its arterial, portal and venous trees retain their
original geometry and calibrated perfusion. The dataset is named
`Rectangle_quad_1000`; its terminal table contains 1,001 entries.

The cellular region spans (39, 41, 3) to (61, 59, 17) mm. Its 50 µm grid
contains 440 × 360 × 280 = **44,352,000 voxels**. The initial tumor is an
ellipsoid centered at (50, 50, 10) mm with semiaxes (10, 8, 6) mm. Resistant
tissue starts in its central core, sensitive tumor surrounds it and healthy
liver occupies the remaining tissue. Tissue identity is exclusive at native
resolution. Partial-volume fractions describe physical phases and vessel
boundaries, rather than mixtures of cellular identities.

Vessels are rasterized independently on the fine grid. Each SBML instance uses
the actual fine voxel volume and tissue share. Resolved lumen is excluded;
porous perfused blood occupies 20% of the remaining tissue. Cell death and
clearance change the tissue identity while perfusion remains fixed.

Seeding follows the face-connected tissue component nearest the ellipsoid's
center. Vessel-separated islands remain healthy liver. For this geometry,
15 islands totaling 19 candidate voxels and 0.000199 mm³ of tissue are excluded;
14,359,549 candidate tissue voxels remain connected. Counts and excluded volume
are recorded in `roi-summary.json`.

Only the whole-box grid solves flow and drug transport. Fine cells receive
tissue-weighted trilinear samples of that solution at each hourly event-step
midpoint. The interpolation weights exclude resolved lumen. A nearest-tissue
fallback is limited to two coarse voxel widths and recorded in the run summary.
There is no independent 50 µm blood transport or pressure solve. Fine-grid
concentration images sample the saved output time, rather than the event midpoint.

## Daily PKPD driver

The source is the flattened `lenvatinib_body` SBML model in `pkdb_models`.
The regimen is 12 mg orally once daily for 28 days, with a 75 kg male,
Child-Pugh A and fasted absorption settings. Every dose is simulated in the
full ODE model, including accumulation. The arterial `Car_free_lvn` and portal
`Cpo_free_lvn` concentrations drive their respective roots in mM. These are
already unbound concentrations and receive no additional binding correction.

The archived source XML, its hash, adopted fit identifiers, settings and
one-minute plasma time courses are preserved with the generated study. Native
transport steps use the exact mean of the piecewise-linear root profile over
each 60 s step. This preserves the prescribed root concentration integral
across dose transients.

![Arterial and portal plasma input profiles](results/hcc-pk-tree/pk.svg)

![Lenvatinib transport through the complete vessel trees](results/hcc-pk-tree/delivery.svg)

The whole-box blood-volume mean reaches 13.11 nM two hours after the first
dose and 14.39 nM two hours after the day 28 dose. Before the next scheduled
dose, the day 28 mean is 1.42 nM. These values use the full half-hourly
transport outputs, including peak times between the six-hour viewer samples.
Download the [1,345-frame delivery time course](results/hcc-pk-tree/delivery.csv).

The tumor kinetics retain the existing illustrative transfer of a thyroid
tumor fit to HCC. Parameters remain configurable. One voxel represents a
tissue patch; changing the grid also changes stochastic patch behavior and
the distance advanced by a division.

## Runtime and verification

The whole-tree transport completed on hu-gpu in **508.24 s**, including setup
and output, using 64 host threads and one RTX 4090 in double precision. It
advanced 40,320 transport steps. The engine recorded a 201,482,284-byte peak
CUDA allocation and a 672,198,656-byte host high-water mark. These are native
engine measurements; driver allocations and the host process measure differ.

The maximum drug balance residual is 3.89 × 10⁻¹⁶. All 116 selected global
viewer snapshots match the native images at every pyramid level and the native
concentrations of all 37,944 vessel pieces. Chromium rendered the actual
global result, vectors and timeline without console errors or mobile overflow.

The native CPU and CUDA cellular ROI tests agree on exposure, exclusive
states and lineage. A separate constant-exposure test compares the six clocks
against the standard SBML cell coupling in a partial 50 µm tissue voxel,
including the model's 60 s time unit and volume scaling.

## Time sampling and viewer stores

The whole-box transport saves **1,345 frames**, every 30 minutes from zero to
day 28. These include every hourly cell-step midpoint. The tumor saves
**116 frames**: zero, 1 h, 2 h, 4 h, 6 h and every 6 h thereafter.

The global report selects the matching 116 transport frames without rerunning
the model. It includes native vessel concentrations and reconstructed tissue
fluid and lenvatinib flux vectors. Those vectors use the coarse finite-volume
face laws and describe instantaneous saved states, excluding terminal-well
exchange and resolved lumen flow.

The tumor report adds relative phase volumes and exclusive state images to its
`result/5` Zarr store. Exact integer lineage and event times are reconstructed
from initial and final checkpoints plus the full event stream, with every saved
state checked against native output. The original source frames and provenance
are retained. The fine store contains sampled drug exposure and the original
vessels; coarse flow vectors are available in the global view.

## Reproduce

Generate the two studies using `voxstrata-models`, pointing to the existing
vessel dataset and source PKPD XML:

```bash
python -m voxstrata_models.studies.hcc_roi inputs \
  --vessels /path/to/Rectangle_quad_1000 \
  --pk-driver /path/to/lenvatinib_body_flat.xml
```

Run the global transport before the fine cellular region:

```bash
voxstrata run inputs/global.study.json --out native/global --threads 64 --device cuda
voxstrata run-roi inputs/roi.json --exposure native/global/result.zarr --check --threads 64 --device cuda
voxstrata run-roi inputs/roi.json --exposure native/global/result.zarr --out native/roi --threads 64 --device cuda
```

`--check` validates exposure coverage, model compatibility and CUDA capacity
without allocating the fine grid. The fine cellular CUDA pool requires
3,388,997,632 bytes; host interpolation, event handling and output use additional
memory. A full-domain 50 µm grid would contain 1.6 billion voxels and exceed
the current single-device solver's capacity.

Create the viewer stores and scientific reports from the completed native runs:

```bash
uv run scripts/examples/hcc_roi_pk.py inputs reports
uv run scripts/examples/hcc_roi_global.py native/global/result.zarr inputs/response.study.json reports/global
uv run scripts/examples/hcc_roi_report.py native/roi reports/roi --global-store native/global/result.zarr
cp scripts/examples/hcc_roi_viewer.html index.html
cp -R viewer/dist viewer
mkdir -p assets/brand
cp -R docs/assets/brand/voxstrata-viewer assets/brand/
python scripts/serve_zarr.py . 18892
```

Open the tumor region or the full liver box using the page navigation. The
plasma profile plot and tumor volume report are linked from the same page.
