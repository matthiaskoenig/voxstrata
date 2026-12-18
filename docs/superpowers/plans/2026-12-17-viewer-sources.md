# The viewer apart from the simulator, fed by sources: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move the viewer to `matthiaskoenig/voxstrata-viewer`. The viewer reads every source of results through one loading path: static HTTP and object storage, local folders, the new `voxstrata serve`, and simulations in the browser.

**Architecture:**
- The simulator gains a `serve-1` contract and `crates/serve`, behind `voxstrata serve <dir>`: it serves stores by byte range, sends Server-Sent Events, and controls runs.
- The wasm module gains the levels of a voxel image.
- The viewer, still in this repository, moves onto the npm packages and gains a stream of updates, a token, a server dialog, a registry of readers, and in-memory stores for browser runs.
- Then it is extracted with its history into its own repository, tested against golden stores and a replay server, and removed here.

**Tech Stack:**
- Simulator: Rust, axum, tokio, tower-http, notify, schemars.
- Viewer: Vue 3, TypeScript, zarrita, vitest and Playwright (SwiftShader).
- Docs: zensical.
- Repositories: GitHub Actions; npm packages `@voxstrata/contract` and `@voxstrata/wasm`.

**Spec:** `docs/superpowers/specs/2026-12-17-viewer-sources-design.md`, which builds on `docs/superpowers/specs/2026-12-12-voxstrata-split-design.md`. Tasks 15 to 22 refresh Tasks 12 to 18 of `docs/superpowers/plans/2026-12-12-voxstrata-split.md`; read those tasks with them. Where this plan says "as 2026-12-12 Task N", that task's steps apply, with the changes listed here.

## Global Constraints

- No em dash anywhere (code, docs, commits). No agent attribution in commits, PRs, code or docs.
- No change to the result/4 or result/5 layout. Anything new on disk is optional.
- The simulator never depends on the viewer: no build, test or docs page of voxstrata needs it.
- After Task 18, no viewer test needs Rust, the native binary or a checkout of voxstrata.
- The viewer pins `@voxstrata/contract` (devDependency) and `@voxstrata/wasm` (dependency) exactly, with no range. From Task 8 the pin is `0.2.0-rc.3`.
- `voxstrata serve` binds `127.0.0.1:8787` by default. Any other address requires `--token <file>`. Run control is on when `--max-runs` > 0, default `1`.
- The server's own records live in `<dir>/.voxstrata-serve/`, which is never listed as a store.
- Events are Server-Sent Events. The viewer reads them with `fetch` and a stream reader, never `EventSource`. A token never appears in a URL that is sent to a server.
- Docs follow the project's prose style (plain sentences, no marketing).
- Implementers never push, tag, publish or create repositories: those are controller steps.
- Tests run locally: Rust with `cargo nextest run -p <crate>`; the viewer with `npm run lint`, `npm run typecheck`, `npm test` and `npx playwright test --project=e2e <specs>`. Use the `taskset`/`nice` caps of `docs/development.md` on this shared machine.

## Review Focus

1. **A run fails or is stopped while a viewer shows it.** The store disappears; the viewer says "the run failed" or "the run was stopped" and keeps the times it has drawn. It must not loop on 404s or crash. Pinned by `a_store_that_disappears_ends_its_updates_as_failed` (Task 9) and `a_failed_run_keeps_its_record_and_log` (Task 4).
2. **The event connection drops** (the server restarts, Wi-Fi goes). The viewer reconnects with back-off, catches up on `written`, and misses no output time. Pinned by `server_updates_reconnect_and_catch_up` (Task 9).
3. **Path tricks:** `..`, `%2e%2e`, absolute paths, or a symlink out of `<dir>`, in a store path, a study or an `out` name. The answer is 404 or 400 and nothing outside `<dir>` is read or written. Pinned by `paths_outside_the_directory_are_refused` (Task 2) and `a_run_request_outside_the_directory_is_refused` (Task 4).
4. **A static host that is not a server:** `/api` gives an HTML 404 (GitHub Pages), a CORS failure, or JSON of another kind. The viewer falls back to polling without showing an error. Pinned by `a_static_host_falls_back_to_polling` (Task 9).
5. **A wrong or missing token.** The viewer asks once for the token, naming the server. It does not retry in a loop, and it never puts the token in a URL. Pinned by `a_refused_token_asks_once` (Task 10).

## PR boundaries

- **PR P1, `feat/serve` (Tasks 1 to 7), this repository:** the `serve-1` contract, `crates/serve`, `voxstrata serve`, its docs, and the wasm package's HCC inputs and voxel levels. After the merge, the controller cuts `v0.2.0-rc.3` (C-b).
- **PR P2, `feat/viewer-sources` (Tasks 8 to 14), this repository:** the viewer on the rc.3 packages, with updates, token, server dialog and replay server, the reader registry, and in-memory stores for browser runs. Its e2e still runs here, partly against the binary.
- **The viewer bootstrap (Tasks 15 to 20)**, built locally in `/datam2/workspaces/voxstrata-viewer` until C10.
- **PR S3, `chore/viewer-moves-out` (Tasks 21 and 22), this repository:** merged only after the viewer repository is green (C10, C11).

Each PR is green in CI on its own. Its description carries the verification output.

## Controller steps

The controller is Claude in the coordinating session. **Outward** steps change something outside this machine. The user confirms `v0.2.0` and the viewer's `v0.1.0`; Claude cuts `-rc` prereleases and merges PRs under the existing authorization.

| Step | When | What | Outward |
|---|---|---|---|
| C-a | P1 green and reviewed | Push, open PR P1, merge. | yes |
| C-b | after C-a | `scripts/release/cut.sh 0.2.0-rc.3` on main; push the commit and tag; `release.yml` publishes both packages under `next`. Check `npm view @voxstrata/contract@0.2.0-rc.3` and `@voxstrata/wasm@0.2.0-rc.3`. | yes |
| C-c | P2 green and reviewed | Push, open PR P2, merge. | yes |
| C10 | Task 20 verified | Create `matthiaskoenig/voxstrata-viewer` (public, empty); push the bootstrap's `main`; its CI runs green. | yes |
| C11 | after C10 | Enable Pages (source: GitHub Actions); `docs.yml` deploys `/voxstrata-viewer/`. | yes |
| C12 | S3 green, C11 done | Push, open PR S3, merge. | yes |
| C13 | after C12 | Release `v0.2.0`, **confirmed by the user**. | yes |
| C14 | after C13 | Merge Dependabot's bump of `@voxstrata/*` to `0.2.0` in the viewer. | yes |
| C15 | after C14 | The viewer's `v0.1.0-rc.1`, then `v0.1.0`, **confirmed by the user**. | yes |

---

## PR P1: `voxstrata serve` and the packages it needs

### Task 1: The `serve-1` contract

**Files:**
- Create: `crates/contracts/src/serve.rs`, `crates/contracts/tests/serve.rs`
- Modify:
  - `crates/contracts/src/lib.rs` (`pub mod serve;` and `pub fn schema_serve() -> schemars::Schema`);
  - `crates/contracts/examples/write-schemas.rs` (the entry `("serve-1.schema.json", contracts::schema_serve())`);
  - `schemas/serve-1.schema.json` (generated);
  - `crates/contracts/npm/build.mjs` (`['ServeMessage', 'SERVE']` in `CONSTANTS`).

**Interfaces:**
- Produces, in `contracts::serve`. Each type derives `Serialize`, `Deserialize`, `JsonSchema`, `Debug`, `Clone` and `PartialEq`.
  - `pub const SERVE_FORMAT: &str = "serve-1";`
  - `pub enum StoreState { Running, Done, Failed }`, serialized as `"running" | "done" | "failed"`.
  - `pub enum RunState { Starting, Running, Done, Failed, Stopped }`, in lowercase.
  - `pub struct ServeInfo { format: String /* "serve-1" */, voxstrata: String, formats: Vec<String>, runs: bool, max_runs: u32 }`.
  - `pub struct StoreEntry { path: String /* relative to <dir>, '/'-separated, the directory holding result.zarr */, format: String, written: u32, times: u32, state: StoreState }`.
  - `pub struct RunRequest { study: String, out: String }`.
  - `pub struct RunRecord { id: String, study: String, out: String, store: Option<String>, state: RunState, states: Vec<(RunState, String /* RFC 3339 */)>, exit: Option<i32>, log_tail: Vec<String> }`.
  - `#[serde(tag = "type", rename_all = "snake_case")] pub enum ServeMessage`, with variants:
    - `Info(ServeInfo)`;
    - `Stores { stores: Vec<StoreEntry> }`;
    - `Store(StoreEntry)`, the event of one store;
    - `Run(RunRecord)`, the event or answer of one run;
    - `Runs { runs: Vec<RunRecord> }`;
    - `RunRequest(RunRequest)`;
    - `Error { message: String }`.
  - Every JSON body of the API and every event is one `ServeMessage`. The schema's title is `ServeMessage`.

- [ ] **Step 1: Write the failing tests** in `crates/contracts/tests/serve.rs`:
  - `every_message_round_trips`: one value of each variant, through `serde_json` to text and back, equals itself.
  - `messages_carry_their_type`: `serde_json::to_value(ServeMessage::Store(..))["type"] == "store"`; likewise `"info"`, `"stores"`, `"run"`, `"runs"`, `"run_request"` and `"error"`.
  - `the_schema_is_written`: `schemas/serve-1.schema.json` equals `serde_json::to_string_pretty(&schema_serve()) + "\n"`.
  - `the_schema_validates_each_variant`: with `jsonschema`, each value of the first test validates.
- [ ] **Step 2: Run** `cargo nextest run -p contracts --test serve`. Expected: FAIL (no module `serve`).
- [ ] **Step 3: Implement** the types and `schema_serve()`. Run `cargo run -p contracts --example write-schemas`. Add the `build.mjs` constant.
- [ ] **Step 4: Run** `cargo nextest run -p contracts`, then `node crates/contracts/npm/build.mjs schemas /datam2/tmp/<tmp>/dist`. Expected: PASS; `dist` holds `SERVE = "serve-1"` in `FORMATS`.
- [ ] **Step 5: Commit** `feat(contracts): serve-1, the messages of voxstrata serve`.

### Task 2: `crates/serve`: the stores over HTTP

**Files:**
- Create:
  - `crates/serve/Cargo.toml`, with `axum`, `tokio` (rt-multi-thread, macros, signal, process, fs), `tower-http` (cors, compression-gzip, trace), `notify`, `serde_json`, `contracts`, `sha2`, `httpdate`, `log` and `anyhow`;
  - `crates/serve/src/lib.rs`, `crates/serve/src/stores.rs`, `crates/serve/src/files.rs`, `crates/serve/src/final_keys.rs`;
  - `crates/serve/tests/files.rs`, `crates/serve/tests/common/mod.rs`.
- Modify:
  - `crates/voxstrata/Cargo.toml` (`serve = { path = "../serve", optional = true }`, feature `serve` in `default`);
  - `crates/voxstrata/src/main.rs` (the subcommand `Serve(ServeArgs)`);
  - `Cargo.toml` (the workspace dependencies `axum`, `tokio`, `tower-http` and `notify`, at their current releases);
  - `about.toml` and `deny.toml`, if present, for the new licenses.

**Interfaces:**
- Produces, in `serve`:
  - `pub struct ServeConfig { dir: PathBuf, bind: SocketAddr, token: Option<String>, max_runs: u32, cors: Vec<String>, runner: PathBuf /* the binary runs use; default std::env::current_exe() */ }`.
  - `pub fn router(config: Arc<ServeConfig>, state: Arc<ServeState>) -> axum::Router`.
  - `pub async fn serve(config: ServeConfig) -> anyhow::Result<()>`.
  - `pub fn list_stores(dir: &Path) -> Vec<StoreEntry>`.
  - `pub fn resolve_inside(dir: &Path, rel: &str) -> Option<PathBuf>`.
  - `pub fn is_final(format: &str, key: &str, written: u32) -> bool`.
- `ServeArgs`:

  ```
  voxstrata serve <DIR> [--bind <ADDR>] [--token <FILE>] [--max-runs <N>] [--cors <ORIGIN>...]
  ```

  It refuses a non-loopback `--bind` without `--token` (exit 2, naming the flag).
- Routes of this task:
  - `GET /api` gives `ServeMessage::Info`.
  - `GET /api/stores` gives `ServeMessage::Stores`.
  - `GET /stores/<path>/<file>` serves the file with `Range` (206 and `Content-Range`; 416 past the end), `ETag` (the sha256 of the size and mtime) and `Last-Modified`. `Cache-Control` is `public, max-age=31536000, immutable` where `is_final(...)` holds, else `no-cache`.
- What a store is, for `list_stores`:
  - It is a directory under `<dir>`, at any depth, that holds `result.zarr/zarr.json`. `.voxstrata-serve` is skipped.
  - `format` is the root attributes' `version` (result/4) or `voxstrata.contract` (result/5).
  - `written` is the root attributes' `written`.
  - `times` is the length of the root attributes' output times. Read the key from `crates/contracts` `result.rs` and `result_voxel.rs`.
  - `state` is `running` when a run of this server writes it, else `done` when `written == times`, else `failed`.

- [ ] **Step 1: Verify which files are final, before any code.** Read the writers: result/4 in `crates/simulation` (the zarr writer; the order "chunks first, then `written`" of docs/contracts.md) and result/5 in `crates/voxel/src/store/mod.rs` (shards of one output time, and `written`). Write the rule as the doc comment of `final_keys.rs`. Final means: a chunk or shard key whose time index is below `written`, for the arrays the writer never rewrites. Never final: any `zarr.json`, result/4's extents arrays, `totals/`, `run`, and anything without a time index. Add a table of the immutable keys per format to the `serve-1` section of `docs/contracts.md` (Task 6 completes that section).
- [ ] **Step 2: Write the failing tests** in `crates/serve/tests/files.rs`. `common/mod.rs` writes synthetic stores: a `result.zarr/zarr.json` with the attributes `list_stores` reads, plus fake chunk files, no real data.
  - `stores_are_listed_with_format_written_and_state`: two stores (`a/`, `b/c/`) and a `.voxstrata-serve/` with a `result.zarr` inside. Expect exactly `a` and `b/c`, with their `written` and `times`.
  - `ranges_are_served`: `Range: bytes=2-5` gives 206, 4 bytes and `Content-Range: bytes 2-5/<len>`; `bytes=-4` gives the last 4; a start past the end gives 416.
  - `final_files_are_immutable_and_others_revalidate`: for each format, a key below `written` per the Step 1 table has `immutable`; the root `zarr.json`, an extents key and a key at `written` have `no-cache`. Both carry an `ETag`. `If-None-Match` with it gives 304.
  - `paths_outside_the_directory_are_refused` (Review Focus 3): `/stores/../x`, `/stores/%2e%2e/x`, `/stores//etc/passwd`, and a symlink `a/result.zarr/link` pointing to a file outside `<dir>`. Each gives 404, and the outside file's bytes never appear in a body.
  - `info_names_the_formats`: `GET /api` is `{"type":"info","format":"serve-1",...}`, and its `formats` contain `result/4` and `result/5`.
  - `a_public_bind_needs_a_token`: `ServeArgs` parsing with `--bind 0.0.0.0:8787` and no token is an error naming `--token`.
- [ ] **Step 3: Run** `cargo nextest run -p serve --test files`. Expected: FAIL.
- [ ] **Step 4: Implement** `stores.rs`, `files.rs`, `final_keys.rs` and `router`, then the subcommand in `main.rs`. Tests drive the router with `tower::ServiceExt::oneshot`, with no socket.
- [ ] **Step 5: Run** `cargo nextest run -p serve`, `cargo clippy -p serve -p voxstrata --all-targets -- -D warnings` and `cargo fmt --check`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(serve): voxstrata serve, the stores of a directory over HTTP`.

### Task 3: Events

**Files:**
- Create: `crates/serve/src/events.rs`, `crates/serve/tests/events.rs`
- Modify: `crates/serve/src/lib.rs` (the route, and the watcher started by `serve`)

**Interfaces:**
- Consumes: `list_stores` and `StoreEntry` (Task 2).
- Produces:
  - `pub struct ServeState { stores: RwLock<BTreeMap<String, StoreEntry>>, events: tokio::sync::broadcast::Sender<ServeMessage>, runs: Mutex<Runs> /* Task 4 */ }`.
  - `pub fn watch(config: Arc<ServeConfig>, state: Arc<ServeState>) -> anyhow::Result<WatchHandle>`.
  - `GET /api/events` returns `text/event-stream`. On connect it sends one `store` event per store and one `run` event per run. Then it sends one event per change, as `data: <ServeMessage JSON>\n\n`, and a comment `: keepalive` every 15 s.
- How changes are found:
  - `notify` watches `<dir>` recursively.
  - A change to any `result.zarr/zarr.json` re-reads that store's entry; an event goes out only if the entry differs.
  - A store directory that disappears sends `Store` with `state: failed` and `written` as last seen, then leaves the map.
  - With no `notify` backend (an error at start), a poll every 1 s does the same.

- [ ] **Step 1: Write the failing tests** in `tests/events.rs`. These use a real socket (`tokio::net::TcpListener` on port 0) and a client reading the stream with `reqwest` (a dev-dependency) or hyper.
  - `connect_gives_the_current_stores`: one store with `written` 1. The first event is a `store` event with `written` 1.
  - `a_new_output_time_is_announced_within_a_second`: rewrite the root `zarr.json` with `written` 2 (by a rename, as the writer does). An event with `written` 2 arrives within 1000 ms.
  - `a_removed_store_is_announced_as_failed`: delete the store's directory. A `store` event with `state` `failed` arrives within 1000 ms.
  - `a_store_written_by_another_process_is_seen`: create a new store directory after connecting. A `store` event for it arrives.
  - `polling_works_without_notify`: force the poll fallback (`ServeConfig` test hook `watch: Watch::Poll`). The second test passes the same way.
- [ ] **Step 2: Run** `cargo nextest run -p serve --test events`. Expected: FAIL.
- [ ] **Step 3: Implement** `events.rs` and the route.
- [ ] **Step 4: Run** `cargo nextest run -p serve`. Expected: PASS, and passing 10 times in a row (`--retries 0`, looped) to show the timing tests are stable.
- [ ] **Step 5: Commit** `feat(serve): events when a store gains an output time`.

### Task 4: Run control

**Files:**
- Create: `crates/serve/src/runs.rs`, `crates/serve/tests/runs.rs`, `crates/serve/tests/fake-run.sh` (the test runner)

**Interfaces:**
- Consumes: `ServeState`, `RunRecord`, `RunRequest`, `RunState`, `resolve_inside`.
- Produces:
  - `POST /api/runs` takes a `RunRequest`. It answers 201 with a `Run(RunRecord)`, 400 with `Error` (a bad path, an `out` that exists, a study that is not a file under `<dir>`), or 409 with `Error` when `max_runs` runs are going.
  - `GET /api/runs` gives `Runs`. `GET /api/runs/<id>` gives `Run`, or 404.
  - `DELETE /api/runs/<id>` sends SIGTERM, then SIGKILL after 10 s. The state becomes `stopped`.
  - The child is `<runner> run <dir>/<study> --out <dir>/<out>`, in the process group of its own, with stdout and stderr appended to `<dir>/.voxstrata-serve/runs/<id>/log.txt`.
  - `run.json` is rewritten at each change of state. `log_tail` is the last 20 lines.
  - The id is the start time, `YYYYMMDDTHHMMSS`, plus a counter.
  - The state goes from `starting` to `running` when `<dir>/<out>/result.zarr/zarr.json` appears. Then it is `done` on exit 0, `failed` on another exit, and `stopped` after a DELETE.
  - Each change also goes out as a `run` event.
  - Records of earlier processes are loaded at start. One left at `starting` or `running` by a server that died becomes `failed`, with `exit: null`.
  - With `max_runs` 0, every run route gives 404.

- [ ] **Step 1: Write the failing tests** in `tests/runs.rs`. `ServeConfig.runner` is `fake-run.sh`: it writes a synthetic store into `--out` with `written` 0, 1, 2 at 200 ms steps, then exits with `$FAKE_EXIT` (default 0). On SIGTERM it exits 143.
  - `a_run_starts_streams_and_ends_done`: POST, then events `starting`, `running`, and store events with `written` 1 and 2, then `done`.
  - `a_failed_run_keeps_its_record_and_log` (Review Focus 1): with `FAKE_EXIT=1` and the script removing its store before exiting, the state is `failed` and `exit` is 1. `GET /api/runs/<id>` still holds it, with its `log_tail`, and `/api/stores` no longer lists the store.
  - `a_run_is_stopped`: DELETE while running. The state is `stopped` within 2 s, and the process group is gone.
  - `a_run_request_outside_the_directory_is_refused` (Review Focus 3): `study: "../x.json"`, `study: "/etc/passwd"`, `out: "../o"` and `out: "a/../../o"` each give 400, and nothing is created outside `<dir>`.
  - `max_runs_is_held`: with `max_runs` 1, a second POST while one runs gives 409.
  - `records_survive_a_restart`: a new router on the same `<dir>` lists the earlier run. A record left `running` loads as `failed`.
  - `runs_are_off_with_max_runs_zero`: POST gives 404.
- [ ] **Step 2: Run** `cargo nextest run -p serve --test runs`. Expected: FAIL.
- [ ] **Step 3: Implement** `runs.rs` with `tokio::process`, a process group (`CommandExt::process_group(0)`) and signals through `nix` or `libc`.
- [ ] **Step 4: Run** `cargo nextest run -p serve`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(serve): start, follow and stop runs`.

### Task 5: Access: token and CORS

**Files:**
- Create: `crates/serve/src/access.rs`, `crates/serve/tests/access.rs`

**Interfaces:**
- Produces: a middleware layer.
  - With a token, every route needs `Authorization: Bearer <token>`; otherwise 401 with `WWW-Authenticate: Bearer realm="voxstrata serve"` and an `Error` body. The comparison runs in constant time.
  - `OPTIONS` preflights pass without a token.
  - CORS allows the `--cors` origins and the methods GET, POST, DELETE and OPTIONS. It allows the headers `authorization`, `range`, `content-type`, `if-none-match`, and exposes `content-range`, `etag` and `content-length`.
  - The token file is one line; surrounding whitespace is trimmed; an empty file is refused at start.

- [ ] **Step 1: Write the failing tests:**
  - `requests_without_the_token_are_refused`: 401 on `/api`, `/api/events` and `/stores/...`.
  - `the_token_opens_every_route`.
  - `a_preflight_passes_without_the_token`: an `OPTIONS` request from an allowed origin gives 204 with `access-control-allow-headers` containing `authorization` and `range`.
  - `other_origins_get_no_cors_headers`.
  - `the_token_is_never_taken_from_the_query`: `/api?token=<token>` gives 401.
  - `an_empty_token_file_is_refused`.
- [ ] **Step 2: Run** `cargo nextest run -p serve --test access`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo nextest run -p serve`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(serve): a token beyond localhost, CORS for the viewer's site`.

### Task 6: A real run through the server, and the docs

**Files:**
- Create: `crates/voxstrata/tests/serve.rs`, `docs/serve.md`
- Modify:
  - `docs/contracts.md` (a section `serve-1`: routes, messages, events, the immutable keys of Task 2 Step 1, access);
  - `zensical.toml` (the nav entry for `serve.md` under usage);
  - `docs/index.md` (one line on watching runs);
  - `scripts/check.sh`, if new crates need listing.

**Interfaces:**
- Consumes: the `voxstrata` binary built by the test harness (as `crates/voxstrata/tests/cli.rs` finds it), and `testdata/golden/fem-2d-lobule.study.json` and `voxel-lobule.study.json`.

- [ ] **Step 1: Write the failing test** `serve_streams_a_real_run`, once per golden study:
  - Start `voxstrata serve <tmp>` on port 0 (the subcommand prints `listening on <addr>` as its first stdout line), with the study copied into `<tmp>`.
  - POST a run. Read events until `done`.
  - Expect one `store` event per output time, with `written` rising by 1 to `times`.
  - While events arrive, every file that `is_final` calls final when first seen keeps the sha256 it had then, until the end. This checks Task 2 Step 1 against the real writers.
  - At the end, a range read of the root `zarr.json` through the server equals the file's bytes.
- [ ] **Step 2: Run** `cargo nextest run -p voxstrata --test serve`. Expected: FAIL (the subcommand prints no address).
- [ ] **Step 3: Implement** the `listening on` line. Write `docs/serve.md`: start, watch from the viewer (its site URL and `?store=http://127.0.0.1:8787/`), start runs, the token, CORS, and a Caddy reverse proxy for TLS (a 5-line Caddyfile). Write the contracts section.
- [ ] **Step 4: Run** the test, then `uvx --from zensical==0.1.3 zensical build --clean --strict`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(serve): a real run through the server; docs`.

### Task 7: The wasm package: the HCC inputs and the levels of a voxel image

**Files:**
- Create:
  - `crates/voxel-core/src/multiscale.rs` (moved with `git mv` from `crates/voxel/src/store/multiscale.rs`; `rayon` behind voxel-core's existing `parallel` feature);
  - `crates/voxel-core/tests/multiscale.rs` (the moved tests).
- Modify:
  - `crates/voxel/src/store/mod.rs` (`use voxel_core::multiscale`), `crates/voxel/src/store/` (the module list), and `crates/voxel/Cargo.toml` (`voxel-core` with `parallel`);
  - `crates/voxstrata-wasm/src/voxel.rs` and `src/lib.rs` (the export `voxstrata_voxel_levels`);
  - `wasm/js/voxstrata.mjs` and `voxstrata.d.ts` (`VoxelSimulation.levels`);
  - `scripts/contract/pack-wasm.sh` (`live/hcc/`: the files of `testdata/studies/hcc_browser` the viewer's `src/live/hcc.ts` loads; list them from its `base` URL loads);
  - `wasm/js/test/` (a test).

**Interfaces:**
- Produces:

  ```ts
  levels(id: string): { dims: [number, number, number]; values: Float32Array }[]
  ```

  This is a method of `VoxelSimulation`. It returns levels 1 to L of image `id` at the current output time, by `multiscale::coarse_levels` with the weight the native writer passes for that image (moved beside it where it lives in `crates/voxel`). An image whose level 0 fits one chunk gives `[]`. The values are float32, as stored, and NaN where the weight is 0.
- Produces: `@voxstrata/wasm/live/hcc/<file>` for each HCC input.

- [ ] **Step 1: Write the failing tests:**
  - In `wasm/js/test/levels.test.mjs`:
    - `levels_of_a_one_chunk_grid_are_none`: the HCC study at grid 20 gives `[]`.
    - `levels_match_the_native_store`: a voxel study whose grid exceeds 64 (`testdata/golden/voxel-lobule.study.json` if its grid exceeds 64, else a copy with a finer `voxel_um`). Read level 1 of a field at the first output from the native run's store (`VOXSTRATA_NATIVE` from `artifacts.env`, run into a temp dir). It equals `levels(id)[0].values` bit for bit, NaN included.
  - In `wasm/js/test/package.test.mjs`, extended: `the_hcc_inputs_are_packed`: each file listed in Step 3 is in the tarball under `live/hcc/`.
- [ ] **Step 2: Run** `npm test --prefix wasm/js -- levels package` after `scripts/wasm/build.sh`. Expected: FAIL.
- [ ] **Step 3: Implement** the move, the export, the JS method and the pack list.
- [ ] **Step 4: Run** `cargo nextest run -p voxel -p voxel-core` (the store's byte-equality tests, such as `a_level_written_shard_by_shard_is_the_bytes_of_a_write_of_the_whole_level`, still pass), `scripts/wasm/build.sh`, `npm test --prefix wasm/js`, and `scripts/contract/pack-wasm.sh` into a temp dir. Expected: PASS.
- [ ] **Step 5: Commit** `feat(wasm): the levels of a voxel image, and the HCC inputs in the package`. Hand over for C-a, then C-b.

## PR P2: the viewer reads sources

### Task 8: The viewer on the packages, nothing reached by path

**Files:**
- Create:
  - `viewer/test/boundary.test.ts`;
  - `viewer/public/` (the icons moved with `git mv` from `docs/assets/brand/voxstrata-viewer/`; this site's docs keep a copy only if a page of this site uses them; check with `rg`).
- Modify:
  - `viewer/package.json` (`"@voxstrata/contract": "0.2.0-rc.3"` in devDependencies, `"@voxstrata/wasm": "0.2.0-rc.3"` in dependencies) and the lock;
  - `viewer/vite.config.ts` (`publicDir: 'public'`, and no `server.fs.allow` of `../testdata`);
  - `viewer/src/live/hcc.worker.ts` (types from `@voxstrata/wasm`);
  - `viewer/src/live/hcc.ts` (inputs from the package's `live/hcc/`, copied by the build as the `.wasm` files are);
  - `viewer/src/live/study.ts` (`@voxstrata/wasm/live/demo.study.json` and the slab scenes);
  - `viewer/src/live/run.ts`;
  - `viewer/test/hcc.test.ts`, `viewer/test/live-study.test.ts` (deleted, as 2026-12-12 Task 15 says);
  - `viewer/test/zarr-source.test.ts` and `zarr-info.test.ts` (golden stores from `@voxstrata/contract/golden/` via a helper `goldenDir`, as 2026-12-12 Task 14 defines);
  - `scripts/wasm/bundle.sh` (wasm files from `viewer/node_modules/@voxstrata/wasm`).

**Interfaces:**
- Produces: `goldenDir(name)` and `copyGolden(name, into)` in `viewer/test/golden.ts`, with the signatures of 2026-12-12 Task 14.

- [ ] **Step 1: Write the failing test** `no_code_reaches_outside_the_viewer`. It scans `viewer/{src,voxel,test,e2e,scripts,bench}/**/*.{ts,vue,mjs}` and `vite.config.ts` for import specifiers and file paths that resolve outside `viewer/`. Allowed for now: `e2e/global-setup.ts` and `e2e/live-site.ts`, until Task 17. The test lists each offender with its file and line.
- [ ] **Step 2: Run** `npm test --prefix viewer -- boundary`. Expected: FAIL, listing today's seams (the spec's coupling map).
- [ ] **Step 3: Implement** the moves to the packages and to `public/`.
- [ ] **Step 4: Run** in `viewer/`: `npm run lint && npm run typecheck && npm test`, and `npx playwright test --project=e2e e2e/live.spec.ts e2e/hcc-live.spec.ts e2e/info-live.spec.ts e2e/site.spec.ts`. Expected: PASS, with the unit count equal to before minus `live-study.test.ts`'s tests.
- [ ] **Step 5: Commit** `refactor(viewer): the packages instead of paths into the simulator`.

### Task 9: Updates: pushed by a server, polled otherwise

**Files:**
- Create: `viewer/src/source/updates.ts`, `viewer/test/updates.test.ts`, `viewer/test/sse-server.ts` (a test helper: a Node `http` server speaking `serve-1` for unit tests)
- Modify: `viewer/src/ui/ResultViewer.vue` (`poll()` replaced by `updatesFor`; the wording "written" or "computed" from `source.kind`, as today), `viewer/src/source/types.ts`

**Interfaces:**
- Produces, in `updates.ts`:
  - `export interface Update { written: number; state: 'running' | 'done' | 'failed' | 'stopped' }`.
  - `export interface Updates { subscribe(fn: (u: Update) => void): () => void; close(): void }`.
  - `export function pollUpdates(source: ResultSource, ms = 5000): Updates`: today's polling. It calls `source.refresh()`, emits `{written, state}` and stops once complete.
  - `export async function serverOf(href: string, fetch: RequestFetch): Promise<ServerRef | undefined>`. `ServerRef` is `{ base: string; store: string; generation?: string }`, `store` being the `StoreEntry.path`. It reads `GET <origin of href>/api` once, and gives a result only for `type: 'info'` with `format: 'serve-1'` and an href of one of the two forms the server serves: `<base>/g/<generation>/stores/<store>/result.zarr` (a `StoreEntry.href`, the one to read: its final keys are cached `immutable`) or `<base>/stores/<store>/result.zarr` (pasted by hand, never cached; the viewer then relists `/api/stores` and reopens on the entry's `href`). Any failure gives `undefined`: an HTML 404, a CORS error, JSON of another kind, or a timeout of 3 s.
  - `export function serverUpdates(server: ServerRef, source: ResultSource, fetch: RequestFetch): Updates`. It reads `/api/events` with `fetch` and a stream reader (the token goes in the `Authorization` header, Task 10). On a `store` event for its store, it calls `source.refresh()` and then emits; `written` is taken as the maximum seen within a generation. A `store` event with a new `generation` (the store was made again; a result/4 store's generation also changes once right after it is created), or a 410 Gone from any read under `g/<generation>/`, means: relist `/api/stores`, reopen the source on the new `href`, then emit. A `store` event with state `failed` means the store vanished or its run ended short: emit and end. On a `run` event whose `store` is its store and whose state is `stopped` or `failed`, it emits that state and ends. A stream the server ends (it does on shutdown and when a client falls behind) reconnects with back-off 1, 2, 4, 8 s, capped at 30 s, and catches up with the connect snapshot plus one `refresh()`.
  - `export async function updatesFor(source: ResultSource, fetch: RequestFetch): Promise<Updates>`. It uses the server if `serverOf` finds one; else, for a live source, the source's own updates (Task 13); else `pollUpdates`.

- [ ] **Step 1: Write the failing tests** in `updates.test.ts`, against `sse-server.ts` and a golden store served by `scripts/serve.ts`:
  - `a_server_store_follows_its_events`: the helper announces `written` 2. `refresh` is called once, and the update carries 2 within 200 ms.
  - `server_updates_reconnect_and_catch_up` (Review Focus 2): drop the connection, announce `written` 3 while disconnected, then accept again. One update with 3 arrives after the reconnect, and none is missed or repeated out of order.
  - `a_new_generation_reopens_the_store`: a `store` event with another `generation` and `href`, and a 410 from a read under the old one, each lead to one relist and a reopen on the new `href`; `written` restarts from the new generation's value.
  - `written_never_falls_within_a_generation`: an event with a lower `written` of the same generation after a higher one gives no update.
  - `a_store_that_disappears_ends_its_updates_as_failed` (Review Focus 1): a `store` event with `state` `failed` gives one update `failed`. Then the updates end; `refresh` is not called again and no request repeats.
  - `a_static_host_falls_back_to_polling` (Review Focus 4): `/api` answering an HTML 404, a CORS-like network error, or `{"type":"other"}` makes `updatesFor` return polling, without an error surfaced.
  - `a_finished_store_is_not_polled`: `written == times` gives one `done` and no further requests.
- [ ] **Step 2: Run** `npm test --prefix viewer -- updates`. Expected: FAIL.
- [ ] **Step 3: Implement** `updates.ts`, and switch `ResultViewer.vue` to it. A `failed` or `stopped` update shows "the run failed" or "the run was stopped" in the place where "written so far" shows today.
- [ ] **Step 4: Run** `npm run lint && npm run typecheck && npm test`, and `npx playwright test --project=e2e e2e/shell.spec.ts e2e/shell-voxel.spec.ts` (the existing tests of growing stores). Expected: PASS.
- [ ] **Step 5: Commit** `feat(viewer): updates pushed by voxstrata serve, polling elsewhere`.

### Task 10: The token

**Files:**
- Create: `viewer/src/source/token.ts`, `viewer/test/token.test.ts`
- Modify: `viewer/src/source/location.ts` (`readerOf` wraps `fetch` with the token of the request's origin), `viewer/src/source/updates.ts`, `viewer/src/main.ts` (reads `#token=` and removes it from the address bar with `history.replaceState`), and the open dialog (`viewer/src/ui/`, the component that takes a store URL) with a password field shown after a 401

**Interfaces:**
- Produces:
  - `tokenFor(origin: string): string | undefined`, read from `sessionStorage['voxstrata-token:' + origin]`.
  - `setToken(origin: string, token: string): void`.
  - `withToken(fetch: RequestFetch): RequestFetch`, which adds `Authorization: Bearer` when a token exists for the request's origin, and never adds anything to the URL.
  - `class TokenRefused extends Error { origin: string }`, thrown on a 401 with `WWW-Authenticate: Bearer realm="voxstrata serve"`.

- [ ] **Step 1: Write the failing tests:**
  - `the_token_goes_in_a_header_of_its_origin_only`: a request to the origin carries the header; one to another origin does not; no URL contains the token.
  - `a_refused_token_asks_once` (Review Focus 5): a 401 gives one `TokenRefused` naming the origin; the store open rejects with it; no request repeats on its own.
  - `the_fragment_token_is_kept_and_removed`: `#token=abc` sets it for the page's store origin, and `location.hash` becomes empty.
  - `the_token_never_reaches_local_storage`: after `setToken`, `localStorage` is untouched.
- [ ] **Step 2: Run** `npm test --prefix viewer -- token`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `npm run lint && npm run typecheck && npm test`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(viewer): a token for voxstrata serve, in a header only`.

### Task 11: The server dialog, and the replay server

**Files:**
- Create:
  - `viewer/src/ui/ServerStores.vue` (the list of a server's stores and runs; start a run; stop a run);
  - `viewer/src/source/server.ts` (the client of `/api/stores` and `/api/runs`);
  - `viewer/scripts/replay-serve.ts` (the replay server);
  - `viewer/test/replay-serve.test.ts`, `viewer/test/server.test.ts`, `viewer/e2e/serve.spec.ts`.
- Modify: `viewer/src/main.ts` (`?store=<server root>` opens `ServerStores`), `docs/viewer.md` (opening a server, starting a run)

**Interfaces:**
- Produces:
  - In `server.ts`, against `serve-1` with types from `@voxstrata/contract` (0.2.0-rc.3 or later): `listStores(base: string, fetch: RequestFetch): Promise<StoreEntry[]>`, `listRuns(base, fetch)`, `startRun(base, request: RunRequest, fetch): Promise<RunRecord>` and `stopRun(base, id, fetch)`. Stores open on their `href` (`g/<generation>/stores/<path>/result.zarr`, relative to the base). A POST carries `Content-Type: application/json`. `RunRequest` has `study` and `out`, and optional `engine` (`fem` or `voxel`), `voxel_um` (only with `voxel`) and `threads`; the run dialog offers them. `RunRecord.states` is a list of `{ state, at }`. A run of the server that outlived a restart of the server is listed `running` (adopted) and can be stopped.
  - `node --experimental-strip-types viewer/scripts/replay-serve.ts --store <golden dir>... [--step-ms 500] [--port 0] [--token <t> | --no-token]`. It prints `listening on <url>`, then `viewer: <url>` as `voxstrata serve` does. It serves each store under `/g/<generation>/stores/<name>/result.zarr` (final keys `immutable`, an older generation 410) and `/stores/<name>/result.zarr` (no-cache), with ranges, and lists each with `generation` and `href`. It starts each at `written` 0, by rewriting the served root attributes, and raises `written` by 1 every `step-ms`, with the matching `store` events.
  - With `--runs`, a POST "starts" a replay of the named golden store as a run (states `starting`, `running`, `done`).
  - It implements `/api`, `/api/stores`, `/api/events` and `/api/runs` with the access rules of `voxstrata serve` as shipped in P1 (docs/serve.md and the `serve-1` section of docs/contracts.md): a token unless `--no-token`, the loopback Host check, the Origin check on other methods than GET, HEAD and OPTIONS, `application/json` on POST, CORS for listed origins. Chunks above `written` answer 404, as an unwritten chunk does.

- [ ] **Step 1: Write the failing tests:**
  - `replay-serve.test.ts`:
    - `every_replay_message_validates_against_the_pinned_schema`: each `/api*` body and event validates against `@voxstrata/contract/schemas/serve-1.schema.json`, with `ajv` as a devDependency.
    - `the_replay_raises_written_to_the_end`.
    - `unwritten_chunks_are_absent`.
  - `server.test.ts` (on the replay server): `stores_and_runs_are_listed`, `a_run_is_started_and_stopped`.
  - `e2e/serve.spec.ts` (Playwright, replay server started in the spec with `fem-2d-lobule` and `voxel-lobule`):
    - `a_server_root_lists_its_stores`;
    - `a_store_of_a_server_streams_its_output_times`: the time bar gains each output time, within 1.5 s of each step at `--step-ms 1000`; `data-written` on `.viewer` rises;
    - `a_run_started_from_the_viewer_streams`;
    - `a_stopped_run_says_so`.
    - One more test, `the_real_server_streams_a_run`, uses `target/release/voxstrata serve` and is skipped when the binary is absent. Task 21 deletes it; the canary covers it.
- [ ] **Step 2: Run** `npm test --prefix viewer -- replay-serve server`, then `npx playwright test --project=e2e e2e/serve.spec.ts`. Expected: FAIL.
- [ ] **Step 3: Implement.** The dialog follows the existing open dialog's style. Check it in Chrome (chrome-devtools-axi, 1400 and 900 px, light and dark). Pixel care applies: alignment, spacing, focus rings and keyboard use (Enter starts, Escape closes).
- [ ] **Step 4: Run** `npm run lint && npm run typecheck && npm test` and the spec. Expected: PASS.
- [ ] **Step 5: Commit** `feat(viewer): the stores and runs of a server; the replay server for the tests`.

### Task 12: Readers by URL scheme (the seam for the fast path)

**Files:**
- Create: `viewer/src/source/readers.ts`, `viewer/test/readers.test.ts`
- Modify: `viewer/src/source/location.ts` (`readerOf` consults the registry first), `viewer/voxel/bricks/pool.ts` and `decode.worker.ts` (a location whose scheme is registered is sent to the workers as its string; the workers import `readers.ts`, so built-in and registered schemes resolve there too)

**Interfaces:**
- Produces:

  ```ts
  type ReaderFactory = (href: string, fetch: RequestFetch) => zarr.AsyncReadable
  function registerReader(protocol: string, factory: ReaderFactory): void
  function readerFor(href: string): ReaderFactory | undefined
  ```

  `protocol` is written with its colon, for example `'bricks+https:'`. Registering the same protocol twice throws.

- [ ] **Step 1: Write the failing tests:**
  - `a_registered_scheme_opens_a_golden_store`: register `test-mem:` with a reader over the files of `goldenDir('voxel-lobule')` in memory. `openResult('test-mem://voxel-lobule')` opens, and a brick read through the decode pool (the pool's Node adapter, as the existing pool tests use) equals the same brick read over HTTP.
  - `the_built_in_schemes_are_unchanged`: `https:` and folder locations take today's readers.
  - `a_scheme_registers_once`.
- [ ] **Step 2: Run** `npm test --prefix viewer -- readers`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `npm run lint && npm run typecheck && npm test`, and `npx playwright test --project=e2e e2e/voxel-slice.spec.ts e2e/shell-voxel.spec.ts`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(viewer): store readers by URL scheme, the seam for a brick service`.

### Task 13: Browser runs write in-memory stores

**Files:**
- Create:
  - `viewer/src/source/memory-store.ts`;
  - `viewer/src/live/result4-writer.ts` (the result/4 writing core, moved out of `viewer/scripts/fixture-result.ts`'s `writeStore`, which then calls it);
  - `viewer/src/live/voxel-writer.ts` (from `viewer/src/live/hcc-store.ts`, generalized);
  - `viewer/test/memory-store.test.ts`, `viewer/test/browser-run.test.ts`.
- Modify:
  - `viewer/src/source/live.ts` (the frames go; `createLiveSource` opens `openZarrResult` over the memory store with `kind: 'live'` and returns its `Updates`);
  - `viewer/src/source/zarr.ts` (`openZarrResult(location, { kind?: 'store' | 'live' })`);
  - `viewer/src/live/hcc-store.ts` (uses `voxel-writer.ts`);
  - `viewer/src/live/hcc.worker.ts` and the lobule demo's worker in `docs/demo/lobule/worker.mjs` (post chunks as transferred buffers, `{type: 'chunks', files: [path, ArrayBuffer][]}`, then `{type: 'written', written, state}`).

**Interfaces:**
- Produces:
  - `class MemoryStore implements zarr.AsyncReadable`, with `get`, `getRange`, `put(key: string, bytes: Uint8Array): void` and `delete(key: string): void`.
  - `writeResult4Frame(store: MemoryStore, frame: FrameMessage, meta: ResultMeta): void` and `writeResult4Mesh(store, mesh: MeshMessage): void`.
  - `writeVoxelOutput(store: MemoryStore, image: string, t: number, level0: Float32Array, dims: [number, number, number], levels: { dims; values }[]): void`. It cuts the data into 64³ chunks; zero chunks are not stored, as the native writer does; `levels` comes from Task 7's `levels(id)`, which gives `[]` for a grid of one chunk, whatever the model, and throws for an exclusive grid above 64 per axis (the exclusive model has no defined coarse levels yet). The viewer's exclusive grids stay at most 60 per axis; a larger exclusive grid, if ever offered, writes level 0 only.
  - `LiveSource` keeps `close()`, and gains `updates: Updates`.

- [ ] **Step 1: Write the failing tests:**
  - `memory-store.test.ts`: `get_and_ranges_read_what_was_put`; `a_missing_key_is_undefined`.
  - `browser-run.test.ts`:
    - `a_fem_run_in_memory_reads_as_the_golden_store`: replay `fem-2d-lobule`'s mesh and rows as worker messages into a memory store. `openZarrResult` over it gives the same `times`, `layers()`, `field(id, t)` for every field and time, `extents` and `meta` as `openResult(goldenDir('fem-2d-lobule'))`.
    - `a_voxel_run_in_memory_reads_as_the_golden_store`: the same for `voxel-lobule`, with levels taken from its store. Each brick at each level and time equals the golden one's.
    - `a_grid_beyond_one_chunk_is_cut_into_chunks`: a 130³ image gives 27 chunks at level 0, and the levels passed.
    - `updates_follow_the_worker`: `written` messages give updates in order, then `done`.
- [ ] **Step 2: Run** `npm test --prefix viewer -- memory-store browser-run`. Expected: FAIL.
- [ ] **Step 3: Implement**, and delete the frame code of `live.ts`.
- [ ] **Step 4: Run** `npm run lint && npm run typecheck && npm test`, then `npx playwright test --project=e2e e2e/live.spec.ts e2e/hcc-live.spec.ts e2e/info-live.spec.ts e2e/flow2d.spec.ts e2e/site.spec.ts`, and the live timing gate `npx playwright test --project=perf e2e/live-slab.perf.ts`. Expected: PASS, with the gate within its bound.
- [ ] **Step 5: Commit** `refactor(viewer): runs in the browser write the stores every other source reads`.

### Task 14: An object-storage store opens by URL

**Files:**
- Create: `viewer/e2e/object-storage.spec.ts`, `viewer/scripts/s3-local.ts` (it starts a local S3-compatible endpoint for the test)
- Modify: `docs/viewer.md` (opening a store on S3: the CORS rule a bucket needs, with an example JSON)

**Interfaces:**
- Produces: `s3-local.ts` starts MinIO from `minio/minio` in Docker when `docker` is on `PATH`, else is skipped with a reason. It creates a bucket with the CORS rule of the docs, uploads `voxel-lobule` and `fem-2d-lobule`, and prints their URLs.

- [ ] **Step 1: Write the failing spec** `a_store_on_object_storage_opens_and_draws`, for both stores: the viewer opened with `?store=<bucket URL>` reaches `data-state="ready"` and draws the first time (`data-drawn` set). Requests use explicit ranges, not suffix ranges, as `index-fetch.ts` makes them.
- [ ] **Step 2: Run** `npx playwright test --project=e2e e2e/object-storage.spec.ts`. Expected: FAIL (no script).
- [ ] **Step 3: Implement** the script and the docs section.
- [ ] **Step 4: Run** the spec. Expected: PASS, or skipped with a reason when there is no Docker.
- [ ] **Step 5: Commit** `test(viewer): a store on S3-compatible storage opens by URL`. Hand over for C-c.

## The viewer bootstrap (local until C10)

### Task 15: The extraction

As 2026-12-12 Task 12, on a fresh clone of main after C-c, with these changes:
- The kept paths add `docs/demo/hcc/`, `docs/viewer/voxel/` and the viewer design documents and plans of December (`--path-glob 'docs/superpowers/specs/*viewer*'` and plans, which already covers them).
- The tool is `uvx --from git-filter-repo git-filter-repo` (the current release).

- [ ] **Step 1: Run** the clone and the filter.
- [ ] **Step 2: Verify** with that task's three equalities. Also check that `viewer/public/` arrived at `public/`.
- [ ] **Step 3: Record** the numbers for the controller.

### Task 16: The layout of the viewer repository

As 2026-12-12 Task 13, with the pins already in `package.json` (Task 8). Additional files: `docs/serve.md` gets a short page "Watching runs" that links to the simulator's `serve.md`.

- [ ] **Step 1: Run** that task's steps, with tests and lint run locally instead of on hu-gpu. Expected: PASS.
- [ ] **Step 2: Commit** `chore: the viewer on its own: layout, site and the pinned packages`.

### Task 17: The tests without the binary

As 2026-12-12 Task 14 (the tests `every_golden_case_opens_with_its_reader`, `the_formats_read_equal_the_pinned_contract`, and the rest), with these changes:
- `e2e/global-setup.ts` copies the golden stores (Task 8's `goldenDir` exists already).
- `boundary.test.ts` loses its two allowances (`global-setup.ts`, `live-site.ts`).
- `e2e/serve.spec.ts` loses `the_real_server_streams_a_run`.

- [ ] **Step 1: Run** `npm test -- boundary contract contract-types`. Expected: FAIL until the steps below.
- [ ] **Step 2: Implement.** Then run `npm run lint && npm run typecheck && npm test && npm run e2e`, with no `target/` anywhere and no `voxstrata` on `PATH`. Expected: PASS; the e2e count is P2's minus 1.
- [ ] **Step 3: Commit** `test: the readers against the golden stores of the pinned contract`.

### Task 18: The live runs and the showcase on the packages

As 2026-12-12 Task 15. `showcase.lock.json` pins `voxstrata-showcase-0.2.0-rc.3.tar` from the rc.3 release assets. The live inputs come from `@voxstrata/wasm/live/` already (Task 8).

- [ ] **Steps:** that task's Steps 1 to 5, run locally. Look at the showcase pages in Chrome against screenshots taken on this repository's site before C-c.

### Task 19: An S3 job

**Files:**
- Create: in `.github/workflows/ci.yml` (Task 20), the job `object-storage`, with MinIO as a service container, running `e2e/object-storage.spec.ts`.

- [ ] **Step 1: Run** `uvx --from actionlint-py actionlint`. Expected: PASS. The job is proven in C10's first CI run.

### Task 20: The viewer's CI and release automation

As 2026-12-12 Task 16, with these changes:
- `ci.yml` adds the job `object-storage` (Task 19).
- The `e2e` job runs `e2e/serve.spec.ts` on the replay server.
- `docs.yml` uses `showcase.lock.json` at rc.3.

- [ ] **Steps:** that task's Steps 1 to 5. The hand-over is for C10 and C11.

## PR S3: the viewer leaves the simulator

### Task 21: Remove the viewer

As 2026-12-12 Task 17, with these changes:
- Also delete `docs/demo/hcc/`, `docs/viewer/voxel/` and `viewer/e2e/serve.spec.ts`'s real-server test (it goes with `viewer/`).
- The canary job also builds `voxstrata`, starts `voxstrata serve` on a golden study's directory, and runs the viewer's `e2e/serve.spec.ts` with `VOXSTRATA_VIEWER_SERVE_URL` pointing at it. The spec gains that variable: when set, it uses the URL instead of starting the replay server.
- For each removed page of this site, a redirect page at the same path: `docs/viewer/**/index.md` and `docs/demo/**/index.md` become one-line pages that use the theme's redirect (meta refresh, a canonical link, and a two-line script keeping the hash). They point to the same page on `https://matthiaskoenig.github.io/voxstrata-viewer/`. The table of old and new paths is in `docs/redirects.md`, which is not in the nav.

- [ ] **Step 1: Run** the deletions and edits.
- [ ] **Step 2: Run** that task's `rg` check. Then fetch each redirect page of a local `zensical build` and check its target. Expected: every old page redirects to its new address.
- [ ] **Step 3: Run** `zensical build --clean --strict`, `actionlint` and `scripts/check.sh --fast`. Expected: PASS.
- [ ] **Step 4: Commit** `chore: the viewer moves to voxstrata-viewer`.

### Task 22: The simulator's site and README without the viewer

As 2026-12-12 Task 18. `README.md` and `docs/index.md` also say how to watch runs: `voxstrata serve` plus the viewer's site.

- [ ] **Steps:** that task's Steps 1 to 3. The full check runs locally (`scripts/check.sh`). The hand-over is for C12.

---

## Self-review

1. **Spec coverage:**
   - Goal 1 (two repositories, one direction): Tasks 8, 15 to 17, 21 and 22.
   - Goal 2 (every source is a store, one loading path): Tasks 9, 12 and 13.
   - Goal 3 (watch over the network, start and stop runs): Tasks 2 to 6 and 11.
   - Goal 4 (browser runs, with pyramids): Tasks 7 and 13.
   - Goal 5 (object storage): Tasks 14 and 19.
   - Goal 6 (the seam for B): Task 12.
   - The contract `serve-1`: Task 1. Access: Tasks 5 and 10. Caching and the check of final files: Task 2 Step 1, verified on real runs in Task 6.
   - Run records and lifecycle: Task 4.
   - Testing without the other side: Tasks 11, 17 and 21 (the canary).
   - The order of the work: the PR boundaries and C-a to C15.
   - Redirects: Task 21.
   - The fast path B itself is a non-goal; its prerequisites are Tasks 12 and 14.
2. **Step scan:** every test step names its tests and assertions, every code step its file and interface. Tasks 15 to 22 point to 2026-12-12 tasks whose steps are already that specific, and list only what changes.
3. **Type consistency:**
   - `ServeMessage`, `StoreEntry`, `RunRecord`, `RunRequest`, `StoreState` and `RunState` (Task 1) are used in Tasks 2 to 6 and, through `@voxstrata/contract`, in Tasks 9 to 11.
   - `Update` and `Updates` (Task 9) are used in Task 13.
   - `RequestFetch` is the existing type of `index-fetch.ts`.
   - `goldenDir` and `copyGolden` (Task 8) are used in Tasks 11 to 14 and 17.
   - `levels(id)` (Task 7) is used in Task 13.
   - `registerReader` (Task 12) is the seam the spec names.
4. **Review Focus:** five lines, each pinned by a named test in Tasks 2, 4, 9 and 10.
5. **Proportion:** the plan is about the spec's length. It holds interfaces, test names and commands, and no bodies.
