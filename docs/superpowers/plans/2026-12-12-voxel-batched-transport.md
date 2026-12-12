# The voxel engine's one-pass (substance-batched) transport Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every field that shares a sweep operator is swept, booked and diffused in one pass, its K values side by side (`[slot][K]`, a thread per cell and field), on the CPU and on CUDA devices, bit for bit per field with today's one-field transport, with the scale track's mid-size-front levers (a step of set 1000 trees at 100 um of at most 80 ms at K = 1) and the many-field gates met.

**Architecture:** A study's fields fall into batches (same phase, advection and coupling class); a batch is one `Transport` over a shared `PhasePlan` (CPU) or `DeviceFlows` (device) and per-lane constants (`Lanes`). Every kernel maps a thread to a (cell, lane), the lane fastest, and repeats today's per-thread arithmetic per lane, so each lane keeps today's bits; a front's cells read a staged 64-byte record (front-local, two dependent rounds). The diffusion is one batched solve behind a solver interface (`BatchDiffusion`), first implemented by today's CG as K independent solves sharing each pass, its method pending the diffusion spike.

**Tech Stack:** Rust 1.100 (edition 2024), rayon, `cudarc` 0.19, CUDA C kernels through NVRTC (`--fmad=false`), serde/schemars contracts, zarrs, nextest, Slurm (`scripts/slurm`), Nsight Systems.

**Spec:** `docs/superpowers/specs/2026-12-12-voxel-batched-transport-design.md` (design 7cc4253a, rulings folded in 90f94aec). Read it, `docs/methods/voxel/transport.md` ("On the GPU", "The wavefront chain", "The trees and the chain", "Precision, balance and determinism", "Across several cards"), `docs/methods/voxel/solver.md` ("Conjugate gradient", "The tissue multigrid", "On the GPU"), "The bound of the mid-size fronts" in `transport.md` at b2e01ae6 (worktree `slidesim-scale-2`), and the ledger `.superpowers/sdd/2026-12-12-batched-transport/progress.md` before any task.

## Global Constraints

- Docs, comments, commits and PRs in plain English; never the em dash character; never any agent attribution (no Co-Authored-By, no "Generated with" lines). Conventional commits. Never push; the controller merges.
- No backwards compatibility (Decided 3): one sweep path batched over K, K = 1 a batch of one; the per-field `Transport` goes with every consumer; no flag, alias or second path. Schemas only via `cargo run -p contracts --example write-schemas`. Never edit CHANGELOG.md or generated files by hand.
- Bits (Decided 2): every lane equal to today's one-field sweep bit for bit, on the CPU and CUDA, in double and in single; the CPU's double equals the device's double to the bit; the fixed-point balance exactly 0 per field after every step (`fixed_balance(k) == Some(0)`), i64 amounts per value and i128 totals as today; the same bits on any number of threads, any KT, any KD, any card. The pins of today (`SWEEP_TREES_400_FLOAT_BITS = 0xa99f_5a54_bbd5_ffb9`, `testdata/voxels/sweep/`, the trees' state hash at 1000 um, Task 2's per-field pins) never move; on a rebase onto a main that changes the trees mode they are taken again from that main first (Ruling B-d).
- Kernels: plain CUDA C in `crates/voxel/kernels/*.cu` through NVRTC with `--fmad=false`; no cuBLAS, CUB, Thrust, NCCL or MPI; no float atomics; integer atomics on i64 allowed. `LANES` is a compile-time constant of every batched kernel, variants cached on disk by SHA-256 as today; the perfusion's multigrid compiles with `LANES = 1`.
- Precision (Decided 5): storage `float` or `double` as today; no bf16 or fp16 for any value, amount or term.
- Layout values from the spec: `[slot][K]`, no padding of K, buffers at the driver's 256-byte alignment; one tile (KT = K) while `median front cells x K x 16 B <= L2 / 2` (36 MB on an RTX 4090), else tiles of KT lanes, a multiple of 32 (and of F for instances), swept one after the other; KD the largest of 1, 2, 4, 8, 16 and the tile's lanes that fits the memory rule, at most 16; the staged record 64 bytes per cell; blocks of 128 threads for KT >= 4, 32 below (until Task 1 fixes them).
- Memory rule (Ruling B-a), single, one advective phase: `B <= 40 + 16 F + s_m F_D` bytes per voxel, `s_m` = 8 for the CG by Jacobi and 16 by the V-cycle, `F_D` the lanes of the largest diffusion tile; one field by Jacobi gives exactly 64. Bile runs keep a measured budget; the cells' budget (30 per tissue voxel) stays apart; double is measured, not gated.
- Gates (Rulings S9-a, B-b, B-d, B-f): K = 1 on an RTX 4090 of hu-gpu: set 1000 trees at 100 um, single, table, a step `<= 80 ms` (89.2 ms today; derived again by Task 8's method if the delay trees land before Task 10), 300 s end to end `<= 120 s` (a recorded target), peak `<= 64` bytes per voxel walking the bins. Many fields on hu-hpc's 80 GB cards (A100 or H100) through Slurm, in the beads mode: set 10 beads at 200 um, the sweep per field at K = 8 `<= 1/4` and at K = 40 `<= 1/10` of K = 1's, the whole transport step per field at K = 40 `<= 1/5`; the batched CG's diffusion per field at K = 8 at least 1.5 times less by Jacobi and 2 times by the V-cycle (or what Task 1 sets); set 10 beads at 100 um, K = 8, the sweep per field `<= 1/3`. SPT lobule (K = 2): transport phase `<= 0.7` of today's on the device, `<= 0.85` on the CPU (4 threads). Gadoxetate with bile (set 10 trees at 100 um with cells, A100): run `<= 1.02` of today's. TPM: the shipped models only.
- Measurement: GPU timings on one harness in one session, alternating at least 3 rounds of main and the branch; a step is the median of `SLIDESIM_TIMINGS_STEPS=20` steps of `gpu_sweep_timings_on_set_10` (`crates/voxel/tests/sweep_cuda.rs`, `SLIDESIM_TIMINGS_CASES=<study>:<um>`, extended by Task 8 with `SLIDESIM_TIMINGS_FIELDS=K`); every gate recorded in the docs with its commit.
- Tests run on hu-gpu, never on the workstation (the user's rule of 2026-12-12). Per task: focused nextest runs and the fast tier; the full check only before a PR:
  - `SYNC`: `rsync -a --checksum --exclude=/.git --exclude=/target --exclude=/.superpowers --exclude=node_modules /datam2/worktrees/slidesim-batched/ hu-gpu:slidesim-work/check/slidesim-batched/`
  - `HG <args>`: `ssh hu-gpu 'cd ~/slidesim-work/check/slidesim-batched && source ~/.cargo/env && export CARGO_TARGET_DIR=$PWD/target && nice -n 10 taskset -c 0-31 cargo nextest run <args>'` (after `SYNC`; the CLI's tests add `source deps/install/native-check/env.sh &&`).
  - `HGC <args>`: `HG` with `CUDA_VISIBLE_DEVICES=<a card nvidia-smi shows free> SLIDESIM_REQUIRE_CUDA=1` exported; plain, then again with `SLIDESIM_POISON_FREED=1` where a task says "poisoned".
  - `FAST`: `/datam2/workspaces/slidesim-remote/remote-check.sh /datam2/worktrees/slidesim-batched --fast`; `FULL`: the same without `--fast`. Pass: the last line reads `==> remote-check slidesim-batched on hu-gpu: status 0`.
  - A test on more than one thread gets an entry in `.config/nextest.toml` (default and ci lists). Long descriptive snake_case test names; doc comments on every public item.
- hu-gpu (shared): `source ~/.cargo/env`; scratch in `mktemp -d ~/slidesim-work/agent.XXXXXXXX`, removed alone at the end (never a glob in `~/slidesim-work`); `nice -n 10 taskset -c 0-31`; one card `nvidia-smi` shows free.
- hu-hpc (Slurm, `docs/slurm.md`): work in `/lustre/biologie/<user>`, never `/home`; no heavy work on the login node; `--mem` at most 8 GB per CPU. A branch build lives in `mktemp -d /lustre/biologie/<user>/agent.XXXXXXXX` holding the branch's tracked files (`git ls-files -z | rsync -a --from0 --files-from=- . hu-hpc:<agent>/`), its `scripts/slurm/site.env` copied from the cluster checkout with `SLIDESIM_PREFIX=<agent>` and `deps/install/native-opt` linked to the cluster checkout's; built with `<agent>/scripts/slurm/submit.sh build`, run with `GPU=a100,h100 <agent>/scripts/slurm/submit.sh run ...`, fetched with `scripts/slurm/fetch.sh`; the agent directory removed after its runs are fetched.
- Workstation: editing and light builds only (`cargo check`, at most 10 CPUs, load below 16), temp files in `mktemp -d /datam2/tmp/agent.XXXXXXXX`.

## Review Focus

1. **A study whose fields of one phase differ in `advection`** (a field that is not advected beside advected ones): two batches, the unadvected one stepping every slot in one launch; each field's bits equal its pin (Task 3 test `fields_that_differ_in_advection_fall_in_two_batches`, Task 8 test `a_field_without_advection_beside_advected_ones_keeps_its_bits_on_the_card`).
2. **A lane of diffusion 0 in a batch whose other lanes diffuse:** outside the diffusion set, its values after the step are the sweep's bits, and the iterate's buffer holds its row untouched (Task 5 test `a_lane_of_diffusion_zero_keeps_the_sweeps_bits_beside_diffusing_lanes`, Task 13 on the card).
3. **A state set from outside on one lane** (`set_state(k, ..)`, the cells writing back one link): only lane k changes; every other lane's values and amounts keep their bits (Task 4 test `setting_one_lane_leaves_the_others_bit_for_bit`, Task 11 on the card).
4. **A card short of memory for KD = 16:** the early check lowers KD before it refuses, and the run's bits do not change; a run that does not fit at KD = 1 is refused naming the fields and the bytes (Task 12 tests `a_short_card_lowers_the_diffusion_tile_and_keeps_the_bits`, `a_run_that_does_not_fit_at_one_lane_a_tile_is_refused_naming_its_fields`).
5. **An output time that is no multiple of `time.dt` with the blood's and the bile's batches on two streams:** both batches take the same rest steps before the stop, and the cells and the outputs at the stop see both batches finished (Task 12 test `two_phases_on_two_streams_stop_together_at_an_odd_output_time`).

---

## PR boundaries

- **Checkpoint (no PR), Task 1:** the spike B0 on a local branch `spike/voxel-batched`, never merged; its numbers set Task 10's block size, the padding, KD's default and Task 13 and 14's gates.
- **PR 1 (Tasks 2-7), the CPU reference (B1):** pins, batches and lanes, the batched CPU sweep, the diffusion interface with the CG, the partitioned sweep, the run on batches and the summary. The device keeps batches of one lane (`DeviceTransport::max_lanes() == 1`) until Task 11.
- **PR 2 (Tasks 8-12), the device's sweep (B2):** lanes in the sweep and the passes, the staged record (Task 9's levers), the consumers, the memory rule and the phases' streams.
- **PR 3 (Tasks 13-14), the device's diffusion (B3):** the batched CG by Jacobi, then by the V-cycle.
- **PR 4 (Tasks 15-16), the gates and the docs (B4).**

Each PR: `FULL` green, `HGC -p voxel -p contracts` plain and poisoned on one free card in its description, reviewed, merged by the controller.

## File Structure

| File | Responsibility | Tasks |
| --- | --- | --- |
| `crates/voxel/src/transport/batch.rs` (new) | `Coupling`, `BatchSpec`, `batches`, `Lane`, `Lanes`, `DiffusionSet`, `DiffusionClass`, `Tile`, `BatchLimits`, `set_batch_limits` | 3, 5 |
| `crates/voxel/src/transport/plan.rs` | `PhasePlan` (the operator, shared), split from `TransportPlan`; `Lanes::of` | 3 |
| `crates/voxel/src/transport/sweep.rs` | the CPU sweep over `[cell][K]` rows; `update`; booking per lane; the chain order's lane loop | 4 |
| `crates/voxel/src/transport/batch_diffusion.rs` (new) | `BatchDiffusion` (CPU), `TileStats`, the application in flux form, `FixedJacobi` (tests) | 5 |
| `crates/voxel/src/transport/diffusion.rs` | the CG as K independent solves behind `BatchDiffusion` | 5 |
| `crates/voxel/src/transport/{parts.rs,pass_loop.rs}`, `crates/voxel/src/partition/emulate.rs` | the partitioned sweep and its single emulation over K-wide rows | 6 |
| `crates/voxel/src/transport/mod.rs` | `Transport` as a batch, lane queries, `FieldRef`, `DeviceField` | 4, 7, 8 |
| `crates/voxel/src/run.rs`, `crates/voxel/src/run/{steps.rs,transport.rs,output.rs}` | the run on batches, progress per batch, the summary | 7, 12 |
| `crates/voxel/src/cells/{mod.rs,gpu.rs}`, `crates/voxel/kernels/cells.cu` | links through `FieldRef` and `LinkArgs.stride` | 7, 11 |
| `crates/voxel/src/observe/{mod.rs,gpu.rs}`, `crates/voxel/kernels/observe.cu` | field views (base, stride, lane) | 7, 11 |
| `crates/contracts/src/voxel_summary.rs`, `schemas/voxel-summary-3.schema.json` | `voxel-summary/3`: `transport_batches`, the per-field record | 7 |
| `crates/slidesim/src/main.rs` | the CLI's lines per batch and per field | 7 |
| `crates/voxel/src/transport/gpu.rs`, `crates/voxel/kernels/sweep.cu` | lanes in every sweep kernel, the staged record, the links' passes, the booking | 8, 9, 10 |
| `crates/voxel/src/transport/device_plan.rs`, `crates/voxel/kernels/plan.cu` | the record's arrays at build, `check_sizes` with K | 8, 10 |
| `crates/voxel/src/transport/pyramid.rs`, `crates/voxel/kernels/pyramid.cu` | the levels of a batch's fields in one pass | 11 |
| `crates/voxel/src/cuda/memory.rs` | the memory rule, KD's choice in the early check | 12 |
| `crates/voxel/src/transport/diffusion_gpu.rs`, `crates/voxel/kernels/{diffusion.cu,vector.cu,multigrid.cu,multigrid_fine.cu,reduce.cuh}` | `DeviceBatchDiffusion`, the batched CG, its passes and V-cycle | 13, 14 |
| `scripts/slurm/{derive_study.py,batched.list}` | `--fields K`; the many-field runs | 15 |
| `docs/methods/voxel/{transport.md,solver.md,cells.md,observation.md,store.md}`, `docs/usage.md`, `docs/contracts.md`, `docs/slurm.md` | each task's own section; the gates' numbers in Task 16 | 4-16 |

---

### Task 1: The spike B0 (checkpoint)

**Files:**
- Create (branch `spike/voxel-batched` from main aa99423a, never merged): a copy of `crates/voxel/kernels/sweep.cu` with the batched link-free `wavefront` and the staged record, `crates/voxel/kernels/diffusion.cu` with batched Jacobi and V-cycle passes, and their timing tests in `crates/voxel/tests/sweep_cuda.rs` behind `#[ignore]`.
- Modify: `.superpowers/sdd/2026-12-12-batched-transport/progress.md` (the results and the decisions).

**Interfaces:**
- Consumes: today's kernels and `gpu_sweep_timings_on_set_10`.
- Produces: the ledger entries Task 10 (block size, whether the record reaches the 80 ms path), Task 8 (padding of K) and Tasks 12-14 (KD's default, the Jacobi and V-cycle gates) read. No code reaches main.

- [ ] **Step 1: The K = 1 levers on set 1000 trees at 100 um** (calibrated, single, table, one free hu-gpu card, 3 alternating rounds against main): the step with (a) today's kernel, (b) the 64-byte staged record and two rounds, (c) (b) with only the in-flow neighbours loaded. Expected: (b) or (c) at or below 80 ms. Record the table (variant, step, tissue chain, registers).
- [ ] **Step 2: Lanes.** The batched link-free `wavefront` (thread per (cell, lane), `LANES` compiled in) on set 10 beads at 200 um with K = 1, 2, 3, 3 padded to 4, 8, 40 synthetic fields (distinct inflow delays), blocks of 32, 64 and 128 threads: the step per field. Expected near the cost model's 0.042 ns per field and cell at K = 40.
- [ ] **Step 3: The links' pass** before the tissue on set 1000 at 100 um with K = 1, 4, 32: the integer atomics on `[node][K]` rows, with and without `__match_any_sync` combining on `n * K + k`.
- [ ] **Step 4: The diffusion.** Jacobi passes (first iterate, first pass, update, application) and one V-cycle at KD = 1, 4, 8, 16 on set 10 beads at 200 um (diffusion numbers 0.022 and about 5), one class and two classes; read beside `/datam2/workspaces/slidesim-liver-scale/diffusion.md` when it exists.
- [ ] **Step 5: Decide (checkpoint).** Write to the ledger: the block size per KT; padding of K (taken only if faster by more than its bytes); KD's default; the B3 gates (at least the spec's floors 1.5 and 2.0 times, raised to what Step 4 measured less 20 %); whether Task 10's record is (b) or (c). A K = 1 variant above 80 ms: report the table to the controller before Task 8 starts.
- [ ] **Step 6: Commit** the ledger entry on the work branch: `docs(voxel): the batched transport spike's numbers and decisions`.

### Task 2: Today's bits, pinned per field

**Files:**
- Create: `crates/voxel/tests/batch_pins.rs`, `crates/voxel/tests/common/fields.rs` (the synthetic study of 6 fields)
- Modify: `crates/voxel/tests/common/mod.rs` (`pub mod fields;`), `.config/nextest.toml`

**Interfaces:**
- Consumes: today's `Transport::new`, `Transport::on_device`, `common::transport::set_10_flow`, `common::fnv1a`.
- Produces: `common::fields::six_fields() -> Vec<FieldSpec>`: ids `f0..f5`, blood phase, advected; diffusion `[300, 700, 300, 700, 0, 300]`; porosity `[0.15, 0.15, 0.15, 0.10, 0.15, 0.10]`; initial `[0, 0, 0.1, 0, 0, 0]`; inflow tables a bolus of 1 mM for 20 s delayed by `2 k` s at every A and P tag. `common::fields::pin_hash(transport: &Transport, field: usize) -> u64` (fnv1a over the state, then the fixed amounts in single, then the boundary totals' bits). Constants `PINS_*` per case, field and step count, taken on main aa99423a.

- [ ] **Step 1: Write the test** `today_s_bits_per_field_are_pinned` in `batch_pins.rs`: for each case of the spec's test 1 (set 10 trees and beads at 1000 and 400 um on the CPU in double; `six_fields` on set 10 trees at 400 um, each field alone), after 3, 20 and 80 steps of 0.25 s: `assert_eq!(pin_hash(&t, k), PINS[case][k][n], "{case} {field} after {n} steps")`. The CUDA cases (device double and single, set 10 trees at 200 um single, the gadoxetate cells and bile studies at 1000 um, the SPT lobule mapped study) go into `cuda_today_s_bits_per_field_are_pinned` behind `cuda_or_skip`.
- [ ] **Step 2: Take the pins** before any code change (the branch's code is main aa99423a's): run both tests with `SLIDESIM_PRINT_PINS=1`, which prints each hash as a Rust constant; `SYNC`, then `HG -p voxel --test batch_pins` and `HGC -p voxel --test batch_pins`; paste the printed constants.
- [ ] **Step 3: Run** `HG -p voxel --test batch_pins` and `HGC -p voxel --test batch_pins`. Expected: PASS (2 tests).
- [ ] **Step 4: Commit** `test(voxel): today's bits pinned per field, before the batched transport`.

### Task 3: Batches, lanes and the phase's plan

**Files:**
- Create: `crates/voxel/src/transport/batch.rs`, `crates/voxel/tests/batch.rs`
- Modify: `crates/voxel/src/transport/{mod.rs,plan.rs}` (`PhasePlan` split from `TransportPlan`), `crates/voxel/src/lib.rs` (`pub use transport::batch::set_batch_limits` with `#[doc(hidden)]`)

**Interfaces:**
- Consumes: `FieldSpec { id, diffusion, porosity, phase, advection, .. }`, `VoxelOptions`, `plan::boundaries_of`, `plan::field_coefficients`.
- Produces:
  - `pub enum Coupling { Cells, Free }`.
  - `pub struct BatchSpec { pub phase: Phase, pub advection: bool, pub coupling: Coupling, pub fields: Vec<usize> }`, `fields` the study's indices in lane order.
  - `pub fn batches(fields: &[FieldSpec], linked: &[usize], max_lanes: usize) -> Vec<BatchSpec>`: a batch per (phase, advection, coupling) in the order of their first field; lanes ordered by the bits of (porosity, diffusion) of their first appearance, then by study order; cut into chunks of `max_lanes`.
  - `pub struct Lane { pub field: String, pub porosity: f64, pub diffusion: f64, pub initial: f64, pub boundaries: Vec<Boundary> }`, `pub struct Lanes { pub lanes: Vec<Lane>, pub dt: f64 }`, `Lanes::of(problem: &PerfusionProblem, fields: &[&FieldSpec], options: &VoxelOptions, dt: f64) -> Result<Lanes, VoxelError>` (the per-field checks of `TransportPlan::new` per lane, the error naming the field).
  - `pub struct PhasePlan` holding today's `TransportPlan` fields but `porosity`, `storage` of tissue cells (nodes keep `node_storage: Vec<f64>`), `initial`, `dt`, `field`, `boundaries`' inflow tables (the tags stay: `boundary_tags: Vec<String>`); `PhasePlan::new(problem, flow, options, advection: bool) -> Result<PhasePlan, VoxelError>`; `PhasePlan::storage(&self, c: usize, porosity: f64) -> f64` = `porosity * f64::from(t) * volume` for a tissue cell (today's order), the node's storage for a node. `TransportPlan` is removed.
  - `pub struct BatchLimits { pub tile: Option<usize>, pub diffusion_tile: Option<usize> }`; `#[doc(hidden)] pub fn set_batch_limits(limits: BatchLimits) -> BatchLimitsGuard` (restores on drop, as `set_driven_limits` will).

- [ ] **Step 1: Write the failing tests** in `crates/voxel/tests/batch.rs`:
  - `fields_of_one_phase_advection_and_coupling_form_one_batch`: `six_fields()` unlinked: one batch of 6 lanes, phase blood.
  - `fields_that_differ_in_advection_fall_in_two_batches` (Review Focus 1): `six_fields()` with `f4.advection = false`: batches `[[0, 2, 1, 3, 5], [4]]`.
  - `linked_fields_form_a_batch_apart_from_free_ones`: `linked = [1, 3]`: two batches, `[[0, 2, 4, 5], [1, 3]]`.
  - `fields_of_the_bile_phase_form_their_own_batch`: the gadoxetate bile study's `ged`, `ged_bile`: two batches.
  - `lanes_are_ordered_by_their_diffusion_class`: `six_fields()` unlinked: `assert_eq!(batches(&fields, &[], usize::MAX)[0].fields, vec![0, 2, 1, 3, 4, 5])` (f2 joins f0's class (0.15, 300)).
  - `max_lanes_cuts_a_batch_in_order`: `max_lanes = 4` gives `[0, 2, 1, 3]` and `[4, 5]`.
  - `the_phase_plan_storage_equals_today_s_bit_for_bit`: set 10 trees at 400 um: for every cell, `phase_plan.storage(c, 0.15).to_bits()` equals the storage today's plan held (pinned as a hash in the test, taken in Task 2's style).
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test batch`. Expected: FAIL to compile (`batch` module missing).
- [ ] **Step 3: Implement** `batch.rs` and `PhasePlan` (move, do not copy, the plan's code; every user of `TransportPlan` moves in Task 4).
- [ ] **Step 4: Run** `HG -p voxel --test batch`. Expected: PASS (7 tests). So that the crate builds between Tasks 3 and 4, `TransportPlan` stays for this one commit as a view built from a `PhasePlan` and one `Lane` (`TransportPlan::of(phase: Arc<PhasePlan>, lane: Lane)`); Task 4 removes it.
- [ ] **Step 5: Commit** `feat(voxel): batches of the fields that share a sweep operator, the phase's plan apart from its lanes`.

### Task 4: The batched CPU sweep

**Files:**
- Modify: `crates/voxel/src/transport/{sweep.rs,mod.rs,wells.rs,order.rs}`, `crates/voxel/tests/{sweep.rs,transport.rs,batch_pins.rs}`, `crates/voxel/src/testing.rs` (helpers take a lane), `docs/methods/voxel/transport.md` ("In a run": one pass per batch)

**Interfaces:**
- Consumes: Task 3's `PhasePlan`, `Lanes`.
- Produces:
  - `Transport::new(plan: Arc<PhasePlan>, lanes: Lanes, threads: usize) -> Result<Transport, VoxelError>`; `Transport::lanes(&self) -> usize`; `Transport::field(&self, k: usize) -> &str`; per lane `state(k) -> Result<Vec<f64>>`, `set_state(k, &[f64])`, `amounts(k) -> Result<Amounts>`, `boundary(k) -> Result<BoundaryTotals>`, `nodes(k) -> Result<Vec<f32>>`, `tissue(k) -> Result<Vec<f32>>`, `fixed_balance(k) -> Result<Option<i128>>`, `courant(k) -> f64`; `check_fixed_point(&mut self)` names the first lane's field out of range.
  - The CPU state `u: Vec<f64>` and `next` as `[cell][K]` rows; `sweep_fronts` reads a cell's operator once and loops the K lanes per part; `pub(crate) fn update(uc: f64, storage: f64, s: Sums, h: f64) -> f64` (today's `new_value`, the one place DRIVEN adds its terms); boundary totals, continuity per brick and chunk per lane; `links_before`/`balls_after` with `[cell][K]` sums.
  - The chain order (`TreesApart` is `None`) loops the lanes inside today's cell loop, for correctness only (Ruling B-e).

- [ ] **Step 1: Write the failing tests:**
  - in `batch_pins.rs`: `batched_lanes_equal_their_pins_on_the_cpu`: `six_fields()` batched (K = 6) on set 10 trees at 400 um, 80 steps, every lane's `pin_hash` equals its `PINS` of Task 2; the same with K = 2 (`f0, f1`).
  - in `transport.rs`: `the_batched_cpu_sweep_gives_the_same_bits_on_1_8_and_32_threads` (K = 6, 20 steps, state and amounts of every lane equal across the three pools); `setting_one_lane_leaves_the_others_bit_for_bit` (Review Focus 3: after 10 steps `set_state(2, spread_values(..))`, 10 more steps: lanes 0, 1, 3, 4, 5 equal a run without the set); `the_chain_order_takes_every_lane` (set 10 trees at 400 um on the frozen explicit references' perfusion, whose terminals drain: K = 2 lanes equal their alone runs).
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test batch_pins --test transport`. Expected: FAIL (signatures).
- [ ] **Step 3: Implement** as the Interfaces say; `CELLS_PER_TASK` blocks unchanged; the lanes' loops over `&mut [f64]` chunks of K, no `unsafe`, no `std::simd`. Move every test and helper of `crates/voxel/tests/{sweep,transport,parts,diffusion,accuracy,bile,cells,reference,residual,properties}.rs` to `Transport::new(plan, lanes, threads)` and lane queries.
- [ ] **Step 4: Run** `HG -p voxel`. Expected: PASS, every pin (Task 2's and today's) unchanged. Then `FAST`.
- [ ] **Step 5: Commit** `feat(voxel)!: the CPU sweep of a batch, its lanes side by side`.

### Task 5: The diffusion behind `BatchDiffusion`, the CG batched on the CPU

**Files:**
- Create: `crates/voxel/src/transport/batch_diffusion.rs`
- Modify: `crates/voxel/src/transport/{diffusion.rs,batch.rs,mod.rs}`, `crates/voxel/tests/diffusion.rs`, `docs/methods/voxel/transport.md` ("Time step and the implicit diffusion": the diffusion set, its classes and the interface)

**Interfaces:**
- Consumes: Task 4's `[cell][K]` rows; today's `Diffusion`, `DiffusionSteps`, `Preconditioner`, `KAPPA_VCYCLE`.
- Produces:
  - In `batch.rs`: `pub struct DiffusionClass { pub porosity: f64, pub diffusion: f64, pub lanes: Range<usize> }`; `pub struct DiffusionSet { pub lanes: Vec<usize>, pub classes: Vec<DiffusionClass> }` (a lane is in the set where `diffusion > 0` and some cell has a diffusive face); `pub fn diffusion_set(plan: &PhasePlan, lanes: &Lanes) -> DiffusionSet`; `pub struct Tile { pub class: usize, pub lanes: Range<usize> }`; `pub fn tiles(set: &DiffusionSet, kd: usize) -> Vec<Tile>` (consecutive lanes of one class, at most `kd`, a tile per preconditioner).
  - In `batch_diffusion.rs`: `pub(crate) trait BatchDiffusion: Send { fn prepare(&mut self, class: &DiffusionClass, dt: f64) -> Result<(), VoxelError>; fn solve(&mut self, tile: &Tile, iterate: &mut [f64], stride: usize) -> Result<TileStats, VoxelError>; fn scratch_bytes_per_voxel_and_lane(&self) -> f64; }`; `pub struct TileStats { pub iterations: Vec<u32> }` (one per lane of the tile); `pub(crate) fn apply_flux_form(plan, lanes, tile, sweep_values, solution, amounts, totals)` (today's application, per lane; the method never writes amounts); `#[doc(hidden)] pub struct FixedJacobi { pub sweeps: u32 }` implementing `BatchDiffusion` without any reduction, reachable through `testing::with_diffusion_method`.
  - `Cg` (today's CG) implements `BatchDiffusion`: per-lane scalars, stop rule, restarts and preconditioner; masked lanes read and write nothing; per-lane sums in today's blocks of 4096.
  - `Transport::diffusion(k) -> Result<Option<DiffusionTally>>`; `DiffusionTally` gains `class: usize` and `method: DiffusionMethod` (`pub enum DiffusionMethod { Cg }`).

- [ ] **Step 1: Write the failing tests** in `diffusion.rs`:
  - `the_batched_cg_equals_each_lane_alone_with_its_iterations`: `six_fields()` on set 10 beads at 400 um at 0.25 s (Jacobi) and on a 32^3 block of 5 um at 10 s (V-cycle): every lane's values, amounts, boundary totals and iterations per step equal its alone run's; with `set_batch_limits(BatchLimits { diffusion_tile: Some(kd), .. })` for kd in 1, 2, 6 alike.
  - `a_lane_of_diffusion_zero_keeps_the_sweeps_bits_beside_diffusing_lanes` (Review Focus 2): lane `f4` after each step equals the sweep's values (a run with the diffusion of every lane set to 0) bit for bit.
  - `lanes_of_one_porosity_and_diffusion_share_a_class`: `diffusion_set` of `six_fields()` (lanes `f0, f2, f1, f3, f4, f5`): classes `(0.15, 300)` lanes `0..2`, `(0.15, 700)` `2..3`, `(0.10, 700)` `3..4`, `(0.10, 300)` `5..6`; `set.lanes == vec![0, 1, 2, 3, 5]` (`f4` of diffusion 0 outside).
  - `a_method_without_reductions_closes_the_balance_through_the_interface`: `testing::with_diffusion_method(FixedJacobi { sweeps: 3 })`, `six_fields()`, 20 steps on the CPU: every lane's balance within 1e-12 and positive.
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test diffusion`. Expected: FAIL.
- [ ] **Step 3: Implement**; the CG's code moves behind the trait, the flux-form application out of it.
- [ ] **Step 4: Run** `HG -p voxel --test diffusion --test batch_pins`. Expected: PASS, pins unchanged.
- [ ] **Step 5: Commit** `feat(voxel): the diffusion of a batch behind one interface, the CG as K solves`.

### Task 6: The partitioned sweep over K-wide rows

**Files:**
- Modify: `crates/voxel/src/transport/{parts.rs,pass_loop.rs}`, `crates/voxel/src/partition/{emulate.rs,exchange.rs}`, `crates/voxel/tests/{parts.rs,emulate.rs,tree_split.rs}`, `docs/methods/voxel/transport.md` ("Across several cards": K-wide cut values and segment sums)

**Interfaces:**
- Consumes: Task 4's batched sweep.
- Produces: `Transport::on_parts(plan: Arc<PhasePlan>, lanes: Lanes, partition: &Partition, threads: usize)`; the exchange's cut values `[cut cell][K]` and segment sums `[segment][K]`; a pass settles when no lane of any received value changed its bits; a repeated pass recomputes a cell where any lane of an input changed; `PartedSweep` (single emulation, `f32` and `i64` per lane) over the same rows; `passes()` of a batch.

- [ ] **Step 1: Write the failing tests:** `the_batched_parts_equal_the_whole_sweep_per_lane` (`parts.rs`: `six_fields()` on set 10 trees at 400 um, 3 cards of 2 blocks along y, 20 steps, double: every lane's state, amounts, totals and continuity equal the whole sweep's); `a_batchs_passes_are_the_most_of_its_lanes` (each step's passes equal the maximum of the lanes' alone runs); `the_batched_emulation_in_single_equals_each_lane_alone` (`emulate.rs`, 5 slabs, single, 20 steps).
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test parts --test emulate --test tree_split`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS. Then `FAST`.
- [ ] **Step 5: Commit** `feat(voxel): the partitioned sweep and its emulation over a batch's rows`.

### Task 7: The run on batches; `voxel-summary/3`

**Files:**
- Modify: `crates/voxel/src/run.rs`, `crates/voxel/src/run/{steps.rs,transport.rs,output.rs}`, `crates/voxel/src/cells/mod.rs`, `crates/voxel/src/observe/mod.rs`, `crates/voxel/src/transport/mod.rs` (`FieldRef`), `crates/contracts/src/{voxel_summary.rs,lib.rs}`, `crates/contracts/tests/contracts.rs`, `schemas/voxel-summary-3.schema.json` (generated; `-2` removed), `crates/slidesim/src/main.rs`, `crates/slidesim/tests/cli.rs`, `crates/voxel/tests/{cells_run.rs,run_cuda.rs,store.rs,provenance.rs}`, `docs/{contracts.md,usage.md}`

**Interfaces:**
- Consumes: Tasks 3-6. `DeviceTransport::max_lanes(&self) -> usize` returns 1 until Task 11; `batches(.., max_lanes)` takes it.
- Produces:
  - `pub struct FieldRef { pub batch: usize, pub lane: usize }`; `steps(run, batches: Vec<BatchRun>, cells, writer)` with `pub(super) struct BatchRun<'a> { pub(super) specs: Vec<&'a FieldSpec>, pub(super) transport: Transport, pub(super) plan: f64 }`; curves per field; progress and timing per batch; `Cells::step(&mut self, transports: &mut [&mut Transport], links: &[FieldRef], t0, t1)`; the observation takes `&[(&Transport, usize)]`.
  - `VOXEL_SUMMARY_VERSION = "voxel-summary/3"`; `VoxelSummary.transport_batches: Vec<VoxelTransportBatch>`; `pub struct VoxelTransportBatch { pub fields: Vec<String>, pub phase: Phase, pub coupling: VoxelCoupling, pub lanes: u32, pub tile: u32, pub diffusion_tile: u32, pub diffuses: Vec<String>, pub diffusion_classes: Vec<VoxelDiffusionClass>, pub dt: f64, pub steps: u64, pub depth: u64, pub order: VoxelSweepOrder, pub well_links: Option<VoxelWellLinks>, pub passes: Option<VoxelPasses>, pub timings: VoxelTransportTimings }`; `pub enum VoxelCoupling { Cells, Free }`; `pub struct VoxelDiffusionClass { pub porosity: f64, pub diffusion: f64, pub fields: Vec<String> }`; `VoxelTransportSummary { field, phase, batch: u32, diffusion: Option<VoxelDiffusionSummary>, courant, residual }`; `VoxelDiffusionSummary` gains `class: u32` and `method: VoxelDiffusionMethod` (`Cg`). `deny_unknown_fields` everywhere.
  - The CLI prints a line per batch (`transport of f0, f1 (blood, free, 2 lanes): ...`) and a line per field (`field f0: diffusion number .., balance residual ..`).

- [ ] **Step 1: Write the failing tests:** contracts `a_voxel_summary_3_has_its_batches` (a `/3` summary round-trips; a `/2` document's `transport[].dt` is refused by `deny_unknown_fields`; the version string is `"voxel-summary/3"`); CLI `the_cli_prints_a_line_per_batch_and_per_field` (the shipped SPT lobule study on the CPU, 10 s: stdout holds `transport of S, P (blood, cells, 2 lanes)`); `cells_run.rs` `strang_with_a_batched_linked_pair_keeps_the_pins` (SPT and gadoxetate cell studies at 1000 um: Task 2's pins and the laws' balances); `store.rs` `a_batched_run_writes_today_s_store` (the shipped set 10 trees study at 1000 um: the store byte-equal to main's but for the summary and the run's records, `without_run_details`).
- [ ] **Step 2: Run** `SYNC`; `HG -p contracts -p voxel -p slidesim --test contracts --test cells_run --test store --test cli`. Expected: FAIL.
- [ ] **Step 3: Implement**; regenerate the schemas; `rg -n "summary\.transport\b|VoxelTransportSummary" crates viewer --glob '!node_modules'` lists every reader to move (the viewer reads `phases.transport` only, `viewer/voxel/ui/run-record.ts`).
- [ ] **Step 4: Run** `FULL` (PR 1's gate) and `HGC -p voxel -p contracts` plain and poisoned. Expected: PASS, every pin unchanged.
- [ ] **Step 5: Commit** `feat(voxel)!: a run steps its fields in batches; voxel-summary/3`. PR 1: the description carries the HGC output and the pins' list; review, fix, merge.

### Task 8: Lanes in the device's sweep

**Files:**
- Modify: `crates/voxel/kernels/{sweep.cu,common.cuh,reduce.cuh}`, `crates/voxel/src/transport/{gpu.rs,device_plan.rs,mod.rs}`, `crates/voxel/tests/{sweep_cuda.rs,batch_pins.rs,device_plan.rs}`, `docs/methods/voxel/transport.md` ("On the GPU": the lanes, the per-lane constants)

**Interfaces:**
- Consumes: Task 7's batches; Task 1's padding decision.
- Produces:
  - `Transport::on_device(flows: &DeviceFlows, problem: &PerfusionProblem, lanes: Lanes, precision: Precision) -> Result<Transport, VoxelError>`.
  - The kernels' `Arrays`/`ArraysArg` gain `lanes: u64` (the address of `[K]` per-lane constants), `lane_count: u64`, and the reserved `sink: u64`, `source: u64` (always 0 until DRIVEN); `LaneConst` (64 bytes, `static_assert` in C, `size_of` in Rust): `porosity, open, k, inv_k, scale, c_max, initial` as doubles and the flags; the step's buffer holds the inflow at the start and the end as `[boundary][K]` doubles; `amount`, `u[2]` as `[slot][K]`, `node_even` `[node][K]`, inflow and outflow `[face][K]`, continuity and exchange slots `[1024][K]`, overflow words `[K]`.
  - Every sweep kernel maps `t` to `cell = t / LANES`, `lane = t % LANES` (`wavefront`, `book_faces`, the continuity, `tree_wavefronts` by (node, lane), the unadvected one-launch step); `wavefront_table`, `wavefront_walked`, `wavefront_chain` loop the lanes inside a cell's thread (Ruling B-e). `check_sizes(sizes, wells, lanes)` checks `cells x K < 2^31` per front and 64-bit indices for the full-grid passes.
  - `DeviceTransport::max_lanes()` returns `usize::MAX`; tiles of KT run one after the other (`set_batch_limits` sets KT for tests).

- [ ] **Step 1: Write the failing tests** (`sweep_cuda.rs` and `batch_pins.rs`):
  - `batched_lanes_equal_their_pins_on_the_card`: `six_fields()` on set 10 trees at 400 um, double and single, 80 steps, K = 6 and with `set_batch_limits(BatchLimits { tile: Some(kt), .. })` for kt in 1, 3: every lane's `pin_hash` equals Task 2's.
  - `gpu_double_batch_equals_the_cpu_bit_for_bit`: K = 6, set 10 trees and beads at 400 um, 40 steps: every lane's state, amounts, totals, continuity.
  - `each_lane_s_fixed_point_balance_is_exactly_zero`: single, K = 6, `fixed_balance(k) == Some(0)` after every step.
  - `a_lane_out_of_its_range_fails_naming_its_field`: `testing::bound_concentrations` on lane 3 only: `check_fixed_point()` errs with a message holding `f3`; lanes 0-2 and 4-5 words clear.
  - `a_field_without_advection_beside_advected_ones_keeps_its_bits_on_the_card` (Review Focus 1).
  - `the_draining_chain_takes_every_lane_on_the_card` (Ruling B-e: the frozen references' perfusion, K = 2, single and double, equal their alone runs).
  - the existing `without_sources_the_float_sweep_keeps_its_bits` unchanged.
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test sweep_cuda --test batch_pins --test device_plan`. Expected: FAIL.
- [ ] **Step 3: Implement.** The per-lane arithmetic is today's per-thread code with `u + s * LANES + lane` addressing; nothing else changes in it.
- [ ] **Step 4: Run** the same, plain and poisoned; then `/usr/local/cuda-13.0/bin/compute-sanitizer --tool memcheck` on `sweep_cuda`'s `batched_lanes_equal_their_pins_on_the_card`. Expected: PASS, 0 errors.
- [ ] **Step 5: Commit** `feat(voxel): the device's sweep takes a batch's lanes side by side`.

### Task 9: The terminals' passes over K

**Files:**
- Modify: `crates/voxel/kernels/{sweep.cu,wells.cuh}` (`links_before_table`, `links_before_bins`, `links_after_table`, `links_after_bins`, `balls_after`, `link_flags_*`), `crates/voxel/src/transport/gpu.rs` (`SummedPart` per lane), `crates/voxel/tests/sweep_cuda.rs`, `docs/methods/voxel/transport.md` ("The trees apart on the card": the passes over K)

**Interfaces:**
- Consumes: Task 8.
- Produces: the passes by (cell, lane): a cell's table entries or bin walk read once per cell (the same addresses for its K lanes), each link's flow computed per lane with today's operations, the node's value `next[n * K + k]`, the sums into `LinksIn[s][k]` (16 bytes per cell and lane, parts as today: 16 with the table, 256 walking the bins); the units by integer atomics on `amount[n * K + k]`, combined in the warp by `__match_any_sync` on `n * K + k` (or per Task 1's Step 3). The terminals' interface: `[node][K]` rows of values and amounts, which the delay trees read and write.

- [ ] **Step 1: Write the failing tests:** `the_batched_links_passes_equal_each_lane_alone` (set 10 trees at 200 um single and 400 um double, K = 6, table and bins, 40 steps: every lane's state, amounts and `fixed_balance(k) == Some(0)`); `a_ball_under_many_cells_books_every_lanes_units_once` (`common::balls` with one ball over 64 voxels, K = 40 synthetic lanes, single, 10 steps: the node's amount per lane equals the sum of its links' units, the balance exactly 0).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test sweep_cuda batched_links a_ball_under`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same and `HGC -p voxel --test sweep_cuda --test batch_pins`, plain and poisoned. Expected: PASS, pins unchanged.
- [ ] **Step 5: Commit** `feat(voxel): the terminals' passes read the table once for a batch's lanes`.

### Task 10: The staged record (scale Task 9's levers, Ruling S9-a)

**Files:**
- Modify: `crates/voxel/kernels/{sweep.cu,plan.cu}` (`stage_cell` writes the record, `wavefront` reads it), `crates/voxel/src/transport/{gpu.rs,device_plan.rs}` (`stage` scratch of two halves of the largest front, 64 bytes a cell), `crates/voxel/src/cuda/memory.rs` (the scratch's bytes), `crates/voxel/tests/{sweep_cuda.rs,memory_cuda.rs}`, `docs/methods/voxel/transport.md` ("The bound of the mid-size fronts": the levers taken and the step)

**Interfaces:**
- Consumes: Task 8; Task 1's decision on the record ((b) or (c)) and the block size.
- Produces: `struct StagedCell` (64 bytes, `static_assert` in C, `STAGED_CELL_BYTES = 64` in Rust): the word, the six neighbours' slots, the six face flows signed into the cell, the continuity residual, the held links' first and mask, the volume source's bit; the cell's chain in two rounds (the record with its own row and amount; then its in-flow neighbours' rows, only those whose flow enters, if Task 1 chose (c)); `WAVEFRONT_THREADS` per KT as Task 1 decided. The bits of every lane unchanged.

- [ ] **Step 1: Write the failing tests:** `the_staged_record_is_64_bytes` (host: `size_of::<StagedCell>() == 64`, the kernel's `static_assert` compiles); `the_staged_record_keeps_every_pin` (set 10 trees at 200 um and 400 um single and double, K = 1 and 6, 40 steps: `SWEEP_TREES_400_FLOAT_BITS`, Task 2's pins, the CPU's double); `the_record_scratch_is_two_halves_of_the_largest_front` (`flows_buffers` counts `2 * largest_front * 64` bytes).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test sweep_cuda --test memory_cuda staged`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `HGC -p voxel --test sweep_cuda --test batch_pins --test memory_cuda`, plain and poisoned. Expected: PASS.
- [ ] **Step 5: The K = 1 gate** on one free hu-gpu card, set 1000 trees at 100 um (calibrated, single, table), 3 alternating rounds against main: `SLIDESIM_TIMINGS_CASES=ged1000:100 HGC -p voxel --test sweep_cuda gpu_sweep_timings_on_set_10 --run-ignored only --no-capture`. Expected: the median step `<= 80 ms` (or the gate derived again under Ruling B-d if the delay trees are on main); the peak bytes per voxel walking the bins `<= 64`. A miss: an Nsight Systems trace of one step, the table of fronts by size, and a stop for the controller's ruling.
- [ ] **Step 6: Commit** `perf(voxel): a front's cells read one staged record, set 1000 step <a> -> <b> ms`.

### Task 11: The consumers of a batch on the card

**Files:**
- Modify: `crates/voxel/kernels/{cells.cu,observe.cu,pyramid.cu}`, `crates/voxel/src/cells/gpu.rs` (`LinkArg` with `stride`), `crates/voxel/src/observe/gpu.rs`, `crates/voxel/src/transport/{pyramid.rs,mod.rs}` (`DeviceField`), `crates/voxel/src/run/steps.rs`, `crates/voxel/tests/{cells_cuda.rs,observe_cuda.rs,run_cuda.rs}`, `docs/methods/voxel/{cells.md,observation.md,store.md}`

**Interfaces:**
- Consumes: Task 8.
- Produces: `pub(crate) struct DeviceField { pub base: u64, pub amount: u64, pub stride: u64, pub lane: u64, pub exchanged: u64, pub scale: f64, pub overflow: u64, pub word: u64, pub voxel_slot: u64, pub slots: u64, pub porosity: f64, pub volume: f64, pub single: bool }` replacing `DeviceBlood`; `Transport::device_field(k) -> Option<(DeviceField, &FlowsIn)>`; `LinkArgs` gains `stride` (its `static_assert` 7 x 8 bytes); `Transport::levels(&mut self, first: usize) -> Result<Vec<PendingLevels>, VoxelError>` builds every lane's level 0 in one pass (a thread per (voxel, lane)) and each field's coarser levels; the observation reads `(base, stride, lane)`.

- [ ] **Step 1: Write the failing tests:** `cells_cuda.rs` `the_cells_read_and_write_their_lanes_bit_for_bit` (SPT and gadoxetate cell studies at 1000 um on the card, single and double: Task 2's pins, the laws' balances, `fixed_balance(k) == Some(0)`); `setting_one_lane_leaves_the_others_bit_for_bit_on_the_card` (Review Focus 3, the cells writing one link back); `observe_cuda.rs` `the_observation_of_a_batch_equals_each_field_alone` (region curves, MRI of the blood fields, K = 2); `run_cuda.rs` `a_batched_run_on_the_card_writes_today_s_store` (the shipped set 10 trees study at 400 um: byte-equal store but for the summary and records).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test cells_cuda --test observe_cuda --test run_cuda`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same, plain and poisoned. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel): the cells, the observation and the outputs read a batch's lanes on the card`.

### Task 12: The memory rule, the diffusion tile's choice and the phases' streams

**Files:**
- Modify: `crates/voxel/src/cuda/memory.rs` (`BYTES_PER_VOXEL_MAX` replaced by `fn bytes_per_voxel_max(phases: u32, fields: u32, scratch: &[(f64, u32)]) -> f64` and the constants `PHASE_BYTES = 40`, `FIELD_BYTES = 16`, `JACOBI_LANE_BYTES = 8`, `VCYCLE_LANE_BYTES = 16`), `crates/voxel/src/run/transport.rs` (`ensure_fields_fit` picks KD), `crates/voxel/src/run/steps.rs` and `crates/voxel/src/transport/gpu.rs` (a stream and a graph per batch, joined at the split steps' ends and at the stops), `crates/voxel/tests/{memory_cuda.rs,run_cuda.rs,bile_cuda.rs}`, `.config/nextest.toml`, `docs/usage.md` (the rule's table), `docs/methods/voxel/transport.md` ("In a run")

**Interfaces:**
- Consumes: Tasks 8-11, Task 5's `tiles`.
- Produces: `fn diffusion_tile(free: u64, need: impl Fn(usize) -> u64, lanes: usize) -> Option<usize>`: the largest of 1, 2, 4, 8, 16 and `lanes` at most 16 whose need leaves a tenth of the card free; `None` refuses with `VoxelError::Memory` naming the fields, the bytes per voxel and the card. Each batch's steps on its own stream.

- [ ] **Step 1: Write the failing tests:** `memory_cuda.rs` `the_device_memory_of_each_phase_stays_within_the_rule` (set 10 trees at 200 um walking the bins: K = 1 at most 64 bytes per voxel with three granules of margin, K = 4 and K = 16 within `bytes_per_voxel_max`); `a_short_card_lowers_the_diffusion_tile_and_keeps_the_bits` (Review Focus 4: `testing::cap_free_memory` so that KD = 16 does not fit but 4 does: the summary's `diffusion_tile == 4`, every lane's pin unchanged); `a_run_that_does_not_fit_at_one_lane_a_tile_is_refused_naming_its_fields` (`VoxelError::Memory` whose message holds `f0, f1, f2, f3, f4, f5` and `bytes per voxel`); `bile_cuda.rs` `two_phases_on_two_streams_stop_together_at_an_odd_output_time` (Review Focus 5: the bile study at 1000 um with an output at 10.1 s: both batches' steps and states equal a run with the batches on one stream).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test memory_cuda --test bile_cuda`. Expected: FAIL.
- [ ] **Step 3: Implement**; the docs' memory table and the 64-byte tests move to the rule.
- [ ] **Step 4: Run** `FULL` (PR 2's gate) and `HGC -p voxel -p contracts` plain and poisoned. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel)!: the memory rule per phase, field and diffusion tile; a stream per batch`. PR 2 with Task 10's gate table; review, fix, merge.

### Task 13: The batched CG on the card, by Jacobi

**Files:**
- Modify: `crates/voxel/src/transport/diffusion_gpu.rs` (`DeviceBatchDiffusion`), `crates/voxel/kernels/{diffusion.cu,vector.cu,reduce.cuh}`, `crates/voxel/tests/sweep_cuda.rs`, `docs/methods/voxel/transport.md` ("The implicit diffusion on the device")

**Interfaces:**
- Consumes: Task 5's `DiffusionSet`, `Tile`, `TileStats`, the flux-form application; Task 12's KD.
- Produces: `pub(crate) trait DeviceBatchDiffusion: Send { fn prepare(&mut self, class: &DiffusionClass, dt: f64) -> Result<(), VoxelError>; fn solve(&mut self, tile: &Tile, iterate: DeviceRows) -> Result<TileStats, VoxelError>; fn scratch_bytes_per_voxel_and_lane(&self) -> f64; }`, `pub(crate) struct DeviceRows { pub base: u64, pub stride: u32, pub first_lane: u32 }`; `DeviceCg` implementing it: the passes over `[voxel][KD]` (first iterate, first pass with the four sums, update fused with the next sums, direction, `p . A p`), per-lane sums in the brick shape, per-lane scalars on the host, masked lanes; the application (a thread per (voxel, lane) into the scratch, a thread per (slot, lane) for the amounts: 64 / KD cells of KD lanes a thread).

- [ ] **Step 1: Write the failing tests:** `gpu_double_batched_cg_equals_the_cpu_bit_for_bit` (`six_fields()` on set 10 beads and trees at 400 um, 0.25 s, Jacobi, 40 steps: every lane's values, amounts, totals and iterations; KD 1, 2, 6); `the_batched_jacobi_in_single_keeps_each_lanes_pin` (single, Task 2's pins, `fixed_balance(k) == Some(0)`); `a_lane_of_diffusion_zero_keeps_the_sweeps_bits_on_the_card` (Review Focus 2); `the_diffusion_kernels_take_no_local_memory_per_tile` (`sweep_kernel_resources` of every diffusion kernel for KD 1 to 16: local bytes 0).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test sweep_cuda batched_cg batched_jacobi diffusion_zero diffusion_kernels`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `HGC -p voxel --test sweep_cuda --test batch_pins`, plain and poisoned. Expected: PASS.
- [ ] **Step 5: The gate** on hu-hpc (A100 or H100, Slurm, the agent build of Global Constraints): the synthetic set 10 beads at 200 um (Task 15's `--fields 8`; until Task 15 exists, the study written by hand with `six_fields()`'s rule for 8 fields), the diffusion per field at K = 8 at least Task 1's Jacobi gate times less than at K = 1. Record the table in `transport.md`.
- [ ] **Step 6: Commit** `perf(voxel): the batched CG by Jacobi on the card, diffusion per field <a> -> <b> ms`.

### Task 14: The batched V-cycle

**Files:**
- Modify: `crates/voxel/kernels/{multigrid.cu,multigrid_fine.cu,diffusion.cu}` (`LANES` in the smoother, restriction, prolongation, coarsest solve), `crates/voxel/src/transport/diffusion_gpu.rs` (coarse levels per class), `crates/voxel/src/perfusion/cuda.rs` (`LANES = 1`), `crates/voxel/tests/{sweep_cuda.rs,perfusion_cuda.rs}`, `docs/methods/voxel/solver.md` ("The tissue multigrid", "On the GPU": several right-hand sides)

**Interfaces:**
- Consumes: Task 13.
- Produces: the V-cycle over `[cell][KD]` vectors; coarse coefficients built per class when the step changes, shared by the class's lanes; the perfusion's solve unchanged at `LANES = 1`.

- [ ] **Step 1: Write the failing tests:** `gpu_double_batched_vcycle_equals_the_cpu_bit_for_bit` (a 32^3 block at 5 um, 700 um^2/s at 10 s, `six_fields()`'s two classes of 700, 20 steps: values, amounts, iterations); `two_lanes_of_one_class_share_its_coarse_levels` (the bytes of the coarse levels for K = 2 lanes of one class equal those for one lane); `the_perfusion_keeps_its_bits_with_the_lanes_compiled_in` (`perfusion_cuda.rs`: `TREES_400_PRESSURES` unchanged).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test sweep_cuda --test perfusion_cuda vcycle coarse_levels perfusion_keeps`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `FULL` (PR 3's gate) and `HGC -p voxel -p contracts` plain and poisoned. Expected: PASS.
- [ ] **Step 5: The gate** on hu-hpc as Task 13 Step 5, the V-cycle variant (diffusion number about 5, one class): the diffusion per field at K = 8 at least Task 1's V-cycle gate times less.
- [ ] **Step 6: Commit** `perf(voxel): the V-cycle over a batch's lanes`. PR 3 with both gates' tables; review, fix, merge.

### Task 15: The synthetic many-field study and its gates

**Files:**
- Modify: `scripts/slurm/derive_study.py` (`--fields K`), `docs/slurm.md` ("A job array": the batched list)
- Create: `scripts/slurm/batched.list`
- Test: `scripts/tests/test_slurm.py`

**Interfaces:**
- Consumes: PRs 1-3 merged.
- Produces: `derive_study.py STUDY DIR --fields K`: K copies of the study's first field, ids `<id>_<k>`, diffusion alternating 300 and 700 um^2/s, porosity alternating its own and 2/3 of it, the inflow table of each tag delayed by `2 k` s; `batched.list`: set 10 beads at 200 um, K = 1, 8, 40; set 10 beads at 100 um, K = 1, 8; each in single.

- [ ] **Step 1: Write the failing tests** in `scripts/tests/test_slurm.py`: `test_derive_study_fields_makes_k_distinct_fields` (K = 4 on `vessels_10_ged_beads.study.json`: ids `ged_0..ged_3`, diffusions `[300, 700, 300, 700]`, porosities `[0.15, 0.1, 0.15, 0.1]`, the second field's inflow table's times those of the first plus 2 s); `test_the_batched_list_runs_k_1_8_40_at_200_um_and_1_8_at_100_um`. Run `ssh hu-gpu 'cd ~/slidesim-work/check/slidesim-batched && uvx --with numpy --with matplotlib pytest -q scripts/tests/test_slurm.py'` after `SYNC`. Expected: FAIL (2 tests).
- [ ] **Step 2: Implement**; run again. Expected: PASS (every test of `test_slurm.py`).
- [ ] **Step 3: The runs on hu-hpc** (agent build, `GPU=a100,h100 RUN_TIME=02:00:00 <agent>/scripts/slurm/submit.sh array <agent>/scripts/slurm/batched.list`), fetched with `fetch.sh`; the timing harness for the sweep alone (`SLIDESIM_TIMINGS_FIELDS=K`) in a `run.sbatch` job. Expected (the spec's gates): the sweep per field at K = 8 `<= 1/4` and at K = 40 `<= 1/10` of K = 1's at 200 um; the whole transport step per field at K = 40 `<= 1/5`; at 100 um, K = 8, the sweep per field `<= 1/3`. A miss: the measured table and a stop for the controller.
- [ ] **Step 4: Commit** `feat(scripts): many-field studies for the batched transport's gates`, with the table in `docs/methods/voxel/transport.md` ("In a run": the batched gates).

### Task 16: The shipped studies' gates and the docs

**Files:**
- Modify: `docs/methods/voxel/{transport.md,solver.md,cells.md,observation.md,store.md,index.md}`, `docs/usage.md`, `docs/contracts.md`, `docs/slurm.md`

**Interfaces:**
- Consumes: Tasks 1-15.
- Produces: the measured gates of the spec's table in the docs, each with its commit and card.

- [ ] **Step 1: K = 1 on hu-gpu** (release CLI, single, one free RTX 4090): set 1000 trees at 100 um, 300 s end to end, 3 alternating rounds against main. Expected: `<= 120 s` (a recorded target: a miss records the per-phase times and the measured cause).
- [ ] **Step 2: SPT lobule** (the mapped study, K = 2): on the card (hu-gpu) and on the CPU (4 threads), 3 alternating rounds against main. Expected: the transport phase `<= 0.7` (card) and `<= 0.85` (CPU) of main's.
- [ ] **Step 3: Gadoxetate with bile** (set 10 trees at 100 um with cells, A100 via Slurm, against main's run of the same job): the run `<= 1.02` of main's; the two streams' overlap reported.
- [ ] **Step 4: Write** every gate's row into `transport.md` (the batched transport's measurements), the memory rule and the summary's fields into `docs/usage.md` and `docs/contracts.md`, the lanes into `cells.md` and `observation.md`, the many-field runs into `docs/slurm.md`; the docs build (`zensical build --strict`) passes in `FULL`.
- [ ] **Step 5: Run** `FULL`. Expected: status 0.
- [ ] **Step 6: Commit** `docs(voxel): the batched transport's gates, measured`. PR 4; review, fix, merge.

---

## Self-review

- **Spec coverage.** Decided 1 (order): PR boundaries, DRIVEN's slots in Task 4 (`update`) and Task 8 (`sink`, `source`); Decided 2: Tasks 2, 4-14 tests; Decided 3: Tasks 4, 7 (`!` commits, no second path); Decided 4 (instances): the lane order and KT rule (Tasks 3, 8), no instance code (non-goal); Decided 5: Global Constraints; Decided 6 and Rulings B-b, B-d: Global Constraints, Tasks 10, 13-16; Decided 7 (delay trees): `tree_wavefronts` correctness only (Task 8), the terminals' rows (Task 9); Decided 8 / S9-a: Task 10 and Task 9's shared table reads; Decided 9 (diffusion interface, pending spike): Tasks 5, 13, 14; B-a: Task 12; B-c: nothing to build; B-e: Tasks 4, 8; B-f: Task 16. Grouping: Task 3; phases' streams: Task 12; layout and tiles: Tasks 3, 8; the partitioned sweep: Task 6; booking shape: Tasks 4, 8; the cells: Tasks 7, 11; outputs and observation: Tasks 7, 11; contracts: Task 7; CPU path: Tasks 4-6; tests 1-12 of the spec: Tasks 2, 4, 5, 6, 8, 10, 11, 12, 13.
- **Left to the controller:** the spec's `book_terms` kernel slot and the batch's `checkpoint`/`restore` are DRIVEN's to build (the spec says so); this plan builds only the `update` function and the null `sink`/`source` arguments. The device and the CPU have one interface each (`DeviceBatchDiffusion`, `BatchDiffusion`) with the same three methods, since their rows differ in type; the spec's "a trait on the CPU and the device alike" is met in shape, not as one Rust trait.
- **One interim inside PR 1:** `TransportPlan::of(phase, lane)` lives for Task 3's commit only, so the crate builds between the split and the batched sweep; Task 4 removes it. The device's `max_lanes() == 1` lives from Task 7 to Task 8, so PR 1 is green on its own; neither reaches main beyond its PR.
- **Type consistency.** `PhasePlan`, `Lanes`, `Lane`, `BatchSpec`, `Coupling`, `DiffusionSet`, `DiffusionClass`, `Tile`, `TileStats`, `BatchLimits`, `FieldRef`, `DeviceField`, `DeviceRows`, `StagedCell`, `VoxelTransportBatch`, `VoxelCoupling`, `VoxelDiffusionClass` are defined once (Tasks 3, 5, 7, 8, 10, 11, 13) and used under those names.
- **Proportion.** About the spec's length; no function bodies but the record's fields and the lane addressing, which the spec fixes.
