# The voxel engine's one-pass (substance-batched) transport: design

Date: 2026-12-12. The user approved building the one-pass transport: every field that shares a
sweep operator is swept, booked and diffused in one pass, the K fields of a cell side by side,
in place of one pass per field. This document is the design only. Items marked **(call)** are
Claude's calls, each with its reason, made for the user and open to correction. Items marked
**(decided)** were ruled by the controller or the user before this design and are not open here.

Base: main aa99423a, branch `feat/voxel-batched-transport`.

Inputs:

- `/datam2/workspaces/slidesim-liver-scale/architectures.md`, A2 and section 3: the measured
  substance- and lobule-batched sweep (`bench/batched_sweep.cu`, `bench/results.txt`).
- `/datam2/workspaces/slidesim-liver-scale/cost-model.md`, sections 2.2, 2.4, 3.5 and 5: the lane
  mapping measured in a synthetic copy of the engine's tissue update (`cost-model-bench/chainl.cu`,
  `chaink.cu`), the diffusion's share at 10 um, the walls and the levers.
- `/datam2/workspaces/slidesim-liver-scale/prior-art.md`, 3.1 (fused multi-tracer transport), 3.2
  (reduced precision), 3.3 (tensor cores and multiple right-hand sides), 3.4 (mixed precision in
  the implicit solve).
- `docs/methods/voxel/transport.md` and `solver.md` on main; "The bound of the mid-size fronts" in
  `transport.md` on `feat/voxel-mid-fronts` (commit b2e01ae6) and the scale track's
  `task-8-report.md`.
- The DRIVEN coupling design, `docs/superpowers/specs/2026-12-12-voxel-driven-coupling-design.md`
  in the worktree `slidesim-coupling`.
- The scale track's ledger (`.superpowers/sdd/2026-12-10-voxel-scale/progress.md`) and plan.
- The delay-trees design being written in the worktree `slidesim-delay-trees`
  (`2026-12-12-voxel-delay-trees-design.md`): the vessel trees become pure delays.

## Intent

A study with K fields in one phase runs K sweeps today, one after the other
(`crates/voxel/src/run/steps.rs`, a `Transport` per field). Each sweep pays the wavefront chain's
latency floor (about 2.1 us a front, 11 607 tissue fronts on set 1000 at 100 um) and reads the
operator (words, voxels, neighbours, face flows, residuals, the well links' table) again, and each
field then runs its own implicit diffusion. Single-field passes scale exactly linearly in K
(architectures.md, section 3: 4 passes cost 4.0 times one). The measured alternative reads the
operator once and carries the K values of a cell side by side: on an organ-like chain of 87.4M
cells 40 fields cost 3.1 times one, and on one lobule 37 times less per value than 40 single
passes, with the same bits per field. The cost model finds the same with a copy of the engine's
own tissue update and its i64 amounts: a lane per (cell, field) costs 0.042 ns per field and cell,
2.4 times cheaper than a single-field sweep, and a front's time stays at about 2 us from 1 to 40
fields.

This project builds that pass on the CPU and on CUDA devices, for the sweep and for the implicit
diffusion, as the only path: K = 1 is a batch of one. It also takes over the scale track's
Task 9 (the mid-size fronts), whose levers are layout levers that must hold for every K.

## Decided before this design

1. **(decided) Order on the sweep kernels.** The one-pass transport is built first. DRIVEN is
   built on top of it: this design reserves the per-(voxel, field) sink and source slots DRIVEN
   needs and makes a batch's steps over a split step repeatable from a checkpoint. Scale PR 3's
   Task 9 waited for Task 8's profile verdict; the verdict is in (b2e01ae6) and **Ruling S9-a**
   moves Task 9's levers into this project ("The order of the work" below says which files each
   project touches).
2. **(decided) Bit-identical per field** to today's one-field sweep, on the CPU and on CUDA, in
   double and in single. The exact fixed-point balance stays as it is (i64 amounts per value,
   i128 totals).
3. **(decided) No backwards-compatible paths.** One sweep path batched over K; K = 1 is a batch
   of one. The per-field `Transport` goes, with every consumer.
4. **(decided) Future targets.** 10 phases and 40 substances; lobule instances later as a second
   batch axis (architecture A1: lobule templates fed by 1D plug-flow trees; not this project).
   The layout must take K = fields x instances without a redesign.
5. **(decided) Precision.** Storage in `float` or `double` as today. bf16 is rejected for
   conserved state (measured: round to nearest stalls at 2.7 % of the peak, stochastic rounding
   leaves 1 to 2 % noise). It may be considered for coefficients only.
6. **(decided) Gates and machines.** All tests run on hu-gpu (the remote check of the worktree).
   Benchmarks and long runs go to hu-hpc GPUs through Slurm (`scripts/slurm`, in
   `/lustre/biologie/<user>`). Speed targets are measured on the shipped multi-substance studies
   (the SPT and TPM lobules, gadoxetate with bile, set 1000 trees at 100 um) and on a synthetic
   40-field case.
7. **(decided) The trees become delays.** The user ordered the vessel trees as pure delays (1D
   plug flow, exact delays tau = sum S/Q, ring buffers or queues in fixed point), designed in
   the `slidesim-delay-trees` worktree. `tree_wavefronts` and the tree part of the chain go away:
   this design does not batch them. It keeps the interface where the terminals feed the tissue
   (the wells' links and balls) batched over K.
8. **(decided) Ruling S9-a.** Scale Task 9's levers move here, settled for every K: a front's
   cells contiguous in memory, fewer dependent loads per cell, and the table's reads shared by the
   K fields in the passes. Task 8's gate, a step of set 1000 trees at 100 um of at most 80 ms
   (single, table, one RTX 4090; 89.2 ms today), is this project's gate at K = 1.
9. **(decided) The diffusion is one vectorised solution over the substances, its method pending
   a spike.** The user confirmed that all substances diffuse together, as one vectorised solution.
   A spike measures other methods against today's V-cycle CG batched over K: LOD/ADI line solves
   with precomputed factors (no iterations, no global reductions), RKL2 super time stepping,
   multirate diffusion, and no physical diffusion in flowing phases where upwind's numerical
   diffusion \(v h / 2\) already exceeds \(d\); and 20 um against 10 um. Its results will be in
   `/datam2/workspaces/slidesim-liver-scale/diffusion.md`. So the diffusion is batched behind a
   solver interface whose winner can replace the CG without touching the layout, the set of
   fields that diffuse and their grouping by \(d\) are explicit, and nothing outside the CG's own
   implementation depends on its global reductions. The spike has reported; item 16 settles the
   method.
10. **(decided, Ruling B-a) The memory rule** becomes "40 bytes per voxel per advective phase, plus
    16 per field, plus the diffusion method's scratch per lane of a diffusion tile" (single
    precision; one field by the sweeps stays exactly 64). The old rule's docs and tests move with it.
11. **(decided, Ruling B-b) Where the gates run.** The 40-field gates at 200 um (set 10) and the
    K = 8 gates at 100 um run on hu-hpc's 80 GB cards (A100 or H100) through Slurm; the K = 1
    gates keep the RTX 4090 of hu-gpu, for continuity with every earlier measurement.
12. **(decided, Ruling B-c) Sparse bricks are a follow-up project**, right after this one and before
    the 10 um liver.
13. **(decided, Ruling B-d) No wait for the delay trees.** This project does not wait for them. If
    they land before B2, the K = 1 gate is derived again from a fresh Nsight Systems profile of the
    new step by Task 8's method; otherwise 80 ms stands. The pins of today's bits are taken again on
    every rebase onto a main that changes the trees mode. The many-field gates (K > 1) that would
    run in the trees mode run in the beads mode as the interim gates; their trees-mode versions move
    to the delay-trees project.
14. **(decided, Ruling B-e) The one-chain path gets a correctness-only lane loop.** Where terminals
    drain (an uncalibrated perfusion, set 10's frozen references), the sweep keeps the trees and
    the links on the one chain: `wavefront_table`, `wavefront_walked`, `wavefront_chain` and the
    CPU's chain order. They take the lanes by a loop over K inside today's thread, for correctness
    only, as `tree_wavefronts` does, in B1 (the CPU) and B2 (the device). `wavefront_walked`'s
    256-byte local frame is exempt from the no-local-memory test (test 10), and the exemption is
    documented.
15. **(decided, Ruling B-f) The TPM gate covers the shipped models only**: SPT, and gadoxetate with
    bile. The other TPM models are reported by the lobule track when they land.
16. **(decided by the user, 2026-12-12) The diffusion drops the conjugate gradient.** Today's
    preconditioned CG is replaced by a fixed single V-cycle (no CG, no global dot product), and,
    for the classes of a small diffusion number, by a fixed number of smoothing sweeps ("The
    implicit diffusion"). The results change, so the change ships with its own accuracy gate and
    its pins are taken again. Evidence: the diffusion spike (`diffusion.md`: one V-cycle 0.311 /
    0.273 ns per voxel, field and step at K = 1 / 40 and \(\kappa\) 4.5, against the PCG's 0.985 /
    0.842, within 0.7 % of the exact backward Euler step) and Task 1's spike (the batched PCG
    reaches only 1.65 times). No path of the CG is kept. Dropping the diffusion where upwind
    smearing exceeds it, the space of Disse as a local exchange and the splitting of the
    diffusion around the sweep are the separate design of `feat/voxel-disse-exchange`; the
    interface and the diffusion classes stay as they are so that they plug in.

### What this design takes from the cost model

| Finding (cost-model.md) | Taken? | How |
| --- | --- | --- |
| 1. The implicit diffusion is 86 % of the GPU time at 10 um (85 fields, V-cycle CG at a diffusion number of 4.5); batching it is the bigger lever | **Yes** | The diffusion is batched in this project, with its own gates and tasks, behind a solver interface; the method is fixed sweeps or one V-cycle without CG (Decided 16), three times cheaper than the PCG per field at \(\kappa\) 4.5: "The implicit diffusion" gives the numbers |
| 2. A thread per (cell, field) costs 0.042 ns per cell and field: 2.4 times below a single-field sweep, 8.4 times below one thread looping over 40 fields | **Yes** | It is the same mapping as architectures.md's `[slot][K]` benchmark: a thread per (cell, field), the fields of a cell contiguous. Both benchmarks measured it; they agree |
| 3. The diffusion's arrays span the bounding box, 58 % of the memory at 10 um (the liver fills 38 % of its box); allocating only occupied bricks is a prerequisite | **No, a follow-up** | **(decided, Ruling B-c)** Sparse bricks are a project of their own, right after this one and before the 10 um liver. Reasons: they change the voxel order of the diffusion and of the multigrid (whose kernels the perfusion shares), of the output's pyramid and of the observation, none of which depends on K; the shipped studies fill 75 to 91 % of their boxes, so sparse bricks gain at most 1.33 times on this project's gates; and this layout puts K innermost, so sparse bricks change only the outer index (voxel to occupied voxel), nothing of the batching |
| 4. A front costs about 2 us, flat from 1 to 40 fields | **Yes** | It is why one chain carries every lane of a batch, and why K is tiled into separate chains only past what the L2 holds ("Tiles of K") |

## Goals

1. **One pass per operator.** On the CPU and on a CUDA device, every field of a batch is swept,
   booked and diffused together: one chain of fronts, one pass before and after the tissue, one
   booking, one batched diffusion solve behind a solver interface (its method pending the
   diffusion spike).
2. **The same bits per field** as today, in double on the CPU and the device and in single on
   the device; the CPU's double and the device's double equal to the bit; the fixed-point balance
   exactly 0 per field after every step; the same bits on any number of threads, any tile of K,
   any card.
3. **K = 1 faster than today**: set 1000 trees at 100 um, single, table, one RTX 4090, a step of
   at most 80 ms (89.2 ms today).
4. **Many fields cheap**: the gates of "Acceptance numbers" on the shipped studies and on the
   synthetic case.
5. **A memory rule per voxel and field** that keeps today's 64 bytes per voxel for one field.
6. **Room for DRIVEN, the delay trees, several cards and lobule instances** without a redesign.

## Non-goals

- New physics, phases, cell models or schemes. The sweep stays first-order upwind backward Euler.
- Sparse bricks (a follow-up, above), the trees as delays (their own design), the sweep on several
  cards (scale PR 4, which builds on this layout), lobule instances (A1).
- DRIVEN itself: this project reserves its slots, DRIVEN fills them.
- A study key for the batching. Batches are formed from the study; nothing new is written in it.

## Anti-goals

- **A per-field path beside the batched one**, behind a flag or for K = 1.
- **Block CG or any solve that mixes the fields' iterates**: it changes the bits (Decided 2).
- **bf16 or fp16 for any value, amount or term**: rejected for conserved state (Decided 5).
- **Float atomics or reductions whose shape depends on K, the tile or the threads.**

## Approaches

The sweep is what decides the layout; the diffusion follows it.

| Approach | What | Measured or expected | Verdict |
| --- | --- | --- | --- |
| **A. Batched in one kernel** | Values `[slot][K]`, a thread per (cell, field), the field fastest; the operator's loads broadcast to the K lanes of a cell, the values coalesced; one chain per step for all K | Measured: lobule 40 fields 37 times less per value than 40 passes; organ chain 87.4M cells, 40 fields 3.1 times one field; the engine's tissue update with i64 amounts 0.042 ns per field and cell; front time flat in K; 0 of 1 821 600 values differ after 200 steps | **Picked** |
| **B. Streams per field** | Today's sweep per field, the K graphs on K streams of the card | Not measured. The chains overlap, so the latency floor is hidden while the card has room (small fronts), but every field reads the whole operator again (K times the operator's bytes), the graph's memory is K times (a node of some 7 kB per launch, about 40 MB per graph at 200 um), the concurrency is capped by the card (128 kernels) and by the operator's bandwidth: at best 2 to 3 times at K = 2 to 4, no better beyond | Rejected for fields of one operator. **(call)** Used between batches of different operators (the blood and the bile phase), which cannot share a pass: their steps run on two streams of the card ("Batches of different phases") |
| **C. Fused field pairs, or one thread looping over K** | A thread per cell computing 2 (or K) fields, the fields interleaved | Measured (cost model 2.2): one thread looping over K costs 13.9 ns at K = 40, 8.4 times the lanes (the interleaved loop thrashes the L1 above K = 8); at K = 2 0.099 against the lanes' 0.099 at K = 1 and 0.049 at K = 4. Pairs need a kernel per pairing, twice the registers and padding for odd K | Rejected |
| **D. Field-major `[K][slot]`, K in the launch's grid** | Today's layout per field, one launch per front covering all K | Not measured. One launch per front for all fields (the latency floor shared), but every lane re-reads its cell's operator (K times the bytes, no broadcast), and the neighbours' gathers stay scattered per field | Rejected: shares the latency, not the bytes |

For the diffusion: **one batched solve behind a solver interface**, filled by reduction-free
methods of a fixed work per step (Decided 16): smoothing sweeps for small diffusion numbers, one
V-cycle above. The K independent CGs of this design's first version (measured at 1.65 times by
Task 1) and block CG (it mixes the fields' iterates) are dropped; the fields' solves one after the
other is today's and is replaced.

## Design

### Terms

- **Lane**: one field of a batch (later one field of one lobule instance), `k` in `0..K`.
- **Batch**: the fields that share one sweep operator and step together ("Grouping").
- **Operator**: what a batch's lanes share: the order, the slots, the flows, the residuals, the
  volume source, the well links, the held links, the tissue fractions.
- **Per-lane constants**: what may differ between the lanes of a batch: the porosity, the
  diffusion coefficient, the initial value, the boundary tags' inflow tables, the fixed point's
  exponent, the overflow word, DRIVEN's terms.
- **Tile**: KT consecutive lanes swept by one chain; a batch is one tile unless the L2 says
  otherwise.
- **Diffusion tile**: KD lanes solved together, sharing one scratch.

### Grouping

**(call)** A batch is the fields of a study with the same

1. **phase**: the same flows, order, slots, wells and volume source (required: fields of different
   phases have different operators);
2. **advection**: advected, or not (a field that is not advected steps every slot in one launch,
   no chain);
3. **coupling class**: linked to the cells (stepped by split steps: Strang's halves today, DRIVEN's
   repeated passes later), or free (stepped from stop to stop).

Reason for 3: a batch steps together. Free fields would otherwise be stepped in the linked
fields' halves (today) or restored and stepped again in every DRIVEN pass (later), work with no
effect on their bits but its cost.

Within a batch the lanes may differ in every per-lane constant:

- **Different diffusion coefficients** (and porosities): per-lane constants of the sweep (the
  storage `porosity_k t V`, nothing else in the sweep depends on them) and of the diffusion (the
  face conductance `open_k hmean(t, t')`, the storage over the step). Which lanes diffuse and how
  they are grouped by \(d\) is explicit in the batch ("The diffusion set and its classes" below),
  not a side effect of the solver.
- **Different well and boundary terms**: the wells' links and the boundary faces are the
  operator's; what differs is the value a boundary carries in (each tag's inflow table per lane, a
  lane's `dirichlet`), read per (boundary, lane) from the step's buffer. A held link of an inflow
  diffuses towards its lane's inflow value. Nothing per lane changes which faces exist or their
  flows.
- **Fields in different phases**: different batches ("Batches of different phases").
- **Lobule instances (later)**: lanes `k = i F + f` for instance `i` and field `f`, instance-major
  and field fastest, so a cell model reads its instance's F fields side by side. Instances differ
  in their per-lane constants only (inflow tables as delayed root signals, initial values), which
  is what the layout already carries.

### Batches of different phases

**(call)** The batches of a run step on streams of their own on a CUDA device (the blood's and the
bile's), each its own graph, joined where the cells read both (the split step's ends) and at the
stops. Reason: the phases share nothing in a step, both chains are latency-bound, and two of them
fill the card better than one after the other; the bits do not depend on the overlap (separate
buffers, no shared atomics). Gadoxetate with bile gains here or nowhere (one field per phase). On
the CPU the batches step one after the other, each on the whole pool.

### The data layout

**(call)** **`[slot][K]`: the K values of a cell contiguous, the slots in wavefront order as
today.** Reasons: it is the layout both benchmarks measured; a cell's operator is read once for
its K lanes; a neighbour's K values are one contiguous row, so the neighbours' gathers of a warp
are coalesced for K >= 8 and K times denser per sector below; a front is still one contiguous
range of slots, now of rows. `[K][slot]` keeps the gathers scattered per field (Approach D);
AoSoA (`[slot / 32][K][32]`) coalesces a cell's own values but splits a neighbour's row over K
sectors, which is the load that bounds the fronts (Task 8: 9.6 sectors a request).

Per batch, on the device (single; double where noted):

| Array | Shape | Bytes | Notes |
| --- | --- | --- | --- |
| values at the step's start and end | `[slot][K]` x 2 | 4 K x 2 per slot (8 K in double) | sized per voxel where a lane diffuses (the iterate lives in the start buffer, as today) |
| amount, fixed point | `[slot][K]` i64 | 8 K per slot | single only, as today |
| a node's even amount | `[node][K]` i64 | 8 K per node | single only |
| boundary faces' inflow and outflow | `[face][K]` i128 (two words), or two compensated doubles | 32 K per face | per lane in its own units |
| continuity slots and totals | `[1024][K]` i64, totals i128 | 8 K x 1024 | per lane, folded at the step's end |
| exchange slots (the cells) | `[1024][K]` i64 | 8 K x 1024 | per lane |
| overflow words | `[K]` u64 | 8 K | per lane, so the error names the field |
| per-lane constants | `[K]` of 64 B | 64 K | porosity, `open`, `k = dt 2^e`, `1/k`, `2^e`, `c_max`, initial, flags |
| inflow at the step's start and end | `[boundary][K]` doubles x 2 | in the step's buffer | written by the host per step, as today's |
| links' sums of a part | `[cell of the part][K]` of 16 B | 16 K per cell of one part | `LinksIn`: two floats and the units |
| **DRIVEN, reserved** | sink `K` and source `f`: `[slot][K]` float each; null pointers until DRIVEN | 8 per slot and lane (16 in double) | the shape DRIVEN's arrays take; see "Room for DRIVEN" |

**(call) No padding of K.** A row is `K` values, not rounded up. Reasons: memory is the first wall
at scale (cost model 3.5), the measured benchmarks ran unpadded rows (40 floats, 160 bytes, five
sectors; 40 amounts, 320 bytes, ten), and a row of 2 or 3 floats straddles a sector at most once.
The spike (B0) measures K = 3 padded to 4 against unpadded; padding is taken only if it is faster
by more than its bytes. Buffers start at the driver's 256-byte alignment.

**Tiles of K.** **(call)** A batch is one tile (KT = K) while the rows of its median front fit half
of the L2 (`median front cells x K x 16 B <= L2 / 2`, 36 MB on an RTX 4090); else it is cut into
tiles of KT lanes (KT a multiple of 32, and of F when the lanes are instances), each tile swept by
a chain of its own, one tile after the other, in `[tile][slot][KT]`. Reasons: the front's time is
flat in K, so cutting K into chains pays the floor again; the benchmark found the L2 to matter
only at K = 40 000 (15 % per value at K = 4000); the shipped and target studies (K <= 120 over a
median front of some 15 000 cells at 100 um, a few hundred at 10 um) are one tile. Tiles change no
bit: each lane is computed alone.

**The kernels are compiled per KT.** **(call)** `LANES` is a compile-time constant of the sweep's,
the diffusion's and the booking's kernels (NVRTC, as `REAL` is), so `cell = t / LANES` and
`lane = t % LANES` are shifts or multiplications and the loops over lanes unroll. A run compiles
at most one variant per batch shape and precision, cached on disk by its SHA-256 as today. The
perfusion's multigrid kernels, which the diffusion's V-cycle shares, take `LANES = 1` for the
perfusion.

**Indices.** A front's threads are `cells x K` plus the next front's staged cells: below 2^31 for
every front the plans hold (the largest tissue front of set 1000 at 100 um, 54 400 cells, times
120 lanes is 6.5e6). The full-grid passes (the links' passes, the booking, the diffusion's passes,
the outputs) index (cell, lane) in 64 bits or stride over the grid: 2e8 cells x 40 lanes passes
2^32. `check_sizes` takes K and checks both.

### The memory budget: the new rule

Today: at most 64 bytes per voxel on the device in single precision, every phase of a blood-only
run, one field (`BYTES_PER_VOXEL_MAX`). Measured on set 1000 trees at 100 um walking the bins
with the diffusion by Jacobi: 60.3 bytes per voxel, of which the field holds about 24.3 (two
values per voxel 8, its amount per cell 7.3, the diffusion's two vectors 8, the samples byte 1)
and the operator about 36.

**(decided, Ruling B-a) The rule becomes per phase, per field and per diffusing field of a tile**, single
precision, every phase of a run with one advective phase:

\[
B \le 40 + 16\,F + 8\,F_J + 16\,F_V \quad \text{bytes per voxel,}
\]

- 40 for the phase's operator: flows, order, slots, the wells by the bins, the samples byte, the
  output's levels, the staged rows of two fronts;
- 16 per field: its two values (per voxel where it diffuses) and its amount, its share of a part's
  links' sums;
- the diffusion method's scratch per lane of the largest diffusion tile: 8 for the sweeps (the
  residual and the correction) and 16 for the V-cycle (and its coarse levels' vectors); a method the spike picks states its own, which the rule then names (\(8 F_J +
  16 F_V\) becomes \(s_m F_D\) for its scratch \(s_m\)).

One field diffusing by the sweeps gives 40 + 16 + 8 = 64: today's rule, unchanged for every shipped
blood-only study. The compact table stays the opportunistic way it is (taken where it leaves a
tenth of the card free). Runs with the bile phase keep a measured budget of their own, as the
scale design ruled, now reported with these terms. The cells' budget (30 bytes per voxel of
tissue, plus DRIVEN's 34 per linked species with a secant, 28 per release-only link) stays apart.
Double precision is measured and reported, not gated, as today. The early check counts the rule's
terms from the study before the perfusion and picks the largest diffusion tile KD that leaves a
tenth of the card free; a run that does not fit at KD = 1 is refused naming the fields, the bytes
and the card.

What it means at the targets: 40 fields that all diffuse by the sweeps in tiles of 8 need 40 + 640 +
64 = 744 bytes per voxel: 18.6 GB at 200 um (2.5e7 voxels, one RTX 4090) and 149 GB at 100 um
(2e8 voxels, no card). The i64 amount is half of the 16; the architectures' i32-per-value amount
with an i64 per brick would take the field to 12 bytes, but it changes the fixed point's contract
(Decided 2) and is a follow-up of its own.

### The sweep kernel

A step on the device: the inflow trees (today's `tree_wavefronts`, until the delay trees replace
them), the pass before each part of the tissue's fronts, the tissue's fronts, the pass after the
tissue, the draining trees, the booking; then the diffusion. Every kernel maps a thread to a
(cell, lane), the lane fastest. **(call)** One mapping everywhere. Reasons: the operator's loads
are the same address for the K lanes of a cell (one request, broadcast), the values are
contiguous in the lanes, and the per-lane arithmetic is exactly today's per-thread arithmetic,
which is what keeps the bits.

**The tissue's fronts (the chain).** A front of c cells launches `c x KT` threads for its cells
and, beyond them, a thread per cell of the next front for its staging. Lane `k` of cell `s` runs
today's `tissue_fixed` (single) or `tissue_cell` (double) with `u[s K + k]`, `amount[s K + k]`,
its neighbours' `next[nb K + k]` and its lane's constants, in the order of today's row: the links'
pre-summed in-flows first, the tissue faces towards -z, -y, -x, +x, +y, +z, the boundary faces.
The checks of the fixed point stay per thread and set the lane's overflow word at the kernel's
end.

**Task 9's levers, settled for every K (Ruling S9-a).** Task 8 named the bound of the mid-size
fronts: the latency of a cell's chain of scattered loads at the few warps a front holds (9.6
sectors per warp's load where 4 would do; 3 to 8 % of the issue slots used; 2.1 us a front plus
0.18 ns a cell). The layout answers its three levers:

1. **A front's cells contiguous in memory: the staged row.** **(call)** Today's staging (the
   launch of front d writes the six neighbours' slots and the held links of front d + 1's cells to
   a scratch of two halves) grows into a **front-local record per cell**: its word, its six
   neighbours' slots, its six face flows signed into the cell (the three it holds and the three
   its lower neighbours hold), its continuity residual, its held links' first and mask, and its
   volume source's bit; 64 bytes, two sectors, the cells of a front side by side. The cell reads
   it in one coalesced request (2 sectors a cell in place of the 9.6 per request of scattered
   words, voxels and the three neighbours' flows). The staging threads gather it from the slot
   arrays off the chain, beside the front before, as today's do; the scratch is two halves of the
   largest front (2 x 54 400 x 64 B = 7 MB on set 1000 at 100 um). Reason: it is the
   front-contiguous layout without a second copy of the operator, its cost is per cell (shared by
   the K lanes), and its scratch is bounded by the largest front, not the grid.
2. **Fewer dependent loads per cell.** With the record, a cell's chain is two rounds: the record
   and its own row of values and amounts (independent, issued together), then its in-flow
   neighbours' rows. Today it is three where the neighbours' flows follow their slots. **(call)**
   Only the neighbours whose face flows into the cell are loaded (the record's flows give their
   signs), about three of six. Reason: the out-flows' products use the cell's own new value and
   the record's flows; no neighbour's value is needed for them. The order of the sums stays the
   row's, so the bits do not move.
3. **More independent values per cell.** The K lanes of a cell are K independent chains of the
   same addresses: at K = 1 the levers above carry the gate alone; at K = 3 the latency is shared
   by three fields (Task 8: three floats a neighbour fit one sector); at K = 40 the fronts move
   toward the memory's bandwidth, where the passes already are, and the record's bytes are 2 % of
   the cell's (64 against some 1900 of values, amounts and neighbours' rows).

The block size: **(call)** 128 threads for KT >= 4, 32 (today's) below, measured in B0 and fixed
then. Reason: Task 8 found 64 or 128 threads add warps only to fronts above some 49 000 cells at
K = 1; with KT lanes a front has KT times the threads, so larger blocks keep the per-block
overheads down without leaving warps idle.

**The passes before and after the tissue (the terminals' interface).** **(call)** The well links
stay the interface between the terminals and the tissue, batched over K, whatever feeds the
terminals (today's tree fronts, the delay trees' queues later):

- The pass before a part: lane `k` of cell `s` reads the cell's link entries from the compact
  table or walks the bins (the same addresses for the K lanes: one request; Ruling S9-a's third
  lever), finds each link's flow from the ball's `G / W` and the pressures (the same float
  operations in each lane; the bits of today's), reads its node's value `next[n K + k]`
  (contiguous over the lanes) and sums in today's order into `LinksIn[s][k]`. In single each link
  takes its units from the node's amount `amount[n K + k]` by an integer atomic; the warp combines
  the lanes of one (node, lane) by `__match_any_sync` on `n K + k` and shuffles, one atomic per
  group, as today's per node. The table's bytes (8 per slot and 4 per link) are read once per
  cell, not once per field.
- The pass after the tissue: lane `k` of each tissue cell books its links out at its new value
  into `amount[n K + k]` (single) or sums the balls' in-flows per (well, lane) in the fixed tree of
  every ball sum (double).
- The terminals' side: the values the pass before reads and the amounts the pass after writes are
  `[node][K]` rows. The delay trees take their inflow at the venous and biliary terminals from
  these rows and give the arterial and portal terminals' values into them, per lane.
- The flags of the link groups (two bits per 32 slots) are the operator's and are unchanged.

**The trees until the delay trees land.** The trees' fronts (`tree_wavefronts`, one block of 256
threads for up to 256 fronts) take lanes by the same mapping, a thread per (node, lane), with no
other change. **(call)** Not designed for speed: the delay trees remove them. At K = 40 the one
block holds 40 times the threads per front, so the many-field gates run in the beads mode
(Ruling B-d), and their trees-mode versions belong to the delay-trees project. If the delay trees
land first, this kernel is never batched.

**The one chain (draining terminals).** **(decided, Ruling B-e)** Where a terminal drains (a
tissue voxel into an A or P node, a venous ball feeding tissue), the plan keeps the trees and the
links on one chain (`TransportPlan::trees_apart` is `None`): on the device `wavefront_table` and
`wavefront_walked` in single and `wavefront_chain` in double, on the CPU the chain order. These
take the lanes by a loop over the K lanes inside today's thread (a thread per cell, each lane's
arithmetic today's), for correctness only: the uncalibrated perfusions and set 10's frozen
references run them, no gate times them. `wavefront_walked` keeps its 256-byte local frame (the
kept links out), exempt from test 10 and documented as such.

**The partitioned sweep.** The CPU's pass loop (`Transport::on_parts`), the emulation of the
partitions (`partition::emulate`) and, later, the cards of scale PR 4 exchange K-wide rows: the
cut values `[cut cell][K]`, the balls' segment sums `[segment][K]`. A pass settles when no lane of
any cut value changed in its bits; a repeated pass recomputes the cells one of whose inputs
changed in any lane (per cell, all its lanes: an unchanged lane gives its bits again). A batch so
takes the most passes of its fields. The booking stays once, after the last pass.

**The booking.** `book_faces` takes a thread per (boundary face, lane). The continuity in single
is booked per cell and lane in the wavefront, a warp's sum per lane into its lane's slots. In
double and for the amounts' sums, **(call)** a warp per (brick, group of up to 8 lanes): lane `j`
of the warp adds the voxels `j, j + 32, ...` of the brick in ascending order for each of the 8
fields (8 compensated sums in registers), the warp's lanes merged in order, the bricks combined in
the fixed tree. Reason: each field's sum has exactly today's shape, so its bits; 8 lanes keep the
registers and read 32 bytes of a row per voxel.

### The implicit diffusion: one batched solve behind a solver interface

This is the bigger lever at 10 um (cost model, finding 1) and is built as a first-class part of
the project. All the fields that diffuse are solved together, as one vectorised solution
(Decided 9). This section fixes the set of fields that diffuse, their classes, the layout, the
application of the solution, the interface, and the methods the user decided (Decided 16).

**The diffusion set and its classes.** **(call)** A batch holds, built once when it is planned
and named in the summary:

- the **diffusion set**: its lanes whose field diffuses (\(d > 0\) and a cell with a diffusive
  face). A lane outside it skips the diffusion and keeps the sweep's bits, as today. Today every
  shipped field diffuses; the spike's option of no physical diffusion in flowing phases, where
  upwind's numerical diffusion \(v h / 2\) exceeds \(d\), would be a rule that takes lanes out of
  the set, and nothing else;
- its **classes**: the lanes of the set grouped by the bits of \((\text{porosity}, d)\), each class
  one operator \((S/\Delta t + \sum D)\) shared by its lanes (the face tables per pair of samples,
  the storage over the step, any factors or coarse levels a method precomputes); a class's lanes
  are contiguous in the batch's lane order (the batch orders its fields so, and lobule instances
  later repeat that order), so a class is a contiguous range of a row;
- its **diffusion tiles**: consecutive lanes of one class, at most KD of them, solved together,
  sharing one scratch. Reason for classes over single lanes: a method's precomputed data (the
  V-cycle's coarse coefficients and its choice by \(\kappa\), LOD/ADI's line factors, RKL2's stage count from the spectral radius) is per
  operator, and two lanes of equal \((\text{porosity}, d)\) have the same operator to the bit.

**Layout (any method).** The iterate lives in the batch's start buffer, `[voxel][K]` where any
lane diffuses (as today per field): the method reads the sweep's values there and leaves its
solution there. A method's scratch is `[voxel][KD]` for one tile, reused by the batch's tiles one
after the other, sized by the method (`scratch_bytes_per_voxel_and_lane`) and counted by the
memory rule. **(call)** KD is the largest of 1, 2, 4, 8, 16 and the tile's lanes that fits the
memory rule, at most 16, the default set by B0. A tile holds lanes of one method. Reasons: past 8 to 16 lanes the shared work is a
small share of a pass; the scratch grows with KD; and KD changes no lane's bits, so the memory
check may lower it freely.

**The application, outside the method.** **(call)** Every method returns the solution \(x\) of
each lane on the voxels; the step then applies it in flux form, the same for every method: each
face's flux of lane \(k\) is \(\text{rint}(k_k D_{f,k} (x_c - x_n))\) in single (in double the
flux in double), given by one cell and taken by the other, a held link's units booked into its
boundary face's totals, a value moved by its units over its storage. Reason: this is what keeps
the balance exact (Decided 2) whatever solves the system, and it holds for line solves, super time
steps and multirate steps as for the sweeps and the V-cycle.

**The interface.** **(call)** One trait per backend with the same three methods (Ruling B-g:
`BatchDiffusion` on the CPU, `DeviceBatchDiffusion` on the device, their rows differing in type):

```text
trait BatchDiffusion {
    // once per class and step length: tables, coarse levels, the method by the class's kappa
    fn prepare(&mut self, class: &DiffusionClass, dt: f64) -> Result<..>;
    // one tile: the lanes `tile` of the batch's iterate, from the sweep's values to the
    // solution at the step's end, in place; per-lane statistics out (the method's fixed count)
    fn solve(&mut self, tile: Tile, iterate: RowsMut<'_>) -> Result<TileStats>;
    fn scratch_bytes_per_voxel_and_lane(&self) -> f64;
}
```

The interface asks nothing of a global reduction: no dot product, norm or host read is part of
it, and the decided methods below take none. The separate design of `feat/voxel-disse-exchange`
(no spatial diffusion where upwind smearing exceeds \(d\), the space of Disse as a local exchange,
the splitting of the diffusion around the sweep) plugs into this interface and the diffusion set
and classes as they are; this project builds none of it.

**The methods (decided, item 16): fixed sweeps or one V-cycle, no conjugate gradient.** The
user replaced today's preconditioned CG by reduction-free methods of a fixed work per step. Both
solve the correction equation from the sweep's values \(x_0 = u'\): the residual
\(r = b - A x_0\), a correction \(z\) from 0, \(x = x_0 + z\), then the application in flux form.

- **Sweeps** (`Sweeps(n)`): \(n\) red-black Gauss-Seidel sweeps of the fine level (each a red
  half sweep then a black one), the tissue multigrid's own smoother, for a class whose diffusion
  number \(\kappa\) (the engine's: \(\Delta t \max_c \sum_f D_f / S_c\) over the class's cells) is
  at most `KAPPA_VCYCLE`: \(n = 2\) up to `KAPPA_TWO_SWEEPS` = 0.15, else \(n = 3\).
- **One V-cycle** (`VCycle`): one V-cycle of today's tissue multigrid (red-black Gauss-Seidel 2 + 2
  per level, the re-discretised coarse faces, the coarsest solve) above `KAPPA_VCYCLE`, which
  moves from 1.0 to **0.6**.

**(call) The rule, from numbers.** The diffusion spike (`diffusion.md`, section 3) measured one
V-cycle against the PCG at \(\kappa\) 4.5 and 1.1; the sweeps below were measured for this design
on 2026-12-12 with a copy of the spike's bench given a smoother-only method (one RTX 4090 of
hu-gpu, single, the spike's geometry; accuracy on 96^3 over 4 steps, smooth field with a front;
the bench's \(\kappa\) is a full voxel's, the engine's the largest over the cells, about 1.7 times
it). The error against the exact implicit step, L2 over the L2 of the 4 steps' change (2e-5 to
8e-5 is single precision's floor; the last column is backward Euler's own error against the
exact solution, for scale):

| \(\kappa\) full voxel (engine's) | 2 sweeps | 3 sweeps | 4 sweeps | one V-cycle | BE against exact |
| --- | --- | --- | --- | --- | --- |
| 0.022 (0.04) | 8.3e-5 | 8.3e-5 | 8.3e-5 | 8.3e-5 | 1.2 % |
| 0.088 (0.15) | 2.1e-5 | 2.0e-5 | 2.0e-5 | 2.0e-5 | 3.7 % |
| 0.35 (about 0.6) | 7.3e-4 | 3.8e-5 | 5.5e-6 | 6.4e-6 | 6.1 % |
| 1.0 (about 1.7) | 1.1e-2 | 2.2e-3 | 4.7e-4 | 3.1e-4 | 4.7 % |
| 4.5 (7.6) | 1.6e-1 | 7.8e-2 | 4.2e-2 | 6.7e-3 | 4.7 % |

The cost, ns per grid voxel, field and step, single, the flux form's application included:

| Method | K = 1 | K = 8 | K = 40 |
| --- | --- | --- | --- |
| 2 sweeps (\(\kappa\) 0.088) | 0.169 | 0.141 | 0.163 |
| 3 sweeps | 0.209 | 0.173 | 0.194 |
| one V-cycle (any \(\kappa\)) | 0.311 to 0.319 | 0.249 to 0.250 | 0.273 to 0.274 |
| the bench's PCG with a V-cycle, \(\kappa\) 4.5 (3 iterations) | 0.985 | 0.777 | 0.842 |
| today's engine, PCG by Jacobi, set 1000 trees at 100 um (\(\kappa\) 0.088, 1.06 iterations) | 0.195 (39 ms of a step over 2e8 voxels) | | |

Reading: up to the engine's \(\kappa\) 0.6, two or three sweeps are as close to the exact step as a
V-cycle (at single's floor) for 55 to 65 % of its cost, which keeps the shipped vessel studies
(\(\kappa\) 0.0008 to 0.088) at today's cost or below; from about 1 the sweeps need four or more
and stay further off than one V-cycle, and at 4.5 they fail. Batching helps the fixed methods
(0.31 to 0.25 for the V-cycle at K = 8) about as it helped the PCG, but from a base three times
lower; Task 1's spike found the batched PCG at 1.65 times, which the user's decision supersedes.

**Positivity.** Neither method guarantees it (an approximate solution in flux form); a value below
0 after the application is set to 0 and counted, in single the amount kept, as today.

**The bits change, by decision.** The diffusing lanes' results differ from today's beyond
rounding (by the errors above); the still lanes' (\(d = 0\)) and every bit of the batching do not.
What moves: every pin of a diffusing field (the batch pins of the diffusing cases and runs,
`SWEEP_TREES_400_FLOAT_BITS`, the trees' state hash at 1000 um, the extracts of
`testdata/voxels/sweep/` held to 1e-12) and the CPU's own double results; what holds: the CPU's
double equal to the device's double bit for bit (both run the same method, operation for
operation), the fixed-point balance exactly 0 (the application is the flux form, unchanged), the
batched lanes equal to each lane alone, the same bits on any threads, KT, KD and card. **(call)**
The pins are taken again once, in the task that swaps the method, after its accuracy gate has
passed: the capture of the pins runs on that commit's code, each changed constant's comment keeps
its old value and the reason, the extracts are written again by the writer that made them, and the
pins of still lanes and the storage pin must come out unchanged (a check of the capture). Reason:
one re-pin with its evidence, rather than pins that drift over several commits.

**(call) The accuracy gate.** Against the exact implicit step: the same run with each step's
system solved by 30 V-cycles (a reference method behind the interface, test-only, itself
reduction-free; 30 and 40 cycles agree to 1e-12 in double, a check of its own), on the shipped
studies: set 10 trees and beads at 1000 and 400 um, gadoxetate with bile at 1000 um, the SPT
lobule's mapped study, in double on the CPU; and on the device in single set 1000 trees at
100 um and gadoxetate with bile at 100 um. At every output time and for every field:

- the largest difference over the voxels at most **1e-3** of the field's peak where its class
  takes sweeps, at most **1e-2** where it takes the V-cycle;
- every total (the amounts, each tag's inflow and outflow, the excreted bile) within **1e-3**
  relative.

Reasons: the per-step errors measured above (at most 4e-5 of a step's change for the sweeps up to
0.6, at most 6.7e-3 for the V-cycle at 4.5), with a margin for the run's accumulation, which the
contracting backward Euler bounds; the totals are booked in flux form and follow the field. A miss
stops for a ruling; two V-cycles (2.4e-4 at \(\kappa\) 4.5, 0.59 ns) are the named fallback for a
class that misses. The transport's accuracy gates of today ("Accuracy and the default step": 3 %
time error, the frozen extracts' agreement, the order) still hold and are measured again. **The
comparison with the finite elements on the 2D SPT lobule** (cells P, blood P, P out, cells S and
T at 1800 s against refinement 1) **is reported, not gated.**

**(call) The speed gates**, from the measured ratios, per field and step of the diffusion, against
today's PCG on the same harness:

- V-cycle classes: at K = 1 at least **2.5 times** less than today's PCG (measured 3.2 at
  \(\kappa\) 4.5); at K = 8 and 40 per field at least **3 times** less than today's K = 1
  (measured 4.0 and 3.6);
- sweep classes: at K = 1 **no slower** than today (set 1000 trees at 100 um, the diffusion's 39 ms
  of a step; measured 0.169 against 0.195 ns); at K = 8 per field at least **1.25 times** less
  than today's K = 1 (0.141 against 0.195).

### Room for DRIVEN

DRIVEN adds to the tissue update an implicit sink \(K u'\) and an explicit source \(f\) per
(voxel, link), repeats a split step's transport from a checkpoint until its fixed point, and books
per step the carried amount and the time integral of \(u'\). This design reserves:

- **The terms' slots.** `sink` and `source` arrays `[slot][K]` of the linked batch (float in
  single, double in double), passed in the kernels' per-batch arguments, null until DRIVEN. The
  tissue update takes them through one function on the CPU and the device,
  `update(uc, storage, sums, h, terms)`. **(call)** The terms are a compile-time variant (`TERMS`),
  not a runtime test: with `TERMS = 0` the update is today's expression to the operation, so no bit
  moves and no register is spent before DRIVEN. Reason: adding a 0 sink would change the bits
  where `q_out` is -0.
- **Its per-(voxel, link) arrays** take the batch's layout `[slot][K]` (carried amount i64, time
  integral, checkpoint amount, slope, history), so the cells kernel and the booking read them
  coalesced with the lanes. With the trees apart (and the delay trees), the tissue cells are one
  range of slots, and these arrays may be sized by it.
- **The booking hook.** The step's booking stage, after the sweep's values are final and before
  the diffusion, has a kernel slot `book_terms` (a thread per (tissue slot, lane)), empty until
  DRIVEN, where DRIVEN books the carried amount and \(h u'\) once per step (its own call, so that a
  partitioned sweep's repeated passes are not counted).
- **Repeatable split steps.** A batch is the unit DRIVEN checkpoints and restores: the API is
  `Transport::checkpoint(&mut self) -> Checkpoint` and `Transport::restore(&mut self, &Checkpoint)`
  on a batch (the amounts in single, the values in double, the totals, the continuity, the
  overflow words, the time and the steps), built by DRIVEN on the layout above.
- **Linked batches.** The grouping's coupling class makes the linked fields of a phase one batch,
  which DRIVEN repeats as a whole.

### The cells coupling

Today (Strang): the linked batch of each phase advances to the split step's half, the cells step,
the batch advances to its end. The cells kernel reads and writes each link's field through its
`LinkArgs`, which gain the batch's stride and the lane: `u[s K + k]`, `amount[s K + k]`, the
lane's scale, exchange slots and overflow word; a bile link reads its batch's slot of the voxel as
today. **(call)** The cells keep a thread per slot reading its L links' lanes. Reason: the kernel
is bound by its Rodas3 integration, not by the gathers (a 4-byte read per link from a row of K);
its layout is DRIVEN's and A3's to change.

DRIVEN later: as above; its per-pass transport is the linked batch's steps over the split step,
its checkpoint and restore the batch's.

### Outputs, the observation and the stores

- **The stores do not change**: one array per field, the same levels, chunks and records
  (`zarr.json` but the summary). **(call)** A batch builds its fields' levels in one pass at an
  output time (a thread per (voxel, lane) reading full rows, writing K level-0 images, then the
  pyramid's coarser levels per field). Reason: the run writes every field at the same output
  times, and a pass per field would read each row K times with a stride (8 times the sectors past
  K = 8).
- **The observation** (region curves, MRI, CT) reads the blood's fields through a view of the
  batch (address, stride, lane). Its sums per field keep their shape and bits; its cost is at the
  curve and output times only. Batched observation is left until a profile asks for it.
- **The totals per field** (amounts, boundaries, continuity, residual) come from the per-lane
  sums: `<id>.amount.blood`, `<id>.inflow.<tag>` and the rest are unchanged.
- **Progress lines** name the batch and its fields, one line per batch.

### Contracts and schemas

- **The study's schema does not change.** **(call)** No key for the batches, tiles or diffusion
  tiles. Reason: they follow from the study, change no result and are not physics; KT and KD get
  a `#[doc(hidden)]` setter for tests and benchmarks (`voxel::set_batch_limits`), as DRIVEN's
  constants do.
- **The summary (`voxel-summary`, next version)**: a new `transport_batches[]`, one per batch:
  `fields` (their ids), `phase`, `coupling` (`cells` or `free`), `lanes`, `tile`,
  `diffusion_tile`, `diffuses` (the ids of its diffusion set), `diffusion_classes` (each class's
  porosity, \(d\) and field ids), `dt`, `steps`, `depth`, `order`, `well_links`, `passes` (of a partitioned
  sweep) and `timings` (plan, steps, output: wall times are the batch's, not a field's). Each
  `transport[]` entry keeps what is the field's own: `field`, `phase`, `batch` (its index),
  `diffusion` (its diffusion number, its class and its method: `sweeps` with their count, or
  `v_cycle`; `VoxelPreconditioner` and the iteration counts go), `courant` (its porosity's),
  `residual`; it loses `dt`, `steps`, `depth`, `well_links`, `order` and `timings`, which move to
  its batch. The consumers move with it: the viewer's About panel, the provenance record, the
  CLI's summary lines, `docs/usage.md` and every test reading `summary.json`. The schema file is
  regenerated.
- **The Rust API.** `Transport` is a batch: `Transport::new(plan, lanes, threads)` on the CPU,
  `Transport::on_device(flows, lanes, ...)`; queries take a lane (`state(k)`, `set_state(k, ..)`,
  `amounts(k)`, `boundary(k)`, `nodes(k)`, `field_levels(k)` and the batch's `levels()`), and
  `check_fixed_point()` checks every lane and names the field. `FieldRef { batch, lane }` replaces
  the per-field transport in the run, the cells and the observation. `DeviceBlood` becomes
  `DeviceField { base, stride, lane, .. }`. The kernels' `Arrays` gains the lanes' constants'
  address and the reserved terms; `LinkArgs` gains the stride.
- **The CPU plan.** `TransportPlan` splits into the phase's `PhasePlan` (the order, the faces and
  their flows, the rows, the boundary faces, the residuals, the volume source, the wells, the
  trees apart, the nodes' storage, the fractions, shared by an `Arc`) and the batch's `Lanes` (per
  lane: id, porosity, `open`, initial value, inflow tables, `dirichlet`, the step). A tissue
  cell's storage is computed per lane as `porosity_k * t * volume` in double in today's order, the
  bits of today's stored storage.

### The CPU path

**(call)** Threads over cells, the lanes innermost in contiguous `f64` (or, in the single
emulation, `f32` and `i64`) rows, vectorised by the compiler.

- The sweep keeps its blocks of `CELLS_PER_TASK` cells on the rayon pool and its parts per block
  (links, faces, balls, boundary faces, new values); inside each part a cell's operator is read
  once and a loop over the K lanes computes each lane's sums in today's order. Rust neither
  reassociates nor contracts floating point, so a vectorised loop over independent lanes keeps
  every lane's operations and bits; no `unsafe` SIMD and no unstable `std::simd`. Rows are slices
  of `[f64]` of length K, in chunks of 4 or 8 for the vectoriser.
- The diffusion on the CPU implements `BatchDiffusion` with the same sweeps and V-cycle as the
  device, operation for operation, over `[voxel][K]` rows (until the method swaps, PR 1 keeps
  today's CG behind the interface, bit for bit with today).
- The pass loop, the emulation of the partitions in single (`f32` and `i64` per lane, the device's
  bits) and the booking follow the same rows.
- The CPU stays the device's reference: every function of the sweep is written once, generic over
  the lanes, and the device repeats it operation for operation.

### Test strategy

All on hu-gpu, one free card per CUDA test, plain and with `VOXSTRATA_POISON_FREED=1`.

1. **Today's bits, pinned before the change.** Before the first code change, a commit on the
   branch records, from main aa99423a, per field the hashes of the states and amounts after 3, 20
   and 80 steps, the totals and the balance in fixed point, for: set 10 trees and beads at 1000 and
   400 um (CPU double, device double, device single), set 10 trees at 200 um single, the gadoxetate
   cells and bile studies at 1000 um, the SPT lobule mapped study, and a synthetic study of 6
   fields on set 10 trees at 400 um (two diffusion coefficients, two porosities, one field of
   diffusion 0, distinct inflow tables, one linked field), each field run alone. The pins of today
   (`SWEEP_TREES_400_FLOAT_BITS`, `testdata/voxels/sweep/`, the trees' state hash at 1000 um) do
   not move. On every rebase onto a main that changes the trees mode (the delay trees), the pins
   are taken again from that main before the branch's code is rebased (Ruling B-d).
2. **Batched equals alone, per field.** The same studies batched (K = 6 and K = 2), on the CPU in
   double and on the device in double and single: every lane's values, amounts, totals, balance
   and diffusion statistics equal its pinned single-field run's, bit for bit; the same for KT in
   {1, 3, K} and KD in {1, 2, K} (a property of each lane alone, checked rather than assumed).
3. **CPU equals device in double**, per lane, the diffusion's statistics included. The pins of
   the diffusing lanes are taken again once, when the method swaps ("The implicit diffusion"),
   after its accuracy gate.
4. **Threads and cards.** The CPU on 1, 8 and 32 threads; the device on two cards of hu-gpu; and a
   gate run comparing the hashes on an RTX 4090 (hu-gpu) and an A100 or H100 (hu-hpc, Slurm).
5. **Balance.** In single the fixed-point balance of every lane is exactly 0 in i128 after every
   step; in double within 1e-12, measured to 1e-16 as today.
6. **Overflow per lane.** A batch whose lane 3 exceeds its fixed point's range fails naming that
   field and the times between which it happened; the other lanes' words stay clear.
7. **Partitions.** The pass loop on 2 to 5 parts and the emulation in single, batched, equal the
   whole sweep per lane; a pass count is the most of its lanes'.
8. **The cells.** The gadoxetate and SPT cell studies with batched linked fields equal their pins
   (Strang today), the laws' balances included.
9. **Outputs.** The store of the shipped studies is byte-equal to today's but for the summary and
   the run's records (the scale ledger's rule N8).
10. **Kernels.** No instruction in double in the single kernels (the PTX test, extended to the new
    kernels), no local memory for KT up to 64 and KD up to 16 (the register test; `wavefront_walked`
    and its 256-byte frame exempt, Ruling B-e), and the
    variants compiled per `LANES` cached.
11. **The diffusion set, its classes and the interface.** A lane outside the diffusion set keeps
    the sweep's bits; lanes of equal \((\text{porosity}, d)\) fall in one class and share its
    prepared data; a test-only method behind `BatchDiffusion` (a fixed number of Jacobi sweeps, no
    reduction at all) runs a batch and closes the fixed-point balance exactly, so the interface
    and the application in flux form hold without any reduction.
12. **Memory.** The rule's test replaces the 64-byte one: set 10 trees at 200 um walking the bins
    with K = 1 (at most 64, three granules of margin as today), K = 4 and K = 16 within the rule.

### Benchmarks and acceptance numbers

Measured with the release CLI and the timing harness (`gpu_sweep_timings_on_set_10`), medians of
three alternating rounds against main, single precision unless stated. **(decided, Ruling B-b)**
The K = 1 gates on an RTX 4090 of hu-gpu; the many-field gates (K = 8 and K = 40) and the long
runs on hu-hpc's 80 GB cards (A100 or H100) through Slurm. **(decided, Ruling B-d)** The K = 1
gate is 80 ms unless the delay trees land before B2, when it is derived again from a fresh
Nsight Systems profile of the new step by Task 8's method; the many-field gates run in the beads
mode.

| Case | K | Today | Gate | Expected, and from what |
| --- | --- | --- | --- | --- |
| Set 1000 trees at 100 um, table, RTX 4090, the step | 1 | 89.2 ms | **at most 80 ms** (Ruling S9-a, Task 8) | 80 ms: the mid-size fronts' 32 ms per-cell term brought to their memory traffic at 72 % of the card; the record and the two rounds are what Task 8 points to |
| The same, 300 s end to end | 1 | 182 s (main) | at most 120 s (the scale design's target, recorded as a target under its rule N4) | |
| The same, peak bytes per voxel walking the bins | 1 | 62.2 | at most 64 | |
| Synthetic, set 10 beads at 200 um (2.5e7 voxels, 4700 fronts), all lanes diffusing by two sweeps, A100 80 GB or H100 (Slurm): the sweep per field | 8 / 40 | K passes | at most 1/4 / **1/10** of K = 1's | 10 to 25 times at K = 40: the latency regime's 16.7 times (cost model, 10 000 fronts of 2000 cells) and 26 times (architectures, 21.9M cells); the engine's per-value bytes are heavier, hence the floor of 10 |
| The same: the diffusion per field (sweep classes) | 1 / 8 | today's PCG by Jacobi at K = 1 | K = 1 no slower; K = 8 at least 1.25 times less | 0.169 and 0.141 against 0.195 ns |
| The same, a V-cycle variant (diffusion number about 5, one class) | 1 / 8 / 40 | today's PCG at K = 1 | at least 2.5 times less at K = 1, 3 times per field at K = 8 and 40 | 3.2, 4.0 and 3.6 (the spike) |
| The diffusion's accuracy against the exact implicit step ("The implicit diffusion") | | | the largest difference at most 1e-3 of the peak (sweeps) or 1e-2 (V-cycle), totals within 1e-3 | the spike's 4e-5 and 6.7e-3 per step |
| The same: the whole transport step per field | 40 | K steps | at most 1/5 of K = 1's | from the two rows above |
| Synthetic, set 10 beads at 100 um (2e8 voxels, 12 690 fronts), A100 80 GB or H100 (Slurm); the interim for set 1000 trees at 100 um, whose trees-mode gate moves to the delay-trees project | 8 | K passes | the sweep per field at most 1/3 of K = 1's | the 87.4M chain measured 3.6 times at K = 4 and 13 times at K = 40 per value |
| SPT lobule (2D, S and P, d 700, V-cycle), the mapped study, device | 2 | 2 passes | transport phase at most 0.7 of today's | the sweep about 2 times per field (latency-bound fronts), the diffusion 1.3 to 1.8 |
| The same on the CPU (4 threads) | 2 | | at most 0.85 of today's | shared rows, half-filled vectors |
| TPM models (Ruling B-f) | | | the shipped ones only: SPT (above) and gadoxetate with bile (below); the others are reported by the lobule track when they land | |
| Gadoxetate with bile, set 10 trees at 100 um with cells, A100 (Slurm) | 1 + 1 | 74.6 % transport | run no slower than today (at most 1.02), the two phases' streams reported | 0.8 to 0.95 of the transport from overlapping two latency-bound chains |
| Memory, set 10 trees at 200 um, bins | 1, 4, 16 | 63.4 (K = 1) | within the rule (Ruling B-a) | |

The synthetic case is the shipped set 10 beads study derived with K fields
(`scripts/slurm/derive_study.py`, extended with a `--fields K` option that copies the field with
distinct inflow delays, two diffusion coefficients and two porosities). It runs in the beads mode
(Ruling B-d). K = 40 at 100 um does not fit any card (149 GB by the rule); K = 8 at 100 um takes
about 46 GB, K = 40 at 200 um about 18.6 GB.

### Risks

1. **The fixed methods miss the accuracy gate somewhere** (a stiff, sharp field at a large
   diffusion number, as the lobule's at 5 um). Mitigation: the gate runs before the pins are taken
   again; two V-cycles are the named fallback per class; a miss stops for a ruling. Positivity is
   not guaranteed: the floor at 0 and its count stay, and the count is reported.
2. **K = 1 slower from the generality.** The lane arithmetic at `LANES = 1` is today's, but the
   record and the block size are new. Mitigation: K = 1 has the hardest gate (80 ms), measured
   first.
3. **Memory.** K fields cost K times today's per-field bytes (the operator is shared, so never
   more than K separate fields would), which caps K per card at 100 um to about 8. Mitigation: the
   rule, the diffusion tile, the early check; i32 amounts and sparse bricks are follow-ups.
4. **Atomics on K-wide rows.** The links' units go to `amount[n K + k]`; at K >= 32 a warp is one
   cell and cannot combine across cells. Mitigation: measured in B0 on set 1000's balls (some 3.35
   links per voxel); the integers' sums have no order, so a different combining changes no bit.
5. **The trees at K > 1 before the delay trees.** One block per 256 fronts with K times the
   threads. Mitigation: the trees-mode gates at K > 1 wait for the delay trees; correctness is
   tested now.
6. **Collisions on `sweep.cu`, `gpu.rs`, `device_plan.rs`, `cells.cu`** with DRIVEN, the delay
   trees and scale PR 4. Mitigation: the order of the work below, and the rule of no merge hold
   (whichever lands first, the others rebase).
7. **NVRTC variants.** A kernel per `LANES` and precision: compile time per new batch shape (some
   seconds each), cached on disk. Mitigation: the shapes are few (KT, KD from a small set).
8. **A batch takes the most passes of its fields** on several cards and blocks. Each repeated pass
   recomputes only changed cells; measured on the emulation before scale PR 4 relies on it.
9. **The summary's move** breaks every reader of `summary.json`: intended (Decided 3), and listed.

### The order of the work

**This project** (branch `feat/voxel-batched-transport`), each PR green on hu-gpu and reviewed:

- **B0, the spike (checkpoint).** Outside the engine, on hu-gpu: the real tissue kernel with the
  record and two rounds at K = 1 (does it reach the 80 ms path?), at K = 2, 3 (padded or not), 8,
  40; the block size; the links' pass with K-wide atomics on set 1000; the diffusion's passes at
  KD = 1, 4, 8, 16, read beside the diffusion spike's `diffusion.md`. Ends with KD's default set,
  in the ledger (its batched-CG gates are superseded by Decided 16).
- **B1, the CPU reference.** `PhasePlan` and `Lanes`; the batched sweep, pass loop, emulation,
  booking, the diffusion set, classes and tiles, the `BatchDiffusion` interface with the CG
  behind it; the run and the cells on batches; the summary's move. Files:
  `crates/voxel/src/transport/{mod.rs,plan.rs,sweep.rs,diffusion.rs,parts.rs,pass_loop.rs,wells.rs}`,
  `crates/voxel/src/partition/` (the emulation), `crates/voxel/src/run.rs`,
  `crates/voxel/src/run/{steps.rs,transport.rs,output.rs}`, `crates/voxel/src/cells/mod.rs`,
  `crates/voxel/src/observe/mod.rs`, `crates/contracts/src/voxel_summary.rs` and its schema, the
  viewer's About panel, the provenance record, `crates/voxel/tests/`.
- **B2, the device's sweep (with Task 9's levers).** The record, the two rounds, the lane
  mapping, the links' passes, the booking, the outputs' pass, the cells' and the observation's
  views, the memory rule. Files: `crates/voxel/kernels/{sweep.cu,cells.cu,observe.cu,pyramid.cu,reduce.cuh,common.cuh}`,
  `crates/voxel/src/transport/{gpu.rs,device_plan.rs,pyramid.rs}`, `crates/voxel/src/cells/gpu.rs`,
  `crates/voxel/src/observe/gpu.rs`, `crates/voxel/src/cuda/memory.rs`, the tests.
- **B3, the diffusion's method and its lanes.** The sweeps and the V-cycle replace the CG on the
  CPU and the device, with the accuracy gate and the pins taken again; then the device's
  diffusion over a batch's lanes. Files: `crates/voxel/kernels/{diffusion.cu,multigrid.cu,multigrid_fine.cu,vector.cu}`,
  `crates/voxel/src/transport/diffusion_gpu.rs`, the perfusion's multigrid callers at `LANES = 1`.
- **B4, the gates and the docs.** The acceptance runs on hu-gpu and hu-hpc;
  `docs/methods/voxel/{transport.md,solver.md,cells.md,observation.md,store.md}`, `docs/usage.md`.

**(call) How the four projects line up on the sweep's files.**

| Project | Starts | Touches | Waits for |
| --- | --- | --- | --- |
| This (B0 to B4) | now | above | nothing |
| Scale PR 3 | Task 8's commit b2e01ae6 (docs only) merges as PR 3 | `docs/methods/voxel/transport.md` | nothing; Task 9 is B2 (Ruling S9-a) |
| DRIVEN | its steps 1 and 2 (the shared crate `crates/driven`, the finite elements' guard, the model rewrite and the laws) now, beside this project | `crates/driven`, `crates/simulation/src/coupled/driven.rs`, `crates/voxel/src/cells/` (the model's laws) | its step 3 (the CPU's terms and pass loop) waits for B1; its step 4 (the device's terms, cells kernel and commit) waits for B2; both fill the reserved slots (`sweep.rs`'s and `sweep.cu`'s `update`, `book_terms`, `checkpoint` and `restore`, `run/steps.rs`) |
| Delay trees | its own design, now | `tree_wavefronts` and the trees' order removed (`sweep.cu`, `order.rs`, `device_plan.rs`, `plan.cu`), the terminals' queues | nothing: it writes and reads the terminals' `[node][K]` rows; whichever of it and B2 lands first, the other rebases (no merge hold) |
| Scale PR 4 (several cards) | after B2 | the exchange, `parts`, the cards | B2: it exchanges K-wide rows |

Reasons: B1 before DRIVEN's transport steps, because both rewrite the CPU's tissue update and the
run's step loop, and the batch is the unit DRIVEN repeats; B2 carries Task 9's levers because
Task 8 showed they are layout levers that the lanes change (a block size tuned at K = 1 would be
thrown away); the delay trees and B2 touch different kernels of `sweep.cu` and meet only at the
terminals' rows, which this design fixes.

## Open questions for the user

None. The two questions of this design's first version were answered by Rulings B-a (the memory
rule) and B-b (where the many-field gates run).
