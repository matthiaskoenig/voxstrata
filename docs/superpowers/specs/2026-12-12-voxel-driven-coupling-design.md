# The voxel engine's driven coupling of transport and cells: design

Date: 2026-12-12. On 2026-12-12 the user chose the driven coupling (DRIVEN below) as the voxel
engine's one coupling of transport and cells, replacing Strang splitting. The lobule mapping sets
a short transport step of about 2 s for now. A second-order transport is a separate, later
project. Items marked **(call)** are Claude's calls, each with its reason, made for the user and
open to correction.

Inputs: the lobule track's Task 12 report
(`.superpowers/sdd/2026-12-10-voxel-lobule/task-12-report.md` in the lobule worktree) and the
coupling spike (`coupling-spike-report.md` beside it, code on the local branch
`spike/voxel-coupling`, commit `c5f4dcb4`, never merged). The spike's numbers below come from
CPU runs on hu-gpu.

**Read "Changes after the design (2026-12-12)" first.** It records the rulings and the later
designs that changed this one, and names the items of the body each change supersedes. Where the
body and that section disagree, that section holds. The plan is
`docs/superpowers/plans/2026-12-12-voxel-driven-coupling.md`.

## Changes after the design (2026-12-12)

Sources: the builder check of 402dabfb and the rulings after it (the lobule track's ledger,
`.superpowers/sdd/2026-12-10-voxel-lobule/progress.md` in the lobule worktree); the batched
transport's design and plan and their ledger, rulings B-a to B-v
(`/datam2/worktrees/slidesim-batched`); the space of Disse's design and plan with D0 and rulings
D-a to D-j (`/datam2/worktrees/slidesim-disse`); the delay trees' design and their PR 1 (#94,
`crate::trees` on main) with its ledger notes; the user's answers to this design's open
questions; the measured baselines in `/datam2/workspaces/slidesim-liver-scale/cell-run-100um.md`.

### C1. No short transport step on the lobule; the splitting fix of the Disse design

**Change.** The lobule mapping keeps the finite elements' `time.dt` (10 s). DRIVEN adds no
`time.dt` difference to `LobuleMapping`, and `lobule_voxel_study` is unchanged by this project.
The time-step error that a 2 s step hid is the Lie splitting of the blood's diffusion from the
sweep, not the first-order transport. The Disse design fixes it by rebalanced splitting (Speth
et al. 2013) and cuts the blood's diffusion to the deficit the upwind sweep leaves (rule
`deficit`, D-d). Both land on the CPU (the Disse plan's PR 2) before DRIVEN's CPU pass loop.

**Reason.** The user ruled "no short-dt workaround, fix the splitting" (the Disse design's
decided 4). D0 measured DRIVEN with rebalanced splitting and the deficit on the 2D SPT lobule at
10 um: cells P 1 469.7 (+2.70 %), blood P 181.7 (+3.95 %), P out 124 240 (-0.28 %), cells S
-0.26 %, cells T -0.21 % against the finite elements at refinement 1, at `time.dt` 10 s. The same
totals at `time.dt` 0.5 s agree to 0.007 %. D0 also ran DRIVEN at 1.7 passes per split step at
`time.dt` 10 s.

**Supersedes:**
- the header's "The lobule mapping sets a short transport step of about 2 s for now";
- Goal 6's "at the mapping's `time.dt` of 2 s" (the goal now holds at 10 s);
- Approaches: "Its remaining error is the transport's `time.dt`, which a short step ... takes
  away";
- the section "The lobule mapping's step" as a whole (no `SetupDifference` for `time.dt`);
- "Docs to change": the lobule method doc's `time.dt` item;
- "Tests: determinism", split independence: it now runs at `time.dt` 10 s, with split steps of
  120 (cut to 60 by the outputs), 20 and 10 s, cells P within 1 % of each other;
- "Acceptance numbers", the lobule table and its "against the spike" line. The lobule's gates are
  the Disse design's D-e, at the mapped study's `time.dt` 10 s and split step 120 s, rule
  `deficit`: cells P within 4 %, blood P within 6 %, P out within 2 %, cells S and T within
  0.5 % of the finite elements at refinement 1; and cells P at `time.dt` 10 s within 0.5 % of
  0.5 s. The implementation lands within 1 % of D0's DRIVEN numbers above on each quantity. Passes
  at most 2.0 per split step on average.

### C2. DRIVEN's time mean and checkpoint under rebalanced splitting

**Change.** A batch's step becomes: the shift \(+h c\) of the diffusing lanes; the sweep with
DRIVEN's terms; DRIVEN's booking; the shift \(-h c\) and the first half update of \(c\); the
diffusion and the second half update. **(call)** DRIVEN books the carried amount and the time
integral from the sweep's value \(v\) of the shifted step, before the \(-h c\) shift. The end
value \(m_1\) is the field after the step's diffusion, as before. The checkpoint of a linked
batch holds the rebalancing constant \(c\) of its diffusing lanes, and a restore brings it back.

**Reason.** The sink acts on \(v\) inside the sweep, so the identity
\(\bar m = (f h - \tilde E)/(K h)\) holds only when both are booked from \(v\). D0 ran DRIVEN this
way. \(c\) changes in every step, so a pass restored without it would start from the pass
before's constant, and a repeated pass would not give the first pass's bits.

**Supersedes:** "The time mean" in "The terms in the transport" (now: the sweep's value of the
shifted step); "Checkpointing", "The fields at \(t_0\)" (adds \(c\)); the memory table (adds 4
bytes in single, 8 in double, per linked lane in the diffusion set, for \(c\)'s checkpoint).

### C3. The space of Disse moves the links' target

**Change.** In a study with `disse` (the Disse plan's PR 3, after DRIVEN's CPU pass loop), a link
of a blood field acts on the field's Disse, not its blood:
- link storage \(S_l = a_l \delta \theta H\);
- \(K\) and \(f\) act on the Disse value \(w'\), folded with the exchange into the blood's sink
  \(\alpha\) and source \(\beta\) by the Disse's pre-pass;
- the carried amount and the time integral come from \(w'\);
- \(m_1 = w(t_1)\) (the Disse does not diffuse);
- the drive the cells see is the path times the unbound fraction \(f_u\);
- the remainder goes into the Disse's amount;
- the checkpoint gains the Disse's amounts.

The secant, its guard, release-only links, the constants and the passes are unchanged. Bile links
are untouched. A study without `disse` is DRIVEN as designed here.

**Reason.** The Disse design's goal 4 and its table "The cells: what changes in DRIVEN". DRIVEN
builds the blood's form; the Disse plan's Tasks 5, 6 and 12 move it.

**Supersedes:** nothing here; it extends the terms, the drive and the remainder for studies with
`disse`. This project builds none of it.

### C4. DRIVEN sits on the batched transport

**Change.** DRIVEN is built on the batched transport's interfaces, as built (rulings B-a to B-v):
- **The update.** The CPU's single update point is `sweep::update` (batched Task 4). It gains the
  terms as a compile-time variant (`TERMS`): with the terms off it is the batched expression to
  the operation. The device's `wavefront` takes the same variant through NVRTC.
- **The terms' arrays.** `sink` and `source` are `[slot][K]` rows of the linked batch (on the CPU
  `[cell][K]` over the tissue cells, which come first in a `PhasePlan`). They are float in single
  and double in double, and null until DRIVEN (batched Task 8 reserved them).
- **The per-(voxel, link) arrays** (carried amount, time integral, checkpoint, slope, history)
  take the same `[slot][K]` layout. The cells read a voxel's L lanes in one thread, as the batched
  design keeps them.
- **The booking.** `book_terms` sits in the step's booking stage, after the sweep's values are
  final and before the diffusion: once per step, after a partitioned sweep's passes settle.
- **Checkpoint and restore** work on a batch, `Lanes` and all. A linked batch (coupling class
  `Cells`) is what a pass repeats. Free batches step from stop to stop and are never repeated.
- **The diffusion** is fixed red-black sweeps or one V-cycle (batched Task 11): no reductions, no
  iteration counts that a repeated pass could change.
- **The CPU's lanes** loop in chunks of 8 per operator read (B-q). The cells keep a thread per
  tissue voxel.

**Reason.** The ruling of 2026-12-12: the batched one-pass transport first, DRIVEN on top of it,
because DRIVEN's per-value sink fits the batched layout.

**Supersedes:**
- "The terms in the transport": `new_value_fixed`, `Sweep::book` and "the cells' compact order"
  are now the batched names and layout;
- the Constraints' "64 bytes per voxel": ruling B-a's per-phase rule
  \(40 + 16F + s_m F_D\) bytes per voxel; the cells' budget stays apart, as below.

### C5. The CPU and the device: the cells within 1e-10, pass counts equal

**Change (ruling of the builder check).** In double the CPU and a CUDA device agree:
- **the transport** with given terms (no cells): bit for bit, as every transport today;
- **the cells' states, the fields and every total** with the cells: within 1e-10, the cells'
  rule of today (`docs/methods/voxel/cells.md`);
- **the counts** `passes`, `unconverged`, `guarded` and `clamped`: equal on the fixed test cases.
  These are the SPT model on set 10 beads at 1000 um, the bile study on set 10 trees at 1000 um,
  and the 2D lobule at 10 um over 300 s.

No shared `exp`/`pow` project.

**Reason.** Today's cells already differ in the last bits (the model's `exp` and `pow` on the
card). A code generation project would buy nothing for correctness.

**Cost.** A future case where a pass decision flips needs a tolerance test of its own.

**Supersedes:** Goal 4's "CPU and CUDA in double give the same bits, pass counts included" for
everything the cells touch; "Tests: determinism", first item, which now states the rule above.
The CPU on 1 and 8 threads still gives the same bits, and so do a restored pass and the first.

### C6. One device; the CPU's partitioned sweep is the reference

**Change (ruling of the builder check).** DRIVEN runs on one CUDA device. The partitioned sweep
gets the terms on the CPU: `Transport::on_parts` in double and `partition::emulate` in single,
with the booking once per step after the passes settle. The device's multi-card DRIVEN waits for
the scale track's multi-GPU PRs. They add the terms' exchange.

**Reason.** Main has no device partitioned sweep.

**Supersedes:**
- Goal 4's "one card against several";
- "The terms in the transport", "The partitioned sweep (... several blocks or cards)", for the
  device;
- "Reductions", "Across cards";
- "Tests: determinism", "one card = 2, 3 and 5 cards and blocks": on the CPU's parts and the
  emulation only.

### C7. The delay trees replace the chain; the trees' checkpoint

**Change.** The user's order is the batched transport, then the delay trees, then DRIVEN.
DRIVEN's device work comes after the delay trees' PR 2, which removes the nodes as cells, the
chain kernels (`wavefront_chain`, `wavefront_table`, `wavefront_walked`) and `tree_wavefronts`.
So the device never carries the terms through them. On the CPU the terms enter through `update`,
whatever the order. The test "chain = trees apart" holds on the CPU for as long as the chain
exists, and goes with it.

The trees' state at \(t_0\) is the delays' content, their counters and books, their clock and
the rings' head. The rings' slots need no copy: the delays' window keeps every slot a restored
pass reads. **(call)** DRIVEN gives `trees::Delays` a real checkpoint and restore
(`Delays::checkpoint`, `Delays::restore`), replacing `Delays::rewind_for_tests`. A linked batch
on delays checkpoints them with its fields. On the device it does the same with the device's
delays.

**Reason.** The delay trees design ("The delay trees before DRIVEN", "DRIVEN's passes") and its
PR 1's notes: the content checkpoint and `rewind_for_tests` were left for DRIVEN.

**Supersedes:**
- "Checkpointing", "the nodes' values" (the trees' state instead, once on delays);
- "The terms in the transport", "The chain" and "The trees apart" (tissue cells alone carry
  terms on the device);
- "Tests: determinism", "Chain = trees apart" (CPU only, until the chain goes).

### C8. Memory: 80 GB cards for cell runs at 100 um, no host checkpoint

**Change (user, open question 1).** Cell runs at 100 um run on hu-hpc's 80 GB cards (A100 or
H100) through Slurm. The field checkpoint stays on the device; the host checkpoint is not built.
The cells' budget in single is 30 bytes per tissue voxel, plus 34 per linked species that keeps
a secant, plus 28 per release-only link, plus 4 per linked lane in the diffusion set (C2).

Measured today (A100 job 1702118 and L40S job 1702125, aa99423a), with what DRIVEN adds:

| run, set 10 at 100 um, single | today, held | DRIVEN, expected | 80 GB card |
| --- | --- | --- | --- |
| gadoxetate cells, blood only | 87.6 B/voxel, 17.5 GB | +34: 121.6 B/voxel, 24.3 GB | 29 % |
| gadoxetate with bile | 151.9 B/voxel, 30.4 GB | +34 +28: 213.9 B/voxel, 42.8 GB | 50 % |

At 100 um the deficit rule drops the blood's diffusion, so no lane carries \(c\) there. An RTX
4090 is refused by the early check, which names the bytes and the card.

**Reason.** The user's ruling on open question 1.

**Supersedes:**
- "The budget (call)", its last paragraph ("Set 10 at 100 um ... 88 % of an RTX 4090 ... only
  with the host checkpoint");
- "Further cuts", the host checkpoint (not built; the other two cuts stay measured options);
- open question 1;
- "Acceptance numbers", "The device", the card: an A100 or H100 80 GB on hu-hpc.

### C9. Speed: up to 1.7x, retuned shipped studies

**Change (user and controller, open question 2).** DRIVEN may cost up to 1.7 times today's run
time on the device's cell studies. The baselines are main's runs of the same job on the same card
type: today 253.5 s for `vessels_10_ged_trees_cells` (A100: transport 200.5 s, cells 5.2 s) and
1 947 s for the bile study (L40S: transport 1 709 s, cells 22.4 s). The shipped studies may move
their `cells.split_step` and `time.dt` to whatever minimises the run time while staying accurate.
That means the compared totals within 1e-3 of the same study at a split step of 0.5 s. The
numbers in `docs/usage.md` are measured again.

**Reason.** The coupling is a correctness fix, and the speed programme recovers its cost.

**Supersedes:** "Acceptance numbers", "The device": its 1.5x gate and the 138 s and 151 s
baselines; open question 2. A run over 1.7x is reported with its split step's sweep (0.5, 1, 2.5
and 5 s) before any shipped study changes.

### C10. The order of the work, and smaller calls

- **(call) The order is the plan's.** "Left to the builder" lists seven steps; the Disse plan
  names them "DRIVEN step 1" to "DRIVEN step 7". The plan maps each to its tasks. Step 5 (the
  partitioned sweep) is the CPU's and comes before step 4 (the device), because the device's
  single precision takes the emulation as its reference.
- **(call) The summary's version.** DRIVEN's PR that changes `VoxelCellsSummary` takes the next
  `voxel-summary/<n>` after main's at its rebase. That is expected to be `/5`, after the batched
  `/3` and the Disse plan's `/4`. The Disse plan's PR 3 then takes the one after.
- **(call) The per-link records.** `release_only` and `clamped_amount` live on
  `VoxelCellLink`. The counts go in a `driven` record of `VoxelCellsSummary`.
- **(call) A release-only link's source is \(f = \max(E, 0)/h\).** An uptake by such a link
  (none in the shipped models) goes to the remainder, so \(f \ge 0\) always holds and the update
  stays positive.
- **(call) One commit on both.** The CPU does the device's commit integration and keeps no
  checkpoint of the cells, so the two run one sequence of operations.
- **(call) The test model** of the finite elements' reproduction lives in `testdata/models`
  beside the other test models, not under `crates/simulation/tests`.
- **The lobule acceptance** holds for the CPU in double and for the mapped study in single on a
  CUDA device on hu-gpu (ruling of the builder check: users run the mapped study on the device).
- **Machines.** Tests on hu-gpu through the remote check; benchmarks and long runs on hu-hpc
  through Slurm. Implementers never push.

## Intent

The voxel engine has to give the finite elements' answer where both run. Task 12 found that it
does not on the 2D SPT lobule. Both engines converge in space, but to different answers. At
1800 s, P in the cells is 23 941 on voxels against 1 431 on the finite elements (mM um^2, x16.7).
The cause is Strang splitting. In the split step the cells see the voxel's blood as the first
half transport left it, with the blood frozen against the flow. SPT's fast export (PEX) then
fills the voxel's blood to the cells' level, and that P stays there until the next half
transport washes it out. So the cells keep P they would have exported. The error is first order
in the split step. With the split step: cells P 23 941 at 60 s, 8 372 at 20 s, 1 818 at 2 s and
1 613 at 1 s. Richardson extrapolation to 0 gives 1 408. The finite elements avoid the problem
with their driven coupling (`docs/methods/cells.md`, "Driven coupling"). There the cells'
exchange is an implicit sink and an explicit source inside the transport, iterated to a fixed
point per split step.

The spike ported that coupling to voxels, with voxel = element. At a split step of 60 s it
gives cells P 1 254 at `time.dt` 10 s and 1 446 at `time.dt` 1 s. At `time.dt` 1 s the result
is the same at split steps of 60, 20 and 2 s (1 446, 1 450, 1 455), and it is within 1 to 2 %
of the finite elements. That costs 1.7 passes per split step. What remains is the transport's
first-order step `time.dt`. Strang's splitting error used to hide it.

## Goals

1. **One coupling, DRIVEN, on the CPU and on CUDA devices.** It runs per split step, voxel =
   element, as `docs/methods/cells.md` describes for the finite elements. Strang splitting goes.
2. **The split step stops mattering.** At a fixed `time.dt`, changing the split step changes the
   compared totals by less than 1 %.
3. **Exact balances, as today.** On the CPU and on a device in double, every field's balance
   closes to the rounding of double. In single, the fixed-point balance closes exactly. Each
   conservation law of the cells closes per voxel and split step.
4. **The same bits everywhere.** CPU and CUDA in double give the same bits, pass counts
   included. So do any number of threads, the chain and the trees apart, and one card against
   several.
5. **Within the device budget stated below**, with the cuts listed there.
6. **The lobule agrees with the finite elements** at the mapping's `time.dt` of 2 s (acceptance
   numbers below).
7. **The finite elements' secant guard fixed**, reproduced first.

## Non-goals

- A second-order transport (BDF2 or Crank-Nicolson sweep): the later project the user named.
- New physics, phases or cell models.
- A driven coupling of fields the cells do not link. Those step from stop to stop as today.
- Changes to the finite elements' coupling beyond the secant guard and its test.
- Comparisons with the finite elements as gates of other projects. The acceptance numbers here
  gate this project only.

## Anti-goals

- **A Strang path kept beside DRIVEN**, behind a flag or a setting. The repo takes no backwards
  compatibility (see Constraints).
- **FLUSH in any form** (measured below and rejected).
- **A coupling whose balance closes only "to tolerance"** where today's closes exactly.
- **A setting in the study for the driven constants.** As in the finite elements, they are
  internal, with a hidden setter for tests and benchmarks.
- **Float atomics or reductions whose order depends on the threads**, in the sink and source
  terms or the pass decisions.

## Constraints

Quoted from the repo:

- **CPU and CUDA bit for bit in double; single closes by fixed point.** `docs/methods/voxel/transport.md`,
  "Precision, balance and determinism":
  - "In double the concentrations, the amounts, the boundaries' inflows and outflows and the
    continuity amount equal the CPU's to the bit".
  - "In single the step computes in `float` alone, and each cell keeps its amount \(A_c\) as an
    `i64` of the unit \(2^{-e}\) mM um^3".
  - The cells (`docs/methods/voxel/cells.md`): "each field's amount is written back as
    \(\text{rint}(2^{e_l} A_l')\) in its transport's fixed point and the exchange booked in its
    units, so each transport's balance in fixed point stays exactly 0 with the cells".
  - The CPU's `couple` is "the reference of the device's operations", repeated "operation for
    operation".
- **No float atomics.** `docs/superpowers/specs/2026-12-10-voxel-scale-design.md`,
  Constraints: "plain CUDA C kernels via NVRTC with `--fmad=false`, no cuBLAS, CUB, Thrust,
  NCCL or MPI in `crates/voxel`; no float atomics; determinism across cards and blocks; double
  equals the CPU reference bit for bit". The same rule appears in
  `docs/superpowers/specs/2026-12-05-voxel-speed-design.md`: "No float atomics, fixed-order
  reductions, `--fmad=false` stay". Integer atomics on `i64` slots are in use and allowed: the
  sweep's `take_from` and `book_warp`, and the cells' exchange slots.
- **64 bytes per voxel; the cells' own budget.**
  - `docs/superpowers/specs/2026-12-06-voxel-multi-gpu-design.md`, goal 3: "At most 64 bytes
    per voxel on the device in single precision, in every phase ... the cells of scale-up B come
    on top of the 64".
  - `docs/usage.md`: "The cells of the gadoxetate model and the observation take their own
    budget of at most 30 bytes per voxel beside these (four stored states and the step in
    `float` per voxel of tissue)", measured at 20.0 and 18.9 bytes per voxel on set 10 at
    100 um.
  - `docs/superpowers/specs/2026-12-10-voxel-scale-design.md`: "The 64 B gate stays for
    blood-only runs; bile runs get a measured budget of their own".
- **No backwards compatibility.** `docs/superpowers/specs/2026-12-10-voxel-scale-design.md`:
  "No backwards compatibility: contracts move, every consumer moves". Strang is replaced, not
  kept, and summaries, schemas, tests and docs move with it.
- **Plain English, never the em dash, never any agent attribution**, in code, docs and commits.
- **Machines.** All tests run on hu-gpu, through the remote check of a worktree, never on the
  loaded workstation. Long runs and benchmarks run on hu-hpc GPUs through Slurm
  (`scripts/slurm`, work in `/lustre/biologie/<user>`, never the login node, never `/home`).
  On hu-gpu use one free card per run, with `nice` and `taskset`.

## Approaches

All runs on the 2D SPT lobule at 10 um, 1800 s, outputs every 60 s, 4 threads on the CPU. The
reference is the finite elements at refinement 1 and a split step of 120 s: cells P 1 431,
blood P 174.8, P out at the central veins 124 586, cells S 955 299, cells T 116 987.

| approach | split / dt (s) | cells P | blood P | P out | run | balance |
| --- | --- | --- | --- | --- | --- | --- |
| Strang (today) | 60 / 10 | 23 941 | 20.9 | 94 956 | 2.4 s | exact |
| Short Strang steps | 2 / 1 | 1 818 | 207.3 | 121 402 | 15.0 s | exact |
| Short Strang steps | 1 / 0.5 (Task 12) | 1 613 | 197.3 | 122 300 | 43 s | exact |
| **DRIVEN** | 60 / 10 | 1 254 | 142.5 | 120 273 | 3.7 s | exact |
| **DRIVEN** | 60 / 2 | 1 411 | 171.9 | 121 159 | 10.4 s | exact |
| **DRIVEN** | 60 / 1 | 1 446 | 177.6 | 121 912 | 17.0 s | exact |
| FLUSH (symmetric) | 60 / 10 | 516 | 21.2 | 121 323 | 2.5 s | off by 17 % |
| FLUSH (one-sided) | 60 / 10 | 515 | 21.2 | 117 505 | 3.0 s | exact |

- **Short Strang steps.** These keep today's code, but the error is first order. 1 s split
  steps (43 s) still leave cells P 13 % high, and the blood is never seen during an exchange.
  At the GPU studies' scale, a split step of 1 s or less means 5 to 10 times more cell
  integrations and half transport steps.
- **FLUSH.** This keeps one pass, but in the cell step the voxel's blood relaxes back to its
  start value at the throughflow rate. The symmetric form fails because an uptake borrows blood
  the voxel never had: amounts written back come out below 0, and the balance breaks by 17 %.
  The one-sided form (flush an excess only) conserves mass, but the cells then export against
  blood that a whole split step of exchange-free transport has washed out. P is lost too fast
  (515 against 1 431), S's uptake stays Strang's, and the error is still first order with the
  opposite sign.
- **DRIVEN (picked by the user).** It removes the splitting error rather than trading it for
  another. The balance stays exact. It costs 1.5 x Strang at the same `time.dt` on the lobule,
  at 1.1 to 1.8 passes per split step. Its remaining error is the transport's `time.dt`, which a
  short step (2 s: cells P -1.4 %) or the later second-order transport takes away.

On the gadoxetate bile study (`testdata/studies/voxels/vessels_10_ged_trees_bile.study.json`,
CPU, 500 um, 600 s):
- Strang at the study's 5 s against 0.5 s moves the compared totals by 0.1 to 0.6 %, and the
  periportal cells' mean by 3.3 %.
- DRIVEN at 5 s is within 3e-4 of DRIVEN at 0.5 s.
- DRIVEN at 5 s cost 3.3 x Strang's run time, because every split step took 3 passes on the
  bile link (see "The bile link").

## Design

### Terms

- **Voxel, element.** The coupling works per tissue voxel. Bead voxels, voxels without tissue
  and vessel nodes hold no cells and take no terms.
- **Link** `l`: a linked species and its field, with phase storage \(S_l\) in the voxel
  (\(\phi\theta H\) for the blood, \(\beta\theta H\) for the bile).
- **Pass**: one transport of every linked field over the split step, then one advance of the
  cells along the drives.
- **Exchange** \(E_l\): the amount the cells gave field `l` over the split step (mM um^3,
  negative for an uptake).
- **Carried** \(\tilde E_l\): the amount the transport's terms gave the field.

### The split steps

The split steps keep to the multiples of `cells.split_step` from time 0, and an output time
ends one early, as today. The transport takes whole steps of `time.dt` within a split step.

**(call)** `cells.split_step` must be a whole multiple of `time.dt`. The check in
`check_voxel_cells` changes from "even multiple" to "whole multiple". Reason: there are no half
steps any more, and equal steps keep one step length per CUDA graph and per fixed-point scale.

### The per-split-step algorithm

The split step runs from \(t_0\) to \(t_1\), with \(h = t_1 - t_0\). It is the finite elements'
`try_step` (`crates/simulation/src/coupled/driven.rs`), on voxels:

1. **Checkpoint** the linked fields and the cells (see Checkpointing).
2. **Pass** \(p = 1, 2, \dots\). From pass 2 on, restore the checkpoint first. Then:
   1. **Terms.** Per tissue voxel and link, set the sink \(K = \kappa S_l\) (um^3/s) and the
      source \(f\) (mM um^3/s). They are those of the pass before, or of the split step before
      in pass 1, and 0 at time 0. Clear the pass accumulators.
   2. **Transport.** Every linked field steps from \(t_0\) to \(t_1\) in its `time.dt` steps,
      with the terms inside the implicit sweep (see "The terms in the transport"). Each step
      books per tissue voxel the carried amount \(h_s (f - K u')\) and the time integral
      \(h_s u'\) of the sweep's new value \(u'\).
   3. **Drive.** Per voxel and link, form the time mean \(\bar m = \sum h_s u' / h\) and the end
      value \(m_1 = u(t_1)\) (after the step's diffusion). The path is the finite elements'
      `drive`: from \(2\bar m - m_1\) to \(m_1\), or from 0 to \(2\bar m\) where that start
      would be below 0. Clamp a time mean below 0 at 0 and count it (`clamped_drives`).
   4. **Cells.** Every tissue voxel's cell model advances from \(t_0\) to \(t_1\) from the
      checkpointed states, with each linked species driven along its path (see "The model
      rewrite"). This gives \(E_l = H\, y_{E_l}(t_1)\). The pass does not keep the cells' end
      states (see Checkpointing).
   5. **Test and coefficients.** In the same thread, per voxel and link:
      - `given` \(= (f - \kappa S_l \bar c) h\), with \(\bar c\) the path's mean (equal to
        \(\bar m\) unless the start was clamped).
      - The distance \(|E - \text{given}| / (\text{ACCEPT\_TOL} \max(|E|, G) + a)\), with
        \(G = m_1 S_l\) and \(a\) the cells' absolute tolerance as an amount of the voxel.
      - The remainder's safety ratio \((\tilde E - E)/(G + a)\).
      - The next pass's \(\kappa, f\) from the secant or the chord (see "The secant").
      The pass's largest distance and largest ratio are reduced over all voxels, links and
      cards (see "Reductions").
3. **Accept** at the first pass at the fixed point (largest distance \(\le 1\)), or after
   `MAX_PASSES` (3) passes where the remainder is safe (largest ratio \(\le 1\)). Otherwise
   keep passing up to `SAFE_PASSES` (20) for a safe remainder (`guarded`). A pass at its fixed
   point ends the passes whatever its remainder. A step accepted without the fixed point counts
   in `unconverged`.
4. **Commit** (see Checkpointing): give back the exact remainder, and write the cells' states
   at \(t_1\).

`ACCEPT_TOL` 1e-3, `MAX_PASSES` 3 and `SAFE_PASSES` 20 are the finite elements' constants.
**(call)** Keep them. Reason: the spike measured 3 passes as accurate as 8 on the lobule (to 4
digits at 1800 s), and 1 pass as wrong in the first minutes (blood P 2 865 against 88 at 60 s).

### The terms in the transport

The update of a tissue cell in the sweep becomes, in double:

\[
u' = u + \frac{h\,(\text{adv} + f - (q_{\text{out}} + K)\,u)}{S + h\,(q_{\text{out}} + K)}
\]

and in single in fixed point (`new_value_fixed` in `crates/voxel/kernels/sweep.cu`):

\[
u' = u + \frac{h\,(\text{adv} + f - (q_{\text{out}} + K)\,u) + r}{S + h\,(q_{\text{out}} + K)},
\]

with the floor at 0 as today. In both, `K` and `f` add to the cell's own `q_out` and `adv`
only. The outflows downwind, the boundary faces and the continuity still read \(u'\) with the
plan's flows, so the terms change no other cell's sums. The update stays the implicit backward
Euler solution of the cell, and the terms cannot drive it below 0 (\(f \ge 0\), \(K \ge 0\)).

**The amounts.** The terms move \(h(f - K u')\) per step into or out of the cell.
- On the CPU and in double on a device this is a double, summed per voxel in the step's order.
- In single it is \(\text{rint}(k\, h (f - K u'))\) units (\(k = 2^e\)). These units are added
  to the cell's own `i64` amount, with an integer atomic because downwind cells subtract from
  it concurrently. The same units go to the voxel's `i64` carried accumulator and to the
  exchange slots of the balance (`book_warp` and its per-step fold, as the cells book today).

So the transport's fixed-point balance closes exactly with the terms, and the carried amount is
exactly what the field got.

**When to book.** **(call)** Book the carried amount and the time integral once per transport
step, in the step's booking stage, after the sweep's values are final. Do not book where the new
value is computed. Reason: a partitioned sweep repeats passes over cells whose upstream values
across a cut were guessed. Booking in the update would count those repeats. Booking at the step's
end counts each step once, and the one-card and many-card results stay equal. The CPU's whole
sweep books the same way (`Sweep::book`), so the CPU stays the device's reference.

**Where.** The terms are per tissue cell, indexed by the cells' compact order of the tissue
voxels, which the fields of the blood phase already share (and the bile's slots for the bile
phase).
- **The chain**: the tissue cells of the wavefronts read `K` and `f`.
- **The trees apart**: only the tissue fronts read them. The inflow and draining fronts are
  nodes and take none. The chain and the trees apart give the same bits.
- **The partitioned sweep** (`transport/parts.rs`, several blocks or cards): each part reads
  the terms of its own tissue cells in every pass of the step. Booking happens once, after the
  passes settle.
- **The diffusion** after the sweep takes no terms.

**The time mean** is taken from the sweep's value \(u'\), before the step's diffusion, because
the sink acts on that value. With \(K > 0\) this makes \(\bar m = (f h - \tilde E)/(K h)\)
exactly, the finite elements' identity. The end value \(m_1\) is the field after the step's
diffusion. **(call)** Reason: this matches the transport's own booking and the finite elements'
form. The spike used it and closed every balance.

### The drive and the exchange

\(E_l\) is the amount the cells gave field `l` along the path. The path is linear in time and
built from the transport's own time mean. So for an uptake linear in the blood, the cells'
exchange at the fixed point is what the transport carried, as in the finite elements.

### The secant, with its guard

Port the finite elements' `coefficients`. Per voxel and link, the slope \(b\) is kept from pass
to pass and from split step to split step.
- **Secant.** Take it through this pass and the one before where their means differ by more
  than 1e-3 of them and \(b > 0\).
- **Relaxation.** With \(b\) and \(a = E + b\bar c \ge 0\): \(\kappa = b/(h S)\) and
  \(f = a/h\).
- **Chord.** Otherwise: \(\kappa = -E/(h S \bar c)\) for an uptake, \(f = E/h\) for a release,
  nothing within the floor.

**The guard (new, in both engines).**
- A secant is taken only where the blood holds more than the cells resolve:
  \(\max(|\bar c|, |\bar c_0|)\, S > a\).
- A coefficient that is not finite is never taken: the chord replaces it.

The spike needed both. On the bile study, the export into the bile does not depend on the
bile. Between passes \(E\) changed through the blood side while the bile's mean moved by
1e-10 mM. The secant then gave a slope near the largest double, `slope = b/h` overflowed at
\(h = 0.5\) s, and the bile's diffusion went to NaN.

**The secant history in one value.** The secant needs the pass before's \((\bar c_0, E_0)\). The
coefficients of the pass already pass through that point:
- the relaxation's line \(E = a - b\bar c\);
- the chord of an uptake, \(E = -\kappa S h \bar c\);
- the chord of a release, \(E = f h\).

So \(E_0 = (f - \kappa S \bar c_0) h\), and the history keeps \(\bar c_0\) alone. The one
exception is the branch within the floor, where \(E_0\) is 0 to within \(a\). **(call)** Reason:
this saves 4 bytes per voxel and link on the device, and gives the same coefficients to within
the floor. The CPU does the same, so the bits agree.

### The bile link: release-only links

On the bile study, every split step at 5 s took 3 passes. At 500 um, 69 of 120 split steps
ended without the fixed point, all on the bile link in the first 345 s. The per-link secant
reads the bile export's change through the blood side as a slope in the bile, and builds a
relaxation towards a bile value the export does not have.

**(call)** A link whose exchange does not depend on its own field is driven by the release
alone: \(\kappa = 0\), \(f = E/h\), never a slope. It is found once, at load:
- after the rewrite, where the rate of its exchange state \(E_l\) does not read the linked
  state \(y_l\);
- taken from the Jacobian pattern sbmlsim-core gives the rewritten model
  (`description.jacobian.pattern()`), so assignment rules count;
- logged with the model's description.

The SPT links read their own field, so they keep the secant. Gadoxetate's blood link (OATP
uptake, MRP3 efflux) reads `ged_ext`, so it keeps the secant. Gadoxetate's bile link (MRP2,
irreversible) reads only `ged`, so it is release-only.

Reasons:
- **Exact.** A release that does not depend on the field is reproduced exactly by `f`, so the
  bile link reaches its fixed point as soon as the blood link and the cells settle.
- **Cheap.** It is structural and free at run time.
- **Simpler than the alternative.** A joint secant over the links of a voxel (a small matrix
  per voxel) needs more memory and has no precedent in the finite elements.

Acceptance: at most 2.0 passes per split step on average for the bile study at 500 um and 5 s,
or the builder reports the measured number.

### The model rewrite

At load (`CellModel::load`), the IR of sbmlsim-core is rewritten before `generate_cuda_model`,
as the spike's `spike_model` does. Per link `l`:

- **The linked state stays a state.** Its rate becomes the point parameter `slope_l`, so Rodas3
  follows the linear path exactly from the start value the coupling sets. The units are amounts
  in the voxel's volume units: `slope_l` is \(S_l/H\) times the path's slope in mM/s times
  `time_unit_s`.
- **The accumulator** \(E_l\) is a new amount state of the linked species' compartment,
  appended after the model's states, with initial value 0. Its rate is the rate the linked
  state had: what the reactions gave it, times its conversion factor.
- The point parameters `slope_l` come after the study's parameters.
  `CellModel::parameter_ids` keeps naming the study's parameters only.

**(call)** Do not use sbmlsim-core's driven species (`sbmlsim_ir::driven::apply`). Reasons:
- They remove the linked species from the states, and the voxel engine's links, laws and stored
  states are built on the linked state.
- They make the model read the time, which the voxel loader refuses (the cells run from model
  time 0 each split step).

The rewrite needs neither, and is about 60 lines in the spike.

**Two consequences:**
- The model's states grow by one per link. This adds to Rodas3's working set and Jacobian
  pattern: SPT goes from 7 to 9 states. The kernel's constexpr tables (`cells.cu`'s `cell_for`)
  keep this in registers. The builder checks with `-Xptxas -v` that no cells kernel takes local
  memory, as is measured today for 1 to 3 links.
- The accumulators are stored states between passes only. They start each pass at 0, and are
  0 at every stop.

### The conservation laws: the remainder on the exchange state

sbmlsim-core finds the laws of the rewritten model:
- A linked state's rate is the single term `slope_l`, so it is in no law.
- Each \(E_l\) shares its terms with the cell states.

For SPT the law is `S + P + E_S_ext + E_P_ext` (today `S_ext + S + P + P_ext`).

**(call)** Each law is closed on its first exchange state: the \(E\) of the first link of the
blood phase, else of its first link, the same choice as today's closing link. After the
integration:
- species states below 0 go to 0, but not the accumulators, which are signed;
- each law's other states keep their values;
- the closing \(E\) takes the law's remainder, \(E_c = (T - \sum_{k \ne c} w_k y_k)/w_c\).

Reasons:
- The spike's first form scaled the law instead, as `couple` does for a law without a link. At
  a law total of 0 (cells start empty) with \(E < 0\), that zeroed every cell.
- Closing on \(E\) puts the integration's error where the field takes it back exactly, the
  role the closing link plays today.

A link's \(E\) that is in no law is booked as the link's own exchange, as today's links in no
law are.

**The bookkeeping stays the law's.** **(call)** Each link keeps its law in `CellModel::links`:
the law of its \(E\). Each law keeps its closing link: the link of its closing \(E\). So
`Balance::Law` and `amount.cells` are unchanged:
- `<id>.amount.cells` is \(H \sum_v \sum_{k \in j, k \notin E} (w_k/w_c) y_k\);
- `<id>.residual` counts the law's fields;
- `region.<r>.<id>.amount.cells` and `region.<r>.<id>.mean.cells` stay.

The accumulators are 0 at every stop, so the totals mean what they mean today. Reason: the spike
treated every link as lawless and lost `ged.amount.cells` and the regions' cell means. That was
the spike's bookkeeping, not the method's.

### The remainder, exactly

At acceptance, per voxel and link, the remainder \(R = E - \tilde E\) goes into the field at
\(t_1\):
- in double, \(A \leftarrow A + R\), \(u = A/S\);
- in single, \(\text{rint}(k R)\) units, booked into the exchange slots like the carried amount.

So the field gets exactly \(\tilde E + R = E\), and each law's total (fields plus cells) is
exact at every stop.

### The safety net: SAFE_PASSES, and a conservative clamp instead of halvings

A remainder could take more than the voxel holds (\(R < -G\)). Rules:
- **Ported:** `SAFE_PASSES`. Passes continue past `MAX_PASSES` until no voxel's remainder is
  unsafe, up to 20, and the count lands in `guarded`.
- **Not ported:** the repeat of the best safe pass, and the halvings.
- **Instead, a conservative clamp.** A remainder still unsafe after the safe passes takes what
  the voxel holds, \(R' = -G\). The cells give the rest, \(d = R' - R > 0\), back through their
  law: the closing \(E\) takes \(E + d\), and the law's cell states are scaled by
  \((s - w_c d/H)/s\), with \(s\) their sum.
  - The field and the cells then still close their law exactly.
  - The clamp counts in `clamped` (voxels, and the amount \(\sum d\)).
  - The run fails only where \(d\) exceeds what the law's cell states hold, which an uptake
    over one split step cannot reach, naming the voxel, the link and the time.

**(call)** Reasons, with the spike's numbers:
- Without `SAFE_PASSES`, the clamp bound in 8 voxel steps on the lobule at 60 s / 10 s
  (0.99 mM um^2 in all, 1e-7 of S's exchange), 253 at 20 s / 10 s (28.5), 86 at 2 s / 1 s
  (0.018), and 0 at `time.dt` 1 s. It never bound on the bile study.
- Halvings need a variable number of transport steps per split step, and a collective decision
  to go back on every card. On the device that means graphs of other step lengths and fixed-point
  scales of other `h`, and the multi-card exchange of a retry.
- The best-pass repeat needs 8 bytes more per voxel and link, for the best pass's
  coefficients.
- The clamp keeps every balance exact. Its error is that of one remainder, which the numbers
  show is small and rare.

If acceptance runs show `clamped` above 1e-5 of the exchange on any shipped study, the builder
reports it before going further.

### Checkpointing

**The fields at \(t_0\).**
- **In double:** the tissue cells' and the nodes' values (8 bytes per cell). The
  boundary faces' inflow and outflow totals and the continuity's totals, the diffusion's
  boundary sums included (the spike found these must come back too), and the transport's time
  and step count.
- **In single:** the cells' `i64` amounts (8 bytes per cell); the `i128` totals and the
  fixed-point slots, which are folded before \(t_0\); and the overflow word as it was.

**(call)** In single, checkpoint the amount alone and restore the value as the float nearest
\(A/(2^e S)\). Pass 1 takes its start value the same way: each split step canonicalises the
linked fields' values from their amounts at \(t_0\). Reasons:
- It saves 4 bytes per cell.
- A restored pass with unchanged coefficients is the first pass bit for bit, which the
  determinism test checks.
- In double the value is the state, and checkpointing it is exact.

**The cells at \(t_0\).** **(call)** No device checkpoint of the cells. The passes integrate
from the stored states without writing them. After acceptance, a commit integration along the
accepted pass's drives writes the states at \(t_1\) and gives back the remainder in the same
thread. Reasons:
- It saves 4 bytes per stored state per tissue voxel, plus 4 for the step `h`: 20 bytes for
  gadoxetate, 24 for SPT.
- The cells cost 4.6 to 5.0 s of a 138 to 151 s run on the device today, so one more
  integration per split step is cheap.
- The integration is deterministic, so the commit gives the accepted pass's bits.

The CPU may keep a checkpoint instead (memory is not its limit) as long as the bits are the
same, which the tests check.

### Reductions

The pass decisions reduce two non-negative doubles over all tissue voxels and links: the
largest distance and the largest safety ratio. There are also counts (unconverged, clamped,
clamped drives) and the clamp's amount.
- **The largest values** use an integer `atomicMax` on the bit patterns of non-negative
  doubles. That order is exact and independent of the threads. It is an integer atomic, not a
  float one.
- **Counts** are `u64` integer atomics.
- **The clamp's amount** sums per fixed brick, in the fixed tree of `crate::reduce`, as the
  cells' exchange of a link in no law does today.
- **Across cards**, the largest and the sums go through the exchange interface.
- **The CPU** reduces in the same fixed shapes.

### The device memory per tissue voxel and link

This is the spike's 60 to 76 bytes in single, cut. Every array is sized by the tissue voxels
(the cells' compact order), not by the grid's voxels.

| what | single | double | lifetime | where |
| --- | --- | --- | --- | --- |
| sink \(\kappa\) and source \(f\) | 8 | 16 | run | device |
| slope \(b\) | 2 (bf16) | 8 | run | device |
| field checkpoint (amount, or value in double) | 8 | 8 | split step | device |
| carried amount (`i64` units, or double) | 8 | 8 | pass | device |
| time integral \(\sum h u'\) | 4 | 8 | pass | device |
| secant history \(\bar c_0\) | 4 | 8 | split step | device |
| path, exchange \(E\), distance, ratio, given | 0 | 0 | thread | registers |
| cells' end states and their checkpoint | 0 | 0 | | recomputed (commit) |
| **sum per link** | **34** | **56** | | |

**Cuts against the spike.**
- **History.** Recompute \(E_0\) from the coefficients: -4 to -8.
- **Exchange.** Do not store \(E\); the commit recomputes it: -4 to -8.
- **Cells' checkpoint.** Recomputed by the commit integration: -4 per stored state, -4 for `h`.
- **The field's value in single.** Canonicalised from the amount: -4.
- **The slope in bf16.** \(b\) only moves the passes, not the accuracy, because the remainder is
  exact: -2. IEEE f16 cannot be used. Its largest value, 65 504, is below the slopes measured at
  500 um, about 1e8 um^3/s. Nothing else may be 16-bit:
  - \(\kappa\) and \(f\) set what the test compares at 1e-3, and bf16's 2^-8 is 4e-3;
  - the history's mean feeds a difference tested at 1e-3 relative;
  - the accumulators feed the exact remainder.

**Further cuts, if a run does not fit:**
- **One accumulator instead of two (-4).** Where \(K > 0\) the time mean follows from the
  carried amount, \(\bar m = (f h - \tilde E)/(K h)\). Where \(K = 0\) the carried amount follows
  from \(f\) and the step count. So one `i64` per link could hold whichever is not derivable.
  It costs a branch per step and loses accuracy where \(K h \ll S\); measure it before adopting.
- **The field checkpoint in page-locked host memory (-8).** Copy out at \(t_0\) behind the first
  pass, and copy back only for pass 2 and later. That is 1.6 GB each way per split step at
  2e8 tissue voxels, about 65 ms at 25 GB/s, against a pass of 20 transport steps of about
  0.1 s each.
- Release-only links do not need \(b\) or the history (-6): their \(\kappa\) is 0 and the
  secant is never taken.

**The budget (call).** The cells' budget becomes 30 bytes per voxel of tissue, plus 34 bytes per
linked species that keeps a secant, plus 28 per release-only link, in single.
- Gadoxetate with the blood alone: about 20 + 34 = 54 bytes per tissue voxel.
- The bile variant: about 22 + 34 + 28 = 84.
- SPT: about 24 + 68 = 92.
- The transport's 64 bytes per voxel is unchanged by the terms: they live in the cells' arrays.

Reason: the spike's cut is all that is exact. Everything further either costs passes, costs
PCIe time, or loses accuracy (the options above). Set 10 at 100 um with the blood-only cells
then needs about 57.8 + 54 + 0.2 bytes per voxel, 112 bytes or 22.4 GB at 2e8 voxels. That is
about 88 % of an RTX 4090's 25.3 GB, under the 10 % free rule only with the host checkpoint.
See the open questions.

### Contracts and schema

- **`check_voxel_cells`.** "even multiple of `time.dt`" becomes "whole multiple", with the
  message saying why.
- **`VoxelCellsSummary`** gains the driven coupling's record, the finite elements' names and
  types (`contracts::Passes`):
  - `passes {total, max}`;
  - `unconverged`, `guarded`, `clamped`;
  - `clamped_amount` (mM um^3, per link);
  - `clamped_drives`;
  - `release_only`: the links driven by the release alone.

  `split_steps` counts the split steps as today. The voxel summary's schema and its consumers
  move: the viewer's About panel, the provenance record, and the tests reading `summary.json`.
- **`VoxelCellLink.closes`** keeps its meaning: the link whose \(E\) closes its law. `laws`
  lists each law's states, the accumulators included (`E_<species>`), so the summary shows what
  is conserved.
- **The driven constants are internal (call).** `ACCEPT_TOL`, `MAX_PASSES` and `SAFE_PASSES`
  live in the shared module below, with a `#[doc(hidden)]` setter for tests and benchmarks
  (`voxel::set_driven_limits`, as `simulation::set_driven_limits`). They are not settings of a
  study, and not in the schema. Reason: the finite elements made this choice and gave it in
  `docs/methods/cells.md`. The constants are numerical, not physical.
- **No study key changes** besides the check. `cells.split_step` keeps its name and meaning.

### One implementation of the coupling's arithmetic

**(call)** `drive`, `coefficients` (with the guard), the distance and the safety ratio become
pure functions in one new, dependency-free crate (`crates/driven`). Both `simulation` and `voxel`
use it, and `cells.cu` repeats it operation for operation, as it repeats `couple` today. Reason:
- The guard bug exists because the logic was written once and is about to be written twice.
- `cells` and `simulation` pull in PETSc, which `voxel` must stay free of.

### The lobule mapping's step

`lobule_voxel_study` sets the voxel study's `time.dt` to the largest step of at most 2 s that
divides `cells.split_step` (120 s gives 2 s), keeping the output times. It lists the difference
as a `SetupDifference`:

- `key`: `time.dt`
- `fem`: the study's step, for example "10 s"
- `voxel`: for example "2 s"
- `why`: "the voxel engine's transport is first-order backward Euler in time; with the cells'
  exchange inside it, its step sets the blood the cells see (on the SPT lobule at 10 um, cells P
  1254 at 10 s, 1411 at 2 s, against the finite elements' 1431)".

The difference comes after `mesh` and before `cells.solver` in `LobuleMapping::differences`.
**(call)** The rule "largest divisor of the split step at most 2 s" keeps the whole-multiple
check true and the step near the user's 2 s.

### The finite elements' secant guard: reproduce, then fix

`coefficients` in `crates/simulation/src/coupled/driven.rs` takes a secant from any two passes
whose means differ by 1e-3 relative, however small the means are. It takes any finite \(b\), so
`slope = b / h` can overflow, and \(\kappa = b/(h v)\) can be any size.

The builder reproduces it first, end to end, as a user would meet it:
- A 2D lobule study on the finite elements whose cells release into a blood field that starts
  at 0, by an export that does not read the blood. For example, the SPT model with `P` in the
  cells initially and PEX made irreversible in a test model under `crates/simulation/tests`.
- A split step short enough (0.5 s) for the means to stay near 0 over the first passes.
- The run should fail, with a non-finite coefficient, `Diffusion` / NaN, or `unaccepted`, or
  take passes far above the voxel spike's.

If no end-to-end failure appears within a day's tries, the builder records what was tried and
falls back to a unit reproduction of `coefficients` with the spike's values (means of 1e-10 mM
and below, \(h = 0.5\) s). Then the fix: the shared `coefficients` with the guard. The
reproduction becomes the test.

### Docs to change

- **`docs/methods/voxel/cells.md`.**
  - Replace "Coupling: Strang splitting" with "Coupling: driven": the passes, the terms, the
    drive, the secant and its guard, release-only links, the law closed on \(E\), the remainder,
    the safety net, and the memory table above with the measured numbers.
  - Delete the paragraph that says the driven coupling "is not needed here", and the Strang
    order measurement (`the_split_error_falls_with_the_split_step`).
  - Remeasure the "Performance" section.
- **`docs/methods/voxel/strang.svg`** gives way to `driven.svg`: one split step, the
  checkpoint, the passes (transport with the terms, the drive, the cells, the test), and the
  commit.
- **`docs/methods/voxel/coupling-split-step.svg`** (in `gadoxetate.md`) is redrawn for two
  links, the bile link marked release-only, and its caption and section rewritten.
- **`docs/methods/voxel/transport.md`**: the terms in the update, in double and in fixed
  point, their booking, and their place in the chain, the trees and the parts.
- **`docs/methods/cells.md`** (finite elements): the guard, with its reason, and the shared
  crate.
- **`docs/usage.md`**: the memory budget and the measured runs, and `cells.split_step` against
  `time.dt`.
- **The lobule method doc**: the mapping's `time.dt` and the acceptance numbers.
- **`docs/examples.md`**, where it mentions the split step.

### Tests: determinism

- **CPU = CUDA in double, bit for bit.** Every field's values and amounts, the cells' states,
  the totals, `passes`, `unconverged`, `guarded` and `clamped`. Run on the SPT model on set 10
  beads at 1000 um, the bile study on set 10 trees at 1000 um (one release-only link), and the
  2D lobule at 10 um over 300 s.
- **Threads.** The CPU on 1 and 8 threads gives the same bits.
- **Chain = trees apart, one card = 2, 3 and 5 cards and blocks**, bit for bit, in single and
  double, with the terms on (the partitioned sweep's booking once per step).
- **Restore.** A pass restored with unchanged coefficients equals the first pass bit for bit
  (fields, carried amounts, time integrals), in single and double.
- **Single's fixed-point balance** is exactly 0 in `i128` after every split step, the terms
  and the remainder included, with and without a clamp. Force a clamp with
  `set_driven_limits` (`MAX_PASSES` 1, `SAFE_PASSES` 1).
- **The law closed on \(E\).** A voxel whose law total is 0 with an uptake keeps its cells. The
  spike's failure is the regression test. Each law's total per voxel is exact to the rounding
  of double, and in single after the fixed point.
- **The guard.** The reproduction above, plus a voxel unit test with the bile study's values.
- **Release-only detection** on the three shipped models: SPT neither link, gadoxetate's blood
  not, the bile link yes.
- **Split independence** replaces the Strang order test. At `time.dt` 2 s on the lobule, split
  steps of 120 (cut to 60), 20 and 4 s give cells P within 1 % of each other.

### Acceptance numbers

On the 2D SPT lobule at 10 um, 1800 s, outputs every 60 s, the mapped study (`time.dt` 2 s,
split step 120 s cut to 60 s), against the finite elements at refinement 1 and the spike:

| quantity at 1800 s | FEM ref 1 | spike, DRIVEN 60 / 2 | gate against the FEM |
| --- | --- | --- | --- |
| cells P | 1 431 | 1 411 | within 2.5 % |
| blood P | 174.8 | 171.9 | within 3 % |
| P out at the central veins | 124 586 | 121 159 | within 3.5 % |
| cells S | 955 299 | 953 094 | within 0.5 % |
| cells T | 116 987 | 116 761 | within 0.5 % |
| cells S at 60 s | 450 202 | 449 266 | within 2 % |

- **Implementation against the spike.** At 60 s / 10 s and 60 s / 2 s on the CPU, within 1 %
  of the spike on each quantity (the spike: 1 254 / 142.5 / 120 273 at 10 s). The guard and
  release-only links may move the numbers by a little, but not more.
- **Every field's balance** at most 1e-14 relative in double, exactly 0 in fixed point in
  single.
- **Passes.** At most 2.0 per split step on average on the lobule at 60 s / 2 s (the spike:
  1.73), and on the bile study at 500 um and 5 s after release-only links (the spike: 3.0).
- **The bile study** at 500 um, 600 s, CPU double, against DRIVEN at 0.5 s: within 1e-3 on every
  compared total (the spike: 3e-4).
- **The device**, on hu-hpc through Slurm: the shipped cell studies of set 10 at 100 um in
  single.
  - The steps' peak is within the budget above.
  - The run time is reported against today's 138 s (beads) and 151 s (trees).
  - **(call)** Gate the run at no more than 1.5 x those. Reason: the spike's lobule cost
    1.5 x at the same `time.dt`, and a pass repeats the transport. Over 1.5 x, the builder
    reports with the split step that minimises it, measured at 0.5, 1, 2.5 and 5 s, before
    changing the shipped studies.

### Gates and machines

- **All tests run on hu-gpu** through the remote check of the worktree
  (`/datam2/workspaces/slidesim-remote/remote-check.sh`). Focused tests and the fast tier come
  per task, and the full `scripts/check.sh` before the PR. The CUDA gates run there too, one
  free card each.
- **Long runs and benchmarks** go to hu-hpc GPUs through Slurm (`scripts/slurm`, on L40S, A100
  80 GB or H100, in `/lustre/biologie/<user>`): the lobule at 5 um, the bile study at 500 um
  over 1800 s, and the set 10 cell studies at 100 um with memory and time.
- **No run on the workstation** beyond light builds.

## Left to the builder

- The order of the work and the PR boundaries. A sensible order:
  1. the shared crate with the guard, and the finite elements' reproduction and fix;
  2. the model rewrite, laws and release-only detection on the CPU;
  3. the CPU transport terms and the pass loop, replacing Strang (the lobule acceptance on the
     CPU);
  4. the device's terms, cells kernel and commit, bit for bit with the CPU;
  5. the partitioned sweep;
  6. memory and speed on hu-hpc;
  7. docs and figures.
- How the cells kernel's pass and commit share code with today's `cell_for`.
- Whether the step's CUDA graph takes the terms' pointers as fixed buffers (they are) or as
  graph parameters.

## Open questions for the user

1. **Memory on one RTX 4090.** The driven coupling adds about 34 bytes per tissue voxel per
   linked species in single, after every exact cut. Set 10 at 100 um with the blood-only cells
   then needs about 112 bytes per voxel, 22.4 GB of the card's 25.3, which breaks the 10 %-free
   rule unless the field's checkpoint moves to host memory (about 65 ms per split step and
   pass). The bile study at 100 um was already beyond one RTX 4090 (185 bytes per voxel) and
   grows by about 62. Options:
   - accept larger cards or more cards for cell runs at 100 um;
   - accept the host checkpoint's time on the RTX 4090;
   - or keep set 10 at 100 um with cells on one RTX 4090 as a hard goal, which leaves only the
     inexact cuts.
2. **Speed.** A pass repeats the linked fields' transport. With the shipped split step of 5 s
   and `time.dt` 0.25 s, the expected cost is 1.2 to 1.7 x today's run time for the GPU cell
   studies, until measured. Is 1.5 x the right gate for replacing Strang everywhere, given the
   speed-first focus? Or should the shipped studies move to whatever split step minimises the
   run time, even where that is not 5 s?
