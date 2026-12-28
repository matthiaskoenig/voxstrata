# Architecture

voxstrata is a Rust workspace with two engines behind one command, `voxstrata run`, and a browser
build of the finite elements in WebAssembly. Its results are drawn by Voxstrata Studio, a native
and web application in Rust on wgpu, a project of its own
([voxstrata-studio](https://matthiaskoenig.github.io/voxstrata-studio/)). The programs around it and
the files between them are fixed by versioned contracts ([Contracts](contracts.md)): a scene and a
study go in, a store and a summary come out, and whatever reads a store needs nothing else.

## The pipeline

A slide passes three programs, joined by two contracts which voxstrata defines:

<svg class="sim-diagram" viewBox="0 12 684 300" xmlns="http://www.w3.org/2000/svg" role="img"
     aria-label="slideviz turns whole-slide images into a scene/1: the mesh and the maps. sbmlsim-core translates an SBML model into C code for the cells. voxstrata reads the scene, the study/1 and the model code, solves the Darcy perfusion, the transport of the fields and the cell models on the elements, coupled to each other, and writes VTU files, the result/4 store for Studio and summary.json.">
  <defs>
    <marker id="sd-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M 0 0 L 10 5 L 0 10 z" fill="currentColor"/>
    </marker>
    <marker id="sd-arrow-accent" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
      <path d="M 0 0 L 10 5 L 0 10 z" fill="var(--sd-accent)"/>
    </marker>
  </defs>
  <!-- the programs before voxstrata -->
  <g>
    <rect x="8" y="36" width="150" height="48" rx="6"/>
    <text x="83" y="57">slideviz</text>
    <text class="sd-sub" x="83" y="73">slides to mesh and maps</text>
    <rect x="8" y="236" width="150" height="48" rx="6"/>
    <text x="83" y="257">sbmlsim-core</text>
    <text class="sd-sub" x="83" y="273">SBML model to C code</text>
  </g>
  <line x1="164" y1="60" x2="188" y2="60" marker-end="url(#sd-arrow)"/>
  <line x1="164" y1="260" x2="188" y2="260" marker-end="url(#sd-arrow)"/>
  <!-- the inputs of a run -->
  <g class="sd-artifact">
    <rect x="194" y="36" width="130" height="48" rx="4"/>
    <rect x="194" y="136" width="130" height="48" rx="4"/>
    <rect x="194" y="236" width="130" height="48" rx="4"/>
  </g>
  <text class="sd-contract" x="259" y="57">scene/1</text>
  <text class="sd-sub" x="259" y="73">mesh, maps</text>
  <text class="sd-contract" x="259" y="157">study/1</text>
  <text class="sd-sub" x="259" y="173">fields, flow, cells</text>
  <text x="259" y="257">model code</text>
  <text class="sd-sub" x="259" y="273">C, QFunction</text>
  <line x1="330" y1="60" x2="354" y2="60" marker-end="url(#sd-arrow)"/>
  <line x1="330" y1="160" x2="354" y2="160" marker-end="url(#sd-arrow)"/>
  <line x1="330" y1="260" x2="354" y2="260" marker-end="url(#sd-arrow)"/>
  <!-- voxstrata -->
  <g class="sd-instance">
    <rect x="360" y="20" width="176" height="284" rx="10"/>
  </g>
  <text class="sd-title" x="448" y="40">voxstrata run</text>
  <g class="sd-module">
    <rect x="374" y="52" width="148" height="50" rx="6"/>
    <rect x="374" y="136" width="148" height="50" rx="6"/>
    <rect x="374" y="230" width="148" height="50" rx="6"/>
  </g>
  <text x="448" y="74">perfusion</text>
  <text class="sd-sub" x="448" y="90">Darcy, conservative flux</text>
  <text x="448" y="158">transport</text>
  <text class="sd-sub" x="448" y="174">flux limiting, BDF2, multigrid</text>
  <text x="448" y="252">cells</text>
  <text class="sd-sub" x="448" y="268">one model per element</text>
  <line class="sd-call" x1="448" y1="106" x2="448" y2="130" marker-end="url(#sd-arrow-accent)"/>
  <text class="sd-label" x="456" y="122">velocity</text>
  <line class="sd-call" x1="448" y1="192" x2="448" y2="224" marker-start="url(#sd-arrow-accent)" marker-end="url(#sd-arrow-accent)"/>
  <text class="sd-label" x="456" y="212">exchange</text>
  <!-- outputs -->
  <line x1="542" y1="96" x2="566" y2="96" marker-end="url(#sd-arrow)"/>
  <line x1="542" y1="166" x2="566" y2="166" marker-end="url(#sd-arrow)"/>
  <line x1="542" y1="236" x2="566" y2="236" marker-end="url(#sd-arrow)"/>
  <g class="sd-artifact">
    <rect x="572" y="72" width="104" height="48" rx="4"/>
    <rect x="572" y="142" width="104" height="48" rx="4"/>
    <rect x="572" y="212" width="104" height="48" rx="4"/>
  </g>
  <text x="624" y="93">VTU files</text>
  <text class="sd-sub" x="624" y="109">for ParaView</text>
  <text class="sd-contract" x="624" y="163">result/4</text>
  <text class="sd-sub" x="624" y="179">for Studio</text>
  <text x="624" y="233">summary.json</text>
  <text class="sd-sub" x="624" y="249">balances, phases</text>
</svg>

- **slideviz** reads the slides, does the image analysis (tissue, lumina, zonation, necrosis),
  builds a 2D gmsh triangle mesh of a field with tagged walls (`portal_wall`, `central_wall`,
  `vessel_wall`, ...) and writes the `scene/1`: the mesh and raster **maps** over the tissue
  (`zonation`, `cyp2e1`, `necrosis`) as Zarr v3.
- **sbmlsim-core** translates the SBML model of one cell into C: point functions for its
  engine (CVODE, IDA), and a libCEED QFunction with a Rosenbrock integrator for the batched path.
- **voxstrata** reads the scene and the `study/1`, which names the fields, their coefficients
  (numbers or tables over maps), the perfusion, the cell model and the times. It reads the gmsh mesh
  of the scene, or meshes tagged polygons, ideal lobules or vascular trees itself, the lobules in 2D
  or as tetrahedra in 3D, the block around the vascular trees as tetrahedra
  ([Meshing](methods/meshing.md)).
  It solves the steady Darcy flow, then steps the fields and the cells, coupled by the driven
  coupling, and writes the fields, the pressure, the velocity and the cell states as VTU, the fields
  and the cell states with the mesh (2D or 3D) as the Zarr store `result/4` for viewers, and a
  `summary.json` with the flows, the mass balance and the time per phase.

Nothing in voxstrata is specific to an organ or a model: maps, tags, fields and models are data
of the contracts. "Portal", "central" and "zonation" appear only as names in the scenes and
studies of the liver.

## From a study to the picture

```mermaid
flowchart TB
  scene[("scene/1<br/>mesh, maps, trees")] --> run
  study[("study/1<br/>fields, flow, cells")] --> run
  model[/"SBML cell model"/] -- "sbmlsim-core" --> run
  run{{"voxstrata run"}} -- "a mesh" --> fem["finite elements<br/>crate simulation"]
  run -- "voxels" --> vox["voxel engine<br/>crate voxel"]
  fem --> r4[("result/4")]
  fem --> vtu["VTU files"]
  vox --> r5[("result/5")]
  fem & vox --> sum["summary.json"]
  r4 & r5 --> studio(["Voxstrata Studio"])
  vtu --> paraview(["ParaView"])
```

A study whose scene is a mesh runs on the finite elements; a scene of `mesh.format` `voxels`, or
`--engine voxel`, runs on the voxel engine ([Running a study](usage.md)). Both write a Zarr v3
store under `<out>/result.zarr` and a summary with the balances and the time of every phase.

## The crates

<div class="vx-stack" role="img" aria-label="The crates in layers: the entry points voxstrata and voxstrata-wasm use the engines simulation and voxel, which build on the numerics pde, cells, driven and voxel-core, on the geometry mesh, mesher, partition, lobules, vessels, maps and geometry, and on the foundations contracts, parallel, the bindings to PETSc, libCEED and Mmg, and sbmlsim-core.">
  <div class="vx-stack__row">
    <span class="vx-stack__label">Entry points</span>
    <span class="vx-stack__chips">
    <span class="vx-chip vx-chip--strong">voxstrata<small>command line</small></span>
    <span class="vx-chip vx-chip--strong">voxstrata-wasm<small>browser build</small></span>
    </span>
  </div>
  <div class="vx-stack__row">
    <span class="vx-stack__label">Engines</span>
    <span class="vx-stack__chips">
    <span class="vx-chip vx-chip--accent">simulation<small>finite elements</small></span>
    <span class="vx-chip vx-chip--accent">voxel<small>voxels, CPU and CUDA</small></span>
    </span>
  </div>
  <div class="vx-stack__row">
    <span class="vx-stack__label">Numerics</span>
    <span class="vx-stack__chips">
    <span class="vx-chip">pde<small>P1, libCEED</small></span>
    <span class="vx-chip">cells<small>a model per element</small></span>
    <span class="vx-chip">driven<small>the coupling</small></span>
    <span class="vx-chip">voxel-core<small>channel transport</small></span>
    </span>
  </div>
  <div class="vx-stack__row">
    <span class="vx-stack__label">Geometry</span>
    <span class="vx-stack__chips">
    <span class="vx-chip">mesh</span>
    <span class="vx-chip">mesher</span>
    <span class="vx-chip">partition</span>
    <span class="vx-chip">lobules</span>
    <span class="vx-chip">vessels</span>
    <span class="vx-chip">maps</span>
    <span class="vx-chip">geometry<small>importer</small></span>
    </span>
  </div>
  <div class="vx-stack__row">
    <span class="vx-stack__label">Foundations</span>
    <span class="vx-stack__chips">
    <span class="vx-chip">contracts</span>
    <span class="vx-chip">parallel</span>
    <span class="vx-chip">petsc, ceed, mmg-sys<small>bindings</small></span>
    <span class="vx-chip vx-chip--external">sbmlsim-core<small>SBML to C and CUDA</small></span>
    </span>
  </div>
</div>

| Crate | What it holds |
| --- | --- |
| `voxstrata` | the command line: `voxstrata run`, `voxstrata mesh`, the choice of the engine |
| `simulation` | a `study/1` as a simulation on a mesh: the fields, the flow and the cells stepped from output to output, the VTU files, `result/4` and `summary.json` |
| `pde`, `cells`, `driven` | P1 finite elements with matrix-free libCEED operators; a cell model per coarse element; the arithmetic of the driven coupling, shared with the voxel engine |
| `mesh`, `mesher`, `partition`, `maps` | gmsh meshes and generated meshes as distributed DMPlex; our own 2D Delaunay mesher and the 3D meshers; the deterministic partitioner; raster maps |
| `voxel`, `voxel-core` | the voxel engine on the CPU and on CUDA (`kernels/*.cu`); its transport on homogeneous channels, also in WebAssembly |
| `lobules`, `vessels` | the geometry of ideal lobules and of vascular trees |
| `geometry` | the importer: the sources of a `model/1` read into a `geometry/1` store (vessel sets so far), in um in the frame of the model |
| `contracts` | the versioned JSON contracts and the schemas of `schemas/` |
| `petsc`, `ceed`, `mmg-sys` and `*-sys` | the bindings to PETSc, libCEED and Mmg, generated by bindgen |
| `voxstrata-wasm` | voxstrata in `wasm32-wasip1` for the browser, the package `@voxstrata/wasm`, which runs the lobule and HCC demos of Studio's web application |

## The voxel engine

The voxel engine needs no mesh and no PETSc. Every voxel holds overlapping compartments with fixed
volume fractions: the lumen of the vessel pieces that cross it, the sinusoidal blood, the
hepatocytes and, with the bile phase, the bile ([The model](methods/voxel/index.md#the-model)).

<figure class="vx-figure">
--8<-- "methods/voxel/voxel-compartments.svg"
<figcaption>The compartments of one voxel of the gadoxetate study and the transporters between
them (<a href="methods/voxel/gadoxetate/">The gadoxetate model</a>).</figcaption>
</figure>

A run solves the steady perfusion once, then alternates transport and cell models by Strang
splitting and observes the MRI, CT and region curves at the output times:

```mermaid
flowchart TB
  subgraph once["once per run"]
    direction LR
    load["study, scene,<br/>vessel set"] --> grid["grid and<br/>vessel graph"] --> frac["volume<br/>fractions"] --> perf["steady<br/>perfusion"]
  end
  subgraph step["per split step &tau;"]
    direction LR
    t1["transport &tau;/2"] --> c["cell models &tau;"] --> t2["transport &tau;/2"] --> obs["MRI, CT,<br/>region curves"]
  end
  once --> step
  step -- "next split step" --> step
  step --> store[("result/5 and<br/>voxel-summary/3")]
```

Each step runs on the CPU in double precision or on an NVIDIA GPU (single or double): the
perfusion solve, the wavefronts of the transport sweep, the cell models and the observation are
CUDA kernels, and the outputs are reduced into pyramids on the GPU before they are written
([Linear solver](methods/voxel/solver.md), [Transport](methods/voxel/transport.md),
[Cell models on the GPU](methods/voxel/cells.md)).

## The stores

<div class="vx-stores">
  <div class="vx-store">
    <div class="vx-store__title"><code>result/4</code> a run on a mesh <small>Zarr v3</small></div>
    <ul>
      <li><code>mesh/</code> vertices, triangles or tetrahedra, tags</li>
      <li><code>fields/</code> nodal values, a chunk per output time</li>
      <li><code>cells/</code> the cell values per coarse element</li>
      <li><code>extents/</code> the range of every array per time</li>
      <li><code>flow/</code>, <code>vessels/</code>, <code>totals/</code>, <code>run</code></li>
    </ul>
  </div>
  <div class="vx-store">
    <div class="vx-store__title"><code>result/5</code> a run on voxels <small>OME-Zarr 0.5</small></div>
    <ul>
      <li><code>fields/</code> pyramids over t, z, y, x in 64³ chunks</li>
      <li><code>properties/</code> pressure, fractions, velocities</li>
      <li><code>vessels/</code> the pieces, their flows and lumen values</li>
      <li><code>totals/</code> balances and region curves</li>
      <li><code>inputs/</code> and <code>provenance</code>: the record of the run</li>
    </ul>
  </div>
</div>

`result/4` holds the mesh once and every field and cell value per output time, one chunk each,
with its range over every time from the extents ([result/4](contracts.md#result4)). `result/5`
holds each image as a multi-resolution pyramid of 64³ chunks grouped in shards, so that a reader
fetches only the bricks of the level and the region it shows: a field of a whole liver at 20 um is
6 GB at one time ([Result store](methods/voxel/store.md), [result/5](contracts.md#result5)).

## Voxstrata Studio

Voxstrata Studio, the viewer and the model builder of voxstrata, is a project of its own,
[matthiaskoenig/voxstrata-studio](https://github.com/matthiaskoenig/voxstrata-studio): one
application in Rust, native and on the web
([matthiaskoenig.github.io/voxstrata-studio](https://matthiaskoenig.github.io/voxstrata-studio/),
WebGPU), which another page shows with its custom element, `<voxstrata-studio>`. It draws the
stores of both engines, from a directory of the machine (natively), from a static host, from
object storage or from `voxstrata serve` ([Serving results](serve.md)), and its web application
runs the browser build live through `@voxstrata/wasm`. A view is a link, whose names
[Studio's link](https://github.com/matthiaskoenig/voxstrata-studio/blob/main/docs/url.md) lists.
Studio depends on voxstrata only through the contracts (the crates `contracts` and `lobules` of a
release's tag), the package `@voxstrata/wasm` ([The packages](contracts.md#the-packages)) and the
commands `voxstrata run` and `voxstrata serve`; voxstrata depends on nothing of it. Studio
replaces voxstrata-viewer, the web viewer in TypeScript which is retired.

## Continuous integration and the site

```mermaid
flowchart TB
  push(["push or pull request"]) --> ci["ci.yml<br/>lint, the tests on Open MPI<br/>and MPICH, wasm, packages"]
  ci -- "contracts, voxstrata" --> canary["ci.yml: canary<br/>Studio's readers on this change,<br/>a warning only"]
  push --> site["docs.yml: docs<br/>zensical build --strict"]
  site -- "main only" --> pages(["GitHub Pages"])
  tag(["tag v*"]) --> release["release.yml<br/>packages, notices,<br/>sources, npm"]
```

The examples of Studio's site are runs of `voxstrata run`: the small ones run by the release
workflow (its showcase), the long ones made once on a large machine, both published as assets of
releases, whose stores Studio's site serves
([Development](development.md#releases)).
