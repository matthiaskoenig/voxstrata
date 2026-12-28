# The compartment equations of the vascular trees

Status: 2026-12-28, branch `feat/vascular-ode`, crate `crates/vascular` (used by the
voxel engine for `voxel.trees: "compartments"`, see [Coupled to the voxels](#coupled-to-the-voxels)). The transport of substances in vascular trees as compartment equations: one
well-mixed compartment per vessel edge, `du_i/dt = Σ_j c_ij u_j - d_i u_i`, inflow trees, a
terminal part and outflow trees. The solver comes from VascularTrees.jl (branch `rust-solver`,
`rust/vascular_solver`) and was evaluated and then rewritten in two rounds. Measured with
`spike/vascular-ode` (a workspace of its own, since it takes sbmlsim-core at v0.108.2) on the
vessel sets `Rectangle_quad_100`, `_1000` and `_10000` (4 trees; 1212, 12 012 and 120 012 edges),
a dose over 7 min, 16 min of transport, on a shared workstation (12th Gen Core i7-12700), one
pinned core unless threads are named. The tables are in `spike/vascular-ode/results/`
(`before/`, `after/`, `round2/`). The timings of a shared machine vary; the steps, errors and
amounts do not.

## Verdict

- **The Radau sweep stays, CVODES does not replace it.** The equations are linear and triangular
  in flow order, so one sweep solves the three stages of Radau IIA exactly, without Newton
  iterations or a factorization. Against CVODES of sbmlsim-engine (BDF, sparse direct solver,
  analytic Jacobian, restarted at every exchange) on the same trees, the original sweep was 4 to
  5.5 times faster at a smaller error; the two implementations of the equations agree to 1e-9.
- **Round 1 made the coupled run 18 times faster on one core**, 57 times on 8 threads (set 10000,
  exchange every 0.25 s: 44.9 s, then 2.44 s, 0.78 s on 8 threads).
- **Round 2: the trees and the terminals as one system have no error of an exchange.** At the
  same cost per step the error falls from 2e-3 to 2e-10, or the steps grow from 0.25 s to 12 s at
  an error of 5e-6: set 10000 in 0.059 s on one core.
- **The amounts are exact**: what entered less what left is what the system holds, to 4e-14 of
  the dose.
- **The exponential scheme is not worth keeping**, and the exchange of mean values is for the
  balance alone.

## The original solver against CVODES

Exchange every 0.25 s, one thread, tolerance 1e-6; the error is the largest difference to the
run at 1e-11, relative to the largest value.

| set | Radau sweep (step doubling) | error | CVODES | error |
|---|---|---|---|---|
| 100 | 0.30 s | 4.0e-9 | 1.50 s | 6.2e-7 |
| 1000 | 3.45 s | 5.4e-9 | 14.4 s | 7.5e-7 |
| 10000 | 44.9 s | 4.9e-9 | 248.8 s | 1.1e-6 |

The error of the exchange itself (values constant over a time step) is 2e-3 at 1.2 s and 4e-4
at 0.25 s: three orders of magnitude above the error of either integrator. So the steps within
a time step were far too accurate for what the coupling keeps.

## Round 1: the five places

The profile of the original solver (set 10000, 0.25 s): 97 % in the sweeps of the four trees,
65 % of the instructions in the 3x3 solve of every edge, 314 instructions per edge and sweep.

| place | change | effect |
|---|---|---|
| steps per exchange | a fixed number of steps (`SolverOptions::Fixed`), one by default | 1 sweep per exchange instead of about 6 |
| error estimate | the embedded estimate of order 3 in the same sweep, not step doubling | 1 sweep per step instead of 3 |
| the 3x3 solve of an edge | an operator per edge and step size, `U = m u0 + N g`, computed when the step changes | 12 products per edge, no division |
| the inputs of an edge | flat arrays in flow order, the inputs before the integrated edges | no lookups in the sweep |
| threads | a tree is a trunk and blocks of whole subtrees, the blocks on rayon threads, with the values of one thread to the bit | 3.1 times on 8 threads (set 10000) |

One fixed step per exchange of 0.25 s has an error of 1.3e-5 (set 1000), two steps 7.5e-7; both
are far below the error of the exchange.

| set 10000, exchange 0.25 s | seconds |
|---|---|
| original, tolerance 1e-6, 1 thread | 44.9 |
| original, 4 threads | 28.6 |
| one fixed step, 1 thread | 2.44 |
| one fixed step, 8 threads | 0.78 |

The steps by the error estimate are not faster than before inside the coupling: the inputs of
the outflow trees jump at every exchange, and the estimate resolves each jump (set 1000 at
1.2 s: 11.6 steps per exchange). They pay in the system of round 2, where nothing jumps.

## Round 2: the equations rewritten

**One system.** The inflow trees flow into the terminals and the terminals into the outflow
trees, so in that order the whole system is triangular as one tree is. `System` sweeps the three
and hands on the stage values, which is the Radau step of the whole system. The reference of
this round is the system at a tolerance of 1e-11.

| set 10000, one core | step | seconds | error | amount lost |
|---|---|---|---|---|
| coupled, values at the end | 1.2 s | 0.51 | 2.2e-3 | |
| coupled, values at the end | 0.25 s | 2.44 | 4.5e-4 | |
| coupled, mean values | 0.25 s | 2.47 | 6.0e-4 | |
| system, fixed | 0.25 s | 2.77 | 7.7e-13 | 4e-14 |
| system, fixed | 1.2 s | 0.58 | 2.4e-10 | 3e-14 |
| system, fixed | 6 s | 0.12 | 2.0e-7 | 4e-14 |
| system, fixed | 12 s | 0.059 | 4.9e-6 | 4e-14 |
| system, tolerance 1e-6, values every 2 min | 635 steps | 1.73 | 1.1e-8 | 4e-14 |
| system, tolerance 1e-4, values every 2 min | 207 steps | 0.57 | 7.3e-7 | 4e-14 |

On 8 threads the system takes 0.28 s at 1.2 s and 0.029 s at 12 s. Set 1000 on one core: 0.046 s
at 1.2 s (error 2.4e-10) and 0.005 s at 12 s (4.6e-6), against 3.45 s for the original solver.
A coupled run at a tolerance of 1e-9 keeps the error of 4.2e-4 (set 1000): it is the error of
the exchange.

**Exact amounts.** Over a step the amount a flow carries out of an edge is
`h Q Σ_s b_s U_s` with the weights of the method, the integral the method itself takes of the
equations. The dose which entered, less what left at the roots of the outflow trees, less what
the edges and terminals hold, is at most 4e-14 of the dose on all sets and step sizes.

**Several substances.** The substances share the operators, since no equation couples two of
them; the values lie `(edge, stage, substance)`.

| substances | 1 | 2 | 4 | 8 | 16 |
|---|---|---|---|---|---|
| set 1000, seconds per substance | 0.046 | 0.040 | 0.031 | 0.027 | 0.028 |
| set 10000, seconds per substance | 0.58 | 0.47 | 0.40 | 0.42 | 0.47 |

The small set gains 1.6 times, the large one 1.2 to 1.4 times: it is bound by the memory.

**The exchange of mean values** (`Exchange::Mean`) hands on the amounts which left a subsystem,
so the coupling by time steps loses nothing. Its concentrations lag half a time step more than
the values at the end, so their error is larger (6.0e-4 against 4.5e-4 at 0.25 s). It is for a
coupling which must keep the balance, as the one with the voxels.

**The exponential scheme** (`Scheme::Exponential`: every edge solved exactly for the inflow as
the parabola through its stage values) costs what the Radau scheme costs, is 10 to 1000 times
less accurate (order 3: 1.4e-4 against 4.9e-6 at 12 s) and loses 1e-6 of the dose. It should be
removed again.

Not pursued: eliminating the stiff edges algebraically (the sweep is L-stable and exact per
stage, so stiffness costs nothing), single precision and the GPU (the sweep is a dependency
chain along the flow and bound by memory, not by arithmetic).

## Coupled to the voxels

The voxel engine takes the solver for the trees of a run with `voxel.trees: "compartments"`
([The trees as compartments](../methods/voxel/compartments.md)): one compartment per vessel
segment on the graph and the flows of the run's perfusion (`Tree::network`, a network of
compartments with flows, inlets and outlets), one Radau step per step of the transport, the
amounts of a step handed over at the pieces of the terminals, which stay cells of the tissue's
sweep. The default stays the sweep over every vessel piece.

On set 10 at 400 um (2769 pieces: 52 compartments, 33 pieces and 33 interfaces in the sweep),
gadoxetate at 0.5 mM from an empty liver over 300 s with the liver model in every voxel, the
compartments against the sweep, on the CPU in double:

| At | Blood of the tissue | Lumen | Cells | Out at the venous root |
| --- | --- | --- | --- | --- |
| 5 s | +2.4 % | -4.7 % | +25 % | +45 % |
| 30 s | -0.08 % | +0.07 % | +0.3 % | -0.1 % |
| 300 s | 0.00 % | +0.12 % | +0.02 % | -0.01 % |

The arrival differs (52 tanks smear a front otherwise than 2736 pieces), the filled trees agree.
The balance closes in both (a residual of about 1e-15), and without cells both end at 0.5 mM
everywhere. The run time is the tissue's in both, 3.1 million voxels against 52 compartments or
2769 pieces; no difference was measurable under the load of the shared machine.

## What is open

- No run of the Julia reference on this machine (no Julia): the comparison is against CVODES
  and between the two forms of the equations.
- The trees are read from the Arrow tables of the vessel sets, not from a geometry store; the
  tree roles, inflow signals per substance and the standalone command are the next milestones.
- The coupling to the voxels is on the CPU, and one compartment per segment; the GPU side and a
  finer division of long segments are open.
- The liver models of voxstrata-models reach the engine through a top model with the phases of
  the liver template (`testdata/models/ged_icg_liver.xml`). The engine takes the hepatocytes'
  share from the model, so the phases need not fill the voxel; the CUDA side of this (the cells'
  and the observation's kernels) is changed with the CPU's but was not run, for want of a GPU on
  the machine of this work. The interstitium is a share of the whole voxel, not of its tissue.
