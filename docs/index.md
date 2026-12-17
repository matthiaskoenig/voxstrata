---
title: Overview
hide:
  - navigation
  - toc
---

<div class="vx-hero" markdown>

<div class="vx-hero__text" markdown>

# voxstrata { .vx-display }

<p class="vx-hero__lead">Spatial simulations of tissue: blood flow, the transport of substances
and a cell model in every element or voxel, on real tissue geometry and on whole vascular trees.
On CPUs, on GPUs and in the browser.</p>

[![ci](https://github.com/matthiaskoenig/voxstrata/actions/workflows/ci.yml/badge.svg)](https://github.com/matthiaskoenig/voxstrata/actions/workflows/ci.yml)
[![docs](https://github.com/matthiaskoenig/voxstrata/actions/workflows/docs.yml/badge.svg)](https://github.com/matthiaskoenig/voxstrata/actions/workflows/docs.yml)
[![release](https://img.shields.io/github/v/release/matthiaskoenig/voxstrata?include_prereleases&sort=semver&filter=v*&label=release)](https://github.com/matthiaskoenig/voxstrata/releases)
[![npm](https://img.shields.io/npm/v/@voxstrata/wasm?label=npm%20%40voxstrata%2Fwasm)](https://www.npmjs.com/package/@voxstrata/wasm)
[![license](https://img.shields.io/github/license/matthiaskoenig/voxstrata)](about.md#license)
{ .vx-badges }

[:lucide-play: Run it in your browser](demo.md){ .md-button .md-button--primary }
[:lucide-box: Open the viewer](viewer.md){ .md-button }
[:lucide-rocket: Get started](installation.md){ .md-button }
{ .button-row }

</div>

</div>

<figure class="vx-live">
  <voxstrata-viewer result="viewer/voxel/example/result.zarr" budget="128"
    view="3d" mode="volume" vars="cells.ged" vcolour="tree"
    pins="30000,40000,10000;70000,62000,10000" autoplay="1">
    <p class="vx-live__fallback">The live viewer did not load here: it needs a browser with
    WebGPU and the viewer's build, which the published site carries.
    <a href="viewer/voxel/index.html">Open the voxel example</a>.</p>
  </voxstrata-viewer>
  <figcaption><strong>Live:</strong> gadoxetate, an MRI contrast agent, perfused for ten minutes
  through a block of liver of 100 x 100 x 20 mm by the arterial (red), portal (violet) and venous
  (blue) trees of vessel set 10 (11 terminals a tree; the study
  <code>vessels_10_ged_trees_bile</code> on these trees), on 200,000 voxels of 1000 um: the colour
  is the agent the hepatocytes have taken up, and the plot on the right its time course at the two
  pinned points. The site's build runs it on two threads of a CI runner at each deploy; your
  browser streams its store and draws it with WebGPU. Drag to turn, scroll to zoom, play or scrub
  the time, click to pin another point.
  <a href="viewer/#the-run-on-the-site">About this run</a></figcaption>
</figure>

<script type="module" src="viewer/voxel/viewer/voxstrata-viewer-element.js"></script>

## What it is

voxstrata simulates spatial PDE-ODE systems on tissue. The geometry and the local parameters come
from whole-slide scans and spatial transcriptomics (preprocessed by
[slideviz](https://github.com/matthiaskoenig/slideviz)) or from synthetic vascular trees. On this
geometry, PDEs describe the perfusion and the transport of substances (diffusion and advection),
and every element or voxel carries an SBML model of its cells, which takes up, converts and
releases what the blood brings. Nothing in it is specific to an organ or a model: maps, tags,
fields and models are data of its [contracts](contracts.md).

<div class="grid cards vx-features" markdown>

-   :lucide-triangle:{ .lg .vx-icon } **Finite elements**

    ---

    Triangles in 2D and tetrahedra in 3D on [PETSc](https://petsc.org) and
    [libCEED](https://libceed.org): conservative Darcy perfusion, flux-limited transport, BDF2 and
    multigrid, one process or many with MPI.

-   :lucide-box:{ .lg .vx-icon } **Voxel engine**

    ---

    Whole vessel trees on a regular grid: Poiseuille flow along the trees, Darcy flow in the tissue,
    an implicit upwind sweep and a cell model per voxel, on the CPU and on NVIDIA GPUs.

-   :lucide-dna:{ .lg .vx-icon } **Cell models everywhere**

    ---

    An SBML model in every element or voxel, compiled to C or to a GPU kernel by
    [sbmlsim-core](https://github.com/matthiaskoenig/sbmlsim-core), coupled to the blood by the
    driven coupling.

-   :lucide-globe:{ .lg .vx-icon } **In the browser**

    ---

    The same solver compiled to WebAssembly runs a lobule live on your computer; the WebGPU viewer
    streams results of any size from their Zarr stores.

</div>

## Explore

<div class="grid cards vx-explore" markdown>

-   :lucide-play:{ .lg .vx-icon } **[Lobule demo](demo.md)**

    ---

    voxstrata in your browser: a liver lobule meshed, perfused and simulated on your computer, in
    2D or as a 3D slab, every output time shown as it is computed.

-   :lucide-box:{ .lg .vx-icon } **[Viewer](viewer.md)**

    ---

    Fields, cell values, vessel trees and MRI of stored runs: slices, volumes, iso-surfaces, pinned
    points with their time courses. Open the [lobule](viewer/app/index.html),
    [3D lobule](viewer/app3d/index.html), [vessel tree](viewer/vessels/index.html) or
    [voxel](viewer/voxel/index.html) examples, or your own result. A running simulation can be
    watched from the viewer with [`voxstrata serve`](serve.md).

-   :lucide-activity:{ .lg .vx-icon } **[HCC in the browser](hcc-demo.md)**

    ---

    A tumor, its tissue fractions and lenvatinib delivery on a voxel grid, simulated in your
    browser.

-   :lucide-layers:{ .lg .vx-icon } **[Architecture](architecture.md)**

    ---

    The crates, the two engines, the stores and the viewer's GPU passes, and the workflows from a
    scene to the picture in the browser.

-   :lucide-sigma:{ .lg .vx-icon } **[Methods](methods/index.md)**

    ---

    The numerics of meshing, perfusion, transport and the cell models, for the finite elements and
    the voxel engine.

-   :lucide-chart-line:{ .lg .vx-icon } **[Results](results/index.md)**

    ---

    The milestone runs on real slides and vessel trees, the performance studies and the reports,
    with every number and figure.

</div>

## From a slide to the browser

```mermaid
flowchart LR
  slide[/"Whole-slide images<br/>or vessel trees"/] --> scene[("scene/1<br/>mesh, maps, trees")]
  sbml[/"SBML cell model"/] --> code["C code or<br/>GPU kernel"]
  study[("study/1<br/>fields, flow, cells")]
  scene --> run{{"voxstrata run"}}
  study --> run
  code --> run
  run --> store[("result/4 or result/5<br/>Zarr v3")]
  run --> summary["summary.json<br/>balances, timings"]
  run --> vtu["VTU for ParaView"]
  store --> viewer(["WebGPU viewer"])
```

The [architecture](architecture.md) page follows each step: what the scene and the study hold,
how a run proceeds on either engine and how the viewer draws a store.

## Quick start

```bash
git clone https://github.com/matthiaskoenig/voxstrata && cd voxstrata
scripts/deps/build-native.sh opt && . deps/install/native-opt/env.sh
cargo build --release
target/release/voxstrata run testdata/studies/lobule_toy/study.json --out out
```

The requirements (Rust, MPI, wasi-sdk) and the other build modes are on
[Installation](installation.md); the command line, its outputs and the voxel engine on
[Running a study](usage.md).
