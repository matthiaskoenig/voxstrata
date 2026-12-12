# The voxel engine's one-pass (substance-batched) transport Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every field that shares a sweep operator is swept, booked and diffused in one pass, its K values side by side (`[slot][K]`, a thread per cell and field), on the CPU and on CUDA devices, bit for bit per field with today's one-field transport, with the mid-size fronts' levers (a step of set 1000 trees at 100 um of at most 80 ms at K = 1) and the many-field gates met.

**Architecture:** A study's fields fall into batches (same phase, advection and coupling class); a batch is one `Transport` over a shared `PhasePlan` (CPU) or `DeviceFlows` (device) and per-lane constants (`Lanes`). Every kernel maps a thread to a (cell, lane), the lane fastest, and repeats today's per-thread arithmetic per lane, so each lane keeps today's bits; a front's cells read a staged 64-byte record (front-local, two dependent rounds). The diffusion is one batched solve behind a solver interface: today's CG behind it in PR 1, replaced in PR 2 by the user's reduction-free methods (two or three red-black sweeps below a diffusion number of 0.6, one V-cycle above), with its own accuracy gate and the diffusing lanes' pins taken again.

**Tech Stack:** Rust 1.100 (edition 2024), rayon, `cudarc` 0.19, CUDA C kernels through NVRTC (`--fmad=false`), serde/schemars contracts, zarrs, nextest, pytest, Slurm (`scripts/slurm`), Nsight Systems.

**Spec:** `docs/superpowers/specs/2026-12-12-voxel-batched-transport-design.md` (design 7cc4253a, rulings B-a to B-f folded in 90f94aec). **One deviation, ruled (B-g):** the spec's one solver interface "on the CPU and the device alike" is two Rust traits with the same three methods, `BatchDiffusion` (CPU rows `&mut [f64]`) and `DeviceBatchDiffusion` (device rows `DeviceRows`), because their row types differ. Read the spec, `docs/methods/voxel/transport.md` ("On the GPU", "The wavefront chain", "The trees and the chain", "Precision, balance and determinism", "Across several cards"), `docs/methods/voxel/solver.md` ("Conjugate gradient", "The tissue multigrid", "On the GPU"), "The bound of the mid-size fronts" in `transport.md` at b2e01ae6 (worktree `slidesim-scale-2`) and the ledger `.superpowers/sdd/2026-12-12-voxel-batched-transport/progress.md` (git-ignored) before any task.

## Global Constraints

- Docs, comments, commits and PRs in plain English; never the em dash character; never any agent attribution (no Co-Authored-By, no "Generated with" lines). Conventional commits.
- **Pushing:** implementers commit on `feat/voxel-batched-transport` and never push. At a PR's last task the implementer hands the controller the PR's evidence (the HGC output plain and poisoned, the gates' tables); the controller pushes, opens the PR, has it reviewed and merges.
- No backwards compatibility (Decided 3): one sweep path batched over K, K = 1 a batch of one; no flag, alias or second path on main. Two interims live inside PR 1 only (ruled B-h, B-j): `TransportPlan` as a one-lane view of a `PhasePlan` from Task 3 to Task 7, and `Transport::on_parts` refusing K > 1 from Task 4 to Task 6. Schemas only via `cargo run -p contracts --example write-schemas`. Never edit CHANGELOG.md or generated files by hand.
- **Device lanes, the one story:** Task 7: the run forms CPU batches of any K and device batches of one lane (`run::transport::DEVICE_RUN_LANES = 1`); `Transport::on_device` refuses a `Lanes` of more than one lane. Task 8: `on_device` takes any K whose lanes do not diffuse, and a K = 1 lane that diffuses; a diffusing lane beside others is refused (`VoxelError::Contract` naming the fields). Task 11 swaps the method (the device at one lane); Task 12 lifts the refusal of diffusing lanes beside others. Until Task 13 every consumer of a device transport (`Transport::device_field`) refuses a transport of more than one lane; Task 13 makes the cells, the observation and the outputs read lanes and removes `DEVICE_RUN_LANES`. PR 2 holds Tasks 8-14, so main sees K > 1 on a device only with every consumer in place.
- Bits (Decided 2): every lane equal to today's one-field transport bit for bit, on the CPU and CUDA, in double and in single; the CPU's double equals the device's double to the bit; the fixed-point balance exactly 0 per field after every step (`fixed_balance(k) == Some(0)`), i64 amounts per value and i128 totals as today; the same bits on any number of threads, any KT, any KD, any card. Today's pins (`SWEEP_TREES_400_FLOAT_BITS = 0xa99f_5a54_bbd5_ffb9`, `testdata/voxels/sweep/`, the trees' state hash at 1000 um) and Task 2's `PINS` never move, with one exception by the user's decision (design item 16): Task 11 replaces the CG and takes the pins of every diffusing field again, once, after its accuracy gate (Task 11 Step 6); the still lanes' pins and `STORAGE_PIN` never move; on a rebase onto a main that changes the trees mode, Task 2's capture runs again on that main first (Ruling B-d).
- Lane order: a batch's lanes are ordered by diffusion class, not by the study; every comparison maps a lane to its field by `Transport::field(k)` and a pin by the field's id, never by position.
- Kernels: plain CUDA C in `crates/voxel/kernels/*.cu` through NVRTC with `--fmad=false`; no cuBLAS, CUB, Thrust, NCCL or MPI; no float atomics; integer atomics on i64 allowed. `LANES` is a compile-time constant of every batched kernel, variants cached on disk by SHA-256 as today; the perfusion's multigrid compiles with `LANES = 1`.
- Precision (Decided 5): storage `float` or `double` as today; no bf16 or fp16 for any value, amount or term.
- Layout values from the spec: `[slot][K]`, no padding of K, buffers at the driver's 256-byte alignment; one tile (KT = K) while `median front cells x K x 16 B <= L2 / 2` (36 MB on an RTX 4090), else tiles of KT lanes, a multiple of 32, swept one after the other; KD the largest of 1, 2, 4, 8, 16 and the tile's lanes that fits the memory rule, at most 16; the staged record 64 bytes per cell; blocks of 128 threads for KT >= 4, 32 below (until Task 1 fixes them).
- Memory rule (Ruling B-a), single, one advective phase: `B <= 40 + 16 F + s_m F_D` bytes per voxel, `s_m` = 8 for the sweeps and 16 for the V-cycle, `F_D` the lanes of the largest diffusion tile; one field by the sweeps gives exactly 64. Bile runs keep a measured budget; the cells' budget (30 per tissue voxel) stays apart; double is measured, not gated.
- Gates (Rulings S9-a, B-b, B-d, B-f): K = 1 on an RTX 4090 of hu-gpu: set 1000 trees at 100 um (`GED1000`: `scripts/slurm/derive_study.py testdata/studies/voxels/vessels_10_ged_trees.study.json <agent> --vessels ~/slidesim-work/mesh-check/Rectangle_quad_1000`, the calibrated study with set 1000's vessels), single, table: a step `<= 80 ms` (89.2 ms today), 300 s end to end `<= 120 s` (a recorded target), peak `<= 64` bytes per voxel walking the bins. If the delay trees are on main before Task 10, the 80 ms is derived again by the method of "The bound of the mid-size fronts": an Nsight Systems trace of one step (`nsys profile --cuda-graph-trace=node`), the tissue's fronts of 4096 to 65 535 cells fitted as `t = a + b c`, and the gate = the step less their per-cell term `b c` summed, plus their DRAM traffic (94 bytes a cell, or the user's counters if run) at 72 % of 1008 GB/s. Many fields on hu-hpc's 80 GB cards (A100 or H100) through Slurm, in the beads mode: set 10 beads at 200 um, the sweep per field at K = 8 `<= 1/4` and at K = 40 `<= 1/10` of K = 1's, the whole transport step per field at K = 40 `<= 1/5`; the diffusion (design item 16, against today's PCG at K = 1): V-cycle classes at least 2.5 times less at K = 1 and 3 times per field at K = 8 and 40, sweep classes no slower at K = 1 and at least 1.25 times less per field at K = 8; its accuracy against the exact implicit step (30 V-cycles): the largest difference over the voxels at most 1e-3 of the field's peak (sweep classes) or 1e-2 (V-cycle classes) and every total within 1e-3, at every output time of the shipped studies; the finite elements' lobule comparison reported, not gated; set 10 beads at 100 um, K = 8, the sweep per field `<= 1/3`. SPT lobule (K = 2, V-cycle classes): transport phase `<= 0.5` of today's on the device, `<= 0.6` on the CPU (4 threads). Gadoxetate with bile (set 10 trees at 100 um with cells, A100): run `<= 1.02` of today's. TPM: the shipped models only.
- Measurement: GPU timings on one harness in one session, alternating at least 3 rounds of main and the branch; a step is the median of `VOXSTRATA_TIMINGS_STEPS=20` steps of `gpu_sweep_timings_on_set_10` (`crates/voxel/tests/sweep_cuda.rs`, `VOXSTRATA_TIMINGS_CASES=<mode or study>:<um>`, and from Task 8 `VOXSTRATA_TIMINGS_FIELDS=K`); every gate recorded in the docs with its commit and card.
- Tests run on hu-gpu, never on the workstation. Per task focused runs and the fast tier; the full check before a PR:
  - `SYNC`: `rsync -a --checksum --exclude=/.git --exclude=/target --exclude=/.superpowers --exclude=node_modules /datam2/worktrees/slidesim-batched/ hu-gpu:slidesim-work/check/slidesim-batched/`
  - `HG <args>`: `ssh hu-gpu 'cd ~/slidesim-work/check/slidesim-batched && source ~/.cargo/env && source deps/install/native-check/env.sh && export CARGO_TARGET_DIR=$PWD/target && nice -n 10 taskset -c 0-31 cargo nextest run <args>'` (after `SYNC`).
  - `HGC <args>`: `HG` with `CUDA_VISIBLE_DEVICES=<a card nvidia-smi shows free> VOXSTRATA_REQUIRE_CUDA=1` exported; "poisoned" adds `VOXSTRATA_POISON_FREED=1`.
  - `FAST`: `/datam2/workspaces/slidesim-remote/remote-check.sh /datam2/worktrees/slidesim-batched --fast`; `FULL`: the same without `--fast`. Pass: the last line reads `==> remote-check slidesim-batched on hu-gpu: status 0`.
  - A test on more than one thread gets an entry in `.config/nextest.toml` (the default and ci lists, `threads-required` as the neighbouring entries). Long descriptive snake_case test names; doc comments on every public item.
- hu-gpu (shared): `source ~/.cargo/env`; scratch in `mktemp -d ~/slidesim-work/agent.XXXXXXXX`, removed alone at the end (never a glob in `~/slidesim-work`); `nice -n 10 taskset -c 0-31`; one card `nvidia-smi` shows free.
- hu-hpc (Slurm, `docs/slurm.md`): work in `/lustre/biologie/<user>`, never `/home`; no heavy work on the login node; `--mem` at most 8 GB per CPU. A branch build (`HPC`) lives in `mktemp -d /lustre/biologie/<user>/agent.XXXXXXXX` holding the branch's tracked files (`git ls-files -z | rsync -a --from0 --files-from=- . hu-hpc:<agent>/`), its `scripts/slurm/site.env` copied from the cluster checkout with `VOXSTRATA_PREFIX=<agent>` and `deps/install/native-opt` linked to the cluster checkout's; built with `<agent>/scripts/slurm/submit.sh build`, run with `GPU=a100,h100 <agent>/scripts/slurm/submit.sh run ...`, fetched with `scripts/slurm/fetch.sh`; the agent directory removed after its runs are fetched.
- Workstation: editing and `cargo check` only (at most 10 CPUs, load below 16), temp files in `mktemp -d /datam2/tmp/agent.XXXXXXXX`.

## Review Focus

1. **Fields of one phase that differ in `advection`:** two batches, the unadvected one stepping every slot in one launch; each field keeps its pin (Task 3 `fields_that_differ_in_advection_fall_in_two_batches`, Task 8 `a_field_without_advection_beside_advected_ones_keeps_its_bits_on_the_card`).
2. **A lane of diffusion 0 beside diffusing lanes:** outside the diffusion set, it ends each step with the sweep's bits (Task 5 `a_lane_of_diffusion_zero_keeps_the_sweeps_bits_beside_diffusing_lanes`, Task 12 on the card).
3. **A state set from outside on one lane** (`set_state(k, ..)`, the cells writing one link back): only lane k changes (Task 4 `setting_one_lane_leaves_the_others_bit_for_bit`, Task 13 on the card).
4. **A card short of memory for KD = 16:** the early check lowers KD before it refuses, the bits unchanged; a run that does not fit at KD = 1 is refused naming its fields and the bytes (Task 14).
5. **An output time that is no multiple of `time.dt` with the blood's and the bile's batches on two streams:** both batches take the same rest steps and the stop sees both finished (Task 14 `two_phases_on_two_streams_stop_together_at_an_odd_output_time`).

---

## PR boundaries

- **Checkpoint (no PR), Task 1:** the spike on `spike/voxel-batched`, never merged.
- **PR 1 (Tasks 2-7), the CPU reference:** pins, batches and lanes, the CPU sweep, the diffusion interface with the CG, the partitioned sweep, the run on batches, `voxel-summary/3`, `TransportPlan` removed.
- **PR 2 (Tasks 8-14), the device and the diffusion's method:** lanes in the sweep, the terminals' passes, the staged record, the fixed sweeps or one V-cycle in place of the CG (CPU and device, pins taken again), the device's diffusion over lanes, the consumers on lanes, the memory rule and a stream per batch.
- **PR 3 (Tasks 15-16), the gates and the docs.**

## File Structure

| File | Responsibility | Tasks |
| --- | --- | --- |
| `crates/voxel/tests/common/fields.rs` (new), `crates/voxel/tests/batch_pins.rs` (new) | the synthetic fields, `pin_hash`, `PINS`, the pin tests | 2, 4, 7, 8, 9, 11 |
| `crates/voxel/src/transport/batch.rs` (new) | `Coupling`, `BatchSpec`, `batches`, `Lane`, `Lanes`, `DiffusionSet`, `DiffusionClass`, `Tile`, `tiles`, `BatchLimits`, `set_batch_limits` | 3, 5 |
| `crates/voxel/src/transport/plan.rs` | `PhasePlan` (the operator); `TransportPlan` as a one-lane view until Task 7 | 3, 7 |
| `crates/voxel/src/transport/{sweep.rs,wells.rs,order.rs}` | the CPU sweep over `[cell][K]` rows; `update`; the booking per lane; the chain order's lane loop | 4 |
| `crates/voxel/src/transport/batch_diffusion.rs` (new), `crates/voxel/src/transport/diffusion.rs` | `BatchDiffusion`, `TileStats`, the flux-form application, `Cg`, the test method | 4, 5 |
| `crates/voxel/src/transport/{parts.rs,pass_loop.rs}`, `crates/voxel/src/partition/{emulate.rs,emulate/fixed.rs,passes.rs,exchange.rs}` | the partitioned sweep and its single emulation over K-wide rows | 4, 6 |
| `crates/voxel/src/transport/mod.rs` | `Transport` as a batch, lane queries, `FieldRef`, `DeviceField` | 4, 7, 8, 13 |
| `crates/voxel/src/testing.rs` | the test hooks per lane (`bound_concentrations`, `with_diffusion_method`, `coarse_level_bytes`) | 4, 5, 12 |
| `crates/voxel/src/run.rs`, `crates/voxel/src/run/{steps.rs,transport.rs,output.rs}` | the run on batches, `DEVICE_RUN_LANES`, progress per batch, the summary, the streams | 4, 7, 13, 14 |
| `crates/voxel/src/cells/{mod.rs,cpu.rs,coupling.rs,gpu.rs}`, `crates/voxel/kernels/cells.cu` | the links through `FieldRef`, `LinkArgs.stride` | 4, 7, 13 |
| `crates/voxel/src/observe/{mod.rs,cpu.rs,gpu.rs}`, `crates/voxel/kernels/observe.cu` | the fields through (base, stride, lane) | 4, 7, 13 |
| `crates/contracts/src/{voxel_summary.rs,lib.rs}`, `schemas/voxel-summary-3.schema.json` | `voxel-summary/3` | 7 |
| `crates/voxstrata/src/main.rs` | the CLI's lines per batch and per field | 7 |
| `crates/voxel/src/transport/{gpu.rs,device_plan.rs,device_plan/view.rs}`, `crates/voxel/kernels/{sweep.cu,plan.cu,common.cuh,reduce.cuh,wells.cuh}` | lanes in every sweep kernel, `for_each_lane`, the staged record, the terminals' passes, the booking | 7, 8, 9, 10 |
| `crates/voxel/src/transport/diffusion_gpu.rs`, `crates/voxel/kernels/{diffusion.cu,vector.cu,multigrid.cu,multigrid_fine.cu}`, `crates/voxel/src/multigrid.rs` | the fixed sweeps and V-cycle on the CPU and the device, `DeviceBatchDiffusion`, their lanes | 11, 12 |
| `crates/voxel/src/transport/pyramid.rs`, `crates/voxel/kernels/pyramid.cu` | a batch's levels in one pass | 13 |
| `crates/voxel/src/cuda/memory.rs` | the memory rule, KD's choice, the record's scratch | 10, 14 |
| `scripts/slurm/{derive_study.py,batched.list}`, `scripts/tests/test_slurm.py` | `--fields K`, the many-field runs | 15 |
| `docs/methods/voxel/*.md`, `docs/{usage.md,contracts.md,slurm.md}` | each task's own section; the gates in Task 16 | 4-16 |

---

### Task 1: The spike (checkpoint)

**Files:**
- Create, on a local branch `spike/voxel-batched` from main aa99423a, never merged: a batched copy of the link-free `wavefront` with the staged record in `crates/voxel/kernels/sweep.cu`, batched Jacobi and V-cycle passes in `crates/voxel/kernels/diffusion.cu`, their `#[ignore]` timing tests in `crates/voxel/tests/sweep_cuda.rs`. Code commits go on that branch.
- Modify (git-ignored, not committed): `.superpowers/sdd/2026-12-12-voxel-batched-transport/progress.md`.

**Interfaces:**
- Consumes: today's kernels and `gpu_sweep_timings_on_set_10`.
- Produces: ledger entries read by Task 8 (padding of K), Task 10 (the record's variant, the block size per KT), Tasks 11-12 (the Jacobi and V-cycle gates) and Task 14 (KD's default).

- [ ] **Step 1: The K = 1 levers on `GED1000`** (single, table, one free hu-gpu card, 3 alternating rounds against main): the step with (a) today's kernel, (b) the 64-byte staged record and two rounds, (c) (b) loading only the in-flow neighbours. Expected: (b) or (c) at or below 80 ms. Table: variant, step, tissue chain, registers.
- [ ] **Step 2: Lanes.** The batched link-free `wavefront` on set 10 beads at 200 um, K = 1, 2, 3, 3 padded to 4, 8, 40 (synthetic lanes, distinct inflow delays), blocks of 32, 64, 128 threads: the step per field.
- [ ] **Step 3: The links' pass** before the tissue on `GED1000`, K = 1, 4, 32: integer atomics on `[node][K]` rows with and without `__match_any_sync` combining on `n * K + k`.
- [ ] **Step 4: The diffusion.** Jacobi passes and one V-cycle at KD = 1, 4, 8, 16 on set 10 beads at 200 um (diffusion numbers 0.022 and about 5), one class and two; read beside `/datam2/workspaces/slidesim-liver-scale/diffusion.md` when it exists.
- [ ] **Step 5: Decide (checkpoint).** Write to the ledger: block size per KT; padding of K (taken only if faster by more than its bytes); KD's default; the Jacobi and V-cycle gates (at least 1.5 and 2.0 times, raised to Step 4's ratio less 20 %); the record's variant. A K = 1 variant above 80 ms: report to the controller before Task 8.
- [ ] **Step 6: Commit** the spike's code on `spike/voxel-batched` (`chore(voxel): the batched transport spike, not for merge`); nothing on the work branch.

### Task 2: Today's bits, pinned per field

**Files:**
- Create: `crates/voxel/tests/common/fields.rs`, `crates/voxel/tests/batch_pins.rs`
- Modify: `crates/voxel/tests/common/mod.rs` (`pub mod fields;`)

**Interfaces:**
- Consumes: today's `TransportPlan::new`, `Transport::new(plan, threads)`, `Transport::on_device`, `voxel::run::run`, `common::transport::{set_10_flow_at, set_10_recorded_flow_at}`, `common::fnv1a`.
- Produces (stable through every later task):
  - `common::fields::six_fields() -> Vec<FieldSpec>`: ids `f0..f5`, blood phase, advected; diffusion `[300, 700, 300, 700, 0, 300]`; porosity `[0.15, 0.15, 0.15, 0.1, 0.15, 0.1]`; initial `[0, 0, 0.1, 0, 0, 0]`; at every A and P tag a bolus of 1 mM for 20 s delayed by `2 k` s. `six_fields_still()`: the same with every diffusion 0 (the device tests of Tasks 8-10).
  - `common::fields::pin_hash(state: &[f64], fixed: Option<&[i64]>, totals: &BoundaryTotals) -> u64`: fnv1a over the state's bits, the fixed amounts, then the totals' bits; independent of the `Transport` API, so Tasks 4-13 call it with `t.state(k)`.
  - `common::fields::PINS: &[(&str, &str, u32, u64)]` (case, field id, steps, hash) and `pub fn pin(case: &str, field: &str, steps: u32) -> u64` (panics naming a missing entry); `STORAGE_PIN: u64` (fnv1a of every cell's storage bits of set 10 trees at 400 um, porosity 0.15).
  - Cases: `cpu-trees-1000`, `cpu-beads-1000`, `cpu-trees-400`, `cpu-beads-400` (the shipped field), `cpu-six-trees-400`, `cpu-six-beads-400`, `cpu-still-beads-400`, `cpu-still-trees-400`, `cpu-still-chain-400` (`six_fields_still` on `set_10_recorded_flow_at("trees", 400.0)`, whose terminals drain); CUDA `gpu-{double,single}-*` of the same plus `gpu-single-trees-200`; runs `run-<dev>-ged-cells-1000`, `run-<dev>-ged-bile-1000`, `run-<dev>-spt-lobule` and `run-<dev>-linked-six-1000` (the shipped `vessels_10_ged_trees_cells` study at 1000 um with `f1..f5` of `six_fields()` added beside its linked `ged`, 20 s), `<dev>` one of `cpu`, `gpu-single`, `gpu-double`, each field's level 0 at the last output read from the store and pinned with `steps = 0`.

- [ ] **Step 1: Write the capture** `capture_today_s_pins` (`#[ignore]`) in `batch_pins.rs`: for every case, every field alone (today's API), after 3, 20 and 80 steps of 0.25 s (runs: at their last output), print `("<case>", "<field>", <steps>, 0x<hash>),` and `STORAGE_PIN`.
- [ ] **Step 2: Run it before any code change** (the branch's code is main aa99423a's): `SYNC`; `HG -p voxel --test batch_pins capture_today_s_pins --run-ignored only --no-capture` and the same with `HGC`. Paste the printed table into `PINS` and `STORAGE_PIN`.
- [ ] **Step 3: Write the tests** `today_s_bits_per_field_are_pinned` (CPU cases) and `cuda_today_s_bits_per_field_are_pinned` (CUDA cases and runs, `cuda_or_skip`): `assert_eq!(pin_hash(..), pin(case, field, n), "{case} {field} after {n} steps")`.
- [ ] **Step 4: Run** `HG -p voxel --test batch_pins` and `HGC -p voxel --test batch_pins`. Expected: PASS (2 tests, the capture ignored).
- [ ] **Step 5: Commit** `test(voxel): today's bits pinned per field, before the batched transport`.

### Task 3: Batches, lanes and the phase's plan

**Files:**
- Create: `crates/voxel/src/transport/batch.rs`, `crates/voxel/tests/batch.rs`
- Modify: `crates/voxel/src/transport/{mod.rs,plan.rs}`, `crates/voxel/src/lib.rs`

**Interfaces:**
- Consumes: `FieldSpec { id, diffusion, porosity, phase, advection, .. }`, `VoxelOptions`, `plan::boundaries_of`, `plan::field_coefficients`.
- Produces (`pub mod batch` under `voxel::transport`):
  - `pub enum Coupling { Cells, Free }`; `pub struct BatchSpec { pub phase: Phase, pub advection: bool, pub coupling: Coupling, pub fields: Vec<usize> }` (study indices in lane order); `pub fn batches(fields: &[FieldSpec], linked: &[usize], max_lanes: usize) -> Vec<BatchSpec>`: a batch per (phase, advection, coupling) in the order of their first field; lanes grouped by the bits of (porosity, diffusion) in the order of each class's first field, study order inside a class; cut into chunks of `max_lanes`.
  - `pub struct Lane { pub field: String, pub porosity: f64, pub diffusion: f64, pub initial: f64, pub boundaries: Vec<Boundary> }`; `pub struct Lanes { pub lanes: Vec<Lane>, pub dt: f64, pub advection: bool, pub phase: Phase }`; `Lanes::of(problem: &PerfusionProblem, fields: &[&FieldSpec], options: &VoxelOptions, dt: f64) -> Result<Lanes, VoxelError>` (today's per-field checks per lane, naming the field; fields of different phase or advection refused).
  - `pub struct PhasePlan`: today's `TransportPlan` without `porosity`, the tissue cells' `storage`, `initial`, `dt`, `field` and the inflow tables (it keeps `boundary_tags: Vec<String>`, `node_storage: Vec<f64>`, `advection: bool`); `PhasePlan::new(problem: &PerfusionProblem, flow: &PerfusionSolution, advection: bool) -> Result<PhasePlan, VoxelError>`; `PhasePlan::storage(&self, c: usize, porosity: f64) -> f64`, `porosity * f64::from(t) * volume` for a tissue cell (today's order), the node's storage for a node.
  - **The interim view (removed in Task 7):** `TransportPlan { pub(crate) phase: Arc<PhasePlan>, pub(crate) lane: Lane, pub(crate) storage: Vec<f64>, pub(crate) dt: f64 }` with `impl Deref for TransportPlan { type Target = PhasePlan; }` and today's `TransportPlan::new(problem, flow, field, options)` and `with_step(dt)`, so every user compiles unchanged; `TransportPlan::into_batch(self) -> (Arc<PhasePlan>, Lanes)`.
  - `pub struct BatchLimits { pub tile: Option<usize>, pub diffusion_tile: Option<usize> }`; `#[doc(hidden)] pub fn set_batch_limits(limits: BatchLimits) -> BatchLimitsGuard` (restored on drop).

- [ ] **Step 1: Write the failing tests** in `crates/voxel/tests/batch.rs`:
  - `fields_of_one_phase_advection_and_coupling_form_one_batch`: `six_fields()` unlinked: one batch, blood.
  - `lanes_are_ordered_by_their_diffusion_class`: `assert_eq!(batches(&six_fields(), &[], usize::MAX)[0].fields, vec![0, 2, 1, 3, 4, 5])` (f2 joins f0's class (0.15, 300)).
  - `fields_that_differ_in_advection_fall_in_two_batches` (Review Focus 1): `f4.advection = false`: fields `[[0, 2, 1, 3, 5], [4]]`.
  - `linked_fields_form_a_batch_apart_from_free_ones`: `linked = [1, 3]`: `[[0, 2, 4, 5], [1, 3]]`.
  - `fields_of_the_bile_phase_form_their_own_batch`: the gadoxetate bile study's `ged`, `ged_bile`: two batches.
  - `max_lanes_cuts_a_batch_in_order`: `max_lanes = 4`: `[[0, 2, 1, 3], [4, 5]]`.
  - `the_phase_plan_storage_equals_today_s_bit_for_bit`: set 10 trees at 400 um: fnv1a of `phase.storage(c, 0.15).to_bits()` over the cells equals `STORAGE_PIN`.
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test batch`. Expected: FAIL to compile (`transport::batch` missing).
- [ ] **Step 3: Implement** `batch.rs`, `PhasePlan` (today's plan code moved into it) and the interim view.
- [ ] **Step 4: Run** `HG -p voxel`. Expected: PASS (the 7 new tests; every other test and Task 2's pins unchanged, the view keeping every user).
- [ ] **Step 5: Commit** `feat(voxel): batches of the fields that share a sweep operator, the phase's plan apart from its lanes`.

### Task 4: The batched CPU sweep

**Files:**
- Modify: `crates/voxel/src/transport/{sweep.rs,mod.rs,wells.rs,order.rs,diffusion.rs,parts.rs,pass_loop.rs}`, `crates/voxel/src/run.rs`, `crates/voxel/src/run/transport.rs`, `crates/voxel/src/cells/{mod.rs,cpu.rs,coupling.rs}`, `crates/voxel/src/observe/cpu.rs`, `crates/voxel/src/testing.rs`, `crates/voxel/examples/cpu_step_timing.rs`, the tests that build a CPU `Transport` (`crates/voxel/tests/{bile,bile_cuda,cells,cells_cuda,device_plan,diffusion,emulate,observe,observe_cuda,parts,sweep,sweep_cuda,transport,tree_split,batch_pins}.rs`, `crates/voxel/tests/common/{reference,sweep,transport}.rs`), `.config/nextest.toml`, `docs/methods/voxel/transport.md` ("In a run": one pass per batch)

**Interfaces:**
- Consumes: Task 3.
- Produces:
  - `Transport::new(plan: Arc<PhasePlan>, lanes: Lanes, threads: usize) -> Result<Transport, VoxelError>` (refuses `lanes.advection != plan.advection`); `lanes(&self) -> usize`, `field(&self, k: usize) -> &str`, `lane_of(&self, field: &str) -> Option<usize>`; per lane `state(k)`, `set_state(k, &[f64])`, `amounts(k)`, `boundary(k)`, `nodes(k)`, `tissue(k)`, `fixed_balance(k)`, `courant(k)`, `pub(crate) bound_concentrations(&mut self, k: usize, c_max: f64)`; `check_fixed_point(&mut self)` names the first lane out of range (`VoxelError::FixedPoint { field, from, to, c_max }`).
  - `testing::bound_concentrations(transport: &mut Transport, k: usize, c_max: f64)`.
  - The CPU state as `[cell][K]` rows; `sweep_fronts` reads a cell's operator once and loops the K lanes per part; `pub(crate) fn update(uc: f64, storage: f64, s: Sums, h: f64) -> f64` (today's `new_value`, the one place DRIVEN adds its terms); boundary totals, continuity per brick and chunk, `links_before` and `balls_after` per lane; the chain order loops the lanes in today's cell loop (Ruling B-e).
  - Interim inside PR 1: the CPU diffusion solves each diffusing lane alone through today's `Diffusion` on a gathered copy of its row (Task 5 replaces it); `Transport::on_parts(plan: Arc<PhasePlan>, lanes: Lanes, partition: &Partition, threads: usize)` refuses `lanes.lanes.len() > 1` (Task 6 lifts it).
  - The run, the cells and the observation build one-lane batches per field (`TransportPlan::into_batch`) until Task 7.

- [ ] **Step 1: Write the failing tests:** in `batch_pins.rs` `batched_lanes_equal_their_pins_on_the_cpu`: `six_fields()` batched (K = 6) and `f0, f2` (K = 2) on set 10 trees and beads at 400 um, 80 steps: for every k, `pin_hash(t.state(k), None, &t.boundary(k)?) == pin("cpu-six-trees-400", t.field(k), n)`; the same for `six_fields_still()` (`cpu-still-*`) and the draining chain (`cpu-still-chain-400`, Ruling B-e). In `transport.rs`: `the_batched_cpu_sweep_gives_the_same_bits_on_1_8_and_32_threads` (K = 6, 20 steps, every lane's state and amounts equal); `setting_one_lane_leaves_the_others_bit_for_bit` (Review Focus 3: after 10 steps `set_state(t.lane_of("f1"), spread_values(..))`, 10 more: every other lane equals a run without the set).
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test batch_pins --test transport`. Expected: FAIL to compile.
- [ ] **Step 3: Implement**; lanes' loops over `&mut [f64]` chunks of K, no `unsafe`, no `std::simd`; move every listed caller; add the 32-thread test to `.config/nextest.toml`.
- [ ] **Step 4: Run** `HG -p voxel` and `HGC -p voxel`. Expected: PASS, every pin unchanged. Then `FAST`.
- [ ] **Step 5: Commit** `feat(voxel)!: the CPU sweep of a batch, its lanes side by side`.

### Task 5: The diffusion behind `BatchDiffusion`, the CG batched on the CPU

**Files:**
- Create: `crates/voxel/src/transport/batch_diffusion.rs`
- Modify: `crates/voxel/src/transport/{diffusion.rs,batch.rs,mod.rs}`, `crates/voxel/src/testing.rs`, `crates/voxel/tests/diffusion.rs`, `.config/nextest.toml`, `docs/methods/voxel/transport.md` ("Time step and the implicit diffusion": the diffusion set, its classes, the interface)

**Interfaces:**
- Consumes: Task 4's rows.
- Produces:
  - In `batch.rs`: `pub struct DiffusionClass { pub porosity: f64, pub diffusion: f64, pub lanes: Range<usize> }` (lane positions; a class is contiguous by Task 3's order); `pub struct DiffusionSet { pub lanes: Vec<usize>, pub classes: Vec<DiffusionClass> }` (a lane is in the set where `diffusion > 0` and some cell has a diffusive face; a class's range holds only lanes of the set); `pub fn diffusion_set(plan: &PhasePlan, lanes: &Lanes) -> DiffusionSet`; `pub struct Tile { pub class: usize, pub lanes: Range<usize> }`; `pub fn tiles(set: &DiffusionSet, kd: usize) -> Vec<Tile>` (consecutive lanes of one class, at most `kd`; a class's lanes share one preconditioner).
  - In `batch_diffusion.rs`: `pub(crate) trait BatchDiffusion: Send { fn prepare(&mut self, class: &DiffusionClass, dt: f64) -> Result<(), VoxelError>; fn solve(&mut self, tile: &Tile, iterate: &mut [f64], stride: usize) -> Result<TileStats, VoxelError>; fn scratch_bytes_per_voxel_and_lane(&self) -> f64; }`; `pub struct TileStats { pub iterations: Vec<u32> }`; `pub(crate) fn apply_flux_form(..)` (today's application per lane; no method writes amounts); `Cg` implements the trait (per-lane scalars, stop rule, restarts, preconditioner, masked lanes, per-lane sums in today's blocks of 4096) and replaces Task 4's interim.
  - `#[doc(hidden)] pub enum TestDiffusion { FixedJacobi { sweeps: u32 } }` and `#[doc(hidden)] pub fn testing::with_diffusion_method(transport: &mut Transport, method: TestDiffusion)` (public enum, private impl: no private trait in a public signature).
  - `Transport::diffusion(k) -> Result<Option<DiffusionTally>>`; `DiffusionTally` gains `class: usize`, `method: DiffusionMethod` (`pub enum DiffusionMethod { Cg }`).

- [ ] **Step 1: Write the failing tests** in `diffusion.rs`:
  - `the_batched_cg_equals_each_lane_alone_with_its_iterations`: `six_fields()` on set 10 beads at 400 um at 0.25 s (Jacobi) and on a 32^3 block of 5 um at 10 s (V-cycle): every lane's pin hash and iterations per step equal its alone run's (`Lanes` of that one field); with `set_batch_limits` `diffusion_tile` 1, 2, 6 alike.
  - `a_lane_of_diffusion_zero_keeps_the_sweeps_bits_beside_diffusing_lanes` (Review Focus 2): lane of `f4` equals, after every step, the same batch with every lane's diffusion 0.
  - `lanes_of_one_porosity_and_diffusion_share_a_class`: lanes `f0, f2, f1, f3, f4, f5`: classes `(0.15, 300)` `0..2`, `(0.15, 700)` `2..3`, `(0.1, 700)` `3..4`, `(0.1, 300)` `5..6`; `set.lanes == vec![0, 1, 2, 3, 5]`.
  - `a_method_without_reductions_closes_the_balance_through_the_interface`: `with_diffusion_method(&mut t, TestDiffusion::FixedJacobi { sweeps: 3 })`, `six_fields()`, 20 steps: every lane's balance within 1e-12, every value at least 0.
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test diffusion`. Expected: FAIL.
- [ ] **Step 3: Implement**; the multi-threaded tests get nextest entries.
- [ ] **Step 4: Run** `HG -p voxel --test diffusion --test batch_pins`. Expected: PASS, pins unchanged.
- [ ] **Step 5: Commit** `feat(voxel): the diffusion of a batch behind one interface, the CG as K solves`.

### Task 6: The partitioned sweep over K-wide rows

**Files:**
- Modify: `crates/voxel/src/transport/{parts.rs,pass_loop.rs}`, `crates/voxel/src/partition/{emulate.rs,emulate/fixed.rs,passes.rs,exchange.rs}`, `crates/voxel/tests/{parts.rs,emulate.rs,partition.rs,tree_split.rs}`, `crates/voxel/examples/{sweep_passes.rs,sweep_depth.rs}`, `.config/nextest.toml`, `docs/methods/voxel/transport.md` ("Across several cards")

**Interfaces:**
- Consumes: Task 4.
- Produces: `on_parts` with any K; cut values `[cut cell][K]`, segment sums `[segment][K]`; a pass settles when no lane of any received value changed its bits; a repeated pass recomputes a cell where any lane of an input changed; `PartedSweep::new(plan: Arc<PhasePlan>, lanes: Lanes, partition: &Partition, precision: Precision)` (`f32` and `i64` per lane in single); `count_crossings` and the emulation off `TransportPlan`.

- [ ] **Step 1: Write the failing tests:** `the_batched_parts_equal_the_whole_sweep_per_lane` (`parts.rs`: `six_fields()` on set 10 trees at 400 um, 3 cards of 2 blocks along y, 20 steps, double: every lane's state, amounts, totals and continuity equal the whole sweep's); `a_batchs_passes_are_the_most_of_its_lanes`; `the_batched_emulation_in_single_equals_each_lane_alone` (`emulate.rs`, 5 slabs, 20 steps).
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test parts --test emulate --test partition --test tree_split`. Expected: FAIL.
- [ ] **Step 3: Implement**; nextest entries for the parts tests.
- [ ] **Step 4: Run** the same and `HGC -p voxel --test sweep_cuda gpu_single_sweep_equals_its_emulation_bit_for_bit`. Expected: PASS. Then `FAST`.
- [ ] **Step 5: Commit** `feat(voxel): the partitioned sweep and its emulation over a batch's rows`.

### Task 7: The run on batches; `voxel-summary/3`; `TransportPlan` removed

**Files:**
- Modify: `crates/voxel/src/run.rs`, `crates/voxel/src/run/{steps.rs,transport.rs,output.rs}`, `crates/voxel/src/cells/{mod.rs,cpu.rs,coupling.rs,gpu.rs}`, `crates/voxel/src/observe/{mod.rs,cpu.rs}`, `crates/voxel/src/transport/{mod.rs,plan.rs,gpu.rs,order.rs,device_plan.rs,device_plan/view.rs}`, `crates/voxel/kernels/sweep.cu` (its comment naming `TransportPlan`), `crates/voxel/src/testing.rs`, `crates/voxel/examples/{sweep_depth.rs,sweep_passes.rs,cpu_step_timing.rs}`, every test still naming `TransportPlan` (`rg -l TransportPlan crates`), `crates/contracts/src/{voxel_summary.rs,lib.rs}`, `crates/contracts/tests/contracts.rs`, `schemas/voxel-summary-3.schema.json` (generated; `-2` removed), `crates/voxstrata/src/main.rs`, `crates/voxstrata/tests/cli.rs`, `crates/voxel/tests/{cells_run.rs,run_cuda.rs,store.rs,provenance.rs,batch_pins.rs}`, `docs/{contracts.md,usage.md}`, `docs/methods/voxel/observation.md` (`voxel-summary/3`)

**Interfaces:**
- Consumes: Tasks 3-6.
- Produces:
  - `pub struct FieldRef { pub batch: usize, pub lane: usize }`; `steps(run, batches: Vec<BatchRun>, cells, writer)` with `pub(super) struct BatchRun<'a> { pub(super) specs: Vec<&'a FieldSpec>, pub(super) transport: Transport, pub(super) plan: f64 }`; `Cells::step(&mut self, transports: &mut [&mut Transport], links: &[FieldRef], t0: f64, t1: f64)`; the observation takes `&[(&Transport, usize)]`; `pub(super) const DEVICE_RUN_LANES: usize = 1` (Global: device lanes).
  - `Transport::on_device(flows: &DeviceFlows, problem: &PerfusionProblem, lanes: Lanes, precision: Precision) -> Result<Transport, VoxelError>`: the options and the step arrive in `Lanes` (built by `Lanes::of(problem, fields, options, dt)`), the advection in `lanes.advection`; the device's operator is `DeviceFlows`, so no `PhasePlan`; refuses more than one lane until Task 8. `FixedBounds::of_phase(plan: &PhasePlan, lane: &Lane, dt: f64)` replaces `of_plan`. `TransportPlan` and `into_batch` are removed: no user is left.
  - `VOXEL_SUMMARY_VERSION = "voxel-summary/3"`; `VoxelSummary.transport_batches: Vec<VoxelTransportBatch>`; `pub struct VoxelTransportBatch { pub fields: Vec<String>, pub phase: Phase, pub coupling: VoxelCoupling, pub lanes: u32, pub tile: u32, pub diffusion_tile: u32, pub diffuses: Vec<String>, pub diffusion_classes: Vec<VoxelDiffusionClass>, pub dt: f64, pub steps: u64, pub depth: u64, pub order: VoxelSweepOrder, pub well_links: Option<VoxelWellLinks>, pub passes: Option<VoxelPasses>, pub timings: VoxelTransportTimings }`; `pub enum VoxelCoupling { Cells, Free }`; `pub struct VoxelDiffusionClass { pub porosity: f64, pub diffusion: f64, pub fields: Vec<String> }`; `VoxelTransportSummary { field, phase, batch: u32, diffusion: Option<VoxelDiffusionSummary>, courant, residual }`; `VoxelDiffusionSummary` gains `class: u32`, `method: VoxelDiffusionMethod` (`Cg`). `deny_unknown_fields` everywhere.
  - The CLI prints a line per batch (`transport of f0, f2 (blood, free, 2 lanes): ...`) and per field (`field f0: diffusion number .., balance residual ..`).

- [ ] **Step 1: Write the failing tests:** contracts `a_voxel_summary_3_has_its_batches` (a `/3` summary round-trips; a document with `transport[].dt` is refused; the version string is `"voxel-summary/3"`); CLI `the_cli_prints_a_line_per_batch_and_per_field` (the shipped SPT lobule study on the CPU, 10 s: stdout holds `transport of S, P (blood, cells, 2 lanes)`); `batch_pins.rs` `batched_runs_keep_the_pins` (the four `run-cpu-*` cases: every field's hash equals `pin(case, field, 0)`; in `run-cpu-linked-six-1000` the summary's `transport_batches[].fields` are `["ged"]` (coupling `cells`) and `["f1", "f2", "f3", "f4", "f5"]` (coupling `free`)); `store.rs` `a_batched_run_writes_today_s_store` (the shipped set 10 trees study at 1000 um: byte-equal to main's store but for the summary and the records, `without_run_details`).
- [ ] **Step 2: Run** `SYNC`; `HG -p contracts -p voxel -p voxstrata --test contracts --test batch_pins --test store --test cli`. Expected: FAIL.
- [ ] **Step 3: Implement**; regenerate the schemas; `rg -n "TransportPlan" crates` is empty; `rg -n "summary\.transport\b|VoxelTransportSummary" crates viewer --glob '!node_modules'` lists every reader to move (the viewer reads `phases.transport` only).
- [ ] **Step 4: Run** `FULL` and `HGC -p voxel -p contracts` plain and poisoned. Expected: PASS, every pin unchanged.
- [ ] **Step 5: Commit** `feat(voxel)!: a run steps its fields in batches; voxel-summary/3`. Hand PR 1's evidence to the controller.

### Task 8: Lanes in the device's sweep

**Files:**
- Modify: `crates/voxel/kernels/{sweep.cu,common.cuh,reduce.cuh}`, `crates/voxel/src/transport/{gpu.rs,device_plan.rs,mod.rs}`, `crates/voxel/tests/{sweep_cuda.rs,batch_pins.rs,device_plan.rs}`, `.config/nextest.toml`, `docs/methods/voxel/transport.md` ("On the GPU": lanes, per-lane constants)

**Interfaces:**
- Consumes: Task 7's `on_device`; Task 1's padding decision.
- Produces:
  - `on_device` takes any K of non-diffusing lanes and one diffusing lane (Global: device lanes); tiles of KT one after the other.
  - `Arrays`/`ArraysArg` gain `lanes: u64` (address of `[K]` `LaneConst`), `lane_count: u64` and the reserved `sink: u64`, `source: u64` (0 until DRIVEN); `LaneConst` 64 bytes (`static_assert` in C, `size_of` in Rust): `porosity, open, k, inv_k, scale, c_max, initial` and the flags; the step's buffer holds the inflows as `[boundary][K]`; `u[2]`, `amount` `[slot][K]`, `node_even` `[node][K]`, inflow and outflow `[face][K]`, continuity and exchange slots `[1024][K]`, overflow words `[K]`.
  - The thread-per-(cell, lane) map (`cell = t / LANES`, `lane = t % LANES`) in `wavefront`, `book_faces`, the continuity, the unadvected step and `tree_wavefronts` (by (node, lane), correctness only); one device helper `template <class F> __device__ void for_each_lane(F f)` in `common.cuh` through which `wavefront_table`, `wavefront_walked` and `wavefront_chain` loop the lanes in a cell's thread (Ruling B-e). The links' passes stay K = 1 (Task 9): a trees-apart batch of more than one lane is refused until Task 9.
  - `check_sizes(sizes, wells, lanes: usize)`: `cells x K < 2^31` per front, 64-bit indices in the full-grid passes.
  - `gpu_sweep_timings_on_set_10` reads `VOXSTRATA_TIMINGS_FIELDS=K` (the study's field copied K times as Task 15's rule, the sweep alone, the step per field printed).

- [ ] **Step 1: Write the failing tests:**
  - `batch_pins.rs` `batched_still_lanes_equal_their_pins_on_the_card`: `six_fields_still()` on set 10 beads at 400 um, double and single, 80 steps, K = 6 and `set_batch_limits` tile 1 and 3: for every k, `pin_hash(..) == pin("gpu-<prec>-still-beads-400", t.field(k), n)`; the draining chain `gpu-*-still-chain-400` with K = 2 (Ruling B-e); K = 1 diffusing lanes (`gpu-*-six-beads-400`, each field a batch of one) unchanged.
  - `sweep_cuda.rs`: `gpu_double_batch_equals_the_cpu_bit_for_bit` (`six_fields_still()`, beads at 400 um, 40 steps: every lane's state, amounts, totals, continuity); `each_lane_s_fixed_point_balance_is_exactly_zero` (single, K = 6, after every step); `a_lane_out_of_its_range_fails_naming_its_field_and_times` (`testing::bound_concentrations(&mut t, t.lane_of("f3"), 0.01)`, 10 steps, `check_fixed_point()` at 2.5 s: `matches!(err, VoxelError::FixedPoint { ref field, from, to, .. } if field == "f3" && from == 0.0 && to == 2.5)`); `a_field_without_advection_beside_advected_ones_keeps_its_bits_on_the_card` (Review Focus 1); `a_diffusing_lane_beside_others_is_refused_until_its_diffusion_takes_lanes` (`six_fields()` K = 6: `VoxelError::Contract` naming `f0`).
  - extend `the_single_step_kernels_have_no_double_instruction` and `the_kernels_of_the_found_links_keep_their_registers_without_spilling` to `LANES` 1, 3, 32 and 64 (no local memory but `wavefront_walked`'s 256-byte frame, exempt by Ruling B-e).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test sweep_cuda --test batch_pins --test device_plan`. Expected: FAIL.
- [ ] **Step 3: Implement**; the per-lane arithmetic is today's per-thread code with `s * LANES + lane` addressing.
- [ ] **Step 4: Run** the same, plain and poisoned, and `/usr/local/cuda-13.0/bin/compute-sanitizer --tool memcheck` on `batched_still_lanes_equal_their_pins_on_the_card`. Expected: PASS, 0 errors.
- [ ] **Step 5: Commit** `feat(voxel): the device's sweep takes a batch's lanes side by side`.

### Task 9: The terminals' passes over K

**Files:**
- Modify: `crates/voxel/kernels/{sweep.cu,wells.cuh}` (`links_before_table`, `links_before_bins`, `links_after_table`, `links_after_bins`, `balls_after`, `link_flags_*`), `crates/voxel/src/transport/gpu.rs` (`SummedPart` per lane), `crates/voxel/tests/{sweep_cuda.rs,batch_pins.rs}`, `docs/methods/voxel/transport.md` ("The trees apart on the card")

**Interfaces:**
- Consumes: Task 8.
- Produces: the passes by (cell, lane): a cell's table entries or bin walk read once for its K lanes; each link's flow per lane with today's operations; the node's value `next[n * K + k]`; sums into `LinksIn[s][k]` (16 bytes per cell and lane, 16 parts with the table, 256 walking the bins); units by integer atomics on `amount[n * K + k]`, combined in the warp as Task 1 decided; the terminals' `[node][K]` rows, which the delay trees read and write. Trees-apart batches of any K accepted.

- [ ] **Step 1: Write the failing tests:** `batch_pins.rs` `batched_still_lanes_equal_their_pins_in_the_trees_mode_on_the_card` (`six_fields_still()` on set 10 trees at 400 um double and single, table and bins, K = 6, 80 steps: pins `gpu-*-still-trees-400`, `fixed_balance(k) == Some(0)`); `sweep_cuda.rs` `a_ball_under_many_cells_books_every_lanes_units_once` (`common::balls`, one ball over 64 voxels, K = 40 still lanes, single, 10 steps: each lane's node amount equals the sum of its links' units, the balance exactly 0).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test batch_pins --test sweep_cuda trees_mode a_ball_under`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `HGC -p voxel --test sweep_cuda --test batch_pins`, plain and poisoned. Expected: PASS, pins unchanged.
- [ ] **Step 5: Commit** `feat(voxel): the terminals' passes read the table once for a batch's lanes`.

### Task 10: The staged record (the mid-size fronts' levers, Ruling S9-a)

**Files:**
- Modify: `crates/voxel/kernels/{sweep.cu,plan.cu}` (`stage_cell` writes the record, `wavefront` reads it), `crates/voxel/src/transport/{gpu.rs,device_plan.rs}`, `crates/voxel/src/cuda/memory.rs` (the scratch's bytes), `crates/voxel/tests/{sweep_cuda.rs,memory_cuda.rs}`, `docs/methods/voxel/transport.md` ("The bound of the mid-size fronts": the levers and the step)

**Interfaces:**
- Consumes: Tasks 8-9; Task 1's record variant and block size.
- Produces: `struct StagedCell` (64 bytes, `static_assert` in C; `STAGED_CELL_BYTES = 64` in Rust): the word, six neighbours' slots, six face flows signed into the cell, the continuity residual, the held links' first and mask, the volume source's bit; the chain in two rounds; `WAVEFRONT_THREADS` per KT as Task 1 decided; the scratch two halves of the largest front.

- [ ] **Step 1: Write the failing tests:** `the_staged_record_is_64_bytes` (`size_of::<StagedCell>() == 64`; the kernel's `static_assert` compiles); `the_staged_record_keeps_every_pin` (`SWEEP_TREES_400_FLOAT_BITS`; `gpu-single-trees-200` at K = 1; `gpu-*-still-trees-400` and `gpu-*-six-trees-400` at K = 6, single and double; the CPU's double); `memory_cuda.rs` `the_record_scratch_is_two_halves_of_the_largest_front` (`flows_buffers` counts `2 * largest_front * 64` bytes).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test sweep_cuda --test memory_cuda staged record_scratch`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `HGC -p voxel --test sweep_cuda --test batch_pins --test memory_cuda`, plain and poisoned. Expected: PASS.
- [ ] **Step 5: The K = 1 gate** on one free hu-gpu card, 3 alternating rounds against main: `VOXSTRATA_TIMINGS_CASES=<agent>/ged1000_100.study.json:100 HGC -p voxel --test sweep_cuda gpu_sweep_timings_on_set_10 --run-ignored only --no-capture`. Expected: median step `<= 80 ms` (or the gate derived again per Global if the delay trees are on main); the peak walking the bins `<= 64` bytes per voxel. A miss: an Nsight Systems trace, the fronts' table and a stop for the controller.
- [ ] **Step 6: Commit** `perf(voxel): a front's cells read one staged record, set 1000 step <a> -> <b> ms`.

### Task 11: Fixed sweeps or one V-cycle replace the conjugate gradient (the CPU, and the device at one lane)

**Files:**
- Modify: `crates/voxel/src/transport/{diffusion.rs,batch_diffusion.rs,diffusion_gpu.rs,gpu.rs,mod.rs}` (the CG, its preconditioner choice, its host scalars and stop rules removed; `Sweeps` and `SingleVCycle` behind `BatchDiffusion`; `DeviceBatchDiffusion` with `DeviceSweeps` and `DeviceVCycle` at one lane; the device's diffusion captured into the step's CUDA graph), `crates/voxel/src/partition/emulate.rs` (its diffusion of each lane after the emulated sweep goes today through `DiffusionSteps` and the CG, `diffuse` in double and `diffuse_fixed`, the single precision's fixed-point application, outside `BatchDiffusion`: it takes the new methods with the same fixed-point application in single, so the emulation stays the device's bits; `DiffusionSteps` in `diffusion.rs` goes with the CG), `crates/voxel/src/multigrid.rs` (the V-cycle as a solver from a zero correction), `crates/voxel/kernels/{diffusion.cu,vector.cu,multigrid_fine.cu,reduce.cuh}` (`dif_pq`, `dif_update`, `dif_direction`, `dif_true`, `dif_seed` and the dot products' brick sums of the diffusion removed; the residual, the sweeps' half sweeps and the correction added), `crates/voxel/src/testing.rs` (`TestDiffusion::VCycles`, `diffusion_in_graph`), `crates/contracts/src/voxel_summary.rs` and the schema (`VoxelDiffusionSummary { kappa, class, method }`, `VoxelDiffusionMethod { Sweeps { count: u32 }, VCycle }`, `VoxelPreconditioner` and `iterations_max`/`iterations_mean` removed; `voxel-summary/3` if no release carried it, else `/4`), `crates/voxstrata/src/main.rs` (the per-field line names the method), `crates/voxel/tests/{diffusion.rs,sweep.rs,sweep_cuda.rs,accuracy.rs,batch_pins.rs,run_cuda.rs}`, `crates/voxel/tests/common/fields.rs` (`PINS` taken again), `testdata/voxels/sweep/*.json` (written again), `.config/nextest.toml`, `docs/methods/voxel/{transport.md,solver.md}` ("Time step and the implicit diffusion", "The implicit diffusion on the device", "The tissue multigrid"), `docs/{usage.md,contracts.md}`

**Interfaces:**
- Consumes: Task 5's `BatchDiffusion`, `DiffusionSet`, `DiffusionClass`, `Tile`, `TileStats`, `apply_flux_form`; Tasks 8-10's device sweep.
- Produces:
  - `pub const KAPPA_VCYCLE: f64 = 0.6` (was 1.0), `pub const KAPPA_TWO_SWEEPS: f64 = 0.15`; `pub enum DiffusionMethod { Sweeps(u32), VCycle }` (replacing Task 5's `Cg`); `pub fn method_of(kappa: f64) -> DiffusionMethod`: `Sweeps(2)` up to `KAPPA_TWO_SWEEPS`, `Sweeps(3)` up to `KAPPA_VCYCLE`, else `VCycle`, `kappa` the class's `dt max_c sum_f D_f / S_c`.
  - Both methods from `x0 = u'`: `r = b - A x0`; the correction `z` from 0 by `n` red-black Gauss-Seidel sweeps of the fine level (red then black half sweep, the tissue multigrid's smoother) or by one V-cycle of today's tissue multigrid; `x = x0 + z`; then `apply_flux_form` unchanged; a value below 0 after it set to 0 and counted (in single the amount kept), as today. `TileStats { iterations }` holds the method's count (sweeps, or 1).
  - CPU and device run the same operations in the same order: in double the device equals the CPU bit for bit.
  - `#[doc(hidden)] TestDiffusion::VCycles { cycles: u32 }`: the reference, `cycles` V-cycles as a stationary solver (no reduction).
  - `#[doc(hidden)] pub fn testing::diffusion_in_graph(transport: &Transport) -> bool`: the device's diffusion is a part of the step's graph (no host read in a step).
  - `pub(crate) trait DeviceBatchDiffusion: Send { fn prepare(&mut self, index: usize, class: &DiffusionClass, dt: f64) -> Result<(), VoxelError>; fn solve(&mut self, tile: &Tile, iterate: DeviceRows, inflow: DeviceRows) -> Result<TileStats, VoxelError>; fn scratch_bytes_per_voxel_and_lane(&self) -> f64; }`, `pub(crate) struct DeviceRows { pub base: u64, pub stride: u32, pub first_lane: u32 }`, used at one lane here (the second trait by Ruling B-g). As the CPU's `BatchDiffusion` (Rulings B-s and B-t, carried here at the PR 1 review): `solve` takes the inflow of each boundary and lane at the step's end, `[boundary][K]` (the held links' `D w` of the right-hand side), and `prepare` takes the class's index in the batch's classes (`index`), so no method searches its classes; `BatchDiffusion::prepare` takes it too.
  - The device's strided access (PR 1 review, Minor 13): a lane's values lie in the rows `[voxel][K]` at the stride K (on the CPU `Column::lane`); the device's methods read and write a tile's lanes in place, a thread per (voxel, lane) with the lane fastest, so that a warp's loads of a voxel's lanes are contiguous; at one lane (this task) the stride is 1. Task 12 measures the strided access at KD > 1 and records whether a copy of the tile into a contiguous scratch pays.
  - The pins of every diffusing field taken again (Step 6); no other bit moves.

- [ ] **Step 1: Write the failing tests:**
  - `diffusion.rs` `the_method_follows_the_diffusion_number`: `method_of(0.15) == Sweeps(2)`, `method_of(0.150001) == Sweeps(3)`, `method_of(0.6) == Sweeps(3)`, `method_of(0.600001) == VCycle`, `method_of(1700.0) == VCycle`.
  - `diffusion.rs` `the_reference_converges`: one step of set 10 beads at 400 um (0.25 s) and of the 32^3 block at 5 um, 700 um^2/s, 10 s, double: `VCycles { cycles: 30 }` and `{ cycles: 40 }` agree to `max_relative_difference <= 1e-12`.
  - `diffusion.rs` `the_fixed_methods_close_the_balance_and_keep_the_bits_of_a_batch`: `six_fields()` on set 10 beads at 400 um and on the block, 20 steps: every lane's balance within 1e-12 (double), every lane equal to its alone run bit for bit, the same on 1 and 8 threads.
  - `accuracy.rs` `the_fixed_diffusion_meets_its_accuracy_gate_at_1000_um` (CPU, double, in the fast tier) and `the_fixed_diffusion_meets_its_accuracy_gate` (`#[ignore]`, run by hand in Step 4): the shipped set 10 trees and beads at 1000 um (the first) and at 400 um, gadoxetate with bile at 1000 um and the SPT lobule's mapped study (the second), each against the same run under `TestDiffusion::VCycles { cycles: 30 }`: at every output time and for every field the largest difference over the voxels at most `1e-3` of the field's peak where its class takes sweeps and `1e-2` where it takes the V-cycle, every total (the amounts, each tag's inflow and outflow, the excreted bile) within `1e-3` relative; each measured value printed.
  - `sweep_cuda.rs` `gpu_double_fixed_diffusion_equals_the_cpu_bit_for_bit` (set 10 trees and beads at 400 um, two sweeps, 40 steps; the block, one V-cycle, 20 steps: values, amounts, totals); `the_diffusion_runs_inside_the_steps_graph` (`testing::diffusion_in_graph(&t)` after a step of each method).
  - `contracts` `a_voxel_summary_names_the_diffusion_method` (a summary with `"method": {"sweeps": {"count": 2}}` round-trips; one with `"preconditioner"` is refused).
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel -p contracts --test diffusion --test accuracy --test contracts` and `HGC -p voxel --test sweep_cuda fixed_diffusion steps_graph`. Expected: FAIL.
- [ ] **Step 3: Implement** on the CPU and the device; `rg -n "conjugate|Preconditioner|iterations_mean|dif_pq|dif_update|dif_direction" crates schemas` is empty; the docs' history of the CG stays in prose where it records measurements.
- [ ] **Step 4: The accuracy gate**: `HG -p voxel --test accuracy the_fixed_diffusion_meets_its_accuracy_gate --run-ignored only --no-capture`. Expected: PASS; the measured table (field, case, largest difference over the peak, worst total) written into `transport.md` ("Time step and the implicit diffusion"), with the comparison of the 2D SPT lobule against the finite elements at refinement 1 (cells P, blood P, P out, cells S and T at 1800 s) **reported, not gated**. A miss: the table and a stop for the controller, two V-cycles the named fallback for the class that misses.
- [ ] **Step 5: Today's transport gates again**: `HG -p voxel --test accuracy the_default_step_meets_the_accuracy_gates_at_400_um --run-ignored only` and the fast tier's accuracy tests. Expected: PASS within their unchanged gates (3 % time error and amounts, 2 s arrival, 5 % bolus peak, order 1.0 +- 0.15).
- [ ] **Step 6: Take the pins again** (after Step 4 passed): `HG -p voxel --test batch_pins capture_today_s_pins --run-ignored only --no-capture` and the same with `HGC`; paste the new hashes of every diffusing case (`cpu-trees-*`, `cpu-beads-*`, `cpu-six-*`, `gpu-*-trees-*`, `gpu-*-beads-*`, `gpu-*-six-*`, `gpu-single-trees-200`, every `run-*`); `SWEEP_TREES_400_FLOAT_BITS`, `SWEEP_TREES_1000_BITS` and `SWEEP_BEADS_1000_BITS` from the hashes their tests print, each comment keeping its old value and "re-pinned with the fixed sweeps or V-cycle in place of the CG"; `VOXSTRATA_WRITE_SWEEP=1 HG -p voxel --test accuracy write_the_sweep_extracts_at_the_default_step --run-ignored only` for `testdata/voxels/sweep/`. Check: every `*-still-*` pin and `STORAGE_PIN` printed unchanged; a change there is a bug, not a re-pin.
- [ ] **Step 7: Run** `HG -p voxel -p contracts -p voxstrata` and `HGC -p voxel -p contracts`, plain and poisoned. Expected: PASS. Then `FAST`.
- [ ] **Step 8: The K = 1 speed gates** on one free hu-gpu card, 3 alternating rounds against main (today's PCG), the diffusion's share of a step from an Nsight Systems trace: `GED1000` (two sweeps at its 0.088) no slower than main's diffusion (39 ms of a step); the SPT lobule's mapped study on the card (its classes take the V-cycle) at least 2.5 times less diffusion per field and step than main's. Record both in `transport.md`. A miss: the trace's table and a stop for the controller.
- [ ] **Step 9: Commit** `feat(voxel)!: the diffusion takes fixed sweeps or one V-cycle, no conjugate gradient`, the body listing every pin's old and new value.

### Task 12: The device's diffusion over a batch's lanes

**Files:**
- Modify: `crates/voxel/src/transport/{diffusion_gpu.rs,gpu.rs,mod.rs}`, `crates/voxel/kernels/{diffusion.cu,multigrid.cu,multigrid_fine.cu,vector.cu}` (`LANES` in the residual, the half sweeps, the restriction, the prolongation, the coarsest solve and the application), `crates/voxel/src/perfusion/cuda.rs` (`LANES = 1`), `crates/voxel/src/testing.rs` (`coarse_level_bytes`), `crates/voxel/tests/{sweep_cuda.rs,batch_pins.rs,perfusion_cuda.rs}`, `.config/nextest.toml`, `docs/methods/voxel/{transport.md,solver.md}`

**Interfaces:**
- Consumes: Task 11's methods and `DeviceBatchDiffusion`; Task 5's tiles; Task 1's KD default.
- Produces: `DeviceSweeps` and `DeviceVCycle` over `[voxel][KD]` (the application 64 / KD cells of KD lanes a thread); coarse coefficients per class, rebuilt when the step changes, shared by the class's lanes; `#[doc(hidden)] pub fn testing::coarse_level_bytes(transport: &Transport) -> Option<u64>`; `on_device` accepts diffusing lanes beside others (Global: device lanes); the perfusion unchanged at `LANES = 1`.

- [ ] **Step 1: Write the failing tests:** `batch_pins.rs` `batched_diffusing_lanes_equal_their_pins_on_the_card` (`six_fields()` on set 10 beads and trees at 400 um, single and double, K = 6, `diffusion_tile` 1, 2, 6: Task 11's pins `gpu-*-six-*-400`, the counts equal the CPU's in double, `fixed_balance(k) == Some(0)`); `sweep_cuda.rs` `a_lane_of_diffusion_zero_keeps_the_sweeps_bits_on_the_card` (Review Focus 2); `gpu_double_batched_vcycle_equals_the_cpu_bit_for_bit` (the block at 5 um, the two 700 classes of `six_fields()`, 20 steps); `two_lanes_of_one_class_share_its_coarse_levels` (`coarse_level_bytes` for `f1` alone equals that of `f1` with a copy of it in its class); extend `the_diffusions_kernels_take_no_local_memory` to `LANES` 1, 2, 4, 8, 16; `perfusion_cuda.rs` `the_perfusion_keeps_its_bits_with_the_lanes_compiled_in` (`TREES_400_PRESSURES` unchanged).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test batch_pins --test sweep_cuda --test perfusion_cuda diffusing diffusion_zero vcycle coarse_levels diffusions_kernels perfusion_keeps`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `HGC -p voxel --test sweep_cuda --test perfusion_cuda --test batch_pins`, plain and poisoned. Expected: PASS.
- [ ] **Step 5: The speed gates** on hu-hpc (`HPC`, A100 or H100), against main's PCG at K = 1 on the same card: hand-written studies (Ruling B-i: the shipped beads study with 8 copies of its field by Task 15's rule) on set 10 beads at 200 um at the shipped step (sweep classes) and at `time.dt` 40 s (V-cycle classes, the full voxel's diffusion number about 4): the diffusion per field and step at K = 8 at least 1.25 times less (sweeps) and 3 times less (V-cycle) than main's K = 1. Record the table in `transport.md`.
- [ ] **Step 6: Commit** `perf(voxel): the device's diffusion over a batch's lanes, per field <a> -> <b> ms`.

### Task 13: The consumers on lanes; the run's device batches

**Files:**
- Modify: `crates/voxel/kernels/{cells.cu,observe.cu,pyramid.cu}`, `crates/voxel/src/cells/{gpu.rs,mod.rs}`, `crates/voxel/src/observe/gpu.rs`, `crates/voxel/src/transport/{pyramid.rs,mod.rs}`, `crates/voxel/src/run/{steps.rs,transport.rs}` (`DEVICE_RUN_LANES` removed), `crates/voxel/tests/{cells_cuda.rs,observe_cuda.rs,run_cuda.rs,batch_pins.rs}`, `docs/methods/voxel/{cells.md,observation.md,store.md}`

**Interfaces:**
- Consumes: Tasks 8-12.
- Produces: `pub(crate) struct DeviceField { pub base: u64, pub amount: u64, pub stride: u64, pub lane: u64, pub exchanged: u64, pub scale: f64, pub overflow: u64, pub word: u64, pub voxel_slot: u64, pub slots: u64, pub porosity: f64, pub volume: f64, pub single: bool }` replacing `DeviceBlood`; `Transport::device_field(k) -> Option<(DeviceField, &FlowsIn)>` (any K from here); `LinkArgs` gains `stride` (`static_assert` 7 x 8 bytes); `Transport::levels(&mut self, first: usize) -> Result<Vec<PendingLevels>, VoxelError>` (every lane's level 0 in one pass, then each field's coarser levels); the observation reads `(base, stride, lane)`; the run forms device batches of any K.

- [ ] **Step 1: Write the failing tests:** `batch_pins.rs` `batched_runs_keep_the_pins_on_the_card` (the four `run-gpu-single-*` and `run-gpu-double-*` cases: every field's pin, the laws' balances, `fixed_balance(k) == Some(0)`); `cells_cuda.rs` `setting_one_lane_leaves_the_others_bit_for_bit_on_the_card` (Review Focus 3: the cells write `ged`'s lane; the free lanes equal a run without cells); `observe_cuda.rs` `the_observation_of_a_batch_equals_each_field_alone` (region curves and MRI of the blood fields, K = 2); `run_cuda.rs` `a_batched_run_on_the_card_writes_today_s_store` (the shipped set 10 trees study at 400 um: byte-equal but for the summary and the records).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test batch_pins --test cells_cuda --test observe_cuda --test run_cuda`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same, plain and poisoned. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel): the cells, the observation and the outputs read a batch's lanes on the card`.

### Task 14: The memory rule, the diffusion tile's choice, a stream per batch

**Files:**
- Modify: `crates/voxel/src/cuda/memory.rs` (`BYTES_PER_VOXEL_MAX` replaced by `pub fn bytes_per_voxel_max(phases: u32, fields: u32, tile_scratch: f64, tile_lanes: u32) -> f64` and `PHASE_BYTES = 40`, `FIELD_BYTES = 16`, `SWEEPS_LANE_BYTES = 8`, `VCYCLE_LANE_BYTES = 16`), `crates/voxel/src/run/transport.rs` (`ensure_fields_fit` picks KD), `crates/voxel/src/run/steps.rs`, `crates/voxel/src/transport/gpu.rs` (a stream and a graph per batch, joined at the split steps' ends and at the stops), `crates/voxel/tests/{memory_cuda.rs,run_cuda.rs,bile_cuda.rs,sweep_cuda.rs}`, `.config/nextest.toml`, `docs/usage.md` (the rule's table), `docs/methods/voxel/transport.md` ("In a run")

**Interfaces:**
- Consumes: Tasks 8-13, Task 5's `tiles`.
- Produces: `fn diffusion_tile(free: u64, need: impl Fn(usize) -> u64, lanes: usize) -> Option<usize>` (the largest of 1, 2, 4, 8, 16 and `lanes`, at most 16, leaving a tenth of the card free; `None` refuses with `VoxelError::Memory` naming the fields, the bytes per voxel and the card); each batch on its own stream.

- [ ] **Step 1: Write the failing tests:** `memory_cuda.rs` `the_device_memory_of_each_phase_stays_within_the_rule` (set 10 trees at 200 um walking the bins: K = 1 at most 64 bytes per voxel with three granules of margin, K = 4 and 16 within `bytes_per_voxel_max`); `run_cuda.rs` `a_short_card_lowers_the_diffusion_tile_and_keeps_the_bits` (Review Focus 4: `run-gpu-single-linked-six-1000` under `testing::cap_free_memory` set so that a tile of 16 lanes does not fit and 4 does: the free batch's `diffusion_tile == 4`, every field's pin); `a_run_that_does_not_fit_at_one_lane_a_tile_is_refused_naming_its_fields` (the message holds `f0`, `f5` and `bytes per voxel`); `bile_cuda.rs` `two_phases_on_two_streams_stop_together_at_an_odd_output_time` (Review Focus 5: the bile study at 1000 um, an output at 10.1 s: both batches' steps and states equal a run on one stream); `sweep_cuda.rs` `the_lanes_give_the_same_bits_on_two_cards` (spec test 4: needs two free cards, skips naming why otherwise; `six_fields()` K = 6 single on set 10 trees at 400 um: every lane's hash equal on both).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test memory_cuda --test run_cuda --test bile_cuda --test sweep_cuda rule diffusion_tile not_fit two_phases two_cards` (two cards free for the last). Expected: FAIL.
- [ ] **Step 3: Implement**; the 64-byte tests and docs move to the rule; nextest entries for the memory tests.
- [ ] **Step 4: Run** `FULL` and `HGC -p voxel -p contracts` plain and poisoned. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel)!: the memory rule per phase, field and diffusion tile; a stream per batch`. Hand PR 2's evidence (Tasks 10-12's gate tables, Task 11's accuracy table and pin list) to the controller.

### Task 15: The synthetic many-field study and its gates

**Files:**
- Modify: `scripts/slurm/derive_study.py` (`--fields K`), `scripts/tests/test_slurm.py`, `docs/slurm.md` ("A job array"), `docs/methods/voxel/transport.md` ("In a run": the many-field gates)
- Create: `scripts/slurm/batched.list`

**Interfaces:**
- Consumes: PRs 1-2 merged.
- Produces: `derive_study.py STUDY DIR --fields K [--dt S]`: K copies of the study's first field, ids `<id>_<k>`, diffusion alternating 300 and 700 um^2/s, porosity alternating its own and half of it (exact in binary), each tag's inflow table delayed by `2 k` s; `--dt` sets `time.dt` (the V-cycle variant); `batched.list`: set 10 beads at 200 um K = 1, 8, 40 at the shipped step and at `--dt 40`, and at 100 um K = 1, 8, single.

- [ ] **Step 1: Write the failing tests** in `scripts/tests/test_slurm.py`: `test_derive_study_fields_makes_k_distinct_fields` (K = 4 on `vessels_10_ged_beads.study.json`: ids `ged_0..ged_3`, diffusions `[300, 700, 300, 700]`, porosities `[0.15, 0.075, 0.15, 0.075]` compared exactly, the second field's inflow times those of the first plus 2 s); `test_derive_study_dt_sets_the_step` (`--dt 40`: `time.dt == 40`); `test_the_batched_list_runs_k_1_8_40_at_200_um_and_1_8_at_100_um`. Run `SYNC`; `ssh hu-gpu 'cd ~/slidesim-work/check/slidesim-batched && uvx --with numpy --with matplotlib pytest -q scripts/tests/test_slurm.py'`. Expected: FAIL (3 tests).
- [ ] **Step 2: Implement**; run again. Expected: PASS.
- [ ] **Step 3: The runs on hu-hpc** (`HPC`, `GPU=a100,h100 RUN_TIME=02:00:00 <agent>/scripts/slurm/submit.sh array <agent>/scripts/slurm/batched.list`; the sweep alone by `VOXSTRATA_TIMINGS_FIELDS` in a `run.sbatch` job). Expected: the sweep per field at K = 8 `<= 1/4` and at K = 40 `<= 1/10` of K = 1's at 200 um; the transport step per field at K = 40 `<= 1/5`; at 100 um, K = 8, `<= 1/3`; the diffusion per field against main's PCG at K = 1 on the same card: the sweep classes (shipped step) at least 1.25 times less at K = 8, the V-cycle classes (`--dt 40`) at least 3 times less at K = 8 and K = 40. A miss: the table and a stop for the controller.
- [ ] **Step 4: Commit** `feat(scripts): many-field studies for the batched transport's gates`, with the table in `transport.md`.

### Task 16: The shipped studies' gates, the cross-machine bits and the docs

**Files:**
- Modify: `docs/methods/voxel/{transport.md,solver.md,cells.md,observation.md,store.md,index.md}`, `docs/{usage.md,contracts.md,slurm.md}`

**Interfaces:**
- Consumes: Tasks 1-15.
- Produces: the spec's table measured, each row with its commit and card.

- [ ] **Step 1: K = 1 end to end** on hu-gpu (release CLI, single, one free RTX 4090): `GED1000`, 300 s, 3 alternating rounds against main. Expected: `<= 120 s` (a recorded target: a miss records the per-phase times and the cause).
- [ ] **Step 2: SPT lobule** (K = 2, V-cycle classes): the card (hu-gpu) and the CPU (4 threads), 3 alternating rounds against main. Expected: transport `<= 0.5` and `<= 0.6` of main's.
- [ ] **Step 3: Gadoxetate with bile** (set 10 trees at 100 um with cells, A100 via `HPC`, against main's run of the same job): the run `<= 1.02` of main's; the streams' overlap reported.
- [ ] **Step 3b: The diffusion's accuracy at production size** (on the device, single): `GED1000` on hu-gpu and gadoxetate with bile at 100 um on an A100 (`HPC`), each against the same run with `TestDiffusion::VCycles { cycles: 30 }` set by `testing::with_diffusion_method` in an ignored test of `run_cuda.rs` (`the_fixed_diffusion_meets_its_accuracy_gate_at_100_um`): the gate of Task 11 Step 4 (1e-3 of the peak for sweep classes, 1e-2 for V-cycle classes, totals within 1e-3). A miss: the table and a stop for the controller.
- [ ] **Step 4: The same bits across machines** (spec test 4): the shipped SPT lobule study and `--fields 8` of set 10 beads at 200 um, single, on an RTX 4090 (hu-gpu) and an A100 (`HPC`): `sha256sum` of every field's level-0 chunks at the last output equal. A difference: the first differing field and chunk reported to the controller.
- [ ] **Step 5: Write** every row into `transport.md`, the rule and the summary into `docs/usage.md` and `docs/contracts.md`, the lanes into `cells.md` and `observation.md`, the many-field runs into `docs/slurm.md`.
- [ ] **Step 6: Run** `FULL`. Expected: status 0 (the docs build strict).
- [ ] **Step 7: Commit** `docs(voxel): the batched transport's gates, measured`. Hand PR 3's evidence to the controller.

---

## Self-review

- **Spec coverage.** Decided 1 (order): PR boundaries; DRIVEN's `update` (Task 4) and null `sink`/`source` (Task 8); `book_terms`, `checkpoint`, `restore` are DRIVEN's (the spec). Decided 2: Tasks 2, 4-14. Decided 3: `!` commits; the two interims inside PR 1 (Global). Decided 4: lane order and KT (Tasks 3, 8), no instance code. Decided 5: Global. Decided 6, B-b, B-d: Global, Tasks 10-12, 15, 16. Decided 7: `tree_wavefronts` correctness only (Task 8), the terminals' rows (Task 9). S9-a: Tasks 9, 10. Decided 9, 16 and B-g: Tasks 5, 11, 12, 15, 16. B-a: Task 14. B-c: nothing to build. B-e: Tasks 4, 8. B-f: Task 16. Spec tests 1-12: Task 2 (1), 4-7 and 8-14 (2, 3), Tasks 14 and 16 (4), every task (5), Task 8 (6, with the times), Task 6 (7), Task 13 (8), Tasks 7 and 13 (9), Tasks 8 and 12 (10), Tasks 5 and 11 (11), Task 14 (12).
- **Order.** Every test uses only what earlier tasks built: the method swap and its re-pinning come before any test that pins a diffusing device lane beside others (Task 11 before 12), the device's diffusing lanes wait for Task 12, the trees-mode device lanes for Task 9, the consumers for Task 13, the memory rule's diffusing lanes for Task 14 after 11-12.
- **Type consistency.** `PhasePlan`, `Lane`, `Lanes`, `BatchSpec`, `Coupling`, `DiffusionSet`, `DiffusionClass`, `Tile`, `TileStats`, `BatchLimits`, `TestDiffusion`, `FieldRef`, `DeviceField`, `DeviceRows`, `StagedCell`, `LaneConst`, `VoxelTransportBatch`, `VoxelCoupling`, `VoxelDiffusionClass`, `pin_hash`, `pin` defined once each and used under those names.
- **Proportion.** About half the spec's length; no function bodies.

## Pre-flight resolution

| Finding | Resolved in |
| --- | --- |
| A2, B3: no source of the storage hash | Task 2 Steps 1-2 capture `STORAGE_PIN`; Task 3 test 7 reads it |
| A3, B2: `pin_hash` against one-field `Transport`; lane k is not field k; `PINS` before the tests | Task 2: `pin_hash(state, fixed, totals)`, `pin(case, field, steps)` by field id, capture (Steps 1-2) before the tests (Step 3); Global "Lane order" |
| A5, B4: `TransportPlan` users between Tasks 4 and 7 | Task 3's one-lane view with `Deref`; Task 4 moves the `Transport::new` callers (listed); Task 6 the partition's; Task 7 removes the view with its last users (`rg -l TransportPlan` empty) |
| A6, B5: `with_diffusion_method` missing; private trait in a public signature | Task 5: `testing.rs` in Files; `TestDiffusion` public enum, the trait stays private |
| A8: `bound_concentrations` per lane | Task 4 Interfaces; Task 8 test uses `(t, k, c_max)` |
| A10: three ends of `max_lanes` | Global "Device lanes, the one story"; Tasks 7, 8, 11, 12, 13 |
| A11: `on_device` signature | Task 7 Interfaces, with options and step through `Lanes`, advection in `Lanes`, no `PhasePlan` on the device (its operator is `DeviceFlows`) |
| A12: Task 8 trees tests before the passes | Task 8 tests beads and the draining chain; trees-mode K = 6 in Task 9 |
| A13: Task 8 diffusing lanes before the device diffusion | Task 8 uses `six_fields_still()` and K = 1 diffusing lanes; diffusing lanes beside others in Task 12 |
| A14, B12: memory rule before the device diffusion | Task 14 (old 12) after Tasks 11-12 (old 13-14) |
| A19, B10: `VOXSTRATA_TIMINGS_FIELDS` unbuilt; "Task 8's method" | Task 8 Interfaces build the variable; Global spells the method out; Task 10 renamed "the mid-size fronts' levers"; `GED1000` defined in Global |
| A21, B7: `observation.md`, `cells/gpu.rs`, `observe/cpu.rs` | Task 7 Files |
| A24: porosity `2/3` not exact | Task 15: half of the porosity, exact, compared exactly |
| A25: Task 15 writes `transport.md` | Task 15 Files |
| A26, B1: ledger path and git-ignored | Header and Task 1: `2026-12-12-voxel-batched-transport`, not committed; the spike's code on `spike/voxel-batched` |
| A27: no linked field pinned | Task 2 case `run-linked-six-1000`; Tasks 7 and 13 check it |
| A28, C9 (test 10): local memory and PTX of lane kernels | Task 8 Step 1 extends the two existing tests; Task 12 extends `the_diffusions_kernels_take_no_local_memory` |
| A29, B16, C9 (test 4): two cards and machines | Task 14 `the_lanes_give_the_same_bits_on_two_cards`; Task 16 Step 4 |
| C9 (test 6): "the times between which" | Task 8 `a_lane_out_of_its_range_fails_naming_its_field_and_times` |
| B6: `emulate/fixed.rs`, `passes.rs` | Task 6 Files |
| B13: wiring of the device's diffusion; duplicate local-memory test | Tasks 11-12 Files (`gpu.rs`, `mod.rs`); the existing test extended in Task 12 |
| B14: coarse-level bytes | Task 12 `testing::coarse_level_bytes` |
| C1: one trait versus two | Ruling B-g, noted in the header |
| C2: pushing versus PR steps | Global "Pushing"; every PR step hands evidence to the controller |
| C3: nextest entries | Tasks 4, 5, 6, 8, 11, 12, 14 Files and Steps |
| The user's decision of 2026-12-12: fixed sweeps or one V-cycle replace the CG | Task 11 (the method on the CPU and the device, the accuracy gate, the pins taken again, the K = 1 speed gates), Task 12 (the device's lanes, the K = 8 speed gates), Task 14 (`SWEEPS_LANE_BYTES`), Tasks 15-16 (the many-field and shipped gates, the accuracy at production size); Global "Bits", "Memory rule", "Gates" |
| C7: lane loop triplicated | Task 8: one `for_each_lane` helper in `common.cuh` |
