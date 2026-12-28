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

[:lucide-play: Run it in your browser](https://matthiaskoenig.github.io/voxstrata-studio/?scene=lobule2d){ .md-button .md-button--primary }
[:lucide-box: Open Studio](https://matthiaskoenig.github.io/voxstrata-studio/){ .md-button }
[:lucide-rocket: Get started](installation.md){ .md-button }
{ .button-row }

</div>

</div>

<figure class="vx-shot">
  <a href="https://matthiaskoenig.github.io/voxstrata-studio/?store=https://matthiaskoenig.github.io/voxstrata-studio/examples/voxel-bile-1000um/result.zarr&amp;p1.var=cells.ged&amp;p1.view=3d&amp;p1.mode=volume&amp;p1.vessels.colour=tree&amp;pins=33000,40000,10000;74000,62000,10000">
    <img src="assets/overview/voxel-example.webp" width="1400" height="820"
      alt="Voxstrata Studio on a run of the voxel engine: gadoxetate taken up by the hepatocytes of a block of liver, the arterial, portal and venous trees through it, and the time courses at two pinned points">
  </a>
  <figcaption>Gadoxetate, an MRI contrast agent, perfused for ten minutes through a block of liver
  of 100 x 100 x 20 mm by the arterial (red), portal (violet) and venous (blue) trees of vessel set
  10 (11 terminals a tree; the study <code>vessels_10_ged_trees_bile</code> on these trees), on
  200,000 voxels of 1000 um: the colour is the agent the hepatocytes have taken up, and the plot
  under it its time course at two pinned points.
  <a href="https://matthiaskoenig.github.io/voxstrata-studio/">Voxstrata Studio</a> draws the
  store, natively and in the browser with WebGPU: <a href="https://matthiaskoenig.github.io/voxstrata-studio/?store=https://matthiaskoenig.github.io/voxstrata-studio/examples/voxel-bile-1000um/result.zarr&amp;p1.var=cells.ged&amp;p1.view=3d&amp;p1.mode=volume&amp;p1.vessels.colour=tree&amp;pins=33000,40000,10000;74000,62000,10000">open
  it there</a> to turn it, play the time and pin other points; "About this run" there shows the
  record the run keeps of itself.</figcaption>
</figure>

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

    The same solver compiled to WebAssembly runs a lobule live on your computer, as the package
    `@voxstrata/wasm`;
    [Voxstrata Studio](https://matthiaskoenig.github.io/voxstrata-studio/), a project of its own,
    streams results of any size from their Zarr stores, with WebGPU.

</div>

## Explore

<div class="grid cards vx-explore" markdown>

-   :lucide-play:{ .lg .vx-icon } **[Lobule demo](https://matthiaskoenig.github.io/voxstrata-studio/?scene=lobule2d)**

    ---

    voxstrata in your browser: a liver lobule meshed, perfused and simulated on your computer, in
    2D or as a 3D slab, every output time shown as it is computed.

-   :lucide-box:{ .lg .vx-icon } **[Voxstrata Studio](https://matthiaskoenig.github.io/voxstrata-studio/)**

    ---

    Fields, cell values, vessel trees and MRI of stored runs: slices, volumes, iso-surfaces, pinned
    points with their time courses, in the browser or as a native application, where studies
    are built and run too. Your own runs, also while they run, through
    [`voxstrata serve`](#watching-runs).

-   :lucide-activity:{ .lg .vx-icon } **[HCC in the browser](https://matthiaskoenig.github.io/voxstrata-studio/?scene=hcc)**

    ---

    A tumor, its tissue fractions and lenvatinib delivery on a voxel grid, simulated in your
    browser.

-   :lucide-layers:{ .lg .vx-icon } **[Architecture](architecture.md)**

    ---

    The crates, the two engines, the stores and the browser build, and the workflows from a scene
    to a store.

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
  store --> studio(["Voxstrata Studio"])
```

The [architecture](architecture.md) page follows each step: what the scene and the study hold,
how a run proceeds on either engine and what the stores hold.

## Quick start

```bash
git clone https://github.com/matthiaskoenig/voxstrata && cd voxstrata
scripts/deps/build-native.sh opt && . deps/install/native-opt/env.sh
cargo build --release
target/release/voxstrata run testdata/studies/lobule_toy/study.json --out runs/toy
```

The requirements (Rust, MPI, wasi-sdk) and the other build modes are on
[Installation](installation.md); the command line, its outputs and the voxel engine on
[Running a study](usage.md).

## Watching runs

[Voxstrata Studio](https://matthiaskoenig.github.io/voxstrata-studio/) draws a store, natively or
in the browser with WebGPU, also while a run writes it. `voxstrata serve` serves the stores under a directory to
it, and starts and stops runs from it:

```bash
target/release/voxstrata serve runs/ --cors https://matthiaskoenig.github.io
# listening on 127.0.0.1:8787
# studio: https://matthiaskoenig.github.io/voxstrata-studio/?server=http://127.0.0.1:8787/#token=3f9c...
```

The second line is Studio's page on the server, with the server's token in the fragment, which
the browser keeps to itself. It lists the stores and the runs; a store opens in Studio and
shows each output time soon after it is written. The options, the token, a server on another
machine and the runs are on [Serving results](serve.md).
