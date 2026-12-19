# The cube trees in the viewer, voxstrata's part: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `voxstrata serve` lists and serves `geometry/1` stores beside result stores, and
`scripts/examples/cube_trees.sh` makes, checks and packs the five `Cube_quad` stores for the
viewer's site and for local serving.

**Architecture:** The server's notion of a store becomes "a store directory" (`result.zarr`,
`geometry.zarr` or `<name>.geometry.zarr`) instead of "a directory holding `result.zarr`"; result
entries keep their `path` and `href`, geometry entries name the store directory itself. A
geometry store is never rewritten in place, so all its files are final under its generation. The
example script follows `scripts/examples/vessels_ged.sh`: build, import, check, pack
deterministically, print the release command and the viewer's pins.

**Tech Stack:** Rust (axum, tokio, notify, serde, schemars), bash, Python 3.11 (the store check),
jq.

**Spec:** `docs/superpowers/specs/2026-12-18-cube-trees-viewer-design.md` (section "voxstrata").
The viewer's part is `docs/superpowers/plans/2026-12-18-cube-trees-viewer.md`.

## Global Constraints

- Build env: `. deps/install/native-check/env.sh; export CARGO_TARGET_DIR=/datam2/builds/voxstrata-cube-trees/target`
  (`deps/install/native-check` is a link to the shared native build; never rebuild or modify it).
- Checks: `cargo nextest run -p serve -p contracts`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo fmt --all --check`, comment width 100 (`scripts/check.sh --fast` runs them all; the full
  `scripts/check.sh` at the end of the plan, with
  `PATH=/datam2/cache/cargo-about-0.9.3/bin:$PATH`).
- Schemas are generated: `cargo run -p contracts --example write-schemas`, then commit `schemas/`.
- `serve-1` keeps its name: the change is additive. Result store entries, routes and headers do not
  change in any byte.
- The geometry format string is `contracts::GEOMETRY_VERSION` (`"geometry/1"`); never a literal.
- The sets are read only: `CUBE_TREES=/data/koeniglab/vascular_trees/julia`, `Cube_quad_<n>` for
  n in 10, 100, 1000, 10000, 100000. Nothing is written under `/data`.
- Large outputs go under `/datam2/builds/voxstrata-cube-trees/`; temporary files under
  `mktemp -d /datam2/tmp/agent.XXXXXXXX`, removed after use.
- No em dash anywhere; no agent attribution in commits, code or docs; docs in normal prose,
  wrapped at 100 columns.
- Commit messages in the repository's style: `type(scope): a sentence of what is now true`.

## Review Focus

1. A directory named `geometry.zarr` that is not a geometry store (no `zarr.json`, another format,
   a file instead of a directory, a link out of the served directory): never listed, never served.
2. A store directory nested in another (a `result.zarr` in a `geometry.zarr` and the reverse): the
   inner one is neither listed nor served, as a `result.zarr` is not searched today.
3. A geometry store made again at the same path by `voxstrata import` (a new directory renamed in
   place): the old generation's URLs answer 410, the listing and the events carry the new one.
4. A name with characters to encode (`a b.geometry.zarr`, `%`): `href` percent-encodes it and the
   route decodes it to the same store.
5. The script on a dirty tree, a missing set, or a store whose counts differ from the table: it
   stops before packing, naming the cause.

---

### Task 1: The server lists and serves geometry stores

**Files:**
- Modify: `crates/serve/src/lib.rs` (`FORMATS`, the module doc's routes, a store-name predicate)
- Modify: `crates/serve/src/stores.rs` (`list_stores`, `walk`, `Root::read`, `store_entry`, `href`)
- Modify: `crates/serve/src/files.rs` (`store_and_key`, `file`)
- Modify: `crates/serve/src/final_keys.rs` (`is_final` for `geometry/1`)
- Modify: `crates/serve/src/events.rs` (the directories watched, the store re-read and removal)
- Modify: `crates/serve/src/runs.rs` (no run output in or below a geometry store)
- Modify: `crates/contracts/src/serve.rs` (docs of `StoreEntry.path`, `href`, `Info.formats`)
- Modify: `schemas/serve-1.schema.json` (generated), `docs/contracts.md` (section `serve-1`)
- Test: `crates/serve/tests/common/mod.rs` (helper), `crates/serve/tests/files.rs`,
  `crates/serve/tests/events.rs`, `crates/serve/tests/runs.rs`, unit tests in `stores.rs`,
  `files.rs`, `final_keys.rs`

**Interfaces:**
- Consumes: `contracts::GEOMETRY_VERSION`.
- Produces:
  - `pub const FORMATS: [&str; 3] = [RESULT_VERSION, RESULT_VOXEL_CONTRACT, GEOMETRY_VERSION];`
  - `pub fn is_store_name(name: &str) -> bool` in `lib.rs`: `result.zarr`, `geometry.zarr`, or a
    name ending in `.geometry.zarr` with a non-empty stem.
  - Internally a store is keyed by its **store directory** relative to the served directory
    (`a/result.zarr`, `a/geometry.zarr`, `a/m.geometry.zarr`). The entry's `path` is the
    directory holding `result.zarr` for a result store (unchanged) and the store directory itself
    for a geometry store; `href` is `g/<generation>/stores/<store directory, percent-encoded>`
    for both (for a result store this equals today's href).
  - A geometry entry: `format` `geometry/1`, `written` 0, `times` 0, `state` `done`, `generation`
    the first 12 hex digits of the SHA-256 of `geometry/1\n\n<inode of the store directory>`.
  - `is_final(GEOMETRY_VERSION, key, _, _)` is true for every non-empty key (a geometry store is
    never rewritten in place; a new import is a new directory, so a new generation).
  - A geometry store is listed where its `zarr.json` has `attributes.voxstrata.format ==
    "geometry/1"`; anything else at such a name is skipped (no log line per skip beyond what
    `walk` does today).
  - The test helper `pub fn geometry_store(dir: &Path, rel: &str) -> PathBuf` writes a minimal
    store at `<dir>/<rel>` (`rel` the store directory, e.g. `cube/geometry.zarr`): the root
    `zarr.json` of a group with `attributes.voxstrata = {"format": "geometry/1", ...}` and one
    array file `graphs/trees.A/edges/radius_um/c/0` of a few bytes.

- [ ] **Step 1: Write the failing listing tests** (unit tests in `stores.rs`, beside the existing
  ones):
  - `a_geometry_store_is_listed_by_its_store_directory`: stores at `cube/geometry.zarr` and
    `m.geometry.zarr` and a result store at `run/result.zarr`; `list_stores` gives three entries
    sorted by `path`: `cube/geometry.zarr` and `m.geometry.zarr` with format `geometry/1`,
    `written == 0`, `times == 0`, state `Done`, href `g/<generation>/stores/cube/geometry.zarr`
    (resp. `.../m.geometry.zarr`), and `run` with its href ending `stores/run/result.zarr` as
    today.
  - `a_directory_named_like_a_geometry_store_of_another_format_is_not_listed`: `x/geometry.zarr`
    whose `zarr.json` has `voxstrata.format` `geometry/9`, `y/geometry.zarr` without `zarr.json`,
    a file named `z.geometry.zarr`, and `.geometry.zarr` (empty stem): none listed.
  - `a_store_inside_a_store_is_not_listed`: `g/geometry.zarr/inner/result.zarr` and
    `r/result.zarr/inner.geometry.zarr`: only `g/geometry.zarr` and `r` are listed.
  - `the_generation_of_a_geometry_store_changes_when_it_is_made_again`: list, remove the store
    directory, write it again at the same path, list: the generations differ (12 hex digits each).
- [ ] **Step 2: Run them to see them fail**: `cargo nextest run -p serve stores` - the geometry
  tests fail (nothing listed).
- [ ] **Step 3: Implement the listing**: `walk` recognises every `is_store_name` directory, never
  descends into one, and reads its root; `Root::read` takes the store directory, reads
  `geometry/1` roots (no times, no run), and the result branches unchanged; `store_entry` and
  `href` work from the store directory.
- [ ] **Step 4: Run the listing tests and the whole crate**: `cargo nextest run -p serve` - all
  pass, the existing result tests unchanged.
- [ ] **Step 5: Write the failing route and header tests** (in `crates/serve/tests/files.rs` and
  the unit tests of `files.rs` and `final_keys.rs`):
  - `a_file_of_a_geometry_store_is_immutable_under_its_generation`: GET the entry's href +
    `/zarr.json` and + `/graphs/trees.A/edges/radius_um/c/0`: 200, the bytes written,
    `Cache-Control: public, max-age=31536000, immutable`.
  - `a_file_of_a_geometry_store_under_stores_is_no_cache`: `GET /stores/cube/geometry.zarr/zarr.json`
    is 200 with `no-cache`.
  - `a_geometry_store_made_again_answers_gone_under_its_old_generation`: the old href's
    `zarr.json` answers 410 with the `Error` message naming the store and the new generation.
  - `a_geometry_store_with_a_name_to_encode_is_served`: store `a b.geometry.zarr`; its href holds
    `a%20b.geometry.zarr` and serves `zarr.json`.
  - `store_and_key` unit cases: `cube/geometry.zarr/zarr.json` gives store directory
    `cube/geometry.zarr` and key `zarr.json`; `m.geometry.zarr/c/0` gives `m.geometry.zarr` and
    `c/0`; `cube/geometry.zarr` (no key), `.geometry.zarr/zarr.json`,
    `.voxstrata-serve/x.geometry.zarr/zarr.json` and `../m.geometry.zarr/zarr.json` give `None`;
    every existing case gives what it gives today.
  - `is_final` unit case: every key of `geometry/1` is final, `""` is not.
  - In the test of `GET /api`: `formats` is `["result/4", "result/5", "geometry/1"]`.
- [ ] **Step 6: Run them to see them fail**: `cargo nextest run -p serve` - the new tests fail.
- [ ] **Step 7: Implement the routes**: `store_and_key` splits at the first component that
  `is_store_name`, returning the store directory and the key; `file` resolves
  `<store directory>/<key>` and reads the root of that store directory; `is_final` and
  `is_final_candidate` take `geometry/1`.
- [ ] **Step 8: Run**: `cargo nextest run -p serve` - all pass.
- [ ] **Step 9: Write the failing event and run tests** (`crates/serve/tests/events.rs`,
  `crates/serve/tests/runs.rs`, following the tests there of a result store):
  - `a_geometry_store_renamed_into_place_is_announced`: with the server watching, a store written
    into `.cube.partial/` and renamed to `cube/geometry.zarr` gives one `store` event of the
    geometry entry (both `Watch::Notify` and `Watch::Poll`, as the existing appearance test runs).
  - `a_removed_geometry_store_is_announced_as_failed`: removing the directory gives a last `store`
    event with state `failed`, as for a result store.
  - `a_run_into_a_geometry_store_is_refused`: `POST /api/runs` with `out` `cube/geometry.zarr/x`
    and with `out` `m.geometry.zarr` answers 400 naming the store.
- [ ] **Step 10: Run to see them fail, implement** the watch of directories outside every store
  directory (a geometry store needs no watch of its own: it never changes in place) and the
  run-output check over `is_store_name`; **run** `cargo nextest run -p serve` - all pass.
- [ ] **Step 11: The contract and the docs**: the doc comments of `StoreEntry.path` ("the
  directory holding `result.zarr` of a result store; the store directory itself, `geometry.zarr`
  or `<name>.geometry.zarr`, of a `geometry/1` store"), `href` and `Info.formats`; regenerate
  `schemas/` (`cargo run -p contracts --example write-schemas`); `docs/contracts.md#serve-1`: the
  first paragraph names the geometry stores, the `/api/stores` row the geometry entry, the final
  keys table a `geometry/1` row ("every key" / "none"), and the generation paragraph its
  geometry form; `crates/serve/src/lib.rs` module doc the same.
- [ ] **Step 12: Checks**: `scripts/check.sh --fast` passes.
- [ ] **Step 13: Commit**:
  `feat(serve): geometry stores listed and served beside the result stores`

### Task 2: The cube trees example script

**Files:**
- Create: `scripts/examples/cube_trees.sh`
- Create: `scripts/examples/check_cube_tree.py`
- Create: `scripts/tests/test_check_cube_tree.py`
- Modify: `docs/development.md` (beside `vessels_ged.sh`), `docs/usage.md` (Importing geometry:
  viewing a store with `voxstrata serve`)

**Interfaces:**
- Consumes: `voxstrata import <model> --out <store>` (PR #147), Task 1's listing (named in the
  docs only).
- Produces: `scripts/examples/cube_trees.sh <out dir>` writing, per n in 10 100 1000 10000 100000:
  `<out>/models/cube_quad_<n>.model.json`, `<out>/cube-quad-<n>/geometry.zarr`,
  `<out>/cube-quad-<n>-<short sha>.geometry.zarr.tar`, `<out>/cube-trees-<short sha>.notes.md`;
  and on stdout one `gh release create example-cube-trees-<short sha> ...` command with the five
  tars and five lock entries
  `{"page": "trees", "name": "cube-quad-<n>", "url": "https://github.com/matthiaskoenig/voxstrata/releases/download/example-cube-trees-<short sha>/cube-quad-<n>-<short sha>.geometry.zarr.tar", "sha256": "<sum>", "format": "geometry/1"}`.
  `check_cube_tree.py <store> --terminals <n> --commit <sha>` exits 0 or 1 with one line naming
  the first difference.

- [ ] **Step 1: Write the failing tests of the check** (`scripts/tests/test_check_cube_tree.py`,
  pytest, run by `uvx pytest` as the other script tests): a synthetic store directory written by
  the test (root `zarr.json` with `voxstrata` attributes; per tree A, B, P, V a group
  `graphs/trees.<T>/edges/radius_um/zarr.json` with `shape [21]`; `points/trees.terminals/position/zarr.json`
  with `shape [44, 3]`):
  - `test_a_complete_store_passes` (`--terminals 10 --commit <sha>`, provenance `commit` that sha,
    `dirty` false): exit 0.
  - `test_another_format_is_refused` (`geometry/9`): exit 1, the message names `geometry/9`.
  - `test_a_missing_tree_is_refused` (no `trees.B`): exit 1, names `trees.B`.
  - `test_other_edge_counts_are_refused` (`shape [20]` in `trees.P`): exit 1, names `trees.P`,
    20 and 21.
  - `test_a_dirty_build_is_refused` and `test_another_commit_is_refused`: exit 1, naming them.
  The expected counts: a set of n gives 2n + 1 edges per tree and 4n + 4 terminals
  (`Cube_quad_10`: 21 per tree, 44 terminals; `Cube_quad_100000`: 200001 per tree, 400004).
- [ ] **Step 2: Run them to see them fail**: `uvx pytest scripts/tests/test_check_cube_tree.py -q`.
- [ ] **Step 3: Implement `check_cube_tree.py`** (standard library only, reads the `zarr.json`
  files, never the chunks).
- [ ] **Step 4: Run**: the tests pass; `ruff check` and `ruff format --check` pass on both files.
- [ ] **Step 5: Write `cube_trees.sh`** after `vessels_ged.sh`: header comment of the same kind
  (what, usage, the steps, needs); `set -euo pipefail`; refuses a dirty tree and a missing
  `$CUBE_TREES/Cube_quad_<n>` (exit 2, naming it) before the build; `cargo build --release -p
  voxstrata`; per set: the model from `testdata/models/cube_quad_10.model.json` with `jq` (`.id`
  `cube_quad_<n>`, `.sources[0].path` the absolute set path), the import, the check, the tar
  (`LC_ALL=C tar --sort=name --mtime='2026-12-02 00:00Z' --owner=0 --group=0 --numeric-owner
  --mode=ug=rwX,o=rX -cf <tar> -C <out>/cube-quad-<n> geometry.zarr`), its sha256; a refused
  `<out>/cube-quad-<n>` that exists (exit 2: the script never overwrites a store); the notes
  (the commit, the command, per tar its bytes and sha256, the data licence CC BY-SA 4.0 as
  `scripts/release/showcase-LICENSE-DATA.in` states it); the release command and the five lock
  entries printed as above; last, the line `voxstrata serve <out>` to view them locally.
  ShellCheck clean.
- [ ] **Step 6: Run it once** at the committed tree:
  `scripts/examples/cube_trees.sh /datam2/builds/voxstrata-cube-trees/cube-trees` - five stores,
  five checks passed, five tars, the printed command and entries. Run it a second time into a
  fresh directory and compare the five sha256: equal.
- [ ] **Step 7: The local path, end to end**:
  `target/release/voxstrata serve /datam2/builds/voxstrata-cube-trees/cube-trees --no-token`
  (loopback), then `curl -s localhost:<port>/api/stores | jq` lists the five entries with format
  `geometry/1`, and `curl -sI` of one entry's href + `/zarr.json` is 200 `immutable`. Stop the
  server.
- [ ] **Step 8: Docs**: `docs/development.md` names the script, its inputs, its outputs, and that
  its release and the viewer's pins are made by a maintainer; `docs/usage.md` (Importing geometry)
  adds viewing: `voxstrata serve <dir>` lists the geometry stores below `<dir>`
  (`geometry.zarr` or `<name>.geometry.zarr`, the default name of `voxstrata import`), and the
  viewer opens them from the printed address.
- [ ] **Step 9: Checks**: `scripts/check.sh --fast` passes.
- [ ] **Step 10: Commit**:
  `feat(examples): the cube trees made, checked and packed for the viewer`

### Task 3: The whole check

- [ ] **Step 1**: the full `scripts/check.sh` at the branch head passes (about 90 minutes); the
  log under `/datam2/tmp`, its last line and the test summary in the report.
- [ ] **Step 2**: the stores of Task 2 stay in `/datam2/builds/voxstrata-cube-trees/cube-trees`
  for the viewer's plan; the tars are not published by the plan (the user cuts the release).

### Task 4: A geometry store lists what it holds (added during execution)

Found by the viewer's Task 1: a `geometry/1` store read over HTTP cannot be listed (the groups
`graphs`, `points`, `edges` and `nodes` carry no attributes, and the root names no graph, point
set or data array), so a browser cannot find the trees, the terminals or the data names. The
store gains Zarr v3 inline consolidated metadata in its root `zarr.json`, as zarr-python writes
it and as zarrita reads it (`withMaybeConsolidatedMetadata`): every node below the root with its
metadata, in one read.

**Files:**
- Modify: `crates/geometry/src/store.rs` (write the consolidated metadata last, after every node;
  `read` accepts it and checks that it agrees with the nodes it reads)
- Modify: `docs/contracts.md` (`geometry/1`: the root holds `consolidated_metadata`, what it
  lists, that a reader may take the listing from it), `crates/contracts` schema only if the root
  attributes' schema covers it (it is a sibling of `attributes`, not inside it)
- Test: `crates/geometry/tests/` (store round trip and determinism tests), the golden
  `geometry-cube-quad` through `scripts/contract/golden.sh` and the ignored golden tests

**Interfaces:**
- Produces: the root `zarr.json` of a `geometry/1` store holds `consolidated_metadata` =
  `{"kind": "inline", "must_understand": false, "metadata": {<path relative to the root>: <the
  zarr.json of that node>, ...}}` for every group and array below the root, keys sorted, written
  by zarrs' `Group::set_consolidated_metadata` (or `Node::consolidate_metadata`) where it gives
  that form; the bytes stay deterministic (the same inputs and build give the same bytes).
- Consumes: nothing new.

- [ ] **Step 1: Failing tests**: `the_root_lists_every_node_of_the_store` (a store written from a
  geometry with two graphs, a point set, a polygon set and a raster: the root's
  `consolidated_metadata.metadata` keys are exactly the paths of every group and array below the
  root, each value equal to that node's own `zarr.json`); the existing determinism test (two writes,
  the same bytes) still passes; `a_store_whose_listing_disagrees_is_refused` (a node's
  `zarr.json` changed after the write: `read` refuses naming the node).
- [ ] **Step 2: Run to see them fail**: `cargo nextest run -p geometry`.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo nextest run -p geometry -p contracts -p voxstrata -p serve`, the
  golden stores (`scripts/contract/golden.sh` into a temporary directory, then the ignored golden
  tests with `VOXSTRATA_GOLDEN_DIR`), `scripts/check.sh --fast`.
- [ ] **Step 5: Commit**: `feat(geometry): a geometry store lists its nodes in its root`
- [ ] **Step 6: The cube stores again**: `scripts/examples/cube_trees.sh` at the new clean commit
  into `/datam2/builds/voxstrata-cube-trees/cube-trees-<short sha>`; then remove the previous
  `/datam2/builds/voxstrata-cube-trees/cube-trees` and rename the new directory to it. The report
  carries the new printed release command and lock entries.
- [ ] **Step 7: The contract package for the viewer**: `scripts/contract/build.sh
  target/release/voxstrata /datam2/builds/voxstrata-cube-trees/contract` (without the browser
  build it skips `@voxstrata/wasm`), and the path of `voxstrata-contract-*.tgz` in the report.

### Task 5: The terminals' design flows of the 2026 sets, and the canary's geometry store (added during execution)

Found by the viewer's Task 4: every terminal's `flow` is NaN in the golden `geometry-cube-quad` and
in all five cube stores. `read_flows` (`crates/geometry/src/import/vessel_files.rs`) knows the
columns `flow_value_L_per_min_<k>` and `flow_value_<k>` of `T.arrow`; the sets regenerated in 2026
(`testdata/vessels/Cube_quad_10` among them) name the design flows `flows_scaled_L_per_min_<k>`,
so the reader skips them without a word and the store holds an array of NaN. And the canary job of
`.github/workflows/ci.yml` copies the golden stores as they are, where `voxstrata serve` finds no
geometry store (it lists `geometry.zarr` or `<name>.geometry.zarr` only), so the viewer's geometry
serve test skips there.

**Files:**
- Modify: `crates/geometry/src/import/vessel_files.rs` (`read_flows`), `crates/geometry/src/import/vessels.rs`
  (the terminal data), the docs of the vessel import (`docs/usage.md` or where the terminal data
  are listed), `.github/workflows/ci.yml` (the canary copies `geometry-cube-quad` also as
  `<dir>/geometry-cube-quad/geometry.zarr`)
- Test: `crates/geometry/tests/` (the importer tests on `testdata/vessels/Cube_quad_10`), the
  golden stores again

**Interfaces:**
- Produces: the terminals of a 2026 set carry the generator's design flows, named after the edges'
  convention (`flows` and `flows_scaled` of the edges): a column `flows_scaled_L_per_min_<k>`
  gives the datum `flow_scaled`, `flow_value*` gives `flow` as today; a terminal datum the set does
  not state at all is not written (no array of NaN; a NaN for single terminals, such as a biliary
  terminal without a flow, stays).

- [ ] **Step 1: Failing tests**: importing `testdata/vessels/Cube_quad_10` gives terminal data with
  finite design flows (the A terminals 0.12273912087084575 L/min, the P ones 0.031818003053745686 or
  0.09090928145232771 as the columns state per species, in um^3/s), no datum of all NaN in any
  group of the store, and the older column names still read (a unit test of `read_flows` with a
  batch holding `flow_value_<k>`).
- [ ] **Step 2: Run to see them fail.**
- [ ] **Step 3: Implement**, and the canary's copy (the step that copies the golden stores, at
  about line 249 of ci.yml).
- [ ] **Step 4: Run** `cargo nextest run -p geometry -p contracts -p voxstrata -p serve`, the
  golden stores and the ignored golden tests, `scripts/check.sh --fast`; `actionlint` (or the
  repository's workflow lint) on ci.yml.
- [ ] **Step 5: Commit**: `fix(import): the terminals' design flows of the 2026 vessel sets`, and
  `ci: the canary serves the golden geometry store where serve finds it`.
- [ ] **Step 6: The cube stores and the contract package again**, as Task 4's Steps 6 and 7.
