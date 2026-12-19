# voxstrata-render and Voxstrata Studio: one native and web tool for every scale: design

Date: 2026-12-19. Status: for the user's approval (builder check done; decisions of 2026-12-19 recorded). Items marked **(call)** are Claude's calls,
made for the user and open to correction. Items marked **(open)** need the user's decision. The
research behind it (ParaViz source and docs, the Rune repository at `dev`, GPUI 0.3 and GPUI Kit
1.0 sources, Rerun, Neuroglancer,
BigDataViewer, the residency-octree and ray-guided volume papers, the crate ecosystem as of
December 2026) is summarized in "Research notes" at the end.

## Intent

Today four tools show our data, each with its own stack, and none of them covers more than one
scale:

| Tool | Shows | Stack | Limits |
|---|---|---|---|
| voxstrata-viewer | result/4 (FEM), result/5 (voxels), geometry/1, slides under meshes, live wasm runs | TypeScript, Vue, WebGPU | browser only; two engines that drifted apart; cannot reach local disks or clusters except through `voxstrata serve` |
| visfem | VTU/XDMF/PVD/d3plot FEM results (heart, knee, liver, organs) | Python, trame, server-side VTK | about 350 MB server RAM per visitor; no slicing, isosurfaces or streamlines |
| slideviz (viewer part) | whole-slide images, registration, readouts | Python, napari | desktop only; no simulation results; the web page (Vitessce) is parked |
| ParaView | anything VTK | C++/Qt | slow to start, not ours to shape, weak on the web, no voxstrata semantics |

The user wants one tool that replaces all of them: a GPU-accelerated renderer specialized on large
voxel data and time courses that also does what VTK/ParaView do for meshes, and that renders whole
slides and MRI/CT, so that organ, lobule, cell and slide data are seen in one frame. The renderer is
a standalone, UI-independent crate, `voxstrata-render`, reusable in VoxStrata, VisFEM, SlideSim and
future digital-twin applications and publishable as an open-source library for high-performance
biomedical visualization. Around it sits a Rust application that is both the viewer and the model
builder: mapping data to visual encodings, and setting up domains, fields and modules of a study.
The application runs natively on Linux, macOS and Windows with access to all local resources and to
remote compute (SSH, Slurm), and in the browser through wasm and web workers.

It is one Rust/wgpu engine with three deployment modes (user, 2026-12-19):

| Mode | Intended use |
|---|---|
| Browser/WASM | interactive visualization, teaching, sharing models, small and medium simulations |
| Native desktop | large datasets, professional scientific workflows, intensive local simulations |
| Native headless/HPC | large-scale batch simulations, GPU clusters, parameter sweeps |

All three share the scientific data model, the WGSL shaders, the GPU compute kernels and the
rendering infrastructure; they differ only in their shell (browser page, egui window, command
line) and in their budgets.

Why now: the voxel engine writes stores of 8 to 60 GB (1.6e9 voxels at 50 um are the goal), the
cube-tree vessel sets reach 800k edges, the importer brings slides and MRI/CT into one um frame,
and the TypeScript viewer has reached the point where its two engines, its browser-only reach and
its hand-written readers cost more than they give.

## Goals

1. **One renderer crate, `voxstrata-render`**, over wgpu, with no dependency on any UI toolkit, on
   voxstrata types or on any file format. It takes a wgpu `Device`/`Queue` and renders a
   `RenderScene` into a target the host supplies (a surface texture, an offscreen texture, a UI
   toolkit's pass). It runs the same way interactive, headless (PNG, video frames) and in tests.
2. **Frame cost independent of data size.** Opening any store shows a first picture within 1 s
   (coarsest level, local or LAN) whatever its size; every cache has a fixed byte budget; the frame
   and the UI never wait on a download, a decode or a filter.
3. **Time courses first.** Every source has a time axis; playback holds its frame rate by lowering
   the level of detail, never by stuttering; the next times are prefetched; a pause refines to full
   resolution; a running simulation appends times live.
4. **All scales and modalities in one world frame (um):**
   - voxel fields and properties (result/5, OME-Zarr multiscale);
   - FEM meshes, triangles and tetrahedra, P1 and per-cell values (result/4, VTU, PVD, XDMF);
   - vessel graphs and point sets (geometry/1, up to 1e6 edges);
   - whole-slide images, multichannel, with registration (OME-Zarr, OME-TIFF, SVS, NDPI; CZI by
     conversion);
   - MRI/CT (DICOM series, NIfTI, NRRD) with multiplanar reconstruction (MPR), window/level and
     label maps.
5. **VTK/ParaView-style visualization:** slices (axis-aligned and oblique), clipping, isosurfaces,
   thresholds, volume rendering with transfer functions, glyphs and arrows, streamlines, tubes,
   points, scalar bars, probes, plots over time and over lines, linked multi-panel views; a
   demand-driven pipeline of filters (ParaViz's design, below).
6. **The model builder:** the same application edits scene/1 and study/1 (domains, fields,
   modules, boundary conditions, regimes) visually against the data they act on, validates against
   the contract schemas, runs the study locally, over SSH or on Slurm, and attaches to the run's
   results while they are written.
7. **Native and web from one codebase.** Desktop binaries for Linux, macOS (Apple silicon), Windows;
   a web build (wasm, WebGPU, decode workers) that opens the same documents and stores over HTTP,
   and runs the browser simulation as the TypeScript viewer does today.
8. **Agent-operable.** Everything a user can do is a command on one serializable document; agents
   drive the app through that command API (MCP natively, `postMessage` on the web), take snapshots
   headlessly, and test the UI through its accessibility tree.
9. **A modern look and feel** from one design system (`voxstrata-ui`, below): consistent tokens,
   type, icons, motion and components in light and dark themes.
10. **Headless/HPC as a first-class mode.** A display-free binary (`voxstrata-batch`, below) renders
   documents, sweeps and running simulations to images, movies and derived arrays on cluster
   nodes, one process per GPU, with the same renderer, kernels and documents as the desktop, and
   with output that is deterministic for a given document, store and adapter class.
11. **Replace the four tools** in stages (Milestones): voxstrata-viewer first, then the viewing parts
   of slideviz, then visfem; ParaView stays for exotic formats and the VTU output stays for it.

## Non-goals

- Pixel streaming (remote rendering on cluster GPUs, video to the client) in the first versions;
  the remote path streams data (Approaches, B). Kept possible: the renderer runs headless anywhere.
- Distributed parallel rendering (MPI, sort-last compositing). One GPU per view.
- The analysis pipelines of slideviz (registration with VALIS, ML necrosis maps, stain flattening)
  and the simulator itself: they stay in Python and in voxstrata. The app shows their outputs and
  launches them as jobs.
- Native readers for every vendor format: CZI, LS-DYNA d3plot and FEBio come in through
  converters (bioformats2raw, meshio/visfem's own importers) rather than readers in the app
  **(call)**.
- A WebGL fallback (consistent with the 2026-12-09 decision for the voxel viewer).
- Mobile and XR in the first versions (visfem's WebXR is dropped until asked for).

## Anti-goals

- A frame, a slider or a button waiting on IO, decoding or a filter.
- Memory growing with the data: GPU, host and wasm memory are budgets, shown in a memory panel.
- A pretty picture that misstates the data: every colour maps to a stated range; a region drawn
  from a coarse level or an interpolated time says so in the probe and in a badge; probes read the
  float32 source, never the quantized display copy.
- A renderer that knows about egui, GPUI, voxstrata contracts or files: then it is not reusable.
- UI state that is not in the document: then agents, URLs, undo and reproducible figures cannot
  reach it.
- Two code paths for desktop and web where one would do; features that exist on only one target
  without a stated reason.
- Copies of the TypeScript viewer's bugs: the rewrite follows the specs, checked against golden
  stores and golden images, not a line-by-line port.

## Constraints

- **wgpu major version** is the one the UI toolkit's integration uses (egui-wgpu 0.38 is on wgpu
  30; wgpu 31.0.1 is out). The renderer follows the toolkit's pin and bumps in lockstep, as Rerun
  does.
- **WebGPU limits on the web:** default `maxBufferSize` 256 MiB, `maxStorageBufferBindingSize`
  128 MiB, `maxTextureDimension3D` 2048; `float32-filterable`, `shader-f16`, `timestamp-query` and
  `subgroups` are optional. The renderer requests higher limits where the adapter has them and
  detects every feature with a fallback. A WebGPU device cannot be shared between workers.
- **wasm32 memory is at most 4 GiB** and memory64 is not in Safari (through 26.5): the web build
  never needs more than a budget of about 1.5 GiB of wasm heap; bulk data stays in chunks.
- **SharedArrayBuffer** needs cross-origin isolation (COOP/COEP); GitHub Pages needs the
  service-worker workaround the voxstrata wasm build already uses.
- **Contracts:** result/4, result/5, geometry/1, scene/1, study/1, model/1, serve-1 are defined
  by voxstrata (`crates/contracts`, `schemas/`). The app depends on the `voxstrata-contracts` crate
  at an exact version, so readers are the simulator's own serde types instead of hand-written ones.
- **Licence:** MIT for every crate of the app and the renderer (voxstrata is MIT); no GPL
  dependency in the renderer or the shell.
- **Platforms:** Linux x86_64 and aarch64 (Vulkan, X11 and Wayland), macOS arm64 (Metal), Windows
  x86_64 (DX12/Vulkan); browsers with WebGPU: Chrome/Edge, Safari 26, Firefox where WebGPU is on.
- **Toolchain:** stable Rust, edition 2024; the web build may need nightly only for wasm threads
  (`-Zbuild-std` with atomics), isolated in its own build script.

## Approaches

### A. The application shell (the user's main how-question)

The user wants a fast, GPU-accelerated Rust UI integrated with an independent wgpu renderer.
Rune was evaluated first and dropped by the user (2026-12-19): it no longer uses wgpu (its own
direct backends since 2026-12-16), so it cannot share a device with our renderer, it cannot draw
UI over a hosted 3D view on Linux, and it is pre-release without pull requests. The two
candidates left are egui/eframe and GPUI with GPUI Kit (user, 2026-12-19).

**GPUI and GPUI Kit, read from their sources on 2026-12-19:**

- GPUI 0.3.0 (2026-12-09), Zed's framework, now its own repository (zed-industries/gpui,
  Apache-2.0, gpui.rs). Pre-1.0 with breaking changes per release, no MSRV, about 1.5 months as a
  standalone crate. Renderers: Metal on macOS, Direct3D 11 on Windows, wgpu 31 on Linux (X11 and
  Wayland) and on the web (WebGPU, WebGL2 fallback). The web platform is official but young (a
  handful of demos; threads need nightly and cross-origin isolation). AccessKit is in the core.
  Tests: `TestAppContext`, `VisualTestAppContext`, `render_to_image`, all behind `test-support`.
  Retained element tree, GPU-batched, 120 fps in Zed and in production apps (Delta, Longbridge Pro).
- GPUI Kit 1.0.0 (2026-12-14, longbridge/gpui-kit, Apache-2.0; the renamed gpui-component, 1.4M
  downloads): 75+ components, among them serializable docking, virtualized data tables (hundreds
  of thousands of rows), tree, virtual list, forms, inputs, a code editor with tree-sitter and LSP,
  business charts (line, bar, area, pie, sankey) and low-level plot primitives, Markdown, themes,
  AccessKit roles, headless tests, and agent guidance files in the repository. No node graph, no
  scientific plotting (log axes, heat maps, linked cursors, millions of points), no 3D or custom
  GPU element.
- **Hosting our renderer is the deciding gap.** GPUI cannot take an app's wgpu device, and on macOS
  and Windows it does not use wgpu at all. `canvas()` paints only GPUI's own primitives (no custom
  pipelines). What exists today:
  1. Render offscreen, read back, show as a `RenderImage` each frame: works on every platform with
     UI drawn over it, but copies GPU to CPU to GPU (about 15 MB a frame at 1440p, about 0.9 GB/s
     at 60 fps per view, plus a new texture per update, gpui#833); the upstream issue (gpui#14)
     says this stalls integrated GPUs.
  2. `surface(CVPixelBuffer)` and `NativeView`: zero copy and UI over the view, macOS only.
  3. A patched GPUI: use `gpui_renderer_wgpu` on all platforms and add an element that draws an
     app-owned wgpu texture on GPUI's device (the shape of gpui#11, about 75 lines, and gpui#14).
     Zero copy everywhere, but a fork of a pre-1.0 framework to carry until upstream takes it; the
     issues were opened 2026-11-27 and 2026-12-08, labelled Backlog, with no maintainer response.

The options:

| | A1. egui/eframe (recommended) | A2. GPUI + GPUI Kit, readback | A3. GPUI + GPUI Kit, patched for shared wgpu device |
|---|---|---|---|
| 3D view integration | egui-wgpu callbacks: same device, renderer draws in egui's pass, zero copy, UI on top, native and web | copy per frame per view; worst on iGPUs and at several panels | zero copy once patched; fork to maintain |
| wgpu version | 30 (egui-wgpu 0.38 pin) | any (own device) | 31 (GPUI's) |
| Web | mature (eframe on WebGPU/WebGL), single-threaded by default | official but young; threads need nightly | same as A2, plus the patch on the web path |
| Docking, tables, forms | egui_tiles, egui_table, forms by hand: thinner | rich and polished (GPUI Kit) | same |
| Plots for science | egui_plot (good enough for time courses, millions of points with decimation) | none suitable; to build | none suitable; to build |
| Node graph | egui-snarl (maintained) | none (ferrum-flow, young, unchecked against 0.3) | same |
| UI performance | immediate mode, fine for our panel sizes; large tables need egui_table | very fast, retained, best for big tables, text, code | same |
| Agent operability | egui_kittest: AccessKit queries, input, wgpu snapshots of the whole window including 3D views | test contexts behind `test-support`; public offscreen API open (gpui#832) | same |
| Maturity | 0.38, breaking each release but well trodden; Rerun ships the same architecture | 0.3 standalone, Kit 1.0 new | plus a fork |
| Licence | MIT or Apache-2.0 | Apache-2.0 | Apache-2.0 |

**Decision: A1, egui/eframe (user, 2026-12-19, "we want a modern feel and look with egui").** The
app's core is several 60 fps volume views with UI drawn over them, on three desktops and the web;
egui is the one shell that does this today without copies or a fork, and it already has the
scientific plotting and node-graph components the viewer and the model builder need. GPUI and
GPUI Kit would give a faster, more polished shell for tables, forms, editors and docking, but the
3D views (the part the user cares about most) would pay a copy per frame (A2) or a fork (A3), and
the web build and the plotting would have to be built up. The agent operability the user wants is
covered by the document and command API (Goal 8), egui_kittest and egui's inspection protocol
with egui_mcp (below). A modern look is a design-system task on top of egui ("Look and feel").

The door to another shell stays open at no cost:

- The renderer does not know its host. It offers two integration modes: draw into a host's
  render pass on a shared device (egui, a patched GPUI), or render into its own offscreen texture
  that the host shows (readback for GPUI today). Either shell can be added without touching the
  renderer.
- Plots, the node graph and the timeline live in `voxstrata-studio` behind small view-model types
  (series, axes, cursors; nodes, ports, edges) so their egui widgets can be replaced.
- GPUI is reconsidered only if it gains zero-copy hosting of app-owned wgpu content on all four
  targets (gpui#11 or gpui#14 merged) and a web build on stable Rust; no GPUI spike is planned
  (call).

Rejected: Rune (above), iced (0.14 is on wgpu 27, no docking or plot ecosystem), Slint (GPL or
royalty-free terms with attribution conditions; no docking or node graphs), Xilem/Masonry and
Dioxus Blitz (alpha), keeping the TypeScript shell around a wasm renderer (no native resources,
two languages, the drift the user wants to end).

### B. Remote data: stream data, not pixels (call)

| | B1. Stream chunks, render locally (recommended) | B2. Render on the cluster, stream video |
|---|---|---|
| Interaction latency | local, 60 fps | network round trip per frame |
| Needs on cluster | a data server (`voxstrata serve`) or SSH | GPU node, encoder, WebRTC |
| Works for the web build | yes, HTTP range with CORS and token | yes |
| Fits our stores | Zarr shards are already range-addressable and immutable per generation | ignores that |
| Breaks when | the visible working set does not fit the link: mitigated by the pyramid and the residency budget | never on data size |

B1 is the default: the app reaches a cluster store through an SSH tunnel to `voxstrata serve` (or
SFTP for plain directories), and the store's pyramid makes the working set screen-sized. B2 stays
possible because the renderer runs headless; it is a later option for data that cannot leave the
cluster.

### C. Where the code lives (call)

A new repository `matthiaskoenig/voxstrata-studio` (workspace), with the renderer and data crates
published to crates.io from it; voxstrata stays the simulator and the owner of the contracts, as
the 2026-12-12 split decided for the viewer. The TypeScript viewer repository is archived when
Milestone 2 reaches parity. One repository for app and renderer keeps the renderer's API honest
(its biggest user is next to it) without coupling it: CI checks that `voxstrata-render` builds and
tests with no other workspace crate.

## Architecture

### Crates

```
voxstrata-render      wgpu renderer: GPU context and capabilities, residency (brick/tile pools,
                      page tables), passes, picking, colormaps/transfer functions, headless capture.
                      Depends on wgpu, glam, bytemuck. No IO, no UI, no voxstrata types.
voxstrata-data        dataset model: typed arrays, ImageData/multiscale grids, unstructured meshes,
                      polylines/graphs, point sets, tile pyramids; time axes; units; coordinate
                      frames and transforms; the ChunkSource trait and the residency scheduler.
voxstrata-io          readers: Zarr v3/OME-Zarr (sharding), voxstrata contracts (result/4, result/5,
                      geometry/1, scene/1), VTK XML/legacy, PVD, XDMF+HDF5, tiled TIFF/OME-TIFF/SVS/
                      NDPI, DICOM, NIfTI, NRRD; HTTP, file, SFTP and object-store backends.
voxstrata-pipeline    demand-driven filter graph (ParaViz-style): slice, clip, threshold, contour,
                      resample, calculator, temporal statistics, probe over line/time, glyphs,
                      streamlines, surface extraction, integrate variables.
voxstrata-doc         the document: sources, pipeline, layers and their visual mapping, views,
                      cameras, time, model-builder content (scene/1, study/1); JSON Schema; commands,
                      undo/redo, patches. The single source of truth for UI, URLs and agents.
voxstrata-kernels     WGSL compute kernels shared by every mode: pyramid downsampling (mean and max),
                      per-brick min/max and occupancy, histograms, resampling, marching cubes,
                      derived fields (calculator), reductions for totals and probes. Depends on
                      `render` for the GPU context only; CPU fallbacks for the same results.
voxstrata-compute     job backends (not GPU compute): local process, SSH (system ssh via ControlMaster, russh fallback),
                      Slurm (CLI over SSH; slurmrestd when offered), voxstrata serve (HTTP + SSE),
                      browser runs (voxstrata-wasm in a worker).
voxstrata-ui          the design system on egui: tokens, light and dark themes, fonts, icons, the
                      component set, motion; a gallery app; no voxstrata data types.
voxstrata-studio      the egui application: docking, panels, inspector, pipeline browser and node
                      graph, timeline, plots, model builder, MCP server; native entry.
voxstrata-studio-web  wasm entry, worker pool, service worker, postMessage API.
voxstrata-batch       the headless/HPC binary: no window system, no egui; render, movie, sweep and
                      in-situ commands over documents (Deployment modes).
voxstrata-py          (later) Python bindings: headless render of a document to PNG/MP4, for
                      notebooks and figures.
```

Dependency direction: `render` <- `kernels`, `data` <- `io`, `pipeline` <- `doc` <- `compute`,
`studio`, `batch`. `batch` never depends on `ui` or `studio`.
`render` depends on nothing of ours; `data` depends on `render` only for the residency interfaces
(or both on a tiny `voxstrata-render-types` if that reads cleaner; left to the builder).

### The renderer (`voxstrata-render`)

**API.** A `Renderer` owns pipelines and pools for one `Device`. The host builds a `RenderScene`
each frame: a plain value (cameras, views, layers with their GPU-ready parameters, widgets,
settings; ParaViz's idea), diffed against the last one so unchanged layers cost nothing.

```rust
let mut r = Renderer::new(&device, &queue, Caps::detect(&adapter), Budgets::default());
r.prepare(&scene, &mut residency_io);          // uploads, residency requests, compute passes
r.render(&scene, view_id, &mut target);        // into a surface/offscreen texture or a host pass
let hits = r.pick(view_id, pixel);             // id buffer readback, async
let png = r.capture(&scene, view_id, size, Quality::Final).await; // waits for all data
```

`Quality::Interactive` never waits; `Quality::Final` (export, tests, headless) waits until every
brick at the target level is resident, so movies and figures are complete and deterministic.

**Residency: one system for every large thing.** Volumes, slide pyramids, and (later) large meshes
are made of chunks addressed by `(source, time, level, chunk)`. Per frame:

1. Each visible layer selects chunks by screen-space error (the Cesium/BigDataViewer rule: the
   level whose voxel or texel is about one pixel), coarsest first.
2. Volume rays write the ids of chunks they needed but did not find into a feedback buffer (the
   ray-guided approach of Hadwiger 2012; the residency octree of Herzberger 2024 for mixing
   resolutions), read back a frame later to refine the request list.
3. A scheduler orders requests by priority (on screen, near the focus, current time before
   prefetch), caps bytes in flight, cancels stale requests, and hands them to the IO side; the
   decoded chunks come back and are uploaded within a per-frame upload budget.
4. Missing chunks draw from the nearest resident coarser level and say so.

GPU side: a brick pool per value format (3D texture atlas, 64^3 bricks with a one-voxel apron, the
layout today's voxel viewer proved) plus a page table per `(source, time)`; a 2D tile array for
slide pyramids; LRU eviction inside fixed budgets (defaults: 1 GiB GPU atlas, 2 GiB host cache of
compressed chunks natively; 512 MiB and 1 GiB on the web).

**Display copy and truth.** Bricks are uploaded as `r16float` (filterable everywhere) or as
`r8`/`r16` with a per-brick scale and offset where the range allows; label maps as integers with
nearest sampling. The float32 source stays in the host cache for probes and quantitative filters.
Where float32 filtering is needed and missing, the shader samples trilinearly by hand (ParaViz).

**Time.** The page table key includes time. Playback asks for the current time at the level that
fits the frame budget and prefetches the next k times; an optional "overview" level of every time
(the coarsest level that fits the host budget) makes scrubbing instant. Between output times the
view shows the nearest time by default; linear interpolation of two resident times is a per-layer
option and is marked as interpolated.

**Passes.**

- Volume: ray marching through the page table, empty-space skipping from per-brick value ranges
  (written by voxstrata at store time; computed on load otherwise), early termination, jitter
  (interleaved gradient noise), gradient shading, 1D and 2D transfer functions with
  pre-integration, MIP/minIP/average modes for imaging, several volumes per view composited in
  one march, clip planes and boxes, depth-aware against opaque geometry.
- Slices and MPR: axis-aligned and oblique planes, thick-slab MIP/mean, window/level, label
  outlines, contour lines of a second field (today's pressure lines); sampled from the same brick
  pool as the volume.
- Surfaces: meshes with per-vertex or per-cell scalars from a time-indexed storage buffer;
  single-pass barycentric edges (no z-fighting; ParaViz); flat/smooth/edge modes; boundary
  extraction of tetrahedral meshes in compute.
- Isosurfaces: per-brick marching cubes (or flying edges) in compute, skipping bricks whose range
  excludes the level, cached per `(time, level, brick, iso value)`; tet meshes by marching
  tetrahedra.
- FEM volume rendering (call): a P1 field on tetrahedra is resampled on the GPU into the brick
  pool at the level the view needs, so volume, slice, MPR and isosurface passes serve meshes and
  voxels alike; exact surfaces and cut faces are still drawn from the mesh.
- Lines and graphs: tubes and capsules as ray-cast impostors (instanced quads), radius per vertex
  and scalar per edge; screen-space lines above a segment budget (cube-trees design);
  points/terminals as sphere impostors; Gaussian splats for dense point sets.
- Glyphs and flow: arrows, streamlines and pathlines integrated on the GPU (RK4) from velocity
  bricks; seeds on planes, lines or points.
- Slides: tile layers on planes in the 3D frame, multichannel compositing in the shader (per
  channel range, gamma, colour, visibility; additive or max), affine plus deformation-field
  registration applied in the shader (no resampling of gigapixel data), RGB brightfield and
  fluorescence; serial sections stack into 3D.
- Overlays: annotations (polygons, points; triangulated, instanced SDF points), scale bars,
  orientation gizmo, cube axes, colour bars, text (rendered by the host UI where it can, by the
  renderer in headless captures).
- Composition: opaque pass, volume pass bounded by opaque depth, weighted blended OIT for
  translucent surfaces, eye-dome lighting for points and lines, MSAA, picking pass (`r32uint` ids
  plus depth).

**Capabilities and budgets** come from the adapter: limits, features, and a measured class
(integrated, discrete) choose the defaults; the memory panel shows every pool.

### Data and IO (`voxstrata-data`, `voxstrata-io`)

- The dataset vocabulary follows VTK/ParaView (ImageData, RectilinearGrid, UnstructuredGrid,
  PolyData, MultiBlock) so filters and users find the familiar names, with two additions VTK lacks:
  multiscale chunked grids (virtual, never fully in memory) and tile pyramids.
- Every source reports metadata first (time axis, bounds, levels, arrays, ranges) without loading
  data (ParaViz's `request_information` pass), so the UI fills instantly.
- Units travel with arrays (um, s, mM, Pa as the contracts say); display units are converted at
  the edge (mmHg, mL/min), as the cube-trees design does.
- Coordinate frames: one world frame in um; each source carries a transform chain (scale, affine,
  deformation field) to it. DICOM (LPS) and NIfTI (RAS, sform before qform) are converted into it
  with tests on deliberately flipped volumes.
- Readers (call on crates; each behind a feature, each tested on golden data):
  - Zarr v3: `zarrs` natively; on the web a thin reader of our own (fetch with range requests,
    shard index first, then the inner chunk; `ruzstd`, `lz4_flex`, pure-Rust deflate), because
    zarrs pulls C codecs and rayon. One codec registry shared by both. M0 (spike c) built the web
    reader: it cuts the same bricks as zarrs on the reference stores, keeps decoded chunks in an
    LRU and lets one reader per chunk fetch it, and reads 130 bricks/s on Chrome's main thread
    against 744 for zarrs on one native thread (ruzstd decodes 6x to 18x slower than libzstd), so
    the web decodes in workers.
  - voxstrata contracts: the `voxstrata-contracts` serde types for metadata; arrays through the
    Zarr reader.
  - VTK: `vtkio` for legacy and XML; PVD and XDMF/HDF5 (HDF5 natively through `hdf5`; on the web
    XDMF needs conversion, stated in the UI).
  - Slides: our own tiled-TIFF reader on the `tiff` crate (BigTIFF, SVS and NDPI quirks) with
    `zune-jpeg` and `hayro-jpeg2000` (pure Rust, so both targets); OpenSlide as an optional native
    backend for formats we lack; on the web, decoding of JPEG tiles may use the browser's
    `createImageBitmap` in workers. M0 (spike d) measured one thread: zune-jpeg 169 MP/s natively
    and 80 MP/s in V8 with wasm SIMD; hayro-jpeg2000 37 and 27 MP/s at 1:23, 1.4x to 1.7x the
    Rust port of OpenJPEG, with the same pixels.
  - DICOM: `dicom-rs` (series assembly by position along the normal, rescale, multiframe); C-backed
    codecs (JPEG-LS, JPEG 2000 via OpenJPEG) natively, pure-Rust codecs on the web where they exist.
  - NIfTI (`nifti`), NRRD, MetaImage.
- Backends: local files, HTTP(S) with range requests (serve-1 generations make chunks immutable and
  cacheable), SFTP over the SSH session, `object_store` for S3-like storage natively, the File
  System Access API on the web, and in-memory stores filled by browser runs.

### Pipeline (`voxstrata-pipeline`)

A demand-driven DAG, after ParaViz and VTK's executive:

- metadata pass, dirty propagation downstream, results keyed by `(node, time, level, region)` in an
  `Arc` cache shared across views;
- a worker queue that keeps only the latest pending request per node (latest wins), cancels
  between tiles, and evaluates edits on a trial graph that is committed atomically;
- filters work per chunk where they can (slice, threshold, calculator, contour, resample), so they
  run at the resolution on screen and refine with the view, and in full only for exports and
  quantitative results (integrals, statistics, probes), which say which level they used;
- GPU filters where they pay (contour per brick, resampling, streamlines), CPU (rayon natively, the
  worker pool on the web) elsewhere.

### The document (`voxstrata-doc`)

One serializable document (a new contract `view/1`, JSON, schema generated with `schemars`) holds:

- sources (URL or path, reader, options), pipeline nodes and their parameters;
- layers: `source -> selection {time, level, channel, region} -> mark {volume, slice, surface,
  iso, tubes, points, glyphs, streamlines, tiles} -> encoding {colour: field, colormap, domain,
  scale; opacity: transfer function; size: field; ...}`, in the spirit of Vega-Lite and Vitessce's
  view config;
- views and their layout, cameras, links (camera, time, slice, probe shared across panels), the
  clock and playback;
- the model-builder content: the scene/1 and study/1 being edited, and runs with their compute
  targets.

Every change is a command (apply, undo, redo, merge into patches). The UI, URL state (compressed
into the fragment on the web), saved sessions, figure provenance (document plus store hashes
written into exported PNG/MP4 metadata) and agents all go through it.

### The application (`voxstrata-studio`)

- **Shell:** eframe with egui_tiles docking (as Rerun). Panels: data browser (local, remote hosts,
  open stores), pipeline browser (tree, ParaView style) with a node-graph view of the same graph
  (egui-snarl), inspector (forms generated from the document's JSON Schema), views (any grid of 2D,
  3D, slice/MPR, slide panels), timeline (play, loop, speed, range, live tail), plots (egui_plot:
  time courses of probes, pins, totals; line plots), memory and performance panel, job panel, log.
- **Viewer interactions** carried over from voxstrata-viewer: synced panels, probe with every
  panel's value, pinned points with time courses, totals plots, ranges from metadata (no scans),
  colour bars, About-run panel, slide underlay, URL state.
- **Model builder:** scene/1 and study/1 editing on top of the data: draw or pick domains and
  regions on slides and volumes, assign fields, boundary conditions, cell models (sbmlsim-core
  models by reference), regimes; schema validation as you type; a dry run (`voxstrata run
  --check`) before submitting; the resulting store opens automatically and fills live.
- **Compute:** local process (`voxstrata run`, kept as a process so PETSc/CUDA never link into the
  app; call), SSH hosts from `~/.ssh/config` (system `ssh` with ControlMaster for ProxyJump, 2FA
  and agents; russh on Windows or where no ssh exists), Slurm through `sbatch/squeue/sacct` over
  SSH (slurmrestd where offered), `voxstrata serve` on the remote side reached through a tunnel for
  data and SSE progress; browser runs through voxstrata-wasm in a worker. Jobs are documents too:
  resumable after the app restarts.
- **Agent API:** `voxstrata-studio --mcp` serves MCP over stdio or HTTP with tools such as
  `get_document`, `apply_commands`, `open_source`, `snapshot(view, size)`, `probe`, `list_jobs`,
  `submit_run`; headless rendering is `voxstrata-batch` (Deployment modes); the web build exposes the same commands over `postMessage`.
  egui_kittest drives UI tests through the AccessKit tree, and eframe's `inspection` feature with
  egui_mcp (egui 0.35+) lets an agent see and operate the running app, so agents can build and
  verify UI features without a person looking.

### Deployment modes

One engine, three shells. The renderer, kernels, data model, readers, pipeline and document are the
same code in every mode; the shell and the budgets differ.

| | Browser/WASM | Native desktop | Native headless/HPC |
|---|---|---|---|
| Shell | `voxstrata-studio-web` (egui in a canvas, workers) | `voxstrata-studio` (eframe window) | `voxstrata-batch` (command line, no window system) |
| GPU | WebGPU, one device per page | Vulkan, Metal, DX12 | Vulkan without a surface (NVIDIA, AMD, Intel); lavapipe on CPU-only nodes, flagged as slow |
| Data | HTTP range reads, `voxstrata serve` | local disks, SSH/SFTP, HTTP | local and parallel file systems, object stores |
| Simulation | voxstrata-wasm in a worker (small, medium) | `voxstrata run` as a local process | `voxstrata run` under Slurm, array jobs per sweep member |
| Budgets | wasm heap about 1.5 GiB, WebGPU limits | per adapter class | per adapter class, all of the device's memory allowed |
| Typical output | interactive views, shared links | interactive views, exports | PNG/EXR frames, MP4, derived Zarr arrays, JSON metrics |

`voxstrata-batch` commands (the CLI of the earlier Agent API section moves here, and the desktop
app calls the same library code for its exports):

- `render doc.json -o out.png [--size WxH] [--time T]` and `movie doc.json -o out.mp4
  [--times A:B] [--fps N]`: `Quality::Final`, waiting until every brick the frame needs is
  resident, so frames are complete and repeatable. MP4 through an ffmpeg process when present;
  numbered PNG frames otherwise.
- `sweep sweep.json`: one document template, many stores (the members of a parameter sweep, as
  voxstrata's set runs write them). It renders the same views of every member and writes a contact
  sheet and per-member metrics (probes, totals) as JSON/CSV. A member is the unit of work, so
  Slurm array jobs split a sweep across nodes and GPUs.
- `follow doc.json --store run.zarr`: in-situ visualization of a running simulation. It renders
  each new time as it is appended (the live tail the desktop uses), so long runs on a cluster
  produce their movie while they run, without copying the store.
- `--adapter N|name` selects the GPU; a node with several GPUs runs one process per GPU. `--json`
  makes every command report progress and results as JSON lines for job scripts and agents.

Packaging: a static-as-possible Linux binary plus an Apptainer image for clusters. M4 (remote
compute) submits batch commands through the same SSH/Slurm backends as simulations, so a sweep
is set up in the desktop app and rendered on the cluster.

The GPU compute kernels (`voxstrata-kernels`) run in every mode. The desktop and the web use
them for interactive filters; headless uses them for derived arrays and metrics in sweeps. Whether
the simulator's own solvers (reaction-diffusion, per-voxel ODEs) move to WGSL kernels as well, so
that browser, desktop and cluster runs share one GPU solver, is open: it is a decision for
voxstrata, not for this design, and the kernel crate is kept free of rendering types so that it
could host them.

### Look and feel (`voxstrata-ui`)

The user wants a modern look and feel with egui (2026-12-19). egui supplies the means; the look
comes from a design system applied everywhere, as Rerun does with its `re_ui` crate. What egui 0.38
offers: full control of `Style` and `Visuals` per light and dark theme (corner radii, strokes,
shadows, spacing), widget-level themes through `StyleProvider` and CSS-like `Ui` classes
(experimental since 0.35), text through skrifa and vello_cpu with hinting and variable fonts, colour
emoji, system fonts, eased value animations, styled grids and tables (`TableStyle`), embedded
native views. Its limits: no backdrop blur or glass, no spring physics, no CSS layout built in
(egui_taffy 0.17 adds flexbox and grid), limited shaping of complex scripts (parley is planned);
none of them matter for this app.

- **Direction: Graphite (user, 2026-12-19),** chosen from three mockups of the main window
  (Graphite, Paper, Midnight; kept in
  `/datam2/workspaces/voxstrata-studio-design/.superpowers/brainstorm/`, file
  `main-window-look-v2.html`, option A): dense, neutral dark chrome, the accent only for focus,
  selection and the primary action, panels separated by 1 px lines rather than gaps, 4 px radii,
  translucent overlays with shadows on the views, a pro-tool feel (Rerun, Blender). Its dark
  tokens: background `#141518`, panel `#1b1d21`, raised `#22252a`, line `#2c3036`, text
  `#e6e8eb`, muted `#8b929b`, view background `#0b0c0e`, control `#2a2e34`, accent `#d2462a`.
- **Tokens (call):** neutral ramps for surfaces and text; the voxstrata accent (`#d2462a`, from
  `docs/stylesheets/extra.css`) for focus and selection; semantic colours for success, warning and
  error; UI colours kept apart from data colours so colormaps never clash with chrome; a 4 px
  spacing grid with 6 px panel padding; radii 4 (controls, panels) and 8 (popovers, modals);
  three elevation levels as shadows; control heights 24 and 28 px (dense);
  motion of 120 to 200 ms with ease-out.
- **Type (call):** the brand fonts in `docs/assets/fonts`: Public Sans for the UI, JetBrains Mono
  for numbers and code, tabular figures in readouts and tables, a five-step type scale, units in a
  muted style next to every value.
- **Icons (call):** one set, Phosphor (egui-phosphor 0.15), regular weight, 16 and 20 px.
- **Themes (call):** Graphite dark is the default; a light variant of the same system (same
  density, radii and accent) for documents and figures, following the OS when asked; a
  high-contrast variant.
- **Components:** toolbar and icon buttons with tooltips that name the shortcut; segmented
  controls; chips (the viewer's field chips); sliders with editable values and units; a colormap
  picker with previews; the transfer-function editor; a timeline scrubber that shows which times
  are resident; inspector rows generated from the schema; tree (egui_ltreeview); tables
  (egui_table); toasts (egui-notify); a command palette (Ctrl/Cmd-K) over every command of the
  document; popovers, modals, empty states, progress and loading placeholders; floating overlays on
  the views (colour bar, probe readout, scale bar, view controls) on translucent surfaces with
  shadows.
- **Feel:** hover and press states on every control, animated panel collapse and tab moves, a
  camera with inertia, no layout jumps, visible feedback within 100 ms of every input and progress
  for anything longer.
- **Gallery:** `voxstrata-ui` ships a gallery app, native and web, with every component in both
  themes; kittest snapshots of the gallery catch visual regressions, and the web gallery is the
  published style guide.
- **Prior art:** Rerun's `re_ui` (studied, not depended on, to keep our brand and release pace),
  shadcn-egui 0.10 (young; palette and component ideas), GPUI Kit's component list as the checklist
  of what a modern desktop app offers.

### Web build (`voxstrata-studio-web`)

- eframe on WebGPU for the UI; the renderer in a dedicated worker drawing into OffscreenCanvases,
  from M1. M0 (spike e) ran voxstrata-render unchanged in a worker in Chrome: 60 fps, and no
  dropped frame while the main thread blocked for 200 ms every 2 s, where the main-thread
  renderer drops 12. Safari and Firefox are still to be checked; a main-thread fallback stays
  until they are.
- Built with wasm SIMD (simd128): the tile decoders run 38% to 55% faster with it.
- IO and decoding in a pool of workers (one wasm instance each, transferable buffers; no
  SharedArrayBuffer required); with cross-origin isolation the pool may share memory and use
  wasm threads.
- Hosted as static files (GitHub Pages and the institute's server behind Caddy, with COOP/COEP
  where we control headers); opens URLs, local folders (File System Access API) and
  `voxstrata serve` instances (token in the URL fragment, as today). Served from the same origin
  as the stores where possible (by `voxstrata serve` itself, or behind one Caddy): a
  cross-origin reader pays a CORS preflight per chunk URL, since `Range` and `Authorization` are
  not safelisted headers.
- Live browser runs: voxstrata-wasm in its own worker writes chunks into an in-memory store the
  viewer reads like any other (the BrowserRunSource design of 2026-12-17).

## Performance targets

Reference stores: the hepatobiliary voxel run at 200 um (25e6 voxels, 181 times, 8.4 GB) and at
100 um (200e6 voxels, 20 GB), a 1.6e9-voxel synthetic store, the 3D lobule FEM (130k tets), the
vessel block (553k tets), Cube_quad_100000 (800k edges), a 100k x 80k pixel 4-channel slide, a
512^3 CT. Machines: a discrete desktop GPU, an Alder Lake iGPU (today's baseline), an Apple M-series
laptop; Chrome on each for the web.

| Metric | Desktop dGPU | iGPU / laptop | Web (same machine) |
|---|---|---|---|
| First picture after open (local) | < 0.5 s | < 1 s | < 1.5 s |
| Interaction frame rate (1440p) | 60 fps | 30 fps | 30 fps |
| Playback, 200e6 voxels, coarse level, from cache | 30 fps | 15 fps | 15 fps |
| Full-resolution refine after pause (visible set) | < 2 s | < 4 s | < 6 s |
| Cube_quad_100000 tubes | 60 fps | 30 fps | 30 fps |
| Slide pan/zoom | 60 fps, no blank tiles (coarse stand-ins) | 60 fps | 60 fps |

Benchmarks run in CI on every PR on a software adapter for regressions in counts and on a real GPU
runner nightly for times; a comparison against ParaView on the same data is kept (ParaViz's
benchmark idea).

## Testing

- Renderer: golden-image tests headless (lavapipe in CI; real GPU nightly) with tolerances per
  pass; property tests for residency (budgets never exceeded, no request starvation, stale
  cancellation).
- Readers: golden stores of every voxstrata contract from the pinned voxstrata release (as the
  TypeScript viewer does today); public DICOM/NIfTI/OME-Zarr/SVS samples with known orientations.
- Pipeline: filter results against VTK on the same inputs (scripted with pyvista in the test
  harness).
- UI: egui_kittest snapshot and interaction tests; end-to-end tests of the web build in Chrome
  with a real GPU (chrome-devtools-axi), SwiftShader in CI.
- Documents: every saved document of the examples gallery renders to the same image after every
  change (catches silent visual regressions).

## Milestones

Each milestone ends in a release that users can use; parity is checked against the tool it
replaces.

- **M0. Spikes and skeleton (2 to 3 weeks).** Workspace, CI (Linux, macOS, Windows, wasm), egui
  shell with a renderer view; measured spikes: (a) brick-pool volume rendering of result/5 at
  1.6e9 voxels native and web; (b) the look: the `voxstrata-ui` tokens, themes and
  first components in the gallery, with the main window built from them around a live 3D view,
  reviewed by the user before M1 builds on it; (c) the web Zarr reader
  and codecs in wasm against zarrs natively; (d) `hayro-jpeg2000` and `zune-jpeg` throughput on SVS
  tiles; (e) wgpu rendering from a worker with OffscreenCanvas.
- **M1. Voxel viewer parity:** result/5 volume, slices, iso, probe, time playback with prefetch,
  vessels, flow lines and arrows, totals plots, synced panels, desktop and web, live updates from
  `voxstrata serve`; `voxstrata-batch render` and `movie` with `Quality::Final`, tested headless in
  CI on lavapipe. On the web the renderer runs in a worker and decoding in a worker pool (M0
  spikes c and e).
- **M2. FEM and geometry parity; retire voxstrata-viewer:** result/4 (triangles, tets, P1 and
  cell values), geometry/1 (cube trees, points, hull), slide underlay, browser runs, URL state.
- **M3. Model builder:** scene/1 and study/1 editing on the data, validation, runs locally and in
  the browser, live attach.
- **M4. Remote compute and HPC:** SSH hosts, Slurm submission and monitoring, remote stores through
  serve tunnels, job persistence; `voxstrata-batch sweep` and `follow` as Slurm array jobs, the
  Apptainer image, multi-GPU nodes (call: right after the model builder, whose runs need the
  clusters).
- **M5. Slides; retire the slideviz viewer:** OME-Zarr/OME-TIFF/SVS/NDPI, multichannel,
  registration overlays from slideviz sidecars, readouts (necrosis, zonation) as layers,
  annotations, serial sections in 3D.
- **M6. Medical imaging:** DICOM series, NIfTI, NRRD; MPR with oblique planes, window/level
  presets, label maps, thick-slab MIP, CT/MRI registered into the um frame with result/5 images.
- **M7. VTK family and pipeline; retire visfem:** VTU/VTK/PVD/XDMF, the filter set, visfem's
  renderers (region ids, fibre glyphs, categorical palettes, patient organs) as document presets;
  visfem datasets converted once.
- **M8. Library release:** `voxstrata-render`, `voxstrata-data`, `voxstrata-io` on crates.io with
  docs and examples; `voxstrata-py` for headless figures and movies.

The model builder comes right after FEM parity, before retiring the other tools (user,
2026-12-19).

## Left to the builder

- Crate boundaries finer than the list above, module layout, the exact `RenderScene` types.
- Brick size per format (64^3 is the store's chunk; the GPU brick may differ), atlas formats and
  page-table encoding, the feedback-buffer protocol.
- Colormap set (at least viridis, cividis, magma, inferno, turbo, a diverging and the categorical
  sets visfem has), transfer-function editor details.
- Which filters come first within M7, beyond those visfem and the viewer use today.
- MP4 encoding natively (ffmpeg process or a Rust encoder) and on the web (WebCodecs).

## Settled by the designer (after the builder check)

Calls made to answer the questions a builder raised; each is open to correction.

1. **`view/1` belongs to Studio (call).** It is the viewer's document, not a simulator input, so
   its schema lives in the Studio repository and is versioned there. scene/1 and study/1 stay
   voxstrata's: the model builder edits them through the pinned `voxstrata-contracts` types, writes
   only the version it pins, validates against voxstrata's schemas, and refuses to save a file
   with fields it does not know rather than dropping them.
2. **wgpu policy (call).** The renderer uses the wgpu major that egui-wgpu uses (30 today) and no
   features of a newer one; a wgpu major bump is a major (pre-1.0: minor) release of
   `voxstrata-render`, stated in its changelog. External users get the lag; that is the price of
   zero-copy egui hosting.
3. **Parity checklists (call).** M0 freezes one checklist per retired tool from its own docs:
   voxstrata-viewer's `docs/` pages and its e2e tests, visfem's `docs/renderers.md`, the slideviz
   napari layers. A milestone retires a tool when every item passes, checked against golden images
   of the old tool on the same data. Frozen 2026-12-20 in the Studio repository's `docs/parity/`:
   `voxstrata-viewer.md` (177 items, sections tagged M1 for result/5 and M2 for result/4, slides,
   URL state and browser runs), `slideviz.md` (66 items) and `visfem.md` (88 items). Items that
   belong to a tool's server or command line rather than to viewing each get a decision when their
   milestone comes: an equivalent in Studio or a recorded "not carried over". M7 includes a converter of visfem datasets (d3plot, FEBio
   through visfem's existing Python importers to VTU/PVD), written in the visfem repository.
4. **Quantities on meshes (call).** For FEM, the float32 truth is the mesh's own values: probes
   locate the point by tet walk and interpolate the P1 field; the resampled bricks serve only the
   volume, slice and iso display, and the probe says so when the display is resampled. result/4's
   layout (one chunk per field per output time, `fields/<id>` [T, V]) is read as is.
5. **Totals and time courses (call).** Totals come from the store's `totals/` (voxstrata computes
   them); a probe's time course reads the probed chunk at every time on demand (one chunk read per
   time, cached, drawn as it arrives). Reductions over whole domains for data without totals run
   as background pipeline jobs with progress, never in the frame.
6. **Web targets (call).** The performance table is a hard gate on native and a target on the web
   (Chrome on the reference machines); Safari is supported best-effort, Firefox where WebGPU is on.
   The worker renderer comes in M1 (spike e showed it keeps every frame while the main thread is
   busy); the main-thread renderer stays as the fallback where a browser lacks WebGPU in workers.
7. **Remote targets (call).** M4 is tested against the clusters `docs/slurm.md` already serves
   (site settings in `scripts/slurm/site.env`); voxstrata is installed there by the existing
   `scripts/slurm/setup.sh`, and Studio checks the remote version before submitting. `voxstrata
   serve` runs on the login node or inside the job, whichever the site allows, reached through the
   SSH tunnel.
8. **Native C dependencies (call).** HDF5 (BSD-style) is linked in the native builds; OpenJPEG
   (BSD) only if hayro-jpeg2000 falls short on a format (M0 measured hayro ahead of the OpenJPEG
   port); OpenSlide (LGPL) is an optional, dynamically loaded backend that is off in the default
   build, so distributed binaries carry no copyleft code.
9. **CI (call).** GitHub-hosted runners for Linux, macOS and Windows builds and software-adapter
   tests; real-GPU performance runs nightly on a self-hosted runner on the workstation (its GPU).

## Decisions of 2026-12-19

The user decided:

1. The shell is egui with a modern design system (`voxstrata-ui`); Rune and GPUI are dropped.
2. The performance targets stay at 60 fps on a discrete GPU and 30 fps on an integrated one.
3. The application is `voxstrata-studio`, in a new repository, with `voxstrata-render` and its
   sibling crates published from it.
4. After FEM parity (M2) the model builder comes next (M3), then remote compute (M4, call), then
   the remaining tool replacements.

5. The look is the Graphite direction (Look and feel); the M0 look spike builds it in egui for
   review before M1.
6. One Rust/wgpu engine with three deployment modes: browser/WASM, native desktop and native
   headless/HPC (batch simulations, GPU clusters, parameter sweeps), sharing the data model, WGSL
   shaders, GPU compute kernels and rendering infrastructure (Deployment modes).

## Research notes

- **ParaViz** (github.com/DimitriTimoz/paraviz, MIT/Apache-2.0, Rust, wgpu 30, egui shell, headless
  CLI, Python with a `paraview.simple` shim). Borrowed: the VTK-mirroring crate split; the
  demand-driven DAG with a metadata pass, time-keyed `Arc` cache, latest-wins worker queue, trial
  graph commits and cancellation; the `RenderScene` value object shared by interactive and headless
  paths; single-pass barycentric edges; sphere impostors and Gaussian splats; eye-dome lighting;
  manual trilinear sampling of float volumes; jitter; tiled GPU marching cubes; JSON state with a
  code trace; benchmarks against ParaView. Not borrowed: its single-texture volumes (no bricking,
  LOD or streaming), and its lack of documented time playback, both of which are this design's
  core.
- **Rune** (anomalyco/rune, `dev` read on 2026-12-19) and **GPUI 0.3 / GPUI Kit 1.0** (crate
  sources, zed-industries/gpui issues #11, #14, #832, #833): see Approaches A.
- **Rerun:** re_renderer (standalone wgpu crate) under an egui viewer, one codebase for native and
  web, an Arrow chunk store with bounded chunks, byte-budgeted prefetch around the playhead, a
  memory panel, egui_tiles docking. The closest precedent for this design.
- **Out-of-core volume rendering:** Hadwiger et al. 2012 (ray-guided virtual memory, petascale
  microscopy), the residency octree (Herzberger et al. 2024, multi-volume web rendering, mixed
  resolutions), GigaVoxels; BigDataViewer's "best available now, refine later"; Cesium 3D Tiles'
  screen-space-error selection; Neuroglancer's sharded range reads and chunk priority queues.
- **Slides:** Viv/Vizarr shader-side channel compositing and declarative view configs (Vitessce).
- **Medical:** Cornerstone3D/OHIF/VolView and 3D Slicer for MPR, window/level, DICOM series
  assembly and NIfTI orientation rules.
- **Crates (December 2026):** wgpu 31.0.1 (egui-wgpu on 30), egui/eframe 0.38.1, egui_tiles 0.19,
  egui-snarl 0.13, egui_plot 0.39, egui_table 0.12, zarrs 0.23.15, ruzstd 0.9, lz4_flex, tiff 0.11,
  zune-jpeg 0.5, hayro-jpeg2000 0.6, jxl-oxide 0.12, dicom-rs 0.10, nifti 0.18, vtkio 0.6,
  russh 0.66, openssh 0.11, object_store 0.14, openslide-rs 3.0 (C, native only).
- **Browsers:** WebGPU in Chrome/Edge 113+, Safari 26, Firefox 141+ on Windows and later on macOS
  (Linux pending at last check); memory64 in Chrome and Firefox, not Safari.
