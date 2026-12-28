# The trees as compartments

A field is carried along the vessel trees of a voxels scene with `terminals: "trees"` in one of
two ways, which the study selects with `voxel.trees`:

| `voxel.trees` | The trees | Where |
| --- | --- | --- |
| `"sweep"` (default) | every vessel piece is a cell of the transport's implicit sweep | CPU and GPU |
| `"compartments"` | every vessel segment is a compartment of an ODE system beside the sweep | CPU |

Both take the flows of the perfusion, exchange with the tissue through the wells of the terminals
and their balls ([Perfusion](perfusion.md#trees-mode-terminals-as-wells)), and carry a field along
a tree by advection alone, a passive substance in the lumen. They differ in what a tank is and in
how it is integrated in time.

## What the sweep does

The rasterizer cuts every segment of a tree at the faces of the voxels, and each part, a **piece**,
is a cell of the finite volumes beside the tissue's voxels: its storage is its lumen, its faces are
the edges of the graph with the perfusion's flows, and the piece of a terminal is linked to the
voxels of its ball. One step solves, for every cell \(c\) with the in-flows \(Q_f\) and the values
\(v_f\) they carry,

\[
S_c\,(u_c' - u_c) = \Delta t \sum_{f\ \text{into}\ c} Q_f\, v_f - \Delta t\, q_{\text{out}}\, u_c'
\]

([Transport](transport.md#the-implicit-step)): first-order upwind in space and backward Euler in
time. The values \(v_f\) are the new values of the cells upwind, so the system is triangular in
the order of the flow, and one pass along it, the sweep, solves it exactly: the arterial and
portal pieces from the roots down, the tissue, then the venous pieces up to the root. There is no
limit on the step, and what a piece takes in a step is what its upwind neighbour gave, so the
amounts balance to rounding.

In this scheme a piece is a mixing tank of the step. A front which passes a chain of pieces is
smeared by the chain (the pieces as tanks in series) and by the step (backward Euler, about
\(\sqrt{\Delta t\,\tau}\) on a transit time \(\tau\)); both are errors of the scheme, not physics.
The resolution of a tree is that of the grid: the same tree has more pieces on a finer grid.

## The compartment equations

With `"compartments"` every segment of a tree is one well-mixed compartment, whatever the grid:
its volume \(V_i\) is the lumen of its pieces, and it takes the concentrations of what flows into
it,

\[
V_i\, \frac{du_i}{dt} = \sum_{j \to i} Q_{ji}\,(u_j - u_i),
\]

with the flows \(Q_{ji}\) of the perfusion between the segments and, at a root, the inflow
concentration of the field. This is the 0D model of a vascular tree of
[vascular_trees.jl](https://github.com/matthiaskoenig/vascular_trees.jl), here on the graph and
the flows of the run. The form with the in-flows alone keeps a constant: where the flows into a
compartment are not the flows out of it to the last digit (the perfusion's residual), a field at
one concentration stays there, and what the flows do not carry on is booked with the continuity,
as the sweep books it.

The system is linear and triangular in the order of the flow. `crates/vascular` integrates it
with the Radau IIA method of three stages (order 5, L-stable) in one step per step of the
transport: along the flow each compartment's three stage values follow from its value and the
stage values of the compartments upwind by a 3 x 3 operator per compartment, computed once for
the step size. There is no Newton iteration, no linear solve and no limit on the step from the
small compartments. The lanes of a batch (its fields) share the operators.

## The coupling to the tissue

The pieces of the terminals, which hold the wells, are no part of a compartment: they stay cells
of the sweep, so the exchange with the voxels of a ball is the sweep's own. The transport is
planned on the graph cut to these pieces. Where an edge of the graph joins a piece of a compartment
and a piece which was kept, the kept piece has a boundary face with the edge's flow, an
**interface**. On set 10 at 400 um the three trees of the blood are 2769 pieces: 52 compartments,
and 33 pieces with 33 interfaces in the sweep.

A step from \(t\) by \(\Delta t\):

1. The trees which feed the tissue (the arterial and the portal tree) are integrated over the
   step, their roots at the inflow concentration of the field, sampled as the sweep samples it
   (`voxel.inflow_sampling`).
2. The amount \(A\) which left a tree at an interface of flow \(Q\) over the step, the integral of
   \(Q u\) by the quadrature of the method, enters the sweep as the concentration
   \(A / (Q\,\Delta t)\) of that boundary.
3. The sweep steps the tissue and the kept pieces, then the diffusion and the cells follow as in
   any run.
4. The amount the sweep handed to a tree at an interface (the venous tree, at the pieces of its
   terminals) is the tree's inflow of the same step, again as \(A / (Q\,\Delta t)\), and the trees
   which feed no interface are integrated over the step.

The trees of both phases are taken so: the blood's (A, P and V) and, in a study with bile, the
biliary tree, whose terminals collect from the tissue (on set 10 at 1000 um 19 compartments, 11
pieces and 11 interfaces).

Nothing lags where the flow runs one way through the trees and the tissue; a tree which both
takes from the tissue and feeds it (a tree whose terminals drain and feed) takes what the tissue
gave one step later, and the amount on its way counts in the lumen meanwhile.

**Conservation.** An amount which left the one side of an interface entered the other. The
totals of a field are those of the whole graph: the amount in the lumen is that of the kept
pieces and of the compartments, the inflow and the outflow are those of the roots, and the
continuity holds, beside the sweep's, what the flows of a compartment do not carry on and the
rounding of the integration (the stage equations are solved to rounding of the values, which is
below 1e-12 of the throughput in the amounts). The balance closes as the sweep's: a residual of
about 1e-15 on the cases below.

**Outputs.** A run writes what it writes with the sweep: the value of every piece of the graph
(`vessels/<field>`, a piece of a compartment at the compartment's value), the lumen of the voxels
in the regions and the signals, and the totals at the roots.

## Against the sweep

The gadoxetate study of the trees with the liver model in every tissue voxel
(`vessels_10_ged_trees_cells.study.json`: set 10 at 400 um, 3.1 million cells, a constant inflow
of 0.5 mM at both roots from an empty liver, 300 s in steps of 0.25 s) and the same study with
`"trees": "compartments"` (`vessels_10_ged_trees_cells_compartments.study.json`), both on the CPU
in double:

| At | Blood of the tissue | Lumen | Cells | Out at the venous root | MRI of the tissue |
| --- | --- | --- | --- | --- | --- |
| 5 s | +2.4 % | -4.7 % | +25 % | +45 % | +0.02 % |
| 15 s | -0.5 % | -0.4 % | +1.5 % | +0.3 % | +0.04 % |
| 30 s | -0.08 % | +0.07 % | +0.3 % | -0.1 % | +0.05 % |
| 60 s | 0.00 % | +0.15 % | +0.12 % | -0.06 % | +0.04 % |
| 300 s | 0.00 % | +0.12 % | +0.02 % | -0.01 % | +0.01 % |

The values are the compartments' amounts relative to the sweep's. The two differ while the front
passes: 52 tanks smear it otherwise than 2736 pieces, so the first agent reaches the tissue and
the venous root earlier and the bulk a little later (at 5 s the outflow is 4 % of the inflow so
far, and the 45 % are of that). Once the trees are filled, they agree to about 0.1 %; what remains
is the cells, which took up a little more during the arrival and give it back slowly. Without
cells (`vessels_10_ged_trees.study.json` and its variant) both runs end at 0.5 mM in every piece
and every voxel, and the amounts and the outflow agree to 1e-4 from 60 s on.

A bolus shows the difference where it is largest. The ICG of the combined study
(`vessels_10_ged_icg_trees_cells.study.json`: the same trees and grid, the liver models of
gadoxetate and ICG in one top model, 0.02 mM of ICG at both roots from 2 s to 10 s, then falling)
with the compartments against the same study with the sweep:

| | Compartments against the sweep |
| --- | --- |
| Peak of the blood of the tissue (10 s) | -1.7 % |
| Peak of the lumen (10 s) | -1.5 % |
| Out at the venous root at 5 s, 10 s, 20 s | +58 %, +3.4 %, -0.9 % |
| In the cells at 5 s, 10 s, 20 s | +29 %, +1.1 %, -0.5 % |
| From 60 s on: blood, cells, outflow | within 0.06 % |
| From 60 s on: lumen | +1.4 % falling to +0.7 % |
| In the bile of the tissue at 20 s, 60 s, 300 s | +2.7 %, +0.7 %, +0.1 % |

The fewer and larger tanks flatten the bolus a little more than the pieces and let its first part
through earlier; the lumen holds a little more while the inflow falls, each segment at the value
of its outlet. Both balances close to 1e-15.

The run time is that of the tissue in both: on this grid the sweep, the diffusion and the cells
of 3.1 million voxels take the step, and the trees are 2769 cells of the one or 52 compartments of
the other. No difference was measurable on the shared machine the runs were made on (the same
study took 180 to 540 s of transport from run to run under other load).

**Which to take.** The sweep is the reference of the engine: it runs on the GPU, and its trees
refine with the grid. The compartments are the 0D model of the trees: the same tree on every grid,
integrated at order 5, and the model which also runs alone, without tissue
(`crates/vascular`, [The compartment solver](../../results/2026-12-28-vascular-ode.md)). Neither
is plug flow: for the exact delays of the paths see [The trees as delays](trees.md), which are not
coupled to a run yet.

## Limits

- On the CPU: a study with `"compartments"` runs there with `--device auto` and is refused with
  `--device cuda`.
- For the advected fields of a study. A field without advection moves nothing along a tree and
  is planned on the whole graph.
- One step of the method per step of the transport, without error control: the step is the
  study's `time.dt`, as for the sweep.
- `Transport::state` and the sweep's own cells are those of the cut graph; the readers a run
  uses (the pieces, the amounts, the boundaries and their totals) are those of the whole graph.

## In the code

| Part | Where |
| --- | --- |
| The compartments of a tree as a network, the Radau sweep | `crates/vascular` (`Tree::network`, `TreeIntegrator`) |
| The cut graph, the interfaces, the coupling of a step, the books | `crates/voxel/src/transport/compartments.rs` |
| The step with the coupling, the readers of the whole graph | `crates/voxel/src/transport/mod.rs` (`Transport::with_compartments`) |
| The study key | `crates/contracts/src/voxel.rs` (`TreeTransport`) |
| Tests | `crates/voxel/tests/compartments.rs`, `crates/vascular/tests/solver.rs` |
