# The cube trees in the viewer, the viewer's part: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The viewer opens `geometry/1` stores (URL, folder, `voxstrata serve` listing) and draws
their vessel graphs in 3D as tubes or lines coloured by tree or by a quantity, the terminals as
dots and the hull as a box, and its site gets a "Cube trees" page of the five pinned stores.

**Architecture:** A third kind of source, `GeometrySource`, read with zarrita like the result
stores, opened by a format-dispatching `openStore`. A small `GeometryRenderer` composes the
existing passes (the tube pass with per-segment colour bands, the voxel path's line pass) and one
new point pass; `GeometryView.vue` drives it with the existing orbit, colour maps and
`ColorLegend`. `App.vue` shows `GeometryView` for a geometry source in place of `ResultViewer`,
which assumes output times. Display units come from a small table; the store keeps reference
units.

**Tech Stack:** TypeScript, Vue 3, WebGPU (WGSL), zarrita 0.7.7, vitest, Playwright.

**Spec:** `docs/superpowers/specs/2026-12-18-cube-trees-viewer-design.md` (section "The viewer")
in matthiaskoenig/voxstrata. voxstrata's part (the `serve-1` listing, the stores) is
`docs/superpowers/plans/2026-12-18-cube-trees-voxstrata.md` there, done before this plan.

## Global Constraints

- Repository: matthiaskoenig/voxstrata-viewer, worktree `/datam2/worktrees/voxstrata-viewer-cube-trees`
  on branch `feat/geometry-trees` from `origin/main`. `/datam2/workspaces/voxstrata-viewer` is
  another session's checkout: never modify it.
- Node from the repository's `.nvmrc`/engines; `npm_config_cache=/datam2/cache/npm`.
- Checks of every task: `npm run lint`, `npm run typecheck`, `npm test`; e2e where the task says:
  `npx playwright test <spec> --project e2e` (SwiftShader).
- **Contract packages before the release:** the viewer pins `@voxstrata/contract` and
  `@voxstrata/wasm` 0.2.0, which lack the `serve-1` change. Until the user cuts `v0.3.0-rc.1`,
  install the packages of voxstrata's PR branch over the pins without changing `package.json`
  (as voxstrata's canary does): download the artifact `packages` of its last green CI run
  (`gh-axi run download <id> --name packages --dir <tmp>`), then
  `npm install --no-save <tmp>/*.tgz`. The golden `geometry-cube-quad` comes with it. Task 7
  bumps the pins once the release exists.
- The stores of voxstrata's plan: `/datam2/builds/voxstrata-cube-trees/cube-trees/cube-quad-<n>/geometry.zarr`
  (n = 10, 100, 1000, 10000, 100000), read only.
- Format strings from the contract package where it exports them; `geometry/1` as one constant
  `GEOMETRY` in `src/source/open.ts`.
- Display units (the user's decision), by the store's `units` attribute of an array:
  `Pa` to `mmHg` (divide by 133.322387415), `um^3/s` to `mL/min` (times 6e-11), `um^3` to `mL`
  (times 1e-12), `um^3/(s*Pa)` to `mL/(min*mmHg)` (times 6e-11 * 133.322387415), `um` to `mm`
  (times 1e-3) except for a quantity whose name starts with `radius`, which stays in `um`, and
  `1` to no unit. Any other unit is shown as stored.
- No em dash anywhere; no agent attribution in commits, code or docs. Commit messages in the
  repository's style (`type(scope): what is now true`). Prettier and ESLint clean.
- Performance target (Task 6): the 100000 set orbits at 30 frames per second or more (median
  frame at most 33 ms) on the Intel UHD 770 of the workstation, measured once, recorded in
  `docs/results/`.

## Review Focus

1. A `geometry/1` store without graphs (the slide importer's): opens and says it holds no vessel
   graphs and that polygons and rasters are not shown, instead of an error or an empty canvas.
2. A quantity with values that are not finite, or zero and negative ones on a log scale (`flows`
   can be 0 at a root, `pressure_drops` negative): those edges take their tree's colour and the
   range ignores them; the colour bar never shows NaN or Infinity.
3. Trees hidden: the automatic range is over the shown trees only, and all trees hidden shows the
   hull and the terminals alone, without an error.
4. Opening a store while another is loading (the page's set choice changed quickly): the late
   result of the first never replaces the second (the generation guard `App.vue` has for results).
5. A result store opened after a geometry one in the same page (and the reverse): the view
   parameters of the other kind are dropped, not misread (`?colour` on a result store, `?vars` on
   a geometry store).

---

### Task 1: The geometry source

**Files:**
- Create: `src/source/arrays.ts` (the zarrita helpers `open` and `whole` and the `Dtype` alias,
  moved out of `src/source/zarr.ts` and exported; `zarr.ts` imports them, its behaviour unchanged)
- Create: `src/source/units.ts`, `src/source/geometry.ts`
- Modify: `src/source/types.ts` (`GeometrySource`, `Quantity`, `Terminals`, `ViewerSource`),
  `src/source/open.ts` (`GEOMETRY`, `openStore`), `test/golden.ts` (the case
  `geometry-cube-quad`), `test/contract.test.ts`
- Test: `test/units.test.ts`, `test/geometry-source.test.ts`, `test/contract.test.ts`

**Interfaces:**
- Produces:
  - `export interface Quantity { key: string; name: string; on: 'edges' | 'nodes' | 'radius' | 'points'; unit: string }`
    (`key` unique: `edges/<name>`, `nodes/<name>`, `radius`, `points/<name>`; `unit` the stored
    unit).
  - `export interface Terminals { position: Float64Array; quantities: Quantity[] }` (the
    quantities of the point set, `on: 'points'`). The cube stores do not say which tree a
    terminal belongs to, so the terminals are shown plain (one neutral colour) or by a quantity
    of theirs; the spec's "by tree" for terminals applies only where a store says it, which no
    store does yet.
  - `export interface GeometrySource { kind: 'geometry'; href: string; title: string; dimension: 2 | 3; box: Box3; hull: Box3 | undefined; vessels: Vessels | undefined; quantities: Quantity[]; terminals: Terminals | undefined; values(key: string, signal?: AbortSignal): Promise<Float64Array>; close(): void }`.
    `vessels` concatenates the graphs in the order of the group `graphs` (sorted by name), `trees`
    the graphs' `tree` attributes (`A`, `B`, `P`, `V`), `start`/`end` the positions of each edge's
    two nodes, `radius` from `edges/radius_um`. `values('edges/<name>')` is one value per edge in
    the order of `vessels`; `values('nodes/<name>')` the mean of the edge's two nodes;
    `values('radius')` the radius; `values('points/<name>')` one per terminal. Values are read on
    first request and cached per key. `hull` from the params `hull.lo.{x,y,z}`/`hull.hi.{x,y,z}` of
    the vessels source where present, else `undefined`; `box` from `bounds_um`.
  - `export type ViewerSource = ResultSource | GeometrySource`.
  - `export const GEOMETRY = 'geometry/1'`; `export async function openStore(location: StoreLocation, options?: OpenResultOptions): Promise<ViewerSource>`
    dispatching on the root (`voxstrata.format === GEOMETRY` to `openGeometrySource`, else
    `openResult` as today). `openResult` is unchanged except that a geometry root refuses with
    `the store at <href> is a geometry/1 store, not a result`.
  - `src/source/units.ts`: `export interface Shown { unit: string; scale: number }` and
    `export function shownUnit(stored: string, name: string): Shown` (the table of the Global
    Constraints).
- Consumes: the golden store `geometry-cube-quad` of the installed contract package (the import of
  `Cube_quad_10`: four graphs of 22 nodes and 21 edges, 44 terminals).

- [ ] **Step 1: Install the contract packages of voxstrata's PR** over the pins (Global
  Constraints) and confirm `node_modules/@voxstrata/contract/golden/geometry-cube-quad` exists.
- [ ] **Step 2: Write the failing tests**:
  - `test/units.test.ts`: `shownUnit('Pa', 'pressures')` is `{unit: 'mmHg', scale: 1/133.322387415}`;
    `shownUnit('um^3/s', 'flows')` scale 6e-11 unit `mL/min`; `shownUnit('um', 'length')` `mm`
    1e-3; `shownUnit('um', 'radius_scaled')` `um` 1; `shownUnit('1', 'ODE_groups')` `''` 1;
    `shownUnit('mM', 'c')` `mM` 1.
  - `test/geometry-source.test.ts` on the golden store served by `scripts/serve.ts` (as
    `test/contract.test.ts` serves stores): `kind === 'geometry'`, `dimension === 3`,
    `vessels.trees` `['A', 'B', 'P', 'V']`, `vessels.radius.length === 84`, every `start`/`end`
    equals the position of the edge's nodes (read with zarrita in the test), `radius` equals
    `edges/radius_um`; `quantities` holds `radius`, `edges/flows`, `nodes/pressures` with units
    `um`, `um^3/s`, `Pa`; `values('nodes/pressures')[k]` is the mean of the two node values;
    `terminals.position.length === 44 * 3` and its quantities hold `points/flow`; `hull` is the
    box of the params; a copy whose root says `geometry/9` is refused naming `geometry/9`; a copy
    with the groups `graphs` and `points` emptied opens with `vessels === undefined` and
    `terminals === undefined`.
  - `test/contract.test.ts`: the `geometry/1` cases of the manifest open with `openStore` as
    `kind === 'geometry'`; `openResult` on `geometry-cube-quad` refuses with the message above.
- [ ] **Step 3: Run them to see them fail**: `npx vitest run test/units.test.ts test/geometry-source.test.ts test/contract.test.ts`.
- [ ] **Step 4: Implement** `arrays.ts` (move only), `units.ts`, `geometry.ts`, the types and
  `openStore`.
- [ ] **Step 5: Run**: those tests pass; `npm test`, `npm run lint`, `npm run typecheck` pass.
- [ ] **Step 6: Commit**: `feat(source): geometry/1 stores opened, their graphs as vessels and their data by quantity`

### Task 2: The colouring of a geometry

**Files:**
- Create: `src/ui/geometry-colour.ts`
- Test: `test/geometry-colour.test.ts`

**Interfaces:**
- Consumes: `pieceColours` and `treeMask` of `voxel/gpu/vessel-pass.ts`, `treeColour` of
  `src/gpu3d/tubes.ts`, `logRange`, `normaliser`, `resolveRange` of `src/ui/range.ts`,
  `shownUnit` of Task 1.
- Produces:
  - `export type Colouring = { by: 'tree' } | { by: 'quantity'; key: string }`
  - `export function parseColour(text: string | undefined, quantities: readonly Quantity[]): Colouring`
    (`tree` or a quantity's `key` or its `name`; anything else is `tree` with a note, as the other
    view parameters report a bad value).
  - `export function autoRange(values: Float64Array, vessels: Vessels, shown: readonly string[], log: boolean): [number, number] | undefined`
    (finite values of the shown trees only, positive ones only where `log`; `undefined` where none).
  - `export function edgeColours(vessels: Vessels, values: Float64Array | undefined, range: [number, number], log: boolean, colormap: ColormapName): Uint32Array`
    (RGBA8 per edge through `pieceColours`; a value that is not finite, or not positive on a log
    scale, takes its tree's colour).
  - `export function pointColours(values: Float64Array | undefined, range: [number, number], log: boolean, colormap: ColormapName): Uint32Array`
    (no values: one neutral colour, `#e6e6e6`; a value outside as for edges takes the neutral
    colour).
- [ ] **Step 1: Write the failing tests**: `parseColour` cases above; `autoRange` with a hidden
  tree, with NaN, with zeros on log; `edgeColours` gives the tree colour for NaN, for 0 on log, and
  the colour map's ends for the range's ends; `pointColours` without values is all neutral.
- [ ] **Step 2: Run to see them fail**: `npx vitest run test/geometry-colour.test.ts`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run**: pass; `npm test`, lint and typecheck pass.
- [ ] **Step 5: Commit**: `feat(ui): a geometry coloured by tree or by a quantity of its edges and terminals`

### Task 3: The geometry renderer

**Files:**
- Create: `src/gpu3d/geometry-renderer.ts`, `src/gpu3d/points.ts` (with its WGSL inline or in
  `src/gpu3d/shaders/points.wgsl` as the repository keeps shaders)
- Modify: `src/gpu3d/tubes.ts` only where a per-segment colour needs an entry point (a
  `VesselState` setter for bands built from per-segment colours, one band per segment:
  `first = [0, 1, ..., n]`, `at = 0`, `colour = edgeColours`)
- Create: `e2e/harness/geometry.html`, `e2e/harness/geometry.ts`, `e2e/geometry-render.spec.ts`

**Interfaces:**
- Consumes: `TubePass`/`VesselState` (`src/gpu3d/tubes.ts`), `VesselPass` (`voxel/gpu/vessel-pass.ts`),
  `Orbit`, `viewMatrix`, `projMatrix` (`src/gpu3d/orbit.ts`), the shared device of
  `src/gpu3d/renderer3d.ts` (`shareDevice`/`releaseDevice`).
- Produces:
  ```ts
  export type GeometryStyle = 'tubes' | 'lines' | 'off'
  export interface GeometryRenderer {
    setBox(box: Box3): void
    setOrbit(o: Orbit): void
    setVessels(vessels: Vessels | undefined, colours: Uint32Array | undefined): void
    setStyle(style: GeometryStyle): void
    setTrees(shown: readonly string[]): void
    setTerminals(position: Float64Array | undefined, colours: Uint32Array | undefined): void
    setHull(box: Box3 | undefined): void
    draw(): Promise<void>
    stats(): { frameMs: number; segments: number; points: number }
    on(event: 'lost' | 'restored' | 'resize', fn: () => void): () => void
    destroy(): void
  }
  export function createGeometryRenderer(canvas: HTMLCanvasElement): Promise<GeometryRenderer>
  ```
  Tubes through the tube pass with per-segment bands, lines through `VesselPass` with the same
  colours, terminals as screen-space dots of 4 device pixels, depth tested, the hull as its 12
  edges in the line pass in a fixed grey. `colours` `undefined` means by tree.
- [ ] **Step 1: Write the failing e2e** `e2e/geometry-render.spec.ts` on the harness page, which
  opens the golden `geometry-cube-quad` (served as the other harness pages serve stores) and
  draws it: with style `tubes` by tree, pixels of each tree's colour are present; with a quantity's
  colours, pixels of the colour map's both ends are present; with style `lines`, fewer coloured
  pixels than tubes but more than zero; with terminals, pixels of the neutral colour are present;
  with the hull, grey pixels on the box's projected edges; all trees hidden leaves only the hull
  and the terminals. `stats().segments === 84` and `points === 44`.
- [ ] **Step 2: Run to see it fail**: `npx playwright test e2e/geometry-render.spec.ts --project e2e`.
- [ ] **Step 3: Implement** the renderer, the point pass, the band setter.
- [ ] **Step 4: Run**: the spec passes; `e2e/render3d.spec.ts`, `e2e/vessels.spec.ts` and
  `npm test` pass unchanged; lint and typecheck pass.
- [ ] **Step 5: Commit**: `feat(gpu3d): a geometry drawn without a mesh, tubes or lines coloured per edge, terminals and the hull`

### Task 4: The geometry view in the app

**Files:**
- Create: `src/ui/GeometryView.vue`
- Modify: `src/App.vue` (open with `openStore`; `GeometryView` for `kind === 'geometry'`; new
  props `colour`, `terminals`, `hull`, `segments`), `src/main.ts` (the new names in
  `EXAMPLE_VIEW`, the copied parameters and the remembered events), `src/element.ts` (the
  attributes), `src/ui/ServerStores.vue` (`kindOf`: `geometry/1` is `vessel trees`)
- Test: `test/geometry-view.test.ts` (the parameter parsing and the view state, no GPU),
  `e2e/geometry.spec.ts`, `e2e/serve.spec.ts` (a geometry entry of the listing)

**Interfaces:**
- Consumes: Tasks 1 to 3; `ColorLegend.vue` (props `range`, `label`, `units`, `note`, `steady`,
  models `colormap`, `rangeMode`, `fixed`, `log`, with `STEADY_RANGE_MODES`), `vesselView` and
  `parseTrees` of `src/ui/vessels.ts`, `src/ui/orbit-link.ts`.
- Produces: URL parameters and element attributes `colour` (`tree` or a quantity), `terminals`
  (`0` off, `1` neutral, or a terminal quantity), `hull` (`0`/`1`, default `1`), `segments` (the
  segment budget, a positive integer; default set in Task 6, 200000 until then); `vstyle`,
  `trees`, `cam` as for results. Above the budget the view starts in lines and offers tubes with
  the note `tubes for <n> segments may be slow`.
- [ ] **Step 1: Write the failing tests**: `test/geometry-view.test.ts` (parameters: a bad
  `colour` falls back to tree with a note; `segments=abc` is refused with a note; the start style
  is lines above the budget and tubes at or below); `e2e/geometry.spec.ts`: `?result=<golden
  geometry-cube-quad>` opens `GeometryView` (no time slider), the quantity list holds `flows`, the
  colour bar's unit for `flows` is `mL/min` and for `pressures` `mmHg`, changing the quantity
  updates the URL's `colour`, hiding tree `P` updates `trees`, the slide-field golden store shows
  the note `this store holds no vessel graphs; its polygons and rasters are not shown`, and opening
  a result store afterwards drops `colour` from the URL; `e2e/serve.spec.ts`: a served directory
  holding a geometry store lists it as `vessel trees` and its link opens it. The spec's replay
  server (its default) learns to list a `geometry/1` entry as `serve-1` now describes it (path the
  store directory, `times` 0, state `done`); the same test runs against a real `voxstrata serve`
  of voxstrata's PR with `VOXSTRATA_VIEWER_SERVE_URL` (run it so once, by hand, and say so in the
  report).
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Implement.** The controls follow the toolbar of `ResultViewer.vue` (style, colour,
  trees, terminals, hull) and `ColorLegend` for the edges, a second one for the terminals where
  they are coloured by a quantity; the orbit starts framed on the hull (else the box).
- [ ] **Step 4: Run**: the new tests and `npm test` pass; `npx playwright test --project e2e`
  passes; lint and typecheck pass.
- [ ] **Step 5: Commit**: `feat(ui): geometry stores open in the viewer and the server's list`

### Task 5: The "Cube trees" page

**Files:**
- Create: `docs/showcase/trees/index.html`
- Modify: `scripts/showcase.mjs` (`formatOf` also reads `voxstrata.format`; a tar of
  `geometry.zarr/` unpacks to `<out>/<page>/<name>/geometry.zarr`), `scripts/bundle.sh` (a case
  `trees` taking one or more named stores, each checked as `geometry/1`, copied to
  `<site>/showcase/trees/<name>/geometry.zarr`; the page list in its messages),
  `test/showcase-lock.test.ts` (`PAGES` gains `trees`), `test/bundle-script.test.ts`,
  `test/showcase-script.test.ts` (or where `showcase.mjs` is tested), `e2e/site.spec.ts`,
  `.github/workflows/docs.yml` (the bundle line and `VOXSTRATA_VIEWER_SITE_TREES_STORE`),
  `docs/index.md` (the link), `zensical.toml` (the nav), `README.md` (what the viewer opens),
  `docs/serve.md` (geometry stores in the list)
- **Interfaces:** the page holds `<voxstrata-viewer result="cube-quad-1000/geometry.zarr">` and a
  set choice (10, 100, 1000, 10000, 100000; 1000 first) that sets the element's `result` to
  `cube-quad-<n>/geometry.zarr`; `colour="tree" terminals="1" hull="1"`.
- [ ] **Step 1: Write the failing tests**: the bundle script accepts
  `trees cube-quad-10=<store> cube-quad-1000=<store>` and refuses a result store there; the
  showcase script unpacks a `geometry.zarr` tar and checks `geometry/1`; the lock test accepts the
  page `trees`; the site e2e bundles `trees` with the golden `geometry-cube-quad` as
  `cube-quad-1000` and `cube-quad-10` (or `VOXSTRATA_VIEWER_SITE_TREES_STORE`), opens the page,
  sees tubes drawn, switches to the 10 set and sees the count change.
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Implement**; the docs workflow bundles `trees` with the five pinned stores
  (`$STORES/trees/cube-quad-<n>/geometry.zarr`).
- [ ] **Step 4: Run**: `npm test`, `npx playwright test e2e/site.spec.ts --project e2e`, lint,
  typecheck pass; `zensical build --strict` (as the docs workflow runs it) passes.
- [ ] **Step 5: Commit**: `feat(showcase): the page of the cube trees`

### Task 6: The 100000 set, measured

**Files:**
- Create: `e2e/geometry.perf.ts`, `docs/results/2026-12-cube-trees-viewer.md`
- Modify: the default of `segments` (Task 4) from the measurement

**Interfaces:**
- Consumes: `VOXSTRATA_PERF_CUBE_TREES=/datam2/builds/voxstrata-cube-trees/cube-trees`, the
  perf helpers (`e2e/gpu-browser.ts` `launchChromium`, `e2e/machine.ts`, `e2e/gpu-share.ts`).
- [ ] **Step 1: Write the perf spec** after `e2e/vessels.perf.ts`: per set (10000 and 100000),
  open time (to the first drawn frame) and the median of 60 frames of a turn (10 warm) in lines
  and in tubes, with the terminals; the gate: the 100000 set in its start style at most 33 ms on
  hardware, printed only on SwiftShader.
- [ ] **Step 2: Run** `npm run e2e:perf -- e2e/geometry.perf.ts` on the workstation (the UHD
  770, the machine quiet as `e2e/machine.ts` waits for it); if lines miss 33 ms, stop and report
  (level of detail is then a new task); set the default budget to the largest segment count whose
  tubes stay within 33 ms, rounded down to a multiple of 50000.
- [ ] **Step 3: Record** `docs/results/2026-12-cube-trees-viewer.md` in the format of
  `docs/results/2026-12-viewer-3d-benchmark.md` (Status, Verdict, Setup with the adapter, the
  table of open time and frame times per set and style, the budget chosen); link it from the
  results index the docs keep.
- [ ] **Step 4: Run** the checks; **commit**: `perf(geometry): the cube trees measured on the integrated GPU, the segment budget set`

### Task 7: The pins (after the user's release)

Blocked until the user has cut `v0.3.0-rc.1` of voxstrata and the prerelease
`example-cube-trees-<short sha>` from the printed command of `scripts/examples/cube_trees.sh`.

- [ ] **Step 1**: `package.json` pins `@voxstrata/contract` and `@voxstrata/wasm` `0.3.0-rc.1`,
  `npm install` updates the lock; `showcase.lock.json` `voxstrata` `0.3.0-rc.1`, the showcase
  archive entries to that release, and the five `trees` entries the script printed.
- [ ] **Step 2**: `npm test`, `npx playwright test --project e2e`, lint, typecheck pass with the
  released packages (no `--no-save` install left); `node scripts/showcase.mjs <tmp>` downloads and
  checks all pins.
- [ ] **Step 3: Commit**: `build: voxstrata 0.3.0-rc.1 and the cube trees pinned`
