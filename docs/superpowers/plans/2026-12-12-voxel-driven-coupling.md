# The voxel engine's driven coupling of transport and cells Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the voxel engine's Strang splitting of the cells by the driven coupling (DRIVEN) on the CPU and one CUDA device. The cells' exchange becomes an implicit sink and an explicit source inside the batched sweep, iterated per split step to a fixed point from a checkpoint and committed with an exact remainder. The finite elements' secant guard is fixed in a crate both engines share.

**Architecture:** A dependency-free crate `driven` holds the coupling's arithmetic (`drive`, `coefficients` with the guard, `distance`, `safety_ratio`, `verdict`, the limits, bf16), used by `simulation` and `voxel` and repeated operation for operation in `cells.cu`. At load the cell model is rewritten: each linked state follows a point parameter `slope_l`, each link gains an accumulator `E_l`, and each conservation law closes on an `E`. A split step checkpoints its linked batches: their values or amounts, totals, rebalancing constant and delays. Each pass restores them, steps the linked batches with the terms inside `sweep::update` and books the carried amount and time integral once per step. It then drives every tissue voxel's cells along the path of the field's time mean and end value without writing their states, and sets the next pass's terms. At the fixed point (or by the safety rules) a commit integration writes the cells' states and gives the field its exact remainder.

**Tech Stack:** Rust 1.100 (edition 2024), rayon, `cudarc` 0.19, CUDA C through NVRTC (`--fmad=false`), sbmlsim-core's IR and Jacobian pattern, PETSc (the finite elements), serde/schemars contracts, nextest, Slurm (`scripts/slurm`).

**Spec:** `docs/superpowers/specs/2026-12-12-voxel-driven-coupling-design.md` (design 402dabfb, rebased to 2772d553). Its section **"Changes after the design (2026-12-12)"** (C1 to C10, commit ad8e7015) overrides the body where they differ: read it first. Also read:
- the batched transport's design, plan and ledger (`/datam2/worktrees/slidesim-batched/docs/superpowers/{specs,plans}/2026-12-12-voxel-batched-transport*.md`, `.superpowers/sdd/2026-12-12-voxel-batched-transport/progress.md`, rulings B-a to B-v);
- the Disse design and plan (`/datam2/worktrees/slidesim-disse/docs/superpowers/{specs/2026-12-12-voxel-disse-exchange-design.md,plans/2026-12-12-voxel-disse-exchange.md}`), with the sections "The cells: what changes in DRIVEN" and "The splitting fix: rebalanced splitting";
- the delay trees' design (`/datam2/worktrees/slidesim-delay-trees/docs/superpowers/specs/2026-12-12-voxel-delay-trees-design.md`, "DRIVEN's passes");
- `docs/methods/cells.md` ("Driven coupling") and `crates/simulation/src/coupled/driven.rs`, the finite elements' coupling DRIVEN ports;
- the spike (local branch `spike/voxel-coupling`, `c5f4dcb4`, worktree `/datam2/worktrees/slidesim-coupling-spike`): a reference for the rewrite and the pass loop, never merged.

## Global Constraints

- Docs, comments, commits and PRs in plain English; never the em dash character; never any agent attribution (no Co-Authored-By, no "Generated with" lines). Conventional commits.
- **Pushing:** implementers commit on `feat/voxel-driven-coupling` and never push. At a PR's last task the implementer hands the controller the PR's evidence (the `FULL` and `HGC` outputs, plain and poisoned, and the gates' tables). The controller pushes, opens the PR, has it reviewed and merges.
- **Names:** today's (`slidesim`, `crates/voxel`, ...). The Voxstrata rename is not on main and is not applied here; after it lands, a rebase follows its paths and names, nothing else.
- **No backwards compatibility:** Strang splitting goes with no flag, setting or second path. Schemas only via `cargo run -p contracts --example write-schemas`. Never edit CHANGELOG.md or generated files by hand. **Interims inside PR 2 only** (never on main): `CellModel::load_driven` beside the Strang loader from Task 3 to Task 9; Tasks 4 to 8's functions unused by the run until Task 9.
- **The constants (spec):** `ACCEPT_TOL = 1e-3`, `MAX_PASSES = 3`, `SAFE_PASSES = 20`, internal, set only through `#[doc(hidden)] driven::set_limits(Option<Limits>)` (re-exported as `simulation::set_driven_limits` and `voxel::set_driven_limits`); not study keys, not in a schema.
- **The arithmetic (spec):**
  - **Drive:** \(\bar m\) below 0 is clamped to 0 and counted where it is below `-1e-12 max(m0, m1)` (`driven::beyond_rounding`, `driven::drive(m1, mbar, h, scale)` with `scale = max(m0, m1)` on the voxel engine, ruling F-e: its commit writes an exact 0 wherever its clamp empties a voxel, so no persistent per-voxel scale; the finite elements keep one per cell, their nodes being shared). The path runs from `2 mbar - m1` to `m1`, or from 0 to `2 mbar` where that start would be below 0.
  - **Secant:** taken where the means differ by more than `1e-3` of the larger, the slope `b > 0`, `max(|cbar|, |cbar0|) S > a` (the guard), and every result is finite. Relaxation: `kappa = b/(h S)`, `f = a'/h` with `a' = E + b cbar >= 0`. Chord: `kappa = -E/(h S cbar)` for an uptake, `f = E/h` for a release, nothing within the floor `a`.
  - **Release-only links:** `kappa = 0`, `f = max(E, 0)/h` (C10).
  - **History:** `E0 = (f - kappa S cbar0) h`.
  - **Distance:** `|E - given| / (ACCEPT_TOL max(|E|, G) + a)`, with `given = (f - kappa S cbar) h` and `G = m1 S`.
  - **Safety ratio:** `(carried - E)/(G + a)`.
  - **Accept:** at the first pass with distance `<= 1`. Otherwise after `MAX_PASSES` with ratio `<= 1`. Otherwise up to `SAFE_PASSES` (`guarded`), then the conservative clamp `R' = -G`: the closing `E` takes `E + d`, the law's cell states are scaled by `(s - w_c d/H)/s`, and the run fails where `d` exceeds the law's cell states, naming the voxel, the link and the time.
- **The update (spec):** `u' = u + h (adv + f - (q_out + K) u) / (S + h (q_out + K))` in double. In single in fixed point the numerator gains the remainder `r`, with the floor at 0. The carried units are `rint(k h (f - K u'))`, `k = 2^e`. The booking is once per step, after the sweep's values are final, from the sweep's value of the shifted step (C2), before the rebalancing's `-h c`.
- **Bits (C5, C6):**
  - CPU on any number of threads: equal to the bit.
  - A restored pass with unchanged coefficients: equal to the first pass to the bit (fields, carried amounts, time integrals, totals, `c`, the delays), in single and double.
  - The transport with given terms: CPU double equals the device's double, and the device's single equals `partition::emulate`, to the bit.
  - With the cells: CPU and device in double within `1e-10` (states, fields, totals), with `passes`, `unconverged`, `guarded` and `clamped` equal on the fixed cases (SPT on set 10 beads at 1000 um, the bile study on set 10 trees at 1000 um, the 2D lobule at 10 um over 300 s).
  - Balances: every field within `1e-14` relative in double; the fixed point exactly 0 in `i128` after every split step in single, terms, remainder and clamp included.
  - The pins of runs without cells never move. Runs with cells take new references, each recorded with its largest relative change in the commit.
- **Reductions:** the largest distance and ratio by integer `atomicMax` on the bit patterns of non-negative doubles; counts as `u64` integer atomics; the clamp's amount per fixed brick in `crate::reduce`'s tree. No float atomics; the CPU reduces in the same shapes.
- **Kernels:** plain CUDA C in `crates/voxel/kernels/*.cu` through NVRTC with `--fmad=false`; no cuBLAS, CUB, Thrust, NCCL or MPI; `TERMS` and `LANES` compile-time like `REAL`. No cells kernel takes local memory (`-Xptxas -v`, `cells::gpu::kernels_local_bytes`).
- **Memory (C8), single:** the cells' budget is 30 bytes per tissue voxel, plus 34 per linked lane with a secant, plus 28 per release-only link, plus 4 per linked lane in the diffusion set. The transport keeps ruling B-a's rule. The device's arrays are sized by the tissue slots, never the grid's voxels. Cell runs at 100 um run on hu-hpc's 80 GB cards; no host checkpoint.
- **Gates:**
  - **Lobule (C1, D-e):** the mapped 2D SPT lobule at 10 um, `time.dt` 10 s, split step 120 s, rule `deficit`, 1800 s, against the finite elements at refinement 1: cells P within 4 %, blood P within 6 %, P out within 2 %, cells S and T within 0.5 %; within 1 % of D0 (cells P 1 469.7, blood P 181.7, P out 124 240); cells P at dt 10 s within 0.5 % of dt 0.5 s; passes at most 2.0 per split step.
  - **Split independence:** split steps of 120 (cut to 60), 20 and 10 s at dt 10 s give cells P within 1 % of each other.
  - **Bile study** at 500 um, 600 s, split step 5 s, CPU double: at most 2.0 passes per split step; every compared total within 1e-3 of DRIVEN at split step 0.5 s; `clamped_amount` at most 1e-5 of the exchange.
  - **Device speed (C9):** at most 1.7x main's run of the same study on the same card type.
- **Order against the other projects:**
  - PR 1 needs nothing.
  - PR 2 needs batched PR 1 (its Tasks 2-7) and the Disse plan's PR 2 (its Tasks 3-4: the deficit and rebalanced splitting) merged. The Disse plan's PR 3 waits for PR 2.
  - PR 3 needs batched PR 2 (Tasks 8-14), the delay trees' PR 2 (Tasks 6-11) and the Disse plan's Task 11 (the deficit and rebalancing on the device) merged. The Disse plan's Task 12 waits for PR 3.
  - PR 4 needs PR 3.
  - The summary's version is the next after main's at each PR's rebase (C10).
- **Machines:** tests on hu-gpu, never on the workstation. Per task: the focused tests and `FAST`; `FULL` before a PR.
  - `SYNC`: `rsync -a --checksum --exclude=/.git --exclude=/target --exclude=/.superpowers --exclude=node_modules /datam2/worktrees/slidesim-coupling/ hu-gpu:slidesim-work/check/slidesim-coupling/`
  - `HG <args>`: `ssh hu-gpu 'cd ~/slidesim-work/check/slidesim-coupling && source ~/.cargo/env && source deps/install/native-check/env.sh && export CARGO_TARGET_DIR=$PWD/target && nice -n 10 taskset -c 0-31 cargo nextest run <args>'` (after `SYNC`).
  - `HGC <args>`: `HG` with `CUDA_VISIBLE_DEVICES=<a card nvidia-smi shows free> SLIDESIM_REQUIRE_CUDA=1` exported; "poisoned" adds `SLIDESIM_POISON_FREED=1`.
  - `FAST`: `/datam2/workspaces/slidesim-remote/remote-check.sh /datam2/worktrees/slidesim-coupling --fast`; `FULL`: the same without `--fast`. Pass: the last line reads `==> remote-check slidesim-coupling on hu-gpu: status 0`.
  - A test on more than one thread gets an entry in `.config/nextest.toml` (default and ci lists). Long-running tests are `#[ignore]` and run with `--run-ignored only`. Long descriptive snake_case test names; doc comments on every public item.
- **hu-gpu** (shared): scratch in `mktemp -d ~/slidesim-work/agent.XXXXXXXX`, removed alone at the end; `nice -n 10 taskset -c 0-31`; one card that `nvidia-smi` shows free.
- **hu-hpc** (Slurm, `docs/slurm.md`): benchmarks and long runs only. Work in `/lustre/biologie/<user>`, never `/home`, never the login node; `--mem` at most 8 GB per CPU.
  - `HPC`, a branch build: `mktemp -d /lustre/biologie/<user>/agent.XXXXXXXX`; `git ls-files -z | rsync -a --from0 --files-from=- . hu-hpc:<agent>/`; `scripts/slurm/site.env` from the cluster checkout with `SLIDESIM_PREFIX=<agent>`; `deps/install/native-opt` linked to the cluster checkout's.
  - Build with `<agent>/scripts/slurm/submit.sh build`, run with `GPU=a100,h100 <agent>/scripts/slurm/submit.sh run ...`, fetch with `scripts/slurm/fetch.sh`. Remove the agent directory after the fetch.
- **Workstation:** editing and `cargo check` only (at most 10 CPUs, load below 16).

## Review Focus

1. **An output time inside a split step:** the split step ends there and each pass takes the same whole steps of `time.dt` and the same rest step. The drive's `h` is the shortened step, and the balances stay exact. Test: Task 9 `an_output_time_inside_a_split_step_cuts_every_pass_alike`.
2. **Cells releasing into a field that starts at 0** (a secant from means near 0): every coefficient is finite, the chord or release is taken, and no NaN reaches the diffusion. Tests: Task 1 `the_guard_refuses_a_secant_whose_slope_overflows`, Task 2 `a_release_into_empty_blood_keeps_the_driven_coupling_finite`, Task 9 `a_release_into_an_empty_field_keeps_every_coefficient_finite`.
3. **A voxel whose law total is 0 with an uptake** (the spike's failure): the cells keep what they took, and the law closes on `E`. Test: Task 4 `a_law_of_total_zero_with_an_uptake_keeps_its_cells`.
4. **Free fields beside linked ones:** a free batch steps from stop to stop, once, whatever the passes. Its lanes keep the bits of a run in which the cells never pass twice. Test: Task 9 `free_fields_step_once_whatever_the_passes`.
5. **A remainder still unsafe after the safe passes** (forced by `set_driven_limits` with `max_passes` 1 and `safe_passes` 1): the clamp keeps every balance exact and counts `clamped`; a `d` beyond the law's cell states fails naming the voxel, the link and the time. Tests: Task 4 `a_clamp_beyond_the_laws_cells_fails_naming_voxel_link_and_time`, Task 9 `a_forced_clamp_keeps_every_balance_exact`, Task 14 `a_forced_clamp_on_the_card_keeps_the_fixed_point_balance_at_zero`.

---

## PR boundaries

- **PR 1 (Tasks 1-2), the shared crate and the finite elements' guard** (DRIVEN step 1). Needs nothing; may start now.
- **PR 2 (Tasks 3-10), the CPU reference** (DRIVEN steps 2, 3 and 5): the rewrite, laws and release-only links; the per-voxel drive; the delays' checkpoint; the terms in the CPU sweep, the parts and the emulation; the batch's checkpoint; the pass loop replacing Strang; the CPU acceptance and the method docs. Needs batched PR 1 and the Disse plan's PR 2.
- **PR 3 (Tasks 11-15), one CUDA device** (DRIVEN step 4): the terms in the device's sweep, its checkpoint, the cells' pass and commit kernels, the device run and its memory, and the lobule's single-precision acceptance. Needs PR 2, batched PR 2, the delay trees' PR 2 and the Disse plan's Task 11.
- **PR 4 (Tasks 16-17), memory, speed and the measured docs** (DRIVEN steps 6 and 7).

### The Disse plan's "DRIVEN step n"

| DRIVEN step (spec, "Left to the builder") | Tasks | PR | The Disse plan's references |
| --- | --- | --- | --- |
| 1, the shared crate and the finite elements' guard | 1, 2 | 1 | Task 8 (FEM Disse) |
| 2, the rewrite, laws, release-only links on the CPU | 3, 4 | 2 | Task 6 (with step 3) |
| 3, the CPU's terms and pass loop | 5, 6, 8, 9, 10 | 2 | PR 2 lands before it; PR 3, Tasks 5, 6, 9, 10 after it |
| 5, the partitioned sweep (the CPU's parts and the emulation, C6) | 7 | 2 | none |
| 4, the device's terms, cells kernel and commit | 11-15 | 3 | PR 4, Task 12 (Task 11 lands before it) |
| 6, memory and speed | 16 | 4 | Task 13 |
| 7, docs | 10 (methods, figures), 17 (measured) | 2, 4 | none |

So "after DRIVEN steps 1-3" means after PR 2 merges, and "after DRIVEN step 4" means after PR 3 merges.

## File Structure

| File | Responsibility | Tasks |
| --- | --- | --- |
| `crates/driven/{Cargo.toml,src/lib.rs}` (new), `crates/driven/tests/driven.rs` (new) | `drive`, `coefficients`, `distance`, `safety_ratio`, `verdict`, `Limits`, `set_limits`, `bf16` | 1 |
| `crates/simulation/{Cargo.toml,src/lib.rs,src/coupled.rs,src/coupled/driven.rs}`, `crates/slidesim/tests/driven.rs`, `testdata/models/spt_release_only.xml` (new), `docs/methods/cells.md` | the finite elements on the shared crate; the guard's reproduction | 2 |
| `crates/voxel/src/cells/rewrite.rs` (new), `crates/voxel/src/cells/model.rs` | the rewrite, the laws on `E`, release-only links | 3, 9 |
| `crates/voxel/src/cells/driven.rs` (new) | the voxel's drive, closure on `E`, the clamp; `DrivenLinks`; `PassOutcome`, `CommitOutcome` | 4, 9 |
| `crates/voxel/src/trees/delay.rs` | `DelaysCheckpoint`, `Delays::checkpoint`, `Delays::restore`; `rewind_for_tests` removed | 5 |
| `crates/voxel/src/transport/terms.rs` (new), `crates/voxel/src/transport/{sweep.rs,mod.rs}` | `Terms`, `Booked`, `update::<TERMS>`, `book_terms`, `add_to_tissue`, `exchanged` | 6 |
| `crates/voxel/src/transport/{parts.rs,pass_loop.rs}`, `crates/voxel/src/partition/{emulate.rs,emulate/fixed.rs}` | the terms in the parts and the single emulation | 7 |
| `crates/voxel/src/transport/checkpoint.rs` (new) | `Checkpoint`, `Transport::{new_checkpoint, checkpoint, restore}` | 8, 12 |
| `crates/voxel/src/cells/{mod.rs,cpu.rs,coupling.rs}`, `crates/voxel/src/run/{steps.rs,transport.rs}`, `crates/voxel/src/lib.rs` | the pass loop, the commit, Strang and `couple` removed | 9 |
| `crates/contracts/src/{voxel.rs,voxel_summary.rs,lib.rs}`, `schemas/voxel-summary-*.schema.json` | the whole-multiple check, `VoxelDriven`, the links' records | 9 |
| `crates/slidesim/tests/lobule_driven.rs` (new) | the lobule's and the bile study's acceptance | 10, 15 |
| `crates/voxel/kernels/{sweep.cu,terms.cu,common.cuh}`, `crates/voxel/src/transport/gpu.rs` | the terms in `wavefront`, `book_terms`, the device's accumulators | 11 |
| `crates/voxel/src/trees/gpu.rs`, `crates/voxel/kernels/{trees.cu,checkpoint.cu (new)}` | the device's checkpoint, the delays' included | 12 |
| `crates/voxel/kernels/cells.cu`, `crates/voxel/src/cells/gpu.rs` | `driven_pass`, `driven_commit`, the reductions | 13, 14 |
| `crates/voxel/src/cuda/memory.rs`, `crates/voxel/src/run/transport.rs` | the cells' DRIVEN budget in the early check | 14 |
| `scripts/slurm/driven.list` (new), `scripts/tests/test_slurm.py`, `testdata/studies/voxels/vessels_10_ged_{beads,trees}_cells.study.json`, `testdata/studies/voxels/vessels_10_ged_trees_bile.study.json` | the runs on hu-hpc; the retuned studies | 16 |
| `docs/methods/voxel/{cells.md,transport.md,gadoxetate.md,driven.svg (new),coupling-split-step.svg}`, `docs/methods/voxel/strang.svg` (removed), `docs/{usage.md,examples.md,contracts.md}` | the method (Task 10) and the measured numbers (Task 17) | 10, 17 |

---

### Task 1: The shared crate `driven`

**Depends on:** nothing. Batched: none. Disse: none. Delay trees: none.

**Files:**
- Create: `crates/driven/Cargo.toml` (no dependencies), `crates/driven/src/lib.rs`, `crates/driven/tests/driven.rs`

**Interfaces:**
- Produces (crate `driven`):
  - `pub const ACCEPT_TOL: f64 = 1e-3; pub const MAX_PASSES: usize = 3; pub const SAFE_PASSES: usize = 20;`
  - `pub struct Limits { pub max_passes: usize, pub safe_passes: usize, pub accept_tol: f64 }` (`Default`: the constants); `#[doc(hidden)] pub fn set_limits(limits: Option<Limits>)` (panics on a limit not positive); `pub fn limits() -> Limits`.
  - `pub struct Drive { pub start: f64, pub slope: f64, pub mean: f64, pub clamped: bool }`; `pub fn drive(m1: f64, mbar: f64, h: f64, scale: f64) -> Drive` (Task 2's fix wave: the rounding scale explicit, `beyond_rounding`, `reduction_key`).
  - `pub struct Before { pub mean: f64, pub exchanged: f64 }`; `pub struct Coefficients { pub kappa: f64, pub source: f64 }`; `pub fn coefficients(before: Option<Before>, slope: &mut f64, mean: f64, exchanged: f64, h: f64, storage: f64, floor: f64) -> Coefficients` (`slope` is `b / h`, kept by the caller); `pub fn release_only(exchanged: f64, h: f64) -> Coefficients`.
  - `pub fn history(c: Coefficients, storage: f64, mean0: f64, h: f64) -> f64` (`E0 = (f - kappa S cbar0) h`).
  - `pub fn distance(exchanged: f64, given: f64, end_amount: f64, floor: f64, accept_tol: f64) -> f64`; `pub fn safety_ratio(carried: f64, exchanged: f64, end_amount: f64, floor: f64) -> f64`.
  - `pub enum Verdict { Again, Accept { converged: bool, guarded: bool }, Clamp }`; `pub fn verdict(pass: usize, distance: f64, ratio: f64, limits: &Limits) -> Verdict`.
  - `pub mod bf16 { pub fn encode(x: f64) -> u16; pub fn decode(b: u16) -> f64 }` (round to nearest even from the `f32` of `x`; for the device's single-precision slope).

- [ ] **Step 1: Write the failing tests** in `crates/driven/tests/driven.rs`:
  - `the_drive_ends_at_m1_with_the_mean_mbar`: `drive(1.0, 2.0, 1.25, 10.0)` gives `start == 0.5`, `slope == 0.15`, `mean == 1.25`; `drive(1.0, 3.0, 1.0, 10.0)` (start would be -1) gives `start == 0.0`, `slope == 0.2`; `drive(1.0, 1.0, -1e-9, 1.0).clamped` and `mean == 0.0`; `!drive(1.0, 1.0, -1e-13, 1.0).clamped`.
  - `the_secant_relaxes_towards_the_cells_value`: `before = Before { mean: 1.0, exchanged: -1.0 }`, `mean 2.0`, `exchanged -3.0`, `h 1.0`, `storage 10.0`, `floor 1e-6`: `slope == 2.0`, `kappa == 0.2`, `source == 1.0`.
  - `the_chord_takes_an_uptake_as_a_sink_and_a_release_as_a_source`: no `before`, slope 0: `exchanged -4.0`, `mean 2.0`, `h 1.0`, `storage 10.0` gives `kappa == 0.2, source == 0.0`; `exchanged 4.0` gives `kappa == 0.0, source == 4.0`; `exchanged 1e-9` with `floor 1e-6` gives both 0.
  - `the_guard_refuses_a_secant_below_the_floor`: `Before { mean: 1e-10, exchanged: 2.0 }`, `mean 1.002e-10`, `exchanged 1.0`, `h 0.5`, `storage 1e6`, `floor 1e-3`: the slope is unchanged (0) and `Coefficients { kappa: 0.0, source: 2.0 }`.
  - `the_guard_refuses_a_secant_whose_slope_overflows` (Review Focus 2; the spike's bile values): `Before { mean: 1e-10, exchanged: 3e295 }`, `mean 1.002e-10`, `exchanged 0.0`, `h 0.5`, `storage 1e15`, `floor 1e-3`: every output finite, the slope unchanged, the chord taken.
  - `a_release_only_link_takes_its_release_alone`: `release_only(3.0, 0.5) == Coefficients { kappa: 0.0, source: 6.0 }`; `release_only(-1.0, 0.5).source == 0.0`.
  - `the_history_recovers_the_exchange_on_each_line`: for the relaxation, the uptake chord and the release chord above, `history(c, S, cbar0, h)` equals the pass's `E` to `1e-15` relative.
  - `the_distance_and_the_ratio_scale_with_the_tolerance_and_the_floor`: `distance(1.0, 1.0005, 2.0, 0.0, 1e-3)` within `1e-9` of `0.25`; `safety_ratio(3.0, 1.0, 1.0, 1.0) == 1.0`; `safety_ratio(1.0, 3.0, 1.0, 1.0) == -1.0`.
  - `the_verdict_accepts_the_fixed_point_then_a_safe_pass_then_clamps`: `(1, 0.5, 9.0)` gives `Accept { converged: true, guarded: false }`; `(2, 2.0, 0.5)` gives `Again`; `(3, 2.0, 0.5)` gives `Accept { converged: false, guarded: false }`; `(3, 2.0, 2.0)` gives `Again`; `(4, 2.0, 0.5)` gives `Accept { converged: false, guarded: true }`; `(20, 2.0, 2.0)` gives `Clamp`; a NaN distance is not the fixed point and a NaN ratio not safe, as values and as their `reduction_key`s: `(1, NaN, 9.0)` and `(3, 2.0, NaN)` give `Again`, `(20, NaN, NaN)` gives `Clamp`.
  - `bf16_rounds_to_nearest_even_and_keeps_large_slopes`: `decode(encode(1e8))` within `2^-8` relative; `encode(1.0 + 2f64.powi(-8)) == encode(1.0)` (a tie to even); `decode(encode(f64::MAX))` is infinite and so is refused by `coefficients`' finiteness test.
  - `set_limits_panics_on_zero`.
- [ ] **Step 2: Run** `SYNC`; `HG -p driven`. Expected: FAIL to compile (package `driven` not found).
- [ ] **Step 3: Implement** `crates/driven` as the finite elements' `drive`, `coefficients` and acceptance in `crates/simulation/src/coupled/driven.rs`, plus the guard and `verdict`. The limits sit behind one `Mutex<Option<Limits>>`, as `simulation::set_limits` today.
- [ ] **Step 4: Run** `HG -p driven`. Expected: PASS (11 tests). Then `FAST`: `status 0`.
- [ ] **Step 5: Commit** `feat(driven): the driven coupling's arithmetic in one crate, with the secant's guard`.

### Task 2: The finite elements' guard, reproduced end to end, then fixed

**Depends on:** Task 1. Batched: none. Disse: none. Delay trees: none.

**Files:**
- Create: `testdata/models/spt_release_only.xml` (the SPT model with `PEX` irreversible: its rate reads `P` alone, not `P_ext`)
- Modify: `crates/simulation/{Cargo.toml,src/lib.rs,src/coupled.rs,src/coupled/driven.rs}`, `crates/slidesim/tests/driven.rs`, `crates/slidesim/examples/driven_run.rs`, `testdata/models/README` (the new model), `docs/methods/cells.md` ("Driven coupling": the guard, its reason, the shared crate)

**Interfaces:**
- Consumes: Task 1.
- Produces: `simulation::DrivenLimits` is `driven::Limits`, and `simulation::set_driven_limits` is `driven::set_limits` (re-exports). `coupled::driven` calls `driven::{drive, coefficients, distance, safety_ratio}` in place of its own `drive`, `coefficients` and `beyond`; its halvings and best-pass repeat stay its own.

- [ ] **Step 1: Write the failing test** in `crates/slidesim/tests/driven.rs`: `a_release_into_empty_blood_keeps_the_driven_coupling_finite` (Review Focus 2). It copies `testdata/studies/lobules/spt_batched.study.json` with `cells.model` set to `spt_release_only.xml`, `P` at 1 mM in the cells at time 0, no `S` in the inflow, `cells.split_step` 0.5 s, `time.dt` 0.5 s and `time.end` 30 s, and runs it on one rank (`run_on`). Assertions: the run succeeds; every total in `summary.json` is finite; `assert_conserved`; `cells.passes.total as f64 / cells.split_steps as f64 <= 3.0`.
- [ ] **Step 2: Run it against today's coefficients:** `SYNC`; `HG -p slidesim --test driven a_release_into_empty_blood`. Expected: FAIL (a non-finite coefficient, a `Diffusion` or NaN error, `unaccepted`, or more than 3 passes per split step). Write the failure into the commit body. **If no end-to-end failure appears within a day's tries** (vary the split step to 0.1 s, P to 1e-3 mM, PEX's rate), record what was tried in the ledger and fall back to a unit test in `crates/simulation/src/coupled/driven.rs` (`#[cfg(test)] the_spikes_bile_values_give_a_finite_slope`, Task 1's overflow values through the module's `coefficients`), shown failing.
- [ ] **Step 3: Implement** the switch to the crate; delete the module's `drive`, `coefficients`, `beyond`, `Limits`, `set_limits`; add the guard to `docs/methods/cells.md`.
- [ ] **Step 4: Run** `HG -p simulation -p slidesim --test driven` and `HG -p simulation`. Expected: PASS: the new test and every test of `driven.rs` unchanged (`driven_bitwise_across_threads`, `driven_conservation`, `driven_non_negative` and the rest). Then `FULL`: `status 0`.
- [ ] **Step 5: Commit** `fix(simulation): the driven coupling's secant only where the blood resolves it, from the shared crate`. Hand PR 1's evidence to the controller.

### Task 3: The rewritten cell model, its laws on `E`, release-only links

**Depends on:** PR 1. Batched: Task 7 merged (PR 2 starts after batched PR 1). Disse: Tasks 3-4 merged (PR 2's start). Delay trees: none.

**Files:**
- Create: `crates/voxel/src/cells/rewrite.rs`
- Modify: `crates/voxel/src/cells/{model.rs,mod.rs}`, `crates/voxel/src/testing.rs`, `crates/voxel/tests/cells_model.rs`

**Interfaces:**
- Consumes: sbmlsim-core's IR (`sbmlsim_ir::build`, the conservation laws, `description.jacobian.pattern()`), `CellModel::load`'s checks.
- Produces:
  - `pub(crate) fn rewrite(ir: &mut sbmlsim_ir::Model, linked: &[usize]) -> Rewritten`, with `pub(crate) struct Rewritten { pub exchange: Vec<usize>, pub slopes: Vec<usize> }`:
    - each linked state's rate becomes the point parameter `slope_l`;
    - a new amount state `E_<species>` per link, in the linked species' compartment, initial 0, appended after the model's states in link order, takes the rate the linked state had (the reactions' terms times its conversion factor);
    - the parameters `slope_<species>` come after the study's.
  - `CellLink` gains `pub exchange: usize` (the state of `E_l`) and `pub release_only: bool`. `CellLink.law` is the law of its `E`. `CellLaw.closing` is the link whose `E` closes the law: the first `E` of a blood link in the law, else its first `E`. `CellModel` gains `pub slopes: std::ops::Range<usize>` (the point parameters' indices). `CellModel::stored` holds every state but the linked ones and the accumulators. `parameter_ids` is unchanged.
  - Release-only: a link whose `E_l` rate does not read its linked state in the rewritten model's Jacobian pattern (assignment rules followed), logged with the model's description.
  - **Interim (removed in Task 9):** `pub(crate) fn CellModel::load_driven(spec, fields, study_dir) -> Result<CellModel, VoxelError>` beside `load`; `#[doc(hidden)] pub fn testing::driven_cell_model(spec: &CellsSpec, fields: &[FieldSpec], dir: &Path) -> Result<CellModel, VoxelError>`.

- [ ] **Step 1: Write the failing tests** in `crates/voxel/tests/cells_model.rs` (through `testing::driven_cell_model`):
  - `the_rewrite_appends_an_exchange_state_per_link`: SPT has 9 states, the last two `E_S_ext`, `E_P_ext`; gadoxetate with bile has `E_ged_ext`, `E_ged_bi`.
  - `a_linked_state_follows_its_slope_parameter`: the rewritten SPT's rate of `S_ext` at any point is the value of `slope_S_ext` (set to 0.37), and `E_S_ext`'s rate equals the original model's rate of `S_ext` at the same point, to `1e-15`.
  - `the_spt_law_closes_on_the_exchange_of_s_ext`: the laws' ids are `[["S", "P", "E_S_ext", "E_P_ext"]]` (state order) and `closing == Some(0)`.
  - `the_gadoxetate_bile_law_holds_both_exchanges`: one law of `ged`, `E_ged_ext`, `E_ged_bi` (and the model's other cell states), closed by link 0.
  - `release_only_links_are_found_from_the_jacobian_pattern`: SPT `[false, false]`; `gdeobdtpa_liver.xml` `[false]`; `gdeobdtpa_liver_bile.xml` `[false, true]`.
  - `the_study_parameters_keep_their_ids_and_the_slopes_follow_them`: `parameter_ids()` equals the Strang loader's; `slopes` starts after them.
  - `the_rewritten_model_reads_no_time`: loading succeeds where `a_model_reading_the_time_is_refused` still refuses.
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test cells_model`. Expected: FAIL to compile (`testing::driven_cell_model` missing).
- [ ] **Step 3: Implement** `rewrite.rs` (port the spike's `spike_model`, about 60 lines) and `load_driven`.
- [ ] **Step 4: Run** `HG -p voxel --test cells_model`. Expected: PASS: 7 new tests, every other test unchanged.
- [ ] **Step 5: Commit** `feat(voxel): the cell model rewritten for the driven coupling, its laws closed on the exchange`.

### Task 4: A voxel's cells driven along their paths, closed on `E`, and the clamp

**Depends on:** Task 3. Batched: Task 7 (the cells' `Voxel` and `CellScratch` as batched leaves them). Disse: none. Delay trees: none.

**Files:**
- Create: `crates/voxel/src/cells/driven.rs`
- Modify: `crates/voxel/src/cells/{mod.rs,coupling.rs}` (`HostIntegrator` takes the slopes), `crates/voxel/src/error.rs` (`VoxelError::Clamp`), `crates/voxel/src/testing.rs` (`drive_voxel`), `crates/voxel/tests/cells.rs`

**Interfaces:**
- Consumes: Task 3's `CellModel` (`links[l].exchange`, `slopes`, `laws`); `driven::Drive`; `HostIntegrator<R>`, `Voxel`, `CellScratch<R>`, `CellReal` from `coupling.rs`.
- Produces (in `cells::driven`):
  - `pub(crate) fn drive_voxel<R: CellReal>(integrator: &mut HostIntegrator<R>, voxel: &Voxel<'_>, stored: &[f64], paths: &[driven::Drive], storages: &[f64], h: f64, scratch: &mut CellScratch<R>, end: &mut [f64]) -> Result<(), VoxelError>`:
    - the linked states start at `storages[l] * paths[l].start / H` in the model's amounts and the accumulators at 0;
    - `slope_l = storages[l] / H * paths[l].slope * time_unit_s`;
    - integrate from `stored` over `h`;
    - species states below 0 go to 0, the accumulators keep their sign;
    - each law's closing `E` takes `(T - sum_{k != c} w_k y_k) / w_c`;
    - `end` gets the stored states, then the accumulators.
  - `pub(crate) fn exchanged(model: &CellModel, volume: f64, end: &[f64], link: usize) -> f64` (`E_l = H y_E`).
  - `pub(crate) fn clamp_voxel(model: &CellModel, volume: f64, link: usize, d: f64, end: &mut [f64]) -> Result<(), ClampBeyond>`: the closing `E` gains `d/H`, the law's cell states are scaled by `(s - w_c d/H)/s`, and `ClampBeyond` where `w_c d/H > s`. `VoxelError::Clamp { voxel: u64, field: String, t: f64 }` is built from it by the caller.

- [ ] **Step 1: Write the failing tests** in `crates/voxel/tests/cells.rs` (double and `f32` each, through a `#[doc(hidden)] testing::drive_voxel` wrapper):
  - `the_linked_state_follows_its_path_exactly`: SPT, `S_ext` path from 2 to 1 mM over 60 s: the linked state at `t1` is 1 mM to `1e-12`.
  - `a_linear_uptake_exchanges_the_paths_integral`: `linear_uptake.xml` at rate `k`, a path of mean 1.5 mM: `E == -k * 1.5 * h * H` to `1e-8` relative.
  - `a_law_of_total_zero_with_an_uptake_keeps_its_cells` (Review Focus 3, the spike's regression): SPT, cells empty, `S_ext` path at 1 mM: after the drive `S + P > 0`, `E_S_ext < 0` and the law's sum is `0` to `1e-15` of the uptake.
  - `species_go_to_zero_but_accumulators_keep_their_sign`.
  - `the_law_closes_on_its_exchange_state_to_the_rounding`: random paths on SPT over 20 voxels: each law's total at `t1` equals the start's to `1e-15` relative.
  - `the_clamp_gives_back_through_the_law_and_keeps_it_exact`: `d = 0.1` of the cells' pool: the closing `E` gains `d/H`, the law's total unchanged to `1e-15`.
  - `a_clamp_beyond_the_laws_cells_fails_naming_voxel_link_and_time` (Review Focus 5): `d` above the pool gives `ClampBeyond`; the run's error text holds `voxel`, the field `S` and the time.
  - `drive_voxel_is_the_same_on_one_and_four_threads` (`rayon` over 64 voxels, bits equal).
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test cells`. Expected: FAIL to compile.
- [ ] **Step 3: Implement**; the thread test gets its nextest entry.
- [ ] **Step 4: Run** `HG -p voxel --test cells --test cells_model`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel): a voxel's cells driven along the transport's path, closed on the exchange, clamped through their law`.

### Task 5: The delays' checkpoint and restore

**Depends on:** nothing of this plan. Delay trees: PR 1 (#94, on main: `Delays<P>` in double and fixed point). Batched: none. Disse: none.

**Files:**
- Modify: `crates/voxel/src/trees/{delay.rs,mod.rs}`, `crates/voxel/tests/trees.rs`, `docs/methods/voxel/trees.md` ("DRIVEN's passes")

**Interfaces:**
- Produces: `pub struct DelaysCheckpoint<P: Packet>` (the content per lane, every counter and book, the clock, the head; not the rings' slots); `Delays::checkpoint(&self) -> DelaysCheckpoint<P>` (outside a step); `Delays::restore(&mut self, from: &DelaysCheckpoint<P>)` (outside a step; panics where the head would move back past the window or before time 0, as `rewind_for_tests` did). `rewind_for_tests` and its callers are removed; the unit test at `delay.rs:1549` moves to `restore`.

- [ ] **Step 1: Write the failing tests** in `crates/voxel/tests/trees.rs`:
  - `a_restored_pass_runs_again_to_the_same_bits`: set 10 trees at 1000 um, two lanes, double and fixed point, a window of 20. After 7 steps, checkpoint; run 5 steps of 0.25 s and record every outlet, `content(k)`, `StepBooks` and the counters; restore; run the same 5 steps. Every recorded value is equal to the bit.
  - `a_restore_brings_back_the_content_and_the_books`: after the restore and before any step, `content(k)` and the books equal those at the checkpoint.
  - `a_restore_past_the_window_panics` (`#[should_panic(expected = "past the window")]`).
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test trees`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** `rg -n rewind_for_tests crates` is empty.
- [ ] **Step 4: Run** `HG -p voxel --test trees` and `HG -p voxel trees::`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel): the delays' checkpoint and restore for repeated passes`.

### Task 6: The terms in the CPU sweep and their booking

**Depends on:** Task 1. Batched: Tasks 4 (`sweep::update`, `[cell][K]` rows) and 7 (coupling class `Cells`, the run on batches). Disse: Task 4 (`Rebalance`: the step's shifts). Delay trees: none.

**Files:**
- Create: `crates/voxel/src/transport/terms.rs`, `crates/voxel/tests/terms.rs`
- Modify: `crates/voxel/src/transport/{sweep.rs,mod.rs,order.rs}`, `crates/voxel/src/testing.rs`, `.config/nextest.toml`, `docs/methods/voxel/transport.md` ("The terms of the cells")

**Interfaces:**
- Consumes: batched `Transport`, `PhasePlan.tissue_cells`, `sweep::update`; Disse Task 4's step order.
- Produces:
  - `pub(crate) fn update<const TERMS: bool>(uc: f64, storage: f64, s: Sums, h: f64, sink: f64, source: f64) -> f64`. With `TERMS = false` it is batched's expression to the operation and does not read `sink` or `source`.
  - `pub struct Terms { pub sink: Vec<f64>, pub source: Vec<f64> }`, both `[tissue cell][K]`, with `K = kappa S_l`.
  - `pub struct Booked { pub carried: Vec<f64>, pub integral: Vec<f64> }`, `[tissue cell][K]`.
  - `Transport::with_terms(&mut self)`: allocates both, zeroed, and turns `TERMS` on; the run calls it for batches of coupling `Cells`.
  - `Transport::terms_mut(&mut self) -> Option<&mut Terms>`, `Transport::booked(&self) -> Option<&Booked>`, `Transport::clear_booked(&mut self)`.
  - `Transport::add_to_tissue(&mut self, k: usize, cell: usize, amount: f64)`: in double `A += amount`, `u = A/S`.
  - `Transport::exchanged(&self, k: usize) -> f64`: the carried amounts and the additions since time 0, summed per fixed brick and counted in the lane's balance.
  - **The step's order:** shift `+h c`; sweep; `book_terms` (`carried += h (f - K u')`, `integral += h u'` from the swept value); shift `-h c` and its half update; diffuse.
  - `#[doc(hidden)] testing::set_terms(transport: &mut Transport, k: usize, sink: &[f64], source: &[f64])`.

- [ ] **Step 1: Write the failing tests** in `crates/voxel/tests/terms.rs` (CPU, double):
  - `with_terms_a_closed_cell_steps_as_its_backward_euler`: a 1 x 1 x 1 closed tissue box, `u0 = 1`, sink 2 um^3/s, source 0.5 mM um^3/s, `h` 0.25 s, 10 steps: `u_n = (S u_{n-1} + h f)/(S + h K)` to `1e-15`.
  - `the_carried_amount_is_what_the_field_got`: set 10 beads at 400 um, `six_fields()` K = 6 as one linked batch, seeded random terms (sink in `[0, 1e5]`, source in `[0, 10]`), 20 steps: per lane the amount's change equals inflow - outflow + continuity + `exchanged(k)` to `1e-14` relative.
  - `the_time_mean_follows_from_the_carried_amount`: per tissue cell with `K > 0`, `integral / h_total == (f h_total - carried) / (K h_total)` to `1e-12` relative, on the SPT lobule's mapped study at 10 um with the deficit and rebalancing on (the swept value read by both).
  - `the_terms_give_the_same_bits_on_1_8_and_32_threads` (K = 6, 20 steps: states, amounts, `Booked`).
  - `without_terms_the_batch_keeps_its_pins`: `batch_pins` of `run-cpu-*` unchanged (no `with_terms`).
  - `the_chain_and_the_trees_apart_give_the_same_bits_with_the_terms`: set 10 trees at 400 um, both orders, 20 steps. If the delay trees' Task 6 has removed the chain on the base, omit this test and say so in the commit.
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test terms`. Expected: FAIL to compile (`transport::terms` missing).
- [ ] **Step 3: Implement**; nextest entry for the thread test; the `transport.md` section.
- [ ] **Step 4: Run** `HG -p voxel --test terms --test batch_pins --test transport --test rebalance`. Expected: PASS, the pins unchanged. Then `FAST`.
- [ ] **Step 5: Commit** `feat(voxel): the cells' sink and source inside the CPU sweep, booked once per step`.

### Task 7: The terms in the CPU's partitioned sweep and the single emulation

**Depends on:** Task 6. Batched: Task 6 (`PartedSweep` over K-wide rows). Disse: Task 4 (the rebalancing in the emulation). Delay trees: none.

**Files:**
- Modify: `crates/voxel/src/transport/{parts.rs,pass_loop.rs}`, `crates/voxel/src/partition/{emulate.rs,emulate/fixed.rs}`, `crates/voxel/tests/{parts.rs,emulate.rs}`, `.config/nextest.toml`, `docs/methods/voxel/transport.md` ("Across several cards": the terms)

**Interfaces:**
- Consumes: Task 6's `Terms`, `Booked`, `update::<TERMS>`.
- Produces:
  - Each part reads its own tissue cells' terms in every pass of a step, and the booking runs once after the passes settle.
  - Single (`emulate::fixed`): `new_value_fixed` with `f` and `K` in its numerator and denominator as the spec writes. The carried units `rint(k h (f - K u'))` go to the cell's `i64` amount, to an `i64` carried accumulator `[tissue cell][K]` and to the lane's exchange slots; the time integral is `f32`.
  - `PartedSweep::with_terms`, `terms_mut`, `booked_units(k) -> &[i64]`.

- [ ] **Step 1: Write the failing tests:**
  - `parts.rs` `the_parts_with_terms_equal_the_whole_sweep_per_lane`: `six_fields()` with Task 6's seeded terms on set 10 trees at 400 um, 3 cards of 2 blocks along y, 20 steps, double. Every lane's state, amounts, totals, continuity and `Booked` equal the whole sweep's.
  - `parts.rs` `terms_do_not_change_the_passes`: the same passes per step as without terms.
  - `emulate.rs` `the_emulation_with_terms_balances_to_the_unit`: single, 5 slabs, 20 steps: `fixed_balance(k) == Some(0)` after every step, the carried units counted.
  - `emulate.rs` `the_emulated_carried_units_are_the_amounts_change`: per lane, the sum of the carried units equals the amounts' change less the flows' units, exactly.
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test parts --test emulate`. Expected: FAIL.
- [ ] **Step 3: Implement**; nextest entries.
- [ ] **Step 4: Run** the same and `HG -p voxel --test partition --test tree_split`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel): the cells' terms in the partitioned sweep and its single emulation, booked once`.

### Task 8: A batch's checkpoint and restore on the CPU

**Depends on:** Tasks 5, 6, 7. Batched: Tasks 4-7. Disse: Task 4 (`Rebalance` of the diffusing lanes). Delay trees: Task 6 if merged (the CPU transport on delays): the batch then checkpoints its `Delays`; without it, the nodes' values and amounts as cells.

**Files:**
- Create: `crates/voxel/src/transport/checkpoint.rs`, `crates/voxel/tests/checkpoint.rs`
- Modify: `crates/voxel/src/transport/{mod.rs,parts.rs}`, `crates/voxel/src/partition/emulate.rs`, `.config/nextest.toml`

**Interfaces:**
- Consumes: Task 5's `DelaysCheckpoint`; Task 6's `Booked`; Disse Task 4's `Rebalance`.
- Produces:
  - `pub struct Checkpoint` (opaque): every lane's values (double) or amounts (single emulation); the boundary faces' totals; the continuity's slots and totals; the diffusion's boundary sums; the overflow words; the time and the step count; `c`; the delays or the nodes.
  - `Transport::new_checkpoint(&self) -> Checkpoint` (allocates once per run); `Transport::checkpoint(&self, into: &mut Checkpoint)`; `Transport::restore(&mut self, from: &Checkpoint)`, which also clears `Booked`. The same three on `PartedSweep`.
  - In single the restore sets each linked lane's value to the float nearest `A / (2^e S)`. Every split step's start does the same (canonicalisation, the spec's call).

- [ ] **Step 1: Write the failing tests** in `crates/voxel/tests/checkpoint.rs`:
  - `a_restored_batch_runs_again_to_the_same_bits`: `six_fields()` K = 6 on set 10 trees at 400 um and the SPT lobule's mapped study at 10 um (deficit, rebalancing on, diffusing lanes). Run 10 steps, checkpoint, 6 steps with Task 6's seeded terms and record states, amounts, totals, continuity, `Booked`, `c` and the delays' outlets; restore; repeat the 6 steps. Equal to the bit.
  - `a_restore_brings_back_every_total`: after the restore the lane's `boundary(k)`, continuity and `exchanged(k)` equal those at the checkpoint.
  - `the_emulation_restores_in_single_with_canonical_values`: 5 slabs: the restored values are `(A as f64 * 2f64.powi(-e) / S) as f32` and the repeat equals the first pass to the bit.
- [ ] **Step 2: Run** `SYNC`; `HG -p voxel --test checkpoint`. Expected: FAIL to compile.
- [ ] **Step 3: Implement**; nextest entries.
- [ ] **Step 4: Run** `HG -p voxel --test checkpoint --test terms --test emulate`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel): a batch's checkpoint and restore, its rebalancing and delays included`.

### Task 9: The pass loop replaces Strang splitting

**Depends on:** Tasks 1-8. Batched: Task 7 (`FieldRef`, `Cells::step` over lanes, `voxel-summary/3`). Disse: Tasks 3-4 (`voxel-summary/4`). Delay trees: none.

**Files:**
- Modify: `crates/voxel/src/cells/{mod.rs,cpu.rs,coupling.rs,driven.rs,model.rs}` (`couple` and the Strang loader removed, `load_driven` becomes `load`), `crates/voxel/src/run/{steps.rs,transport.rs}`, `crates/voxel/src/lib.rs` (`pub use driven::{Limits as DrivenLimits, set_limits as set_driven_limits}`), `crates/voxel/Cargo.toml`, `crates/contracts/src/{voxel.rs,voxel_summary.rs,lib.rs}`, `crates/contracts/tests/contracts.rs`, `schemas/voxel-summary-<n>.schema.json` (generated, the previous removed), `crates/slidesim/src/main.rs` (the cells' progress line with passes), the viewer's About panel and the provenance record (the `driven` record), `crates/voxel/tests/{cells.rs,cells_run.rs,bile.rs,store.rs,provenance.rs,batch_pins.rs,lobule.rs}`, the references of runs with cells (re-baselined), `.config/nextest.toml`

**Interfaces:**
- Consumes: Tasks 1-8.
- Produces:
  - `pub(crate) struct DrivenLinks { slope: Vec<f64>, history: Vec<f64> }`, `[tissue voxel][L]` per link (double on the CPU).
  - `Cells::pass(&mut self, transports: &mut [&mut Transport], links: &[FieldRef], t0: f64, t1: f64, pass: usize) -> Result<PassOutcome, VoxelError>`. Per voxel and link: the means from `Booked`, clamped at 0, each counted only where `driven::beyond_rounding` of its own scale (the end value at any value below 0, scale 0); `driven::drive(m1, mbar, h, max(m0, m1))` (ruling F-e: the commit leaves no voxel below 0, so the scale is the step's own, no per-voxel array); `drive_voxel` (no write); `given`, `distance`, `safety_ratio`, reduced by their `driven::reduction_key` (a NaN reads as neither converged nor safe); the next `Coefficients` (`release_only` or `coefficients` with the history) into the transports' `Terms`.
  - `pub struct PassOutcome { pub distance: f64, pub ratio: f64, pub clamped_drives: u64 }` (`distance` and `ratio` are keys: non-negative, NaN as infinity).
  - `Cells::commit(&mut self, transports, links, t0, t1, clamp: bool) -> Result<CommitOutcome, VoxelError>`: integrates along the accepted pass's drives, writes the stored states, adds `R = E - carried` per tissue cell through `add_to_tissue`, and where `clamp` and `R < -G` takes `R' = -G` with `clamp_voxel`, which writes an exact 0 into the emptied voxel (ruling F-e). A NaN `R` is an error naming the voxel, the link and the time, never a clamp.
  - `pub struct CommitOutcome { pub clamped: u64, pub clamped_amount: Vec<f64> }` (per link).
  - `run::steps`: per split step, checkpoint the linked batches; pass `p = 1, 2, ...` (restore from `p = 2`); `clear_booked`; advance the linked batches to `t1` in whole steps of `time.dt` and the rest step; `cells.pass`; `driven::verdict`; commit. Free batches advance from stop to stop, outside the passes.
  - `check_voxel_cells`: `cells.split_step (<s>) must be a whole multiple of time.dt (<dt>): the transport takes whole steps of time.dt in each split step of the driven coupling`.
  - `voxel-summary/<n>` (the next after main's): `VoxelCellsSummary.driven: VoxelDriven { passes: Passes, unconverged: u64, guarded: u64, clamped: u64, clamped_drives: u64 }`; `VoxelCellLink` gains `release_only: bool` and `clamped_amount: f64`; `laws` list the accumulators (`E_<species>`).

- [ ] **Step 1: Write the failing tests:**
  - `contracts.rs` `the_split_step_is_a_whole_multiple_of_the_step` (0.75 / 0.25 accepted, 0.6 / 0.25 refused with the message above) and `a_voxel_summary_records_the_driven_coupling` (round trip; a document without `driven` is refused; the version string).
  - `cells_run.rs`:
    - `a_driven_run_closes_its_balance_to_1e_14` (replaces `a_coupled_run_closes_its_balance_to_1e_12`'s bound);
    - `an_output_time_inside_a_split_step_cuts_every_pass_alike` (Review Focus 1: outputs at 7.3 s with split 5 s and dt 0.25 s: every pass of the cut split step takes 9 steps and a rest of 0.05 s, the balance within `1e-14`);
    - `a_release_into_an_empty_field_keeps_every_coefficient_finite` (Review Focus 2, the voxel twin of Task 2's study on set 10 beads at 1000 um);
    - `free_fields_step_once_whatever_the_passes` (Review Focus 4: `run-cpu-linked-six-1000` with `set_driven_limits` `max_passes` 5 and `accept_tol` 1e-12: every free lane's hash equals its run under the default limits);
    - `a_forced_clamp_keeps_every_balance_exact` (Review Focus 5: `max_passes` 1, `safe_passes` 1: `clamped > 0`, every residual within `1e-14`);
    - `the_summary_counts_the_passes` (`passes.total >= split_steps`, `passes.max <= 20`);
    - `release_only_links_take_the_release_alone` (the bile study at 1000 um: `links[1].release_only`, its sink 0 after every pass);
    - `the_driven_run_is_the_same_on_one_and_eight_threads`.
  - Removed: `the_split_error_falls_with_the_split_step`. Its successor, split independence, is in Task 10.
- [ ] **Step 2: Run** `SYNC`; `HG -p contracts -p voxel --test contracts --test cells_run`. Expected: FAIL.
- [ ] **Step 3: Implement**; regenerate the schemas. `rg -n "Strang|strang|fn couple\b|load_driven" crates` is empty (docs aside). Re-baseline the references whose tests fail by each one's documented capture, on hu-gpu, and record per reference the largest relative change in the commit body.
- [ ] **Step 4: Run** `HG -p voxel -p contracts -p slidesim`, then `FULL`. Expected: PASS; `status 0`.
- [ ] **Step 5: Commit** `feat(voxel)!: the driven coupling of the cells replaces Strang splitting on the CPU; voxel-summary/<n>`.

### Task 10: The CPU's acceptance, and the method docs

**Depends on:** Task 9. Batched: none beyond PR 1. Disse: Tasks 3-4 (the lobule at dt 10 s needs the deficit and rebalancing). Delay trees: none.

**Files:**
- Create: `crates/slidesim/tests/lobule_driven.rs`, `docs/methods/voxel/driven.svg`
- Modify: `.config/nextest.toml` (a `slow` group), `docs/methods/voxel/{cells.md,transport.md,gadoxetate.md,coupling-split-step.svg}`, `docs/methods/voxel/strang.svg` (removed), `docs/{usage.md,examples.md}`

**Interfaces:**
- Consumes: the CLI (`slidesim run --engine fem|voxel`), `summary.json`, the stores' totals.
- Produces: the C1 gates as tests; the method docs of "Docs to change" (spec), with the measured numbers left to Task 17.

- [ ] **Step 1: Write the tests** (each `#[ignore]`, CPU double, 4 threads) in `lobule_driven.rs`:
  - `the_driven_lobule_meets_the_fem_gate`: `testdata/studies/lobules/spt_batched.study.json` mapped at 10 um, `time.end` 1800 s; the finite elements at refinement 1 in the same test. Gates: cells P within 4 %, blood P within 6 %, P out within 2 %, cells S and T within 0.5 %. Within 1 % of D0 on each of cells P 1 469.7, blood P 181.7 and P out 124 240. `passes.total / split_steps <= 2.0`. The table is printed.
  - `the_driven_lobule_does_not_depend_on_dt`: dt 10 against 0.5 s, cells P within 0.5 %.
  - `the_split_step_no_longer_matters`: split steps 120 (cut to 60), 20 and 10 s at dt 10 s, cells P within 1 % of each other.
  - `the_bile_study_meets_its_driven_gates`: `vessels_10_ged_trees_bile.study.json` at 500 um, `time.end` 600 s. Passes at most 2.0 per split step; every compared total within 1e-3 of the same run at split step 0.5 s; `clamped_amount` at most `1e-5` of `|exchanged|` per link.
- [ ] **Step 2: Run** `SYNC`; `HG -p slidesim --test lobule_driven --run-ignored only --no-capture`. Expected: PASS. These are acceptance tests over built code: a FAIL is a finding to report to the controller with its table, not a number to tune.
- [ ] **Step 3: Write the docs**:
  - `cells.md`: "Coupling: Strang splitting" becomes "Coupling: driven". It covers the passes, the terms, the drive, the secant and its guard, release-only links, the law closed on `E`, the remainder, the safety net, the checkpoint (rebalancing and delays) and the memory table. The "not needed here" paragraph and the Strang order measurement are deleted.
  - `driven.svg` (one split step: the checkpoint, the passes of transport with terms, drive, cells and test, then the commit) replaces `strang.svg`.
  - `coupling-split-step.svg` is redrawn for two links, the bile link marked release-only, and `gadoxetate.md`'s section and caption are rewritten.
  - `transport.md`: the terms in the step's order with the rebalancing.
  - `usage.md`: `cells.split_step` against `time.dt`.
  - `examples.md` where it mentions the split step.
  - The gates' table goes in `cells.md` with the commit and the machine.
- [ ] **Step 4: Run** `FULL`. Expected: `status 0` (the docs build strict).
- [ ] **Step 5: Commit** `docs(voxel): the driven coupling's method, figures and CPU gates`. Hand PR 2's evidence to the controller.

### Task 11: The terms in the device's sweep and their booking

**Depends on:** PR 2. Batched: Tasks 8 (lanes, the reserved `sink`/`source`), 9, 10 (the staged record), 14 (a stream per batch). Disse: Task 11 (`terms.cu`, the device's `c`). Delay trees: Task 10 (the device's sweep without the chain kernels).

**Files:**
- Modify: `crates/voxel/kernels/{sweep.cu,terms.cu,common.cuh}`, `crates/voxel/src/transport/{gpu.rs,mod.rs}`, `crates/voxel/src/testing.rs`, `crates/voxel/tests/sweep_cuda.rs`, `.config/nextest.toml`, `docs/methods/voxel/transport.md` ("On the GPU": the terms)

**Interfaces:**
- Consumes: Task 6's semantics (CPU double) and Task 7's (emulation single).
- Produces:
  - `wavefront` compiled with `TERMS` 0 or 1. With 1 it reads `sink[s K + k]` and `source[s K + k]` (`REAL`).
  - `book_terms` in `terms.cu` gains DRIVEN's booking per (tissue slot, lane):
    - double: `carried` and `integral` in double;
    - single: units by `atomicAdd` on the cell's `i64` amount, an `i64` carried row, `float` integral, the units into the exchange slots by `book_warp`;
    - it runs before the rebalancing's `-h c`.
  - `Transport::with_terms` on a device batch allocates the rows `[tissue slot][K]`. `testing::set_terms` and `testing::booked(transport, k) -> (Vec<f64>, Vec<f64>)` work on the device.

- [ ] **Step 1: Write the failing tests** in `sweep_cuda.rs`:
  - `gpu_double_terms_equal_the_cpu_bit_for_bit`: Task 6's seeded terms, `six_fields()` K = 6 on set 10 trees at 400 um, 40 steps: states, amounts, totals, `Booked`.
  - `gpu_single_terms_equal_the_emulation_bit_for_bit`: the same, 5 slabs' emulation, plus the carried units.
  - `each_lanes_fixed_point_balance_is_zero_with_the_terms` (single, after every step).
  - `terms_off_keep_the_pins_on_the_card` (`batched_*_on_the_card` pins unchanged).
  - Extend `the_kernels_of_the_found_links_keep_their_registers_without_spilling` and `the_single_step_kernels_have_no_double_instruction` to `TERMS = 1`.
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test sweep_cuda terms`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `HGC -p voxel --test sweep_cuda --test batch_pins`, plain and poisoned, and `/usr/local/cuda-13.0/bin/compute-sanitizer --tool memcheck` on `gpu_single_terms_equal_the_emulation_bit_for_bit`. Expected: PASS, 0 errors.
- [ ] **Step 5: Commit** `feat(voxel): the cells' terms inside the device's sweep, booked once per step`.

### Task 12: The device's checkpoint and restore

**Depends on:** Tasks 8, 11. Batched: Task 13 (`DeviceField`). Disse: Task 11 (the device's `c`). Delay trees: Task 9 (`DeviceDelays`).

**Files:**
- Create: `crates/voxel/kernels/checkpoint.cu`, `crates/voxel/tests/checkpoint_cuda.rs`
- Modify: `crates/voxel/src/transport/{gpu.rs,checkpoint.rs}`, `crates/voxel/src/trees/gpu.rs`, `crates/voxel/kernels/trees.cu`, `.config/nextest.toml`

**Interfaces:**
- Consumes: Task 8's `Checkpoint` API; `DeviceDelays`.
- Produces:
  - `Checkpoint` holds device buffers for a device batch: amounts (single) or values (double) `[tissue slot][K]`, the folded `i128` totals and slots, the overflow words, `c`, and `DeviceDelays::checkpoint` (`DeviceDelaysCheckpoint`).
  - The restore and each split step's start canonicalise a linked lane's values in single (`(float)(A * 2^-e / S)`).
  - Copies are device to device, in the batch's stream.

- [ ] **Step 1: Write the failing tests** in `checkpoint_cuda.rs`:
  - `a_restored_pass_on_the_card_equals_the_first_bit_for_bit`: single and double, Task 8's two cases (the lobule's diffusing lanes, set 10 trees at 400 um on delays), seeded terms. States, amounts, totals, `Booked`, `c`, the delays' outlets.
  - `the_cards_double_restore_equals_the_cpus`: double, the repeated pass's bits equal Task 8's CPU run.
  - `the_canonical_start_is_the_amounts_value` (single).
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test checkpoint_cuda`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same, plain and poisoned. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel): the device's checkpoint of a linked batch, its rebalancing and delays included`.

### Task 13: The cells' pass on the device

**Depends on:** Tasks 4, 9, 11. Batched: Task 13 (`LinkArgs.stride`, the cells on lanes). Disse: none. Delay trees: none.

**Files:**
- Modify: `crates/voxel/kernels/cells.cu`, `crates/voxel/src/cells/{gpu.rs,mod.rs}`, `crates/voxel/tests/cells_cuda.rs`, `.config/nextest.toml`

**Interfaces:**
- Consumes: Task 4's `drive_voxel` and Task 9's `Cells::pass` (the CPU reference, operation for operation); Task 1's arithmetic and `bf16`.
- Produces:
  - `driven_pass` (a thread per tissue voxel, the voxel's L lanes) does each link's mean and drive, the integration from the stored states without writing them, `E`, `given`, distance and ratio, and the next `kappa`, `f`. It keeps the slope (`u16` bf16 in single, `double` in double) and the history (`REAL`) in `[tissue slot][L]`, sets `atomicMax` on the bit patterns of the largest distance and ratio, and adds the `u64` count of clamped drives.
  - `DeviceCells::pass(..) -> Result<PassOutcome, VoxelError>` behind `Cells::pass`.

- [ ] **Step 1: Write the failing tests** in `cells_cuda.rs`:
  - `gpu_double_pass_equals_the_cpu_within_1e_10`: SPT on set 10 beads at 1000 um, one split step. Per voxel `E`, `kappa`, `f` and the reduced distance and ratio within `1e-10` relative of Task 9's.
  - `the_pass_reductions_do_not_depend_on_the_block_size`: blocks of 32, 128 and 256, the same bits.
  - `the_cells_kernels_take_no_local_memory_with_the_accumulators`: `kernels_local_bytes` is 0 for SPT (9 states, 2 links) and gadoxetate with bile in single and double.
  - `the_single_slope_is_stored_in_bf16`: the slope row equals `driven::bf16::encode` of the CPU's slope.
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test cells_cuda pass`. Expected: FAIL.
- [ ] **Step 3: Implement**; how `driven_pass` shares code with `cell_for` and the commit is the implementer's choice (spec, "Left to the builder").
- [ ] **Step 4: Run** `HGC -p voxel --test cells_cuda`, plain and poisoned. Expected: PASS.
- [ ] **Step 5: Commit** `feat(voxel): the cells' driven pass on the device`.

### Task 14: The commit, the device run and its memory

**Depends on:** Tasks 12, 13. Batched: Task 14 (the memory rule, the streams). Disse: none. Delay trees: Task 11 (the device's pieces and memory on delays).

**Files:**
- Modify: `crates/voxel/kernels/cells.cu`, `crates/voxel/src/cells/{gpu.rs,mod.rs}`, `crates/voxel/src/run/{steps.rs,transport.rs}`, `crates/voxel/src/cuda/memory.rs`, `crates/voxel/tests/{cells_cuda.rs,run_cuda.rs,memory_cuda.rs,bile_cuda.rs}`, `.config/nextest.toml`, `docs/usage.md` (the cells' budget)

**Interfaces:**
- Consumes: Tasks 9, 12, 13.
- Produces:
  - `driven_commit` integrates along the accepted pass's drives and writes the stored states. It gives `R` to the field: `rint(k R)` units booked in the exchange slots in single, `A += R` in double. It applies the clamp where unsafe, sums the clamp's amount per fixed brick and adds the `u64` clamped count.
  - `DeviceCells::commit(..) -> Result<CommitOutcome, VoxelError>`.
  - The run's pass loop drives the device: a pass's linked steps on their streams, the reductions read once per pass.
  - `pub fn cells_bytes_per_tissue_voxel_max(secant_links: u32, release_links: u32, diffusing_links: u32) -> f64` (`30 + 34 s + 28 r + 4 d`). The early check counts it and refuses a run that leaves less than a tenth of the card free, naming the bytes per voxel and the card.

- [ ] **Step 1: Write the failing tests:**
  - `run_cuda.rs` `cpu_and_cuda_in_double_agree_on_the_fixed_cases` (C5): SPT on set 10 beads at 1000 um, the bile study on set 10 trees at 1000 um, the 2D lobule at 10 um over 300 s. Cells' states, fields and totals within `1e-10`; `passes`, `unconverged`, `guarded` and `clamped` equal.
  - `run_cuda.rs` `single_on_the_card_balances_exactly_after_every_split_step` (`i128` fixed balance 0 with the terms and the remainder).
  - `run_cuda.rs` `a_forced_clamp_on_the_card_keeps_the_fixed_point_balance_at_zero` (Review Focus 5).
  - `cells_cuda.rs` `each_law_closes_per_voxel_in_single`.
  - `memory_cuda.rs` `the_cells_driven_arrays_stay_within_their_budget` (set 10 trees at 200 um with cells and with bile: the cells' bytes per tissue voxel at most `cells_bytes_per_tissue_voxel_max`).
  - `memory_cuda.rs` `a_run_beyond_the_cells_budget_is_refused_naming_its_bytes` (`testing::cap_free_memory`).
  - `bile_cuda.rs` `the_release_only_link_on_the_card_takes_no_sink`.
- [ ] **Step 2: Run** `SYNC`; `HGC -p voxel --test run_cuda --test cells_cuda --test memory_cuda --test bile_cuda driven fixed_cases balances clamp budget release_only`. Expected: FAIL.
- [ ] **Step 3: Implement**; the budget in `docs/usage.md`.
- [ ] **Step 4: Run** `HGC -p voxel -p contracts`, plain and poisoned, and `compute-sanitizer --tool memcheck` on `single_on_the_card_balances_exactly_after_every_split_step`. Expected: PASS, 0 errors.
- [ ] **Step 5: Commit** `feat(voxel)!: the driven coupling on a CUDA device, its commit and its memory budget`.

### Task 15: The lobule's acceptance in single on the device

**Depends on:** Task 14. Batched: none beyond PR 2. Disse: Task 11. Delay trees: none.

**Files:**
- Modify: `crates/slidesim/tests/lobule_driven.rs`, `docs/methods/voxel/cells.md` (the gates' table)

**Interfaces:**
- Consumes: Task 10's tests and the CLI's `--device cuda --precision single`.
- Produces: the C10 ruling's device gate.

- [ ] **Step 1: Write the tests** (`#[ignore]`):
  - `the_driven_lobule_meets_the_fem_gate_on_the_card`: Task 10's first test with `--device cuda --precision single`, the same gates. Its passes are within 0.2 of the CPU's mean per split step.
  - `the_bile_study_meets_its_driven_gates_on_the_card`: Task 10's last test in single on the card.
- [ ] **Step 2: Run** `SYNC`; `HGC -p slidesim --test lobule_driven on_the_card --run-ignored only --no-capture`. Expected: PASS (a FAIL is a finding for the controller with its table).
- [ ] **Step 3: Record** the table in `cells.md` with the commit and the card.
- [ ] **Step 4: Run** `FULL`. Expected: `status 0`.
- [ ] **Step 5: Commit** `test(voxel): the driven lobule's gates in single on the card`. Hand PR 3's evidence (HGC plain and poisoned, FULL, the gates' tables) to the controller.

### Task 16: Memory and speed on hu-hpc; the shipped studies retuned

**Depends on:** PR 3 merged. Batched: none. Disse: none. Delay trees: none.

**Files:**
- Create: `scripts/slurm/driven.list`
- Modify: `scripts/slurm/derive_study.py` (`--split-step S`), `scripts/tests/test_slurm.py`, `testdata/studies/voxels/{vessels_10_ged_beads_cells,vessels_10_ged_trees_cells,vessels_10_ged_trees_bile}.study.json` (only where retuned), `docs/usage.md` (the measured runs), `docs/slurm.md`

**Interfaces:**
- Consumes: `derive_study.py` (`--dt` from the batched plan's Task 15), `submit.sh array`.
- Produces: `derive_study.py STUDY DIR --split-step S [--dt S]`; `driven.list` (the cells and bile studies at 100 um, single, split steps 0.5, 1, 2.5, 5 s at the shipped `time.dt`); the C9 numbers.

- [ ] **Step 1: Write the failing tests** in `test_slurm.py`: `test_derive_study_split_step_sets_the_cells_split_step` (`--split-step 2.5`: `cells.split_step == 2.5`; `time.dt` unchanged); `test_the_driven_list_runs_both_cell_studies_at_four_split_steps`. Run `SYNC`; `ssh hu-gpu 'cd ~/slidesim-work/check/slidesim-coupling && uvx --with numpy --with matplotlib pytest -q scripts/tests/test_slurm.py -k "split_step or driven"'`. Expected: FAIL (2 tests).
- [ ] **Step 2: Implement**; run again. Expected: PASS.
- [ ] **Step 3: The runs** (`HPC`, `GPU=a100,h100`; the bile study on the card type of its baseline, else main's run of it on the same card in the same array). `vessels_10_ged_trees_cells` and the bile study at 100 um, single, main against the branch, 3 alternating rounds each. Expected:
  - the steps' peak within C8's table (about 121.6 and 213.9 bytes per voxel) and within `cells_bytes_per_tissue_voxel_max`;
  - run time at most 1.7 times main's;
  - passes per split step reported.

  Over 1.7x: the split-step sweep of `driven.list`, its table, and a stop for the controller before any study changes.
- [ ] **Step 4: Retune** a shipped study's `cells.split_step` (and `time.dt`) where a sweep's split step is faster and its compared totals stay within 1e-3 of the same study at split step 0.5 s. Each change goes in the commit with its numbers. Re-measure the runs in `docs/usage.md`. Also run the lobule at 5 um (CPU, reported) and the bile study at 500 um over 1800 s (reported).
- [ ] **Step 5: Run** `FULL`. Expected: `status 0`. **Commit** `perf(voxel): the driven coupling measured on 80 GB cards; the shipped split steps retuned`.

### Task 17: The measured docs

**Depends on:** Task 16. Batched: none. Disse: none. Delay trees: none.

**Files:**
- Modify: `docs/methods/voxel/{cells.md,gadoxetate.md,transport.md}`, `docs/{usage.md,contracts.md}`

**Interfaces:**
- Consumes: Tasks 10, 15 and 16's tables.
- Produces:
  - `cells.md`: the "Performance" section measured again, and the memory table with Task 16's peaks;
  - `contracts.md`: the `driven` record and the links' records;
  - `usage.md`: the cells' budget and the 80 GB rule for 100 um cell runs.

- [ ] **Step 1: Write** the sections; every number carries its commit and card.
- [ ] **Step 2: Run** `FULL`. Expected: `status 0`.
- [ ] **Step 3: Commit** `docs(voxel): the driven coupling's memory and speed, measured`. Hand PR 4's evidence to the controller.

---

## Self-review

- **Spec coverage:**
  - **Goals.** 1, one coupling on CPU and CUDA: Tasks 9, 14. 2, the split step stops mattering: Task 10. 3, exact balances: Tasks 6-9, 11, 14. 4, determinism as C5 and C6 restate it: Tasks 6-8, 11-14. 5, the budget: Tasks 14, 16. 6, the lobule: Tasks 10, 15. 7, the finite elements' guard: Task 2.
  - **Design sections.** The algorithm (9, 13, 14); the terms (6, 7, 11); when to book (6, 11); the drive (1, 9); the secant and guard (1, 2); release-only links (3, 1); the rewrite (3); the laws on `E` (3, 4); the remainder (9, 14); the safety net and clamp (1, 4, 9, 14); checkpointing (5, 8, 12); reductions (9, 13, 14); memory (14, 16); contracts (9); one crate (1, 2); the finite elements (2); docs (2, 10, 17); tests (each task); acceptance (10, 15, 16).
  - **Changes after the design.** C1: Tasks 10, 15. C2: Tasks 6, 8. C3: none, it is the Disse plan's. C4: Tasks 6, 7, 11. C5: Tasks 13-14. C6: Task 7. C7: Tasks 5, 8, 12. C8: Tasks 14, 16. C9: Task 16. C10: Global Constraints and Tasks 1, 2, 9, 15.
  - **Not built:** the lobule mapping's `time.dt` (C1); the host checkpoint (C8); the device's multi-card DRIVEN (C6, the scale track's).
- **Step scan:** each test step names its tests and their numbers; each code step names its file and signatures; re-baselining (Task 9) is bounded by the failing tests and recorded per reference. Task 13's code sharing with `cell_for` and the graph's buffers are left to the builder, as the spec leaves them.
- **Type consistency:** these names are defined once and used under the same names: `Drive`, `Before`, `Coefficients`, `Verdict`, `Limits`, `set_limits`, `bf16::{encode, decode}`, `Rewritten`, `CellLink.exchange`, `CellLink.release_only`, `drive_voxel`, `clamp_voxel`, `ClampBeyond`, `VoxelError::Clamp`, `DelaysCheckpoint`, `Terms`, `Booked`, `update::<TERMS>`, `with_terms`, `terms_mut`, `booked`, `clear_booked`, `add_to_tissue`, `exchanged`, `Checkpoint`, `new_checkpoint`, `checkpoint`, `restore`, `DrivenLinks`, `PassOutcome`, `CommitOutcome`, `Cells::pass`, `Cells::commit`, `VoxelDriven`, `cells_bytes_per_tissue_voxel_max`.
- **Review Focus:** its five lines are tests in Tasks 1, 2, 4, 9 and 14.
- **Proportion:** no function bodies; one block of numbers per test.

## Pre-flight: shared files, interfaces, and what each task's tests need

| Shared file or interface | Tasks (this plan; others) | Resolution |
| --- | --- | --- |
| `crates/driven` | 1 creates; 2, 4, 9, 13 use; Disse 8 needs PR 1 | one crate for both engines; `cells.cu` repeats it |
| `simulation::set_driven_limits` | 2 re-exports `driven::set_limits` | `slidesim/examples/driven_run.rs` and `tests/driven.rs` keep their calls |
| `CellModel` (`links`, `laws`, `stored`, `slopes`) | 3 (interim `load_driven`), 4, 9 (becomes `load`), 13; Disse 6 | the interim lives inside PR 2 only |
| `cells/driven.rs` | 4 creates; 9 adds `DrivenLinks`, `pass`, `commit`; 13-14 repeat in `cells.cu` | the CPU is the device's reference |
| `trees::Delays` | 5 adds `checkpoint`, `restore`, removes `rewind_for_tests`; delay trees 6 and 9 consume | if delay trees 6 lands first, Task 8 checkpoints `Delays`; if after, delay trees 6 adds them to `Checkpoint` (Task 8's test then covers it) |
| `sweep::update` | batched 4 creates; 6 adds `TERMS`; Disse 5 adds `alpha`, `beta` through `Terms` | `TERMS = false` is batched's expression |
| `Terms`, `Booked` (`transport/terms.rs`) | 6 creates; 7, 8, 9, 11 use; Disse 5, 6, 12 consume | Disse 5 folds `K`, `f` into `alpha`, `beta` in the same rows |
| The step's order | Disse 4 (shifts), 6 (`book_terms` between the sweep and `-h c`) | the booking reads the swept value (C2) |
| `partition::emulate` | batched 6; Disse 4; 7, 8 | each adds its own passes |
| `Checkpoint` | 8 creates (CPU), 12 (device); Disse 6 adds the Disse's amounts | `c` and the delays are in it from Task 8 (C2, C7) |
| `run/steps.rs` | batched 7, 14; Disse 4; 9 (passes), 14 (device) | free batches stay outside the passes |
| `crates/contracts/src/voxel_summary.rs` | batched 7 (`/3`), Disse 3-4 (`/4`), 9 (next), Disse 7 (after) | C10: the next version after main's at the rebase |
| `crates/contracts/src/voxel.rs` (`check_voxel_cells`) | 9 | whole multiple |
| `kernels/terms.cu` | Disse 11 creates; 11 adds DRIVEN's booking; Disse 12 adds the Disse's | Disse 11 lands before PR 3 |
| `kernels/cells.cu` | batched 13 (stride); 13, 14; Disse 12 | DRIVEN's kernels come before the Disse's target |
| `cuda/memory.rs` | batched 14 (rule); 14 (cells' budget); Disse 12 | the cells' budget is separate from the transport's rule |
| `docs/methods/voxel/cells.md` | 10, 15, 17; Disse 6 | |
| `.config/nextest.toml` | 4, 6, 7, 8, 9, 10, 11, 12, 13, 14 | one entry per multi-threaded or slow test |

**What each task's tests need:**
- Task 1: nothing.
- Task 2: 1.
- Task 3: PR 1, batched PR 1, Disse PR 2.
- Task 4: 3.
- Task 5: the delay trees' PR 1 (main).
- Task 6: 1, batched 4 and 7, Disse 4.
- Task 7: 6, batched 6, Disse 4.
- Task 8: 5, 6, 7, Disse 4 (and delay trees 6 if merged).
- Task 9: 1-8, batched 7, Disse 3-4.
- Task 10: 9, Disse 3-4.
- Task 11: PR 2, batched 8-10 and 14, Disse 11, delay trees 10.
- Task 12: 8, 11, batched 13, Disse 11, delay trees 9.
- Task 13: 4, 9, 11, batched 13.
- Task 14: 12, 13, batched 14, delay trees 11.
- Task 15: 14, Disse 11.
- Task 16: PR 3.
- Task 17: 16.

No task's tests need a later task.

**What the other plans need to change:**
- The Disse plan's Task 6 lists "`Rebalance`" among the checkpoint's new members. DRIVEN's Task 8 already holds `c`, so Disse 6 adds the Disse's amounts alone.
- The Disse plan's PR 4 splits: Task 11 lands before this plan's PR 3, and Task 12 after it.
- The Disse plan's summary versions shift by one if this plan's PR 2 lands between its PR 2 and PR 3 (C10).
- The delay trees' Task 6 adds `Delays` to `Checkpoint` if it lands after this plan's PR 2.
