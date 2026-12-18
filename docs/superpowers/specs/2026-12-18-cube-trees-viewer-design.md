# The cube trees in the viewer: design

Date: 2026-12-18. The user asked for the five `Cube_quad` vessel trees of the Julia tree generator
as examples in the viewer, easy to open, both locally and on the viewer's published site, with the
shapes of the trees and the data the generator computed on them. Items marked **(call)** are
Claude's calls, open to correction.

## Where this starts

- `voxstrata import` (PR #147, merged 2026-12-18) reads a vessel set of the generator into a
  `geometry/1` store: per tree (A, P, V, B) a graph of nodes in um and edges with their lumen
  radius, the generator's numeric columns as data of the edges and of the nodes in reference units,
  the terminals of `T.arrow` as a point set with their data, and the build record's parameters
  (among them the hull corners `hull.lo.*` and `hull.hi.*`). `docs/contracts.md#geometry1`.
- The five sets are under `/data/koeniglab/vascular_trees/julia/Cube_quad_<n>`, n = 10, 100, 1000,
  10000, 100000 terminals per tree (2.8 MB to 1 GB of input; `Cube_quad_100000` has its files flat).
  Their stores are 130 kB, 225 kB, 1.1 MB, 10.3 MB and 102 MB, with 84, 804, 8,004, 80,004 and
  800,004 edges over the four trees
  (`docs/results/2026-12-importer/import-cube-quad.md`). `Cube_quad_10` is in
  `testdata/vessels/`, and the golden store `geometry-cube-quad` of `@voxstrata/contract` is its
  import.
- The edge data of a cube store: `radius`, `radius_scaled`, `length`, `flows`, `flows_scaled`,
  `pressure_drops`, `pressure_flows`, `conductances`, `conductances_scaled`, `volumes`,
  `volumes_scaled`, `volumes_generator_scaled`, `ODE_groups`; the node data `pressures` and
  `target_pressures`; the terminals' data `pressure`, `flow`, `pressure_flow`.
- The viewer (`matthiaskoenig/voxstrata-viewer`, v0.1.0, pinning `@voxstrata/contract` 0.2.0)
  opens `result/4` and `result/5` stores only (`src/source/open.ts`), by `?result=<url>`, a local
  folder, or the listing of `voxstrata serve` (`?store=`). Every view assumes output times and a
  mesh or a voxel grid. It draws vessels as tubes coloured by tree (`src/gpu3d/tubes.ts`, the mesh
  path) and, on the voxel path, as tubes or lines coloured per segment by a scalar
  (`voxel/gpu/vessel-pass.ts`, `pieceColours`, today the lumen concentration). Its one colour bar
  is `src/ui/ColorLegend.vue`. It draws no points and no box outline.
- `voxstrata serve` (`serve-1`) lists the directories holding `result.zarr/zarr.json` only.
- The viewer's one vessel example, `vessels-ged`, is a `result/4` store made once by
  `scripts/examples/vessels_ged.sh`, published as the asset of a prerelease
  `example-vessels-ged-<sha>` of voxstrata and pinned in the viewer's `showcase.lock.json`.
- The canary of voxstrata's CI (the viewer's main against each change) fails since PR #147: the
  viewer's `test/contract.test.ts` opens every golden case of the contract as a result store, and
  `geometry-cube-quad` is none.

## Intent

The trees are what the importer reads and what the engines will compute on from PR 2 on. Seeing
them, and the numbers the generator put on them, is the check a user makes before trusting a
simulation on them, and the published examples show what the generator and the importer produce.
This is the "viewer preview" deferred in the importer design, for vessel graphs.

## Goals

1. **The viewer opens a `geometry/1` store** by the same means as a result store: a URL, a local
   folder, and the listing of `voxstrata serve`.
2. **It draws the vessel graphs in 3D** as tubes (radius from `radius_um`) or as lines, coloured
   by tree or by one quantity of the edges, with a colour bar (linear or log, the colour map and
   the range as for fields), each tree shown or hidden.
3. **It draws the terminals as dots**, coloured by tree or by one of the terminals' own quantities
   (`pressure`, `flow`, `pressure_flow` in a cube store) with a colour bar of their own, and can
   hide them. The names of the edge, node and terminal data differ (`flows`, `pressures`,
   `flow`), so the terminals have their own choice rather than following the edges' **(call)**.
4. **It outlines the hull**, the box of `hull.lo.*` and `hull.hi.*` of the source's parameters,
   else `bounds_um`.
5. **`voxstrata serve` lists geometry stores** beside the result stores, so `voxstrata import`
   followed by `voxstrata serve <dir>` gives a list in the viewer in which one click opens a tree.
6. **The viewer's site has a page of the five cube trees** with a choice of the set, the stores
   pinned like `vessels-ged`.
7. **The canary passes again.**

## Non-goals

- Polygons and rasters of a `geometry/1` store (the slide importer's). A store without graphs
  opens and says that it holds no vessel graphs and that its polygons and rasters are not shown.
- The liver trees (`Liver_<n>`) and other generators' sets. The page and the script take the five
  cube sets; another set is another entry, not new code.
- Editing a model, choosing sources, the importer in the browser.
- Simulation results on the trees (PR 2 and later).

## Anti-goals

- A viewer that reads the generator's Arrow files. It would repeat the importer and tie the
  viewer to one generator; the viewer reads `geometry/1` and nothing else of the import.
- A fake `result/4` around a tree (a mesh and times that do not exist).
- The 100000 set unusable: it must open and orbit on the hardware the viewer's other examples
  need, or the page is not done.
- A voxstrata build, test or docs page that needs the viewer (the split's rule stands).

## Approaches

1. **The viewer reads `geometry/1`** (chosen, the only one that fits): a third kind of source
   beside the mesh and the voxel source, drawn by its own view.
2. **A `result/4` wrapper per tree**: needs a mesh and fields; rejected.
3. **The viewer reads the vessel sets directly**: duplicates the importer; rejected.

For the site: the stores made once by a script and published as a prerelease asset (chosen, as
`vessels-ged`), against building them in the release workflow, which cannot reach the sets on
`/data` (only `Cube_quad_10` is in the repository).

## The design

### voxstrata

- **`serve-1` lists geometry stores.** A directory below `<dir>` named `<name>.geometry.zarr` (the
  name `voxstrata import` writes by default) or `geometry.zarr`, whose `zarr.json` has
  `voxstrata.format` `geometry/1`, is a store entry with `format` `geometry/1`, `times` 0,
  `written` 0 and `state` `done`. Its `path` and `href` name the store directory itself, not a
  `result.zarr` in it; the routes take the files of a geometry store under that `href` with the
  same headers (every file `immutable` under the generation's prefix, since a geometry store is
  never rewritten in place; a new import is a new inode, so a new generation). `GET /api` lists
  `geometry/1` among its `formats`. Entries of result stores do not change **(call: additive,
  `serve-1` keeps its name; a viewer of today shows the new entries by their raw format and cannot
  open them)**. A geometry store inside a `result.zarr` is not listed.
- **`scripts/examples/cube_trees.sh <out dir>`**, after `vessels_ged.sh`: builds the release
  `voxstrata`, writes the model of each set (`testdata/models/cube_quad_10.model.json` with the id
  `cube_quad_<n>` (a `model/1` id takes no hyphen) and the path of the set), imports the five
  sets from `CUBE_TREES=/data/koeniglab/vascular_trees/julia` (read only) into
  `<out>/cube-quad-<n>/geometry.zarr`, checks each store (the format, the four graphs, the edge
  counts of the table above, the provenance naming the clean commit), packs each as
  `cube-quad-<n>-<short sha>.geometry.zarr.tar` (the same bytes for the same store, as
  `vessels_ged.sh` packs), and prints the release command for a maintainer and the five entries of
  the viewer's `showcase.lock.json`. `<out>` is at once the directory a local user serves:
  `voxstrata serve <out>` lists the five trees.
- **The release** is a prerelease `example-cube-trees-<short sha>` with the five tars as assets
  under the data licence of the showcase stores (`LICENSE-DATA`, CC BY-SA 4.0), the stores as the
  importer writes them, with the absolute paths of their files (the user's decision). It is cut
  by the user from the script's printed command.
- **The package**: `@voxstrata/contract` already ships `geometry-1.schema.json`, its types and the
  golden `geometry-cube-quad`; the `serve-1` schema gains the geometry entry. The viewer needs a
  voxstrata release carrying both: the next prerelease (`0.3.0-rc.1`) **(call: minor, a new
  format listed)**, cut by the user.
- **Docs**: `docs/usage.md` (import, then serve, then open), `docs/contracts.md#serve-1`, a page
  under `docs/results/` is not needed (no new measurement); `docs/development.md` names the script
  beside `vessels_ged.sh`.

### The viewer

- **A geometry source** (`kind: 'geometry'`, `src/source/geometry.ts`): `openResult` (renamed or
  kept, the builder's choice) dispatches on `voxstrata.format` `geometry/1` of the root. It reads
  the root attributes and, per graph, `nodes/position`, `edges/nodes`, `edges/radius_um`, and the
  names, units and (on demand, when chosen) the values of the edge and node data, and per point set
  `position` and the names of its data. It holds no times. It yields the graphs as the viewer's
  `Vessels` (start and end of each edge from its nodes, radius, tree index, tree names) and, per
  quantity, one value per edge. A node quantity is shown per edge as the mean of its two nodes,
  labelled as such **(call)**. `radius_um` is offered as the quantity "radius" (um); the data
  `radius`, `radius_scaled` are offered by their names too.
- **A geometry view** (`GeometryView`), picked in `App.vue` for a geometry source in place of
  `ResultViewer`, which assumes times. 3D only (a `dimension` 2 store with graphs is drawn in the
  plane z = 0). Orbit camera framed on the hull. Controls: the style (tubes, lines, off), the
  colouring (tree, or a quantity from a list of the edge data, the node data as edge means and the
  radius), the trees shown, the terminals shown, the hull outline shown. The colour bar is
  `ColorLegend` with the colour maps, log or linear, and the range modes that make sense without
  times (automatic over the shown trees, fixed). Edges with a value that is not finite, or not
  positive on a log scale, take the tree colour (as `pieceColours` does).
- **Drawing**: per-edge colours on the tube and line passes (the voxel path's `pieceColours` and
  colour buffer show how; the builder picks which pass to extend or share, without duplicating a
  tube implementation). The terminals: a new point pass (screen-space dots of a fixed pixel size,
  depth tested). The hull: the 12 edges through `src/gpu3d/lines3d.ts`.
- **Scale**: the 100000 set (800,004 edges, 400,004 terminals) opens and orbits at 30 frames per
  second or more on the integrated GPU of the workstation the viewer's perf tests and 3D benchmark
  run on (Alder Lake); a one-off measurement recorded in the viewer's results, not a gated test,
  since the e2e runs on SwiftShader without a GPU **(call)**. Above a segment budget (a new
  parameter `?segments=`; `?budget=` is the voxel atlas size and keeps that meaning; the builder
  sets the default by measurement) the view starts in lines, and tubes are offered with a note of
  the cost **(call)**. Level of detail or culling only if lines alone miss the frame rate.
  Loading reads the edge and node arrays of the chosen quantity only, not all data at open.
- **URL parameters**: `?result=<url>` opens a geometry store as well (one way to open any store the
  viewer reads) **(call)**; new view parameters for the quantity (`?colour=<name>|tree`), the
  terminals (`?terminals=0|1|<name>`: off, by tree, or by a quantity of theirs) and the hull
  (`?hull=0|1`); `vstyle`, `trees` and `cam` keep their meaning. The custom element takes the
  same as attributes.
- **Units shown** (the user's decision): the viewer converts for display only, by a table per
  dimension in the viewer: pressure in mmHg, flow in mL/min, volume in mL, length in mm, radius in
  um, conductance in mL/(min*mmHg); a dimension the table lacks is shown in the store's unit. The
  store and the reader keep the reference units; the colour bar and the quantity list name the
  shown unit.
- **The server listing**: `ServerStores.vue` names `geometry/1` "vessel trees" (or "geometry"),
  opens it through the same open path, and shows no output times for it.
- **The page**: `docs/showcase/trees/index.html`, "Cube trees", with a choice of the set (10 to
  100000, the 1000 set first **(call: small to load, already a tree to look at)**), coloured by
  tree with the terminals and the hull. The lock pins five entries `{page: "trees", name:
  "cube-quad-<n>", url, sha256, format: "geometry/1"}`; `scripts/showcase.mjs` accepts
  `geometry/1` and unpacks to `<page>/<name>/geometry.zarr`; `scripts/bundle.sh` gets a `trees`
  case taking several named stores (as the `voxel` case does) checked as `geometry/1`; the docs
  workflow bundles the page; `docs/index.md` and the nav link it; the e2e site test covers it
  with the golden `geometry-cube-quad` in place of the pinned stores.
- **The contract**: the viewer pins the voxstrata prerelease of the section above. Its
  `test/contract.test.ts` opens each golden case with the reader of its format: result cases as
  today, `geometry/1` cases with the geometry reader; `FORMATS_READ` gains `geometry/1` and the
  equality check covers the result and geometry formats. `test/golden.ts` gains
  `geometry-cube-quad` (and skips `geometry-slide-field`, a store without graphs, or opens it to
  check the "no vessel graphs" note) **(call)**.
- **Docs of the viewer**: the README's list of what it opens, `docs/serve.md`, the page.

## The order of the work

0. **Viewer PR, the canary** (the user's decision: first, on its own): `test/contract.test.ts`
   opens only the golden cases with a `result/` format, so voxstrata's canary is green again.
1. **voxstrata PR**: `serve-1` lists geometry stores (with the schema, tests of the listing and of
   the routes for a geometry store, docs); `scripts/examples/cube_trees.sh`, run once, its stores
   kept under `/datam2` for the viewer's work; docs. Merged by the user's go.
2. **The prerelease** `v0.3.0-rc.1` (the contract with the `serve-1` change) and the prerelease
   `example-cube-trees-<sha>` (the five stores): both cut by the user.
3. **Viewer PR**: the geometry source, the view, the drawing, the listing, the page, the pins, the
   contract test. Until the prerelease exists it is built and tested against the packages of the
   voxstrata PR (`npm install --no-save`, as the canary does), and against the stores of step 1
   served locally.

## Testing

- voxstrata: unit tests of the listing (a geometry store listed, one inside a result store not,
  a directory without the format not, a mixed tree of result and geometry stores), the routes (a
  file of a geometry store served with its headers, 410 on a stale generation), the schema; the
  script's checks; `scripts/check.sh`.
- Viewer: unit tests of the source on the golden `geometry-cube-quad` (counts, the edges' ends
  equal the node positions, radius, the tree names, the data names and units, a node quantity as
  edge means, a store with another format refused naming it); of the colouring (tree, a quantity,
  log with non-positive values); of the bundle and showcase scripts with `geometry/1`; the e2e of
  the page (opens, draws, changes the set and the quantity, the colour bar shows the unit) and of
  the listing against `voxstrata serve` on a directory holding the golden geometry store; a
  measured check of the 100000 set (open time, frame time) recorded in the viewer's results.
- By hand, the user's way: `scripts/examples/cube_trees.sh <out>`, `voxstrata serve <out>`, the
  printed address, each of the five trees opened and coloured by flow; the site's page after the
  pins.

## Success

The five trees open from the viewer's published page and from a local `voxstrata serve` in one
click each, coloured by tree or by any of their quantities with a colour bar, with the terminals
and the hull; the 100000 tree orbits smoothly; the canary is green.

## Left to the builder

The names of the new modules and components, whether `openResult` is renamed, which tube pass
carries the per-edge colours, the point pass's shader, the default segment budget (by
measurement), the label of a geometry entry in the listing, and the layout of the controls within
the viewer's existing toolbar style.
