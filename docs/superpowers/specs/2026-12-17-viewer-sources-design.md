# The viewer apart from the simulator, fed by sources: design

Date: 2026-12-17. Issue #143. The user asked for a clear separation of the viewer (frontend,
viewer, analyser) from the core simulator: voxstrata keeps the simulator and the setup of
simulations, and the viewer moves to its own repository, `voxstrata-viewer`, on top of it. The
viewer should integrate easily with the simulator, open existing results, and stream the
visualization of running simulations, with efficient loading and transfer of the data. Items marked
**(call)** are Claude's calls, open to correction.

## Where this starts

The split was designed and decided on 2026-12-12
(`docs/superpowers/specs/2026-12-12-voxstrata-split-design.md`, plan
`docs/superpowers/plans/2026-12-12-voxstrata-split.md`). Its first half is done:

- the rename to voxstrata (PR S1);
- the contract packages and the release automation (PR S2);
- the prereleases `v0.2.0-rc.1` and `rc.2`, which put `@voxstrata/contract` and `@voxstrata/wasm`
  on npm under `next`.

Its second half is not: the viewer repository (Tasks 12 to 16, controller steps C10 and C11) and the
removal of the viewer from this repository (PR S3). The 2026-12-12 design stays in force for
everything this one does not change: two public repositories under `matthiaskoenig`, the contract
published by each simulator release and pinned exactly by the viewer, the history extraction with
`git filter-repo`, the two docs sites, no viewer on npm (it ships as a release bundle), no test on
either side that needs the other side's toolchain, and no cross-repository merge gate.

This design adds what the user asked for on 2026-12-17 and the 2026-12-12 design did not cover:

1. one model of a **source** of results, of which a simulation in the browser, a directory on a
   server with running simulations, and stored results are kinds;
2. **`voxstrata serve`**, the endpoint in the simulator that serves a directory of results over
   the network, tells viewers when a running simulation has written an output time, and starts and
   stops simulations;
3. **pyramids for simulations in the browser**, so that every source hands the viewer the same
   layout;
4. a **seam for a fast path for stored results** in object storage (S3 or similar), planned now
   and built later.

It also brings the extraction steps up to date with the viewer as it is today. The viewer has
grown since 2026-12-12: the voxel viewer, the HCC run in the browser, and the keyboard and rim
work.

## Intent

voxstrata becomes the simulation library that users drive through a Python layer (#142) and a
simple setup of simulations (#139), and that they watch and analyse in the viewer (#144). For that,
the viewer must be a separate product that can be pointed at any producer of results without
knowing how the results were made. The engineering reason is the 2026-12-12 one: today every
viewer change pays for a Rust toolchain, the native dependencies and wasi-sdk, and every simulator
change pays for Node and a browser. The product reason is new: one viewer for every place a
simulation runs.

## Goals

1. **Two repositories, one direction.** `matthiaskoenig/voxstrata-viewer` holds the viewer, its
   tests, its showcase pages and the lobule and HCC demos. The viewer depends on the simulator only
   through `@voxstrata/contract`, `@voxstrata/wasm` and the documented HTTP interface of
   `voxstrata serve`. The simulator never depends on the viewer: no build, test or docs page of
   voxstrata needs the viewer **(call)**.
2. **Every source is a results store.** The viewer has one loading path: the result/4 (finite
   element) and result/5 (voxel) stores read through Zarr, with the brick scheduler, decoder pool
   and GPU atlas of today. Four kinds of source feed it:

   | Source | Where the store is | How the viewer learns of new output times |
   |---|---|---|
   | Static HTTP, object storage (S3 and similar), `file://` folder | files | none needed (finished), or polling of `written` (today's behaviour) |
   | `voxstrata serve` | files on the server's disk | pushed events, polling as the fallback |
   | Simulation in the browser | an in-memory store written in the worker | messages from the worker |
   | A future fast path for stored results (below) | behind a brick service | none needed (finished) |

3. **Watch running simulations over the network.** With `voxstrata serve <dir>` on a machine, a
   viewer anywhere it can reach lists the stores in `<dir>`, opens one, and draws each output time
   within about a second of the writer completing it. It can also start a simulation from a study
   in `<dir>` and stop it.
4. **Simulations in the browser keep working**, the lobule demo and the HCC run, and they write the
   same pyramid layout as native runs, so a large browser grid streams like a stored one.
5. **Stored results in object storage open directly.** A store on S3 (or anything that serves HTTP
   range requests with CORS) opens by its URL with no server of ours. This already works for
   static HTTP; this design makes it a tested case.
6. **A seam for the fast path B.** All brick reads go through one interface, so a later brick
   service can replace per-chunk range reads for stored results without touching the scheduler,
   the cache or the GPU code.

## Non-goals

- Building the fast path B itself (planned below, built later).
- Moving the cell and tissue models to `voxstrata-models` (#143 names it; it is a separate piece
  of work).
- The Python library (#142) and the simple setup (#139). `voxstrata serve`'s run control is shaped
  so that Python can drive it later, but no Python client is part of this.
- Changing the result/4 or result/5 layout. The pyramid, chunks, shards and the `written` counter
  stay as they are. Whatever this design needs on disk is optional attributes only.
- A job scheduler: `voxstrata serve` starts runs on its own machine. Slurm and queues stay outside.
- Accounts and users. The server's access control is a shared token (below), no more.

## Anti-goals

- A second data path for live results. A running simulation and a finished one are read by the same
  code. A design that streams live data in another shape than the stored one has failed even if it
  works.
- A viewer that cannot open plain static files. `voxstrata serve` is an addition, never a
  requirement.
- The viewer importing anything from the simulator's tree by path, or the simulator's docs
  embedding a build of the viewer.
- Losing test coverage in the move. The viewer's unit, e2e and site tests keep their counts or
  grow, and the timing gates hold.
- A server that writes anywhere outside its directory or runs anything but `voxstrata run` on a
  study inside it.

## Approaches

The user picked A on 2026-12-17, with B planned later as a fast path for stored results in object
storage.

**A, every source looks like a results store (picked).** The producer writes the existing store
layout. The viewer reads it the way it reads stored results, and learns of new output times by an
event or by polling. The server hands out byte ranges of the store's files, sends one short event
per written output time, and takes requests to start and stop runs. A simulation in the browser
writes the same layout into memory. One loading path; recordings and live runs are the same thing;
static hosting keeps working; PR #86's speedups (fewer requests, a float16 display copy, level
blending) help every source at once. The cost: a simulation in the browser builds pyramid levels,
and a new output time shows once it is fully written, not voxel by voxel.

**B, a dedicated streaming connection (deferred, as the fast path for stored results).** A server
pushes bricks for the region and level the viewer shows, in a compact encoding. It is faster
where requests dominate, but it is a second data path, the server must track each viewer, and it
does not work from plain static files. As the fast path it comes back in a narrower form: a
stateless brick service in front of stored results in object storage, which answers one request
for many bricks with a compact encoding. Planned under "The fast path B, later".

**Rejected: keep the viewer in this repository behind a stricter boundary.** #143 asks for a
separate repository, and the 2026-12-12 design already weighed and rejected one repository with
two projects.

## The source model in the viewer

Today the viewer reaches stores through zarrita's `FetchStore` (HTTP range requests, the shard
index first, then the chunks), a folder store for local folders, `refresh()` that re-reads the
metadata past the HTTP cache, and a separate path for live runs (`viewer/src/source/live.ts` keeps
whole frames in memory; `viewer/src/live/hcc-store.ts` presents the HCC run as a one-chunk voxel
store).

The design gives the viewer one interface, `Source` **(call: names and exact signatures are the
builder's)**:

- `store`: a Zarr store (zarrita's `AsyncReadable`) through which every read goes: metadata,
  shard indexes, chunks.
- `updates`: an async stream of `{written, state}` events, where `state` is `running`, `done` or
  `failed`. A finished source yields one `done` and ends. A source that cannot push events
  polls the store's `written` behind this stream, as today, with the current back-off.
- `close()`.

The kinds:

- **`HttpSource`**: `FetchStore` on a URL. It serves static HTTP, object storage and
  `voxstrata serve` alike. Its `updates` are server events when the URL is a `voxstrata serve`
  store (found by `GET <server>/api`), otherwise polling.
- **`FolderSource`**: the folder store of today (`file://`, a directory handle). It polls.
- **`BrowserRunSource`**: an in-memory store that the simulation worker fills chunk by chunk
  (transferred `ArrayBuffer`s), and the worker's messages as `updates`. It replaces both
  `source/live.ts` frames and `hcc-store.ts`.
- **A brick service** (later, path B): a reader registered for its URL scheme, see below.

**What the two formats read through it.** Both formats share `Source` (the store, the updates).
They differ below it, as today:

- result/5 (voxel) is read brick by brick through its pyramid, by the scheduler, the decoder pool
  and the GPU atlas.
- result/4 (finite element) holds the mesh once and each field as `T` rows, one per output time,
  NaN until written (docs/contracts.md, the result/4 store). The viewer reads the mesh once and a
  field's row whole for the output time shown, plus the extents of all times in one request. Its
  optional 2D raster pyramid (`raster/<field>/<level>`) is read in tiles.
- The number of output times is known when a store is created, in both formats (the rows of
  result/4, the time axis of result/5, the study's `outputs`), so a viewer opened mid-run lays out
  its time slider at once and marks the times beyond `written` as not yet there.

**Brick reads.** Every read of a store, on the page and in the decoding workers, goes through
the store reader that `readerOf` (`viewer/src/source/location.ts`) makes for a location: a zarrita
`AsyncReadable` (`get`, `getRange`). The seam for B is a registry of readers by URL scheme,
`registerReader(protocol, factory)`, which `readerOf` consults before its built-in HTTP and folder
readers, in the page and in each decoding worker alike. A brick service registers its scheme (for
example `bricks+https:`) with a reader that gathers the range reads of one moment into one request;
the scheduler, decoder pool, cache and GPU code above it do not change. The same place takes PR
#86's coalescing of adjacent ranges of one shard. **(call, refined while planning: the existing
`VoxelStore.chunk` already funnels every brick read through the reader, so the seam is the reader,
not a new `readBricks` function.)**

**Store URLs** **(call)**: the viewer's `?store=` takes an `https://` URL (static, S3, or a
`voxstrata serve` store such as `https://host:8787/stores/run-7/result.zarr`), a `file://` path where
the page allows it, or `browser:<demo>` for a simulation in the browser. A `voxstrata serve` root
URL opens a list of its stores.

## `voxstrata serve`

A new subcommand of the `voxstrata` binary, in a crate of its own (`crates/serve`) **(call: keeps
the HTTP dependencies out of the other crates; built into the CLI by default, optional through a
cargo feature for builds that do not want it)**.

```
voxstrata serve <dir> [--bind 127.0.0.1:8787] [--token <file>] [--max-runs 1] [--cors <origin>...]
```

**What it serves.** Every result store under `<dir>` (a directory holding `result.zarr`), read-only,
over HTTP/1.1 and HTTP/2:

- `GET /stores/<path>/...`: the store's files with `Range`, `ETag` and `Last-Modified`.
  Caching: every file carries an `ETag`, and is served `Cache-Control: no-cache` (revalidated on
  each use) unless it is known final. Files that change while a run writes include the root
  attributes (replaced at each output time, with `written`), result/4's extents chunks (replaced
  whole at each output time) and result/5's ranges in the attributes. A file is served as
  `immutable` only when its key holds an output time below `written` and the writer never
  rewrites it. **The first task of step 1 verifies this from both writers** (result/4: "chunks
  first, then `written`"; result/5: chunks of one time per shard, written before `written` rises)
  and lists the immutable keys in the `serve-1` docs. Until a key is confirmed it stays
  `no-cache`, which is correct, only slower **(call)**.
- `GET /api`: the server's version, the formats it knows (from `crates/contracts`), and whether
  run control is on.
- `GET /api/stores`: the stores under `<dir>`, each with its path, format, `written`, the number of
  output times, and its state (`running` if a run of this server writes it, else `done` or
  `failed` from the run record).
- `GET /api/events` (Server-Sent Events): one event per change, of two kinds: `store`
  `{store, written, state}` and `run` `{run, state, store}` (below); on connect, the current
  state of every store and run. **(call: SSE over WebSocket: one-way is
  all the viewer needs, it is plain HTTP through proxies, and the browser's `EventSource`
  reconnects by itself.)** The server learns of changes by watching the stores' root metadata
  (inotify or kqueue through the `notify` crate, with polling as the fallback), so it also reports
  runs it did not start, for example a `voxstrata run` started by hand or by Slurm writing into a
  shared directory.

**Run control** (on with `--max-runs` > 0):

- `POST /api/runs` `{study, out}`: `study` a path of a study file under `<dir>`, `out` a new
  directory name under `<dir>`. Spawns `voxstrata run <study> --out <dir>/<out>` as a child
  process with the server's own binary. Answers `201` with the run's id and store path, or `409`
  when `max-runs` runs are going.
- `GET /api/runs`, `GET /api/runs/<id>`: state, start time, the last lines of its log.
- `DELETE /api/runs/<id>`: stops the run (SIGTERM, then SIGKILL after a grace period).
- **A run's life** **(call)**: `starting` (spawned, no `result.zarr` yet), `running` (the store
  exists), then `done`, `failed` or `stopped`. A run that fails or is stopped removes its store, as
  any failed run does today, so the store leaves `/api/stores`. The server therefore keeps its own
  record of each run it started, in `<dir>/.voxstrata-serve/runs/<id>/` (`run.json` with the
  study, the output directory, the states with their times, the exit status, and `log.txt`, the
  run's output), which outlives the store. `/api/runs` reads these records, so a restarted server
  still lists past runs. The directory `.voxstrata-serve` is never listed as a store.

Paths are resolved and must stay under `<dir>`; symlinks out of it are refused. The run's arguments
come only from the study file; no command line passes through the API.

**Access** **(call)**:

- It binds to `127.0.0.1` by default.
- Binding to any other address needs `--token`. Then every request carries
  `Authorization: Bearer <token>`, the store reads too: `HttpSource` builds its `FetchStore` with
  a fetch that adds the header. The viewer reads the events with `fetch` and a stream reader rather
  than `EventSource`, which cannot set headers, and reconnects by itself; so the token never goes
  into a URL a proxy logs. The user gives the token in the URL's fragment (`#token=...`, which the
  browser does not send) or in a field of the open dialog; the viewer keeps it in
  `sessionStorage` for that server, never in `localStorage` **(call)**.
- With `--cors`, the server answers CORS for the listed origins, so the viewer's site on GitHub
  Pages can read a server on a lab machine.
- TLS is left to a reverse proxy; the docs show one. A page on `https://` cannot read a plain
  `http://` server other than localhost (mixed content). Browsers allow `http://127.0.0.1` from a
  secure page, which covers the common case of watching runs on one's own machine.

**The contract.** The API is part of the contract. Its request and response bodies and the event
are types in `crates/contracts` with JSON schemas (`serve-1`) in `schemas/`, shipped in
`@voxstrata/contract` like the store schemas, and documented in `docs/contracts.md`.

**HTTP stack** **(call)**: `axum` on `tokio`, with `tower-http` for ranges, compression of JSON and
CORS. The simulator's run path stays free of the async runtime; only `crates/serve` uses it. The
native binary is built and tested on Linux (CI runs on Ubuntu only), so the server is Linux first;
it uses nothing Linux only beyond what `notify` and Unix signals give, which macOS also has. The
wasm module does not link the CLI, so it does not see the server.

## Simulations in the browser

The worker runs `@voxstrata/wasm` (`createSimulation` for finite elements, `createVoxelSimulation`
for voxels) from the npm package, never from `../wasm/js`. At each output time it:

- for voxels, cuts every image into 64³ chunks and takes its coarser levels from the wasm module,
  which computes them with the native writer's code (`multiscale`, moved from `crates/voxel` to
  `crates/voxel-core` so both builds share it) and the native weights per image. **(call, refined
  while planning: the levels are weighted means whose weights differ per image (blood volume, bile
  volume, plain mean); one implementation in Rust keeps the browser's levels the native ones bit
  for bit, where a TypeScript copy would drift.)** The HCC grids of today (at most 60³) fit one
  chunk and so have level 0 alone, by the store's rule; the levels matter for larger grids.
- for finite elements, writes the fields as the result/4 arrays (the frames of today in store
  form);
- writes the chunks into the in-memory store with the metadata a native run would write (the
  `written` counter and the ranges included), and posts `{written, state}`.

The pool of kernel workers, the isolation (COOP and COEP) and the demos' inputs stay as they are.
The inputs move with the wasm build: `@voxstrata/wasm`'s `live/` gains the HCC run's inputs
(`testdata/studies/hcc_browser`: scene, study, composition, the HCC cell models) as it already
holds the lobule slabs' **(call: they must match the build that reads them; the models move with the
rest of them to `voxstrata-models` later)**.

## The fast path B, later

For large stored results in object storage, a request per chunk becomes the limit (PR #86). Plan:

- A stateless **brick service** beside the bucket (a small HTTP service or a serverless function,
  decided then) that answers `POST /bricks {store, requests[]}` with one response carrying many
  bricks. It reads shards with range reads close to the data, and may re-encode chunks as float16
  for display, which is PR #86's "display copy" made on demand.
- In the viewer, the service's reader is registered for its URL scheme and serves the metadata and
  the bricks. Nothing above the reader changes.
- Prerequisites now: the reader registry, a golden store served from an S3-compatible endpoint in
  a test (below), and PR #86's float16 display copy decided as an optional attribute set of
  result/5, so that the service and a static store can both provide it.

## The viewer repository

The extraction is the 2026-12-12 design's, refreshed for today's tree:

- **Paths kept** (in addition to 2026-12-12's list): `docs/demo/hcc/`, `docs/viewer/voxel/`,
  `docs/assets/brand/voxstrata-viewer/` (the viewer's icons, today its `publicDir`), and the viewer
  design documents and plans of December (`docs/superpowers/**/*viewer*`, also kept here as
  records). The builder takes the list from `git log --name-only` over `viewer/` and the
  cross-references the coupling map below names, and keeps it in the plan.
- **The seams to cut**, from the map of 2026-12-17:
  - `viewer/src/live/hcc.worker.ts` imports types from `../../../wasm/js/voxstrata`;
  - `viewer/src/live/study.ts` imports `testdata/studies/live/demo.study.json`;
  - `vite.config.ts` points `publicDir` into `docs/assets` and allows `testdata/studies/live`;
  - unit tests read `testdata/studies/{hcc_browser,lobules,lobules3d}`;
  - `e2e/global-setup.ts` runs `target/release/voxstrata`, and `live.spec.ts` reads
    `testdata/models`;
  - `scripts/wasm/bundle.sh`, `docs.yml`, `ci.yml`'s `viewer` and `viewer-e2e` jobs, and
    `scripts/check.sh` build or test the viewer from this repository.

  Each moves to the packages (golden stores, `@voxstrata/wasm` with its `live/`), to the viewer
  repository, or is deleted here in PR S3.
- **Tests that needed the binary** take the golden stores. The voxel e2e and timing gates that need
  larger stores take the showcase archive of a pinned release (`showcase.lock.json`, as 2026-12-12
  planned). Every release already carries one (`voxstrata-showcase-0.2.0-rc.2.tar`, with its
  sha256), so this needs no new simulator step.
- **Testing live sources without the simulator** **(call)**:
  - `voxstrata serve` is tested in this repository against its schemas: a Rust integration test
    starts it on a temporary directory, runs a golden study, and checks the events, the ranges,
    the caching headers, the path checks and the token.
  - The viewer is tested against a **replay server** in its own repository: a small Node server
    that implements the `serve-1` API from the pinned schemas and replays a golden store output
    time by output time, so the e2e tests "a run in progress" on every pull request without Rust.
    A test asserts the replay server's responses validate against the pinned schemas.
  - An S3-compatible test serves a golden store from a local MinIO (or a static server with range
    support and CORS) to check direct object-storage reads **(call: in the viewer's CI)**.
- **A cross-repository check**: the simulator's non-required canary job of 2026-12-12 also starts
  `voxstrata serve` and runs the viewer's live e2e against it.

## The order of the work

Each step is a pull request that is green on its own. Decoupling happens inside this repository
first, while the viewer's e2e can still run against the binary, so every seam is cut under the full
test suite before the code moves **(call)**.

1. **The contract gains `serve-1`, and `voxstrata serve` lands** (simulator, this repository):
   first the check of which store files are final (above), then `crates/serve`, the subcommand,
   the schemas, the integration test, the docs, and in `@voxstrata/wasm` the HCC inputs in `live/`
   and the levels of a voxel image (`VoxelSimulation.levels`).
   After it merges, Claude cuts the prerelease `v0.2.0-rc.3` from main (the 2026-12-12 decision:
   Claude cuts `-rc` prereleases once CI is green), which publishes both packages under `next`.
2. **The viewer gets its source model, in this repository**, on the rc.3 packages from npm: `Source`, `HttpSource`,
   `FolderSource`, `BrowserRunSource` (with pyramids for voxel runs), the reader registry, server
   events, and the replay server. The viewer drops every path import into `wasm/`, `testdata/` and
   `docs/`. Its e2e still runs here, against stores the binary writes, so each seam is cut under
   the full suite.
3. **The viewer repository** (2026-12-12 Tasks 12 to 16, refreshed): extraction, layout, golden
   stores and the replay server in the tests, the S3 test, CI, Pages. Created and pushed by the
   controller (C10, C11).
4. **PR S3, the viewer leaves**: `viewer/`, the viewer's pages and demos, its CI jobs and
   `scripts/wasm/bundle.sh`'s viewer part go; this site links to the viewer's site, which exists
   from step 3. Each removed page of this site (`viewer/**`, `demo/**`) leaves a redirect page
   (meta refresh, canonical link, the hash kept) to its new address on the viewer's site, so no
   link from outside breaks **(call)**.
5. **After**: `v0.2.0` (confirmed by the user), the viewer's bump and its `v0.1.0` (confirmed by the
   user), and the 2026-12-12 tail (redirects, tui-lobule, rename tooling removal) where still open.

Fast path B, PR #86's items and the move of the models are separate work after this.

## Success

- The viewer repository builds and passes all its tests with no checkout of this repository, and
  this repository builds and passes with no viewer.
- `voxstrata serve` on a directory where a run writes: a viewer shows each output time within 1 s
  of the writer's `written` update, on the same machine and over a LAN; a viewer opened mid-run
  shows what is written so far and follows from there.
- A run started from the viewer through the server appears, streams and can be stopped.
- A golden store on an S3-compatible endpoint opens by URL.
- The lobule demo and the HCC run work as today. A voxel run in the browser on a grid larger than
  one brick streams by its pyramid.
- The viewer's unit, e2e and site test counts do not fall, and the timing gates hold.

## Left to the builder

- Names and exact signatures of `Source` and the replay server.
- How `BrowserRunSource` hands chunks to the store (transfer versus `SharedArrayBuffer`).
- Which store files are final while a run writes, from the two writers, for the caching headers.
- The polling back-off and the SSE heartbeat interval.
- The exact list of kept paths for the extraction.
- The reverse proxy shown in the docs.
