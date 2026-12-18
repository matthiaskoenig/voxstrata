# The importer: a geometry store, `model/1` and modules: design

Date: 2026-12-17. The user asked for an importer that loads geometry from many kinds of data
files (2D histological slides with quantified layers as in the APAP examples, vessel trees in
Arrow, 3D geometries in VTK), turns them into 2D and 3D geometries for simulation, and gives one
way to define a voxstrata model: the tissues and pieces of the geometry, the materials and cells
mapped onto them, and boundary conditions that depend on fields, tensors and data on the geometry.
The geometry has one common format, which can be voxelized or meshed at different resolutions.
The first source is the newest vessel trees, `/data/koeniglab/vascular_trees/julia/Cube_quad_*`.
Every existing example goes through the importer. The work runs in parallel to the separation of
the viewer (`docs/superpowers/specs/2026-12-17-viewer-sources-design.md`).

The user decided on 2026-12-17:

- the setup is a **file** now; a **viewer preview** of the model (an overview of the materials
  and their behaviour) comes later, and this design only keeps it possible;
- **regions** are the labels of the sources plus derived rules (thresholds on data, distances,
  inside a surface or shape, set operations);
- on top of the geometry, the cell models (ODE, SBML) and the transport in the phases are
  composed from **module files**, so different cell behaviours and transports can run on one
  geometry (for example vessel trees in a tissue with a tumor);
- geometries come in different units and frames and are converted to **one reference system**;
- the common format is a **Zarr v3 geometry store** written by the importer (approach 1 below).

Items marked **(call)** are Claude's calls, open to correction.

## Where this starts

- **`scene/1`** (`crates/contracts/src/scene.rs`) names one `MeshSource` (serde tag `format`):
  `gmsh`, `polygons`, `lobules` (2D and 3D), `vessels`, `avascular` or `voxels`, plus 2D raster
  `maps` and an optional `slide` frame. Each variant mixes the geometry with its discretization
  (`size`, `voxel_um`, `bounds_um`, `radius_cutoff_um`, `terminals`), and the tags are fixed per
  source (`A_terminal`, `vessel_wall`, `bile_wall`, `block`, `tissue`, `A_root`, `x_min`, ...,
  `crates/vessels/src/domain.rs:59`, `crates/contracts/src/voxel.rs:66`). One vessel set needs one
  scene for the finite elements and another for the voxels. Only length unit `um` is accepted.
- **`study/1`** (`crates/contracts/src/study.rs`) holds everything else: fields and their
  coefficients (numbers or tables over a map), the perfusion and its pressures by tag, the bile
  phase, the cell model and its species links, the time, the solver, and the voxel options. The
  voxel options carry geometry too: `voxel.initial_states` (sphere and ellipsoid seeds, the HCC
  tumor) and `voxel.regions` (observation boxes).
- **Dispatch.** `contracts::runs_on_voxels` (`crates/contracts/src/voxel.rs:2316`) and `engine_of`
  (`crates/voxstrata/src/main.rs`) choose the engine from raw JSON. The finite elements go through
  `mesh::mesh_serial` (`crates/mesh/src/lib.rs:863`), a match on `MeshSource`. The voxel engine
  builds `voxel::Grid` (`grid.rs:24`), `Fractions` (`fractions.rs:92`, from `vessels::Capsule`)
  and `VesselGraph::rasterize` (`graph.rs:238`) from `vessels::VesselTrees`.
- **Vessel reader.** `vessels::VesselTrees::load` (`crates/vessels/src/read.rs:195`) reads the
  five Arrow files of a vessel set from `<path>/graphs/`, including the 2026 columns with units
  in their names, and converts mm, mmHg, L and L/min.
- **The newest sets.** `Cube_quad_{10,100,1000,10000}` keep their Arrow files and
  `build_info.toml` in `graphs/`. `Cube_quad_100000` holds the same files flat at the top level
  (the hashes match the build record, so it is a flattened copy). The sets add
  columns the reader ignores (`radius_scaled_mm`, `conductances_scaled_L_per_mmHg_min`,
  `volumes_scaled_L`, `flows_scaled_L_per_min`, `nodes_target_pressures_mmHg`, `ODE_groups`, ...).
  `build_info.toml` records the inputs and outputs with sha256, the liver parameters (root and
  terminal pressures per tree in mmHg, root flows in L/min, root radii, viscosity), the scaling of
  each tree to the 1.5 L hull, and the bounds of the hull in mm. Every set is grown in the same
  hull, a cube of 114.47 mm (1.5 L); only `Cube_quad_100000` ships it as `cube_1.5L.ply` (ASCII
  PLY, mm), and every set records it by path and sha256 under `inputs.mesh`. Each set ships
  `pressure_volume.vti` (VTK XML ImageData, zlib, point data `pressure` and `inside`) and
  `pressure.vtu` (VTK XML UnstructuredGrid, the 12 triangles of the hull with pressure; the same
  bytes in every set). The set of 100000 is 4 x 300k segments, about 350 MB of Arrow.
- **Composition vocabulary.** `voxstrata-models` (`/datam2/workspaces/voxstrata-models`, Python)
  has a phase catalog (`data/phase_catalog.json`: `blood`, `plasma`, `interstitial_fluid`,
  `lymph`, `bile`, `cell`, `lipid`, `necrotic_material`, `extracellular_matrix`, `scar_matrix`,
  `tubular_fluid`), a property catalog with reference units, and `voxstrata.composition/1`
  (identities and pools with a `phase_key` and a fraction symbol) that the HCC examples write as a
  sidecar. voxstrata itself does not read these: today the modules are Python generators that
  write whole studies.
- **The browser build** (`crates/voxstrata-wasm`) takes the scene and the study as JSON, runs
  lobules and avascular boxes without files, and refuses `voxels`.
- **The viewer** is leaving this repository. The contract package `@voxstrata/contract` carries
  the schemas generated from `crates/contracts` (`crates/contracts/examples/write-schemas.rs`,
  checked by `scripts/contract/build.sh`) and golden stores; the viewer pins it. `voxstrata serve`
  (viewer sources design) will serve directories to the viewer.
- **Examples** (scene formats): gmsh `cells_manufactured`, `cells_toy`, `channel`,
  `lobule_toy`, `tissue_oxygen`; polygons `slide_fields` (APAP 000, 281, 500 mg, with maps
  `zonation`, `cyp2e1`, `necrosis` and the slide frame); lobules `lobules`, `lobules3d`; vessels
  `vessels`; voxels `voxels`, `hcc_tree`; avascular `hcc_browser`, `hcc_browser_exclusive`; and
  `live`, `m2_real_slide`, `m3_real_slide`, whose scenes slideviz writes and are not committed.

## Intent

A voxstrata model today is spread across a scene that mixes geometry and resolution, a study that
mixes the model with the experiment, and Python generators that hold the composition. Adding a
source type means a new `MeshSource` variant and a new path through both engines; a tumor in a
vessel tree is an ellipsoid in the voxel options; a boundary value that the tree generator already
computed (the terminal pressures, the root flows) is typed again by hand into a study; and the same
tissue at two resolutions needs two scenes. The importer separates the layers: sources are imported
once into a common geometry in one reference frame, the model says what the pieces of that geometry
are and how they behave, and a study says what to run and at which resolution. Both engines read
the same model, and a viewer can later show it before anything runs.

## Goals

1. **One geometry store, `geometry/1`**: Zarr v3, independent of resolution, in the reference
   frame (lengths in um), holding typed primitives and the data on them, with the provenance of
   every source. Written by `voxstrata import`.
2. **Importers** for every source the examples use and the ones the user named: Arrow vessel sets
   (both layouts, every column, `build_info.toml`), gmsh, `polygons/1`, 2D raster maps with the
   slide frame, VTK XML (ImageData, UnstructuredGrid, PolyData), PLY surfaces, and the generated
   sources (lobules, boxes, spheres, ellipsoids). The Arrow vessel sets come first.
3. **`model/1`**: the setup file. Sources with their units and transforms, the domain, the regions
   (tissues and selections), the modules applied to the tissues, and the boundary conditions,
   whose values may come from data on the geometry.
4. **`module/1`**: a reusable unit of behaviour (the phases it brings, the fields and their
   transport, a cell model and its links, its parameters with units), composed by reference from
   a model, with parameters a model or a study can override.
5. **`study/2`**: a model, the engine, the resolution, the parameter overrides, the time, the
   outputs, the observations and the solver. The same model runs at 400 um and at 100 um without
   an edit.
6. **Discretizers** that build a voxel grid or a mesh from the geometry and the model at a given
   resolution, reusing the existing meshers, the lobule and vessel geometry, and the voxel
   fractions and graphs.
7. **Every example migrated**, with results equal to those of main before the migration, and
   `scene/1` and `study/1` removed.
8. **A preview stays possible**: the store and the resolved model are what a viewer reads, and
   their schemas go into the contract package.

## Non-goals

- The viewer preview itself (later, in `voxstrata-viewer`).
- New physics, new engines, new meshing algorithms, or any change to `result/4`, `result/5` or
  `voxel-summary/3` beyond the provenance of the model.
- Image analysis (stays in slideviz), tree generation (stays in VascularTrees, Julia) and the
  computation of registrations (slideviz computes them; the importer applies a given transform).
- Legacy VTK (`.vtk`), STL, OBJ, gmsh v2, NIfTI and DICOM in the first version **(call: no example
  needs them; each is one more importer behind the same interface)**.
- Mixing 2D and 3D sources in one model **(call: a 2D model takes 2D sources, a 3D model 3D
  sources; slide stacks are a later source type)**.

## Anti-goals

- No unit guessed: a source without a stated unit, a column without a unit the importer knows,
  or an unknown unit string is refused, naming it.
- No resolution baked into the store: no region, mask or label is evaluated at import.
- No store that drifts silently from its sources: every source is recorded with its sha256, and a
  run refuses (or re-imports, see below) a store whose sources changed.
- No backwards compatibility: no reader of `scene/1` or `study/1` after the migration, no shim, no
  alias for the old tag names.
- No Python needed to run a model: modules are files voxstrata reads.
- No module that knows an organ: liver, portal and central stay names in the data, as today.

## Approaches

**1. A Zarr v3 geometry store (picked by the user).** `voxstrata import` reads every source of a
model and writes `geometry.zarr` in the reference frame. The discretizers read only the store.
One reader per engine, chunked arrays for the big vessel sets, the same Zarr stack as the result
stores (so the viewer reads it with what it has), provenance as in `result/5`. It costs an import
step and a copy of the data.

**2. Adapters without a store (rejected).** `model/1` points at the raw sources and a Rust trait
per format builds the common geometry in memory at every run. No copy, but the common format
exists only in memory, every run parses 350 MB of Arrow again, and a preview would need every
reader again in TypeScript or wasm.

**3. VTK as the common format (rejected).** Polylines with a radius, polydata, ImageData.
ParaView opens it, but it is not chunked, it is poor in a browser, and units, frames and tags are
conventions on top of it, which is what this design is for. ParaView gets an export instead
(`voxstrata import --vtk`).

## The layers

```
sources (raw files, own units and frames)
   │  voxstrata import: importers, units, transforms
   ▼
geometry.zarr  (geometry/1: primitives + data, um, provenance)       ◄── model/1: sources
   │  discretizer(resolution): regions evaluated, modules bound     ◄── model/1: domain, regions,
   ▼                                                                     modules, boundaries
voxel grid or mesh with tissue labels, selections, bound data        ◄── study/2: engine,
   │                                                                      resolution, overrides
   ▼
engines (voxel, finite elements), unchanged in their physics
```

### The reference system

- **Units.** Lengths in um, time in s, concentrations in mM, pressures in Pa, flows in um^3/s,
  volumes in um^3, viscosity in Pa*s, diffusivity in um^2/s, permeability in um^2: the units the
  engines use today. Every source states its length unit (`m`, `mm`, `um`, `nm`, or `px` with
  `um_per_px`), and every quantity the store holds carries a unit attribute in the reference
  units. A small unit table in Rust converts the units the sources use (`mmHg`, `kPa`, `L`, `mL`,
  `L/min`, `mL/min`, `min`, `h`, `M`, `uM`, `mPa*s`, `L/(mmHg*min)`, ...) **(call: a table, not a
  units library; the set is small and closed, and refusing what is not in it is the point)**. The
  Arrow importer reads the unit from the column name suffix (`_mm`, `_mmHg`, `_L`, `_L_per_min`,
  `_L_per_mmHg_min`), as `read.rs` does today for the columns it knows; a column without a
  known suffix is imported as dimensionless only where a table in the importer says it is
  (`ODE_groups`, ids), otherwise refused.
- **Frame.** One Cartesian frame, right-handed, origin and axes as the model states. Each source
  may carry a `transform`, applied after the unit conversion: `{"scale": s, "rotate_deg": [rx,
  ry, rz], "translate_um": [x, y, z]}` (rotations about the fixed x, then y, then z axes) or
  `{"matrix": [[...4 rows of 4...]]}` (affine, row-major). A non-uniform scale or a shear of a
  source with radii (vessel graphs) or analytic shapes is refused **(call: a radius has no meaning
  under it)**. Radii, lengths and volumes of data scale with the uniform scale. A 2D source in a
  2D model takes the 2D forms (`rotate_deg` a single angle, `matrix` 3 x 3).
- **The slide frame** of `scene/1` stays as it is: a 2D source made from a slide names the slide
  (`slide: {name, um_per_px}`), its pixel frame scaled by `um_per_px` is the model frame, and the
  run copies it to `result/4` as today.

### The geometry store, `geometry/1`

A Zarr v3 group, written deterministically (same sources, same bytes), with the codecs of the
result stores (zstd level 3, sharded where an array is large) **(call)**.

```
geometry.zarr/
  zarr.json            attributes.voxstrata: format "geometry/1", dimension, frame
                       {length: "um"}, bounds_um, sources [{id, kind, files [{path, bytes,
                       sha256}], units, transform}], data catalogue, provenance (voxstrata
                       version, commit, time)
  graphs/<id>/         a vessel graph: nodes/position [N, 3] f64, edges/nodes [E, 2] u32,
                       edges/radius_um [E] f64, edges/<column> and nodes/<column> data;
                       attributes: tree id, inflow flag, roots, labels
  points/<id>/         a point set (the terminals of T.arrow): position [N, 3], <column> data,
                       attributes: labels (per tree affiliation)
  surfaces/<id>/       a closed or open triangle surface: vertices [N, d], triangles [F, 3],
                       faces/<label> masks or face/<column> data
  polygons/<id>/       2D areas with holes and tagged edges, as polygons/1 holds them
  meshes/<id>/         an unstructured mesh already discretized (gmsh, VTU): points, cells by
                       type, cell tags (physical groups), point and cell data
  rasters/<id>/        a 2D or 3D image: the array, attributes origin_um, spacing_um (per axis),
                       units, no_value
  shapes/<id>          an analytic shape in the attributes only: box, sphere, ellipsoid
                       (centre, semiaxes, rotation), cylinder, capsule, or a generated family
                       (lobules: the LobuleSpec parameters)
  params/<id>          scalars with units from a source's metadata (build_info.toml liver
                       parameters, scaling factors), attributes only
```

- Data arrays are named `<primitive>/<element>/<name>` and carry `units` and `shape` (scalar,
  vector `[.., 3]`, tensor `[.., 3, 3]`). Data is addressed in a model as
  `"<source>.<primitive>.<name>"`, for example `trees.A.nodes.pressure` **(call: the exact path
  grammar is the builder's, one grammar for every primitive)**.
- **Lobules stay analytic** **(call)**: the store holds the `LobuleSpec` parameters, and the
  discretizer calls `lobules::Lobules` / `Lobules3d` as now, so the hexagons and the veins remain
  exact at any resolution. The same holds for boxes and ellipsoids.
- **gmsh and VTU meshes** are already discretized. A finite element study runs on them as they
  are (with `refinements`), a voxel study samples their cell tags and data at the voxel centres.
  A study that asks a mesh source for an element size is refused **(call: no remeshing of an
  imported mesh in the first version)**.
- The store is an artefact, not an input a person edits. Its default place is
  `<model dir>/<model file stem>.geometry.zarr` **(call)**.

### The importers

One Rust module per source kind in a new crate **`geometry`** **(call)**, behind one trait (read
the source, convert units and frame, write primitives and data, record the provenance). The crate
also holds the in-memory `Geometry` the store serializes, so the browser build can import the
generated sources in memory without files.

| Source kind | Files | Writes |
| --- | --- | --- |
| `vessels` | a vessel set directory: `graphs/{A,P,V,B,T}.arrow` or the same files flat, and `build_info.toml` beside the Arrow files if present (an Arrow file in both places refused as ambiguous) | one graph per tree, the terminals as a point set, every column as data with its unit, `liver_parameters` and the per-tree `scaling` of `build_info.toml` as `params`, the recorded sha256 of every file checked against the files (a mismatch refused, naming the file) |
| `gmsh` | `.msh` v4 | a mesh with its physical groups as labels |
| `polygons` | `polygons/1` GeoJSON | polygons with area and edge tags |
| `raster` | a 2D Zarr v3 array (the slideviz maps) or a VTK ImageData (`.vti`) | a raster with its origin, spacing and units; every point or cell array of a `.vti` one raster |
| `vtk` | VTK XML UnstructuredGrid (`.vtu`) or PolyData (`.vtp`), raw, base64 or zlib, appended or inline | a mesh, or a surface when every cell is a triangle |
| `ply` | ASCII or binary little-endian PLY | a surface; vertex properties other than the position as data |
| `shape` | none: parameters in the model | an analytic shape |
| `lobules` | none: `LobuleSpec` in the model | the lobule parameters (2D or 3D) |

- The VTK XML reader is our own, for these three types and their encodings **(call: no VTK C++
  dependency for the native and the wasm build)**.
- The `vessels` importer keeps what `VesselTrees::load` does today (columns padded with nulls,
  coordinate snapping, the capsule radius from the volume where no radius is given) and moves it
  behind the trait; `VesselTrees` is then built from the store, not from the files.
- **The scaled columns are the simulation's** (the user's decision, 2026-12-17). Each tree file
  of the newest sets carries the generator's columns (`radius_mm`, `conductances_L_per_mmHg_min`,
  `volumes_L`, `flows_L_per_min`) and the versions scaled to the 1.5 L hull and the liver
  parameters (`radius_scaled_mm`, `conductances_scaled_L_per_mmHg_min`, `volumes_scaled_L`,
  `flows_scaled_L_per_min`; per-tree factors in `build_info.toml`). The importer stores both, and
  the lumen radius, the volumes and the conductances of the trees default to the scaled set where
  a file carries it; a source may choose `"columns": "generator"` to take the unscaled set. The
  choice is per source and applies to the radius, the volumes and the conductances together, never
  mixed. The migrated examples keep today's results because PR 2's converter writes
  `"columns": "generator"` for every migrated vessel set, while new models default to the scaled set.

### `model/1`

```json
{
  "version": "model/1",
  "id": "cube_quad_1000_tumor",
  "dimension": 3,
  "sources": [
    {"id": "trees", "kind": "vessels", "path": "/data/.../Cube_quad_1000",
     "units": {"length": "mm"}},
    {"id": "hull", "kind": "ply", "path": "/data/.../Cube_quad_100000/cube_1.5L.ply",
     "units": {"length": "mm"}},
    {"id": "tumor", "kind": "shape",
     "shape": {"ellipsoid": {"centre_um": [57000, 57000, 57000],
                             "semiaxes_um": [10000, 8000, 6000]}}}
  ],
  "domain": {"inside": "hull"},
  "tissues": [
    {"id": "lumen", "rule": {"lumen": "trees", "trees": ["A", "P", "V"]}},
    {"id": "tumor", "rule": {"inside": "tumor"}},
    {"id": "liver", "rule": "rest"}
  ],
  "selections": [
    {"id": "A_root", "rule": {"roots": "trees", "trees": ["A"]}},
    {"id": "periportal", "rule": {"all": [{"region": "liver"},
                                          {"near": "trees", "trees": ["P"], "within_um": 500}]}}
  ],
  "modules": [
    {"use": "modules/perfusion_trees.module.json", "tissues": ["lumen", "liver", "tumor"]},
    {"use": "modules/gadoxetate_hepatocyte.module.json", "tissues": ["liver"]},
    {"use": "modules/hcc_lenvatinib.module.json", "tissues": ["tumor"],
     "parameters": {"k_kill": {"value": 0.2, "unit": "1/d"}}}
  ],
  "boundaries": [
    {"on": "A_root", "pressure": {"data": "trees.params.pressures.root.A"}},
    {"on": "A_root", "field": "ged", "dirichlet": {"parameter": "ged_inflow"}}
  ],
  "parameters": {"ged_inflow": {"value": 0.5, "unit": "mM"}}
}
```

- **Sources**: `id`, `kind`, `path` (relative to the model file), `units`, optional `transform`,
  and the kind's own keys.
- **Domain**: a rule (below) or a box `bounds_um`; what the tissue fills. For `vessels` it replaces
  `bounds_um` of `scene/1`; terminals outside it are refused or clipped (`clip`), as now.
- **Tissues**: an ordered list; each point of the domain belongs to the first tissue whose rule
  holds, and `"rest"` takes what is left. Tissues partition the domain, so every point has one
  material set **(call: exclusive by order, so overlaps are resolved where they are written)**.
  A point no tissue takes is an error naming a point.
- **Selections**: named rules that may overlap: the boundaries, the terminals and roots, the
  observation regions of a study. A selection of a face (a wall, a terminal bead, a box side) and
  of a volume (a region to observe) share the grammar; the discretizer turns each into the face
  tags of a mesh or the voxel sets of a grid.
- **Rules** (evaluated at discretization, never at import):
  - labels of a source: `{"label": "<source>.<tag>"}` (physical groups, polygon tags, tree ids,
    the six sides of a box `x_min` ...);
  - geometric: `inside` (a closed surface, a shape, polygons), `lumen` (the capsule union of a
    graph, with `trees` and `radius_cutoff_um`), `near` (within a distance of a graph, a surface or
    a point set), `roots`, `terminals` (with `bead_um`), `box`;
  - data: `{"data": "<path>", "above": x}`, `below`, `between` (a raster or mesh data sampled at
    the point);
  - composition: `all`, `any`, `minus`, `not`, `{"region": "<tissue or selection id>"}`.
  A rule may not refer to itself through `region` (checked, naming the cycle).
- **Modules**: `use` (a `module/1` file), the `tissues` it applies to, `parameters` overrides.
  Two modules that define one field or link one species twice in one tissue are refused, naming
  both.
- **Boundaries**: `on` a selection, and either a field condition (`dirichlet`, `flux`) or a flow
  condition (`pressure`, `inflow`), the value a number with unit, a `parameter`, a `data` path
  (a scalar, or data on the selection's own elements: a terminal's own pressure), or a table over
  data as the coefficients of `study/1`. A selection evaluates to its elements (faces or voxels)
  and, for selections made from points or nodes (`terminals`, `roots`), the source element each
  belongs to, so a per-terminal value reaches the bead, the well or the face of that terminal.
  Beads and wells keep today's rules where they overlap (a voxel held by two beads is decided as
  `voxel/src` decides it now) **(call: the evaluator returns elements with an optional source
  index, not a bare mask)**. Pressure boundaries may be per tree (a scalar) or per node or
  terminal (data); `study/1` could only do the first.
- **Parameters**: named values with units, the ones the modules and boundaries refer to; a study
  overrides them.

The existing vessel options map as follows: `radius_cutoff_um` and `terminals` (beads or points,
beads or trees) become rules and selections (`lumen` with a cutoff, `terminals` with a bead);
`bead_um`, `terminal_ball_um` and `carve_lumen` stay with the module of the trees' transport,
since they decide how the trees exchange with the tissue, not what the geometry is **(call)**.

### `module/1`

```json
{
  "version": "module/1",
  "id": "gadoxetate_hepatocyte",
  "description": "Gadoxetate uptake and biliary excretion by hepatocytes.",
  "phases": [
    {"id": "blood", "phase_key": "blood", "fraction": {"parameter": "porosity"}},
    {"id": "cells", "phase_key": "cell"},
    {"id": "bile", "phase_key": "bile", "fraction": {"parameter": "bile_fraction"}}
  ],
  "fields": [
    {"id": "ged", "phase": "blood", "diffusion": {"parameter": "D_ged"}, "advection": true}
  ],
  "cells": {
    "model": "gadoxetate_hepatocyte.xml",
    "time_unit_s": 60.0,
    "species": [{"species": "ged_ext", "field": "ged"}],
    "volumes": {"blood": "Vext", "cells": "Vli", "bile": "Vbi"}
  },
  "parameters": {
    "porosity": {"value": 0.15, "unit": "1"},
    "D_ged": {"value": 300.0, "unit": "um^2/s"},
    "bile_fraction": {"value": 0.02, "unit": "1"}
  }
}
```

- A module brings **phases** (keyed by the phase catalog), **fields** in those phases with their
  transport (diffusion, decay, source, advection), optionally the **perfusion** (viscosity, the
  permeability as a scalar or a tensor, for example along the gradient of a map), the **trees'
  transport** (the trees mode, wells, terminal conductances), a **cell model** (the SBML file, its
  species links, volumes and parameter bindings, as `study/1` `cells` today), and **identities and
  initial fractions** (what `voxel.initial_states` and `composition/1` hold today).
- Values may be numbers with units, parameters, or tables over data (the coefficients of
  `study/1`, generalized from maps to any data path).
- **Phases in a tissue.** The phases of a tissue are the union of the phases of the modules
  applied to it; a phase id declared by two modules must have one `phase_key`, and at most one of
  them sets its fraction (both setting it is refused, naming both modules). Fractions are shares
  of the tissue's volume after the lumen is carved (the lumen is geometry, from the `lumen` rule
  and `Fractions::new`, never a module's fraction); exactly one phase of a tissue leaves its
  fraction out and takes the rest (the cells, as `1 - phi - beta` today), and the given fractions
  must sum to at most 1 at every point **(call: this is the voxel engine's accounting today,
  written down)**.
- **The phase catalog** moves into `crates/contracts` as a closed vocabulary of `phase_key` (an
  unknown key is refused), published in the contract package as JSON with its catalog version.
  Step 1 copies the catalog of `voxstrata-models` as it is; `voxstrata-models` reads it from the
  contract package in step 6 and drops its own copy, so no step before 6 waits on that
  repository **(call: the contract owner defines the vocabulary)**.
- The model's **resolution**: voxstrata resolves the model (modules loaded, overrides applied,
  units converted, rules checked against the store) and writes `model.resolved.json` beside the
  results, recorded in the run's provenance **(call)**. The preview reads the same resolved model.

### `study/2`

```json
{
  "version": "study/2",
  "model": "cube_quad_1000_tumor.model.json",
  "engine": "voxel",
  "resolution": {"voxel_um": 400.0},
  "parameters": {"ged_inflow": {"value": 0.25, "unit": "mM"}},
  "time": {"end": 300.0, "dt": 0.25, "outputs": [0, 60, 300]},
  "observe": {"regions": ["periportal", "tumor"], "mri": {...}},
  "voxel": {"device": "auto", "curve_dt": 1.0}
}
```

- `engine` is stated, not inferred from the scene (`runs_on_voxels` goes away); `--engine` still
  overrides it.
- `resolution`: `voxel_um` for the voxel engine; for the finite elements the size field of the
  mesher (`wall_um`, `interior_um`, `bead_um` for vessels; `min_um`, `max_um`, `dist_min_um`,
  `dist_max_um`, `walls` for polygons; the lobule sizes), and `refinements`.
- `observe.regions` names selections (or tissues) of the model instead of boxes. The voxel engine
  today keeps the boxes of `voxel.regions` in constant memory; arbitrary selections become voxel
  masks, which the observation has to take **(left to the builder: the representation of the
  masks on CUDA, with boxes kept as a fast case if it pays)**.
- Everything of `study/1` that is the experiment or the numerics stays, with its keys and
  meaning unchanged: `time`, `solver`, `result.raster`, the voxel engine's options (`device`,
  `mri`, `ct`, `images`, `fluxes`, `neighborhoods`, `exclusive`, `curve_dt`, ...). Only
  `voxel.regions` (to `observe.regions`) and `voxel.initial_states` (to shapes, tissues and the
  initial fractions of a module) leave it.

### Discretization

- The **voxel grid** of a 3D model is the smallest whole-voxel box that covers the domain's
  bounding box, anchored at its lower corner **(call: `scene/1` requires the box to be a whole
  number of voxels and never rounds; with the resolution in the study, the grid has to adapt to
  any `voxel_um`)**. Voxels whose centre lies outside the domain hold no tissue. The tissues and
  the volume selections are evaluated at the voxel centres; the lumen keeps its sampled fractions
  (`Fractions::new`) as now.
- The **finite element mesh** comes from the existing meshers: polygons and lobules through
  `mesher::generate`, 3D lobules and vessels through `mesher::generate_volume` with the vessel
  `VolumeDomain`, gmsh and VTU meshes as imported. The tissues become the volume (area) tags and
  the face selections the face (edge) tags, under the model's names. Where a rule cannot be a face
  tag of the generated mesh (a data threshold on a face), it is refused, naming the selection.
- `mesh::mesh_serial` and `contracts::MeshSource` are replaced by a dispatch on the store's
  primitives; the engines take the discretized geometry and the resolved model.

### The browser build

The wasm request takes the model, the study and the modules as JSON. Generated sources (lobules,
boxes, shapes) are imported in memory into a `Geometry` with no store; sources with files keep
needing a pre-generated mesh, as `gmsh`, `polygons` and `vessels` do today. The lobule and HCC
demos move to `model/1` with the other examples.

### `voxstrata import` and `voxstrata run`

- `voxstrata import <model.json> [--out <dir>] [--check] [--vtk <dir>]`: imports every source,
  writes the store, prints what it imported (primitives, counts, units, bounds) and the time per
  source. `--check` validates the model and the sources without writing. `--vtk` also writes the
  primitives for ParaView.
- `voxstrata run <study.json>` imports the model when its store is missing or a source's sha256
  differs from the store's record **(call: one command runs an example; the hash check is cheap
  next to a run, about 1 s per GB)**.
- `voxstrata mesh` takes a study (it needs the resolution) and writes the mesh as now.

## The contract and the viewer

- `geometry/1`, `model/1`, `module/1` and `study/2` are new versioned formats in
  `crates/contracts`, with schemas generated into `schemas/` by `write-schemas.rs` and checked by
  `scripts/contract/build.sh`; `scene/1` and `study/1` and their schemas are removed at the end of
  the migration. A golden geometry store (from `Cube_quad_10`) joins the golden stores of the
  contract package, so the viewer's preview can test its reader against it later.
- The viewer repository pins the contract; it needs no change for this work. Its separation and
  this work meet only in `crates/contracts`, `schemas/` and the contract package; the PRs of each
  rebase on the other there.
- slideviz writes `scene/1` today (`live`, `m2_real_slide`, `m3_real_slide` and the source of
  `slide_fields`). It writes a `model/1` skeleton instead (the gmsh or polygons source, the maps as
  rasters, the slide frame, tissues and selections for its tags). That change is in the slideviz
  repository and lands with the removal of `scene/1` **(call)**.
- `voxstrata-models` emits `module/1` files and models instead of whole studies.

## Testing

- **Importers**: unit tests per importer on small fixtures (`Cube_quad_10` copied into
  `testdata/vessels/Cube_quad_10`, 120 KB of Arrow, with its `build_info.toml`, PLY and VTK files;
  the flat layout tested by a fixture of its own), the units and transforms checked against hand
  values, every refusal (unknown unit, missing unit, hash mismatch, non-uniform scale of a graph)
  tested with its message. The fixture takes `graphs/` (with its `build_info.toml`),
  `pressure.vtu` and `pressure_volume.vti` of `Cube_quad_10` and the hull `cube_1.5L.ply` of
  `Cube_quad_100000`, whose sha256 the fixture's `build_info.toml` records.
- **Round trip**: a store written, read back, written again is byte-identical; the vessel set of
  the store gives the same `VesselTrees` as `VesselTrees::load` gave before.
- **Equivalence**: every migrated example gives on its new model the mesh or grid of main before
  the migration, bit for bit, and its `summary.json` and result store within the tolerance of the
  current golden checks. The converter writes each old box (`bounds_um`) as the model's
  `domain` box, so the new grid rule gives the old grid exactly; terminal clipping, coordinate
  snapping and `carve_lumen` keep their behaviour; a seed of `voxel.initial_states` becomes a
  shape source, a tissue and its initial fraction. Meshes are compared by their coordinates and
  connectivity, with the tags compared through the converter's map from the old tag names to the
  new ones. A difference is a bug of the migration, not a tolerance to widen. The migration is done by a one-off converter (`scene/1` + `study/1` to
  `model/1` + modules + `study/2`), kept until every open branch has crossed it, as the rename's
  script was **(call)**.
- **Scale**: `Cube_quad_100000` imports and voxelizes at 400 um on the workstation; the import
  time and the peak memory are recorded in `docs/results/`.
- **Resolution**: one model run at two `voxel_um`, its totals converging as the existing
  convergence checks of the voxel engine expect.

## The order of the work

Each step is a PR that leaves main green; `scene/1` and `study/1` live beside the new formats until
the last step **(call: a migration of 16 example directories and two engines in one PR is too
large to review; the anti-goal on shims holds for the end state)**.

1. **Contracts and the vessel importer.** `geometry/1`, `model/1`, `module/1`, `study/2` types and
   schemas; the `geometry` crate with the in-memory `Geometry`, the store writer and reader, the
   unit table, transforms; the `vessels` importer (both layouts, all columns, `build_info.toml`,
   hash check); `voxstrata import`; the `Cube_quad_10` fixture and golden store. `Cube_quad_*`
   10 to 100000 import.
2. **Rules and the voxel discretizer.** Tissues, selections and the rule evaluator; the voxel
   grid, fractions and graphs from the store; modules for the voxel studies; `study/2` on the
   voxel engine. `testdata/studies/voxels` and `hcc_tree` migrated, equal to main; a Cube_quad
   model runs.
3. **Vessels and boxes on the finite elements.** The vessel mesher and `avascular` from the store;
   `testdata/studies/vessels`, `hcc_browser`, `hcc_browser_exclusive` migrated.
4. **2D and lobules.** gmsh, polygons, rasters (maps) with the slide frame, lobules 2D and 3D; the
   gmsh, `slide_fields`, `lobules`, `lobules3d`, `live` examples migrated; the browser build.
5. **VTK, PLY and shapes.** The VTK XML and PLY importers, analytic shapes, `inside` a surface;
   a new example: the Cube_quad trees inside the hull with a tumor ellipsoid, the tissue with the
   gadoxetate module and the tumor with the HCC module, run at two resolutions.
6. **Removal.** `scene/1`, `study/1`, `MeshSource`, `runs_on_voxels` and the converter go; the
   docs (`contracts.md`, `examples.md`, `architecture.md`, `usage.md`) describe the new formats;
   the contract package is released; slideviz and `voxstrata-models` move to the new formats.

## Success

- `voxstrata import` reads every `Cube_quad_*` set as it lies in `/data/koeniglab/vascular_trees/
  julia/`, and a model of it runs on the voxel engine at two resolutions without an edit.
- Every example of `testdata/studies` runs from `model/1` and `study/2` with the results of main.
- A tumor in a vessel tree is a source and a tissue in a model, with its own module, not an option
  of the voxel engine.
- `git grep -w 'scene/1\|study/1'` outside `docs/superpowers` and the recorded results finds
  nothing.

## Left to the builder

- The exact grammar of data paths and rules, and the names of the keys not fixed above.
- The representation of observation masks on CUDA.
- The chunk sizes and the sharding of the store's arrays. The store uses the `zarrs` stack of
  `crates/voxel/src/store` (Zarr v3, sharding, zstd); step 1 starts by checking that its output is
  byte-identical across runs, which the round-trip test needs.
- How the importer trait is split between reading and writing, and how much of `vessels`,
  `lobules` and `maps` moves into `geometry` and how much stays and is fed from it.
