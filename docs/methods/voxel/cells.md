# Cell models on the GPU

!!! success "Implemented on the GPU and on the CPU"

    The `cuda` target of sbmlsim-core, available since 0.69.0 (current release 0.74.0), generates
    the Rodas3 kernel described below from an SBML model. Its coupling to the voxel transport
    (Strang splitting, the closed voxel, the conservation projection) runs where the transport
    runs: on a CUDA GPU a thread per tissue voxel in the run's precision, the model's source and
    the coupling compiled together at run time; on the CPU in double, the same source compiled
    on the host (`crates/voxel/src/cells/`, `crates/voxel/kernels/cells.cu`). The cell studies
    of `testdata/studies/voxels` run the gadoxetate model in every tissue voxel of set 10, with
    the MRI of the hepatocytes ([Observation](observation.md)).

Every voxel holds a cell model: the hepatocytes of the voxel and the blood they exchange with.
The first model is the liver model of gadoxetate (`testdata/models/gdeobdtpa_liver.xml`, five
states: uptake from the plasma by OATP1B1 and OATP1B3, export back to the plasma by MRP3 and into
the bile by MRP2), the model the finite element study couples
([Example studies](../../examples.md#gadoxetate-through-the-tissue)). The finite element engine
integrates such models per element with CVODE or a Rosenbrock QFunction
([Cell models](../cells.md)); at 1.5e9 voxels the voxel engine needs one model instance per GPU
thread instead.

## The ODE per voxel

Each voxel \(v\) integrates its own initial value problem

\[
\frac{d\mathbf{y}_v}{dt} = \mathbf{f}(t, \mathbf{y}_v, \lambda_v),
\]

with the states \(\mathbf{y}_v\) of the model and the parameters \(\lambda_v\) of the voxel. The
model's compartments are the voxel's phases in units of the voxel's volume \(H = h^3\): the plasma
`Vext` is the voxel's blood share \(\phi\, \theta\), the liver `Vli` its hepatocytes' \((1 - \phi -
\beta)\, \theta\) and, in the variant of the bile phase, the bile `Vbi` its bile share \(\beta\,
\theta\) (\(\phi\) the porosity of the field, \(\beta\) the study's `bile.fraction`, 0 without bile,
\(\theta\) the tissue fraction). In litres these are the voxel's \(\phi\, \theta\, H\), \((1 - \phi
- \beta)\, \theta\, H\) and \(\beta\, \theta\, H\) times \(10^{-15}\) L per um^3
(`voxel::cells::LITRES_PER_UM3`, the one conversion). The shares give the concentrations of those
litres because each extensive rate is homogeneous of degree 1 in its compartments' sizes and
amounts: scaling both by \(c\) scales the rate of each species by \(c\) and leaves its
concentrations unchanged. A dimensionless fraction and its rate both have degree zero.
The gadoxetate model is: each rate law is proportional to `Vli` (the uptake
`GEDIM_OATP1B1` and `GEDIM_OATP1B3`, the export `GEDEX2PL` and the excretion `GEDEX`). The load of a
cell model checks it from the form of the math, not from values at a point: the compartments and the
amounts are of degree 1, ordinary parameters of degree 0, a product adds its factors' degrees, a sum, a
maximum or the pieces of a `piecewise` take the one degree of their terms, a comparison takes two
sides of one degree, any other function terms of degree 0. It refuses a reaction's rate of another
degree than 1 (a rate rule's of another than its state's), naming the reaction, so a threshold on an
amount or a volume (a `piecewise` on `V S > 1e-6`, a `max` with a number), which would take one
branch at the voxel's scale and the other in litres, is refused too. So the model's amounts are per
voxel volume: times \(H \cdot 10^{-15}\) they are mmol, and an amount of the engine in mM um^3 times
\(10^{-15}\) is one in mmol. The species `ged_ext` of the model is the blood concentration of the
field `ged`; with the bile phase the species `ged_bi` of the variant below is the bile
concentration of the bile's field `ged_bile`. `cells.species` links any number of species, each
to a field of its own: species of `cells.volumes.blood` to fields of the blood phase (at least
one, all of one porosity, the cells' one blood compartment) and species of `cells.volumes.bile` to
fields of the bile phase; the SPT model links `S_ext` to the field `S` and `P_ext` to `P`.

**Constants at 0.** A parameter of the model of the value 0 which neither the study's
`cells.parameters`, an assignment rule nor an initial assignment sets is 0 in the CUDA source
and in the check above, of every degree: a reaction it switches off (the SPT model's exchange of
`S_ext` and `P_ext` with the body, `f_tpm` 0) is 0 at every scale and loads. The same parameter
set by the study is a point parameter, its value the study's, and is checked by its form: a rate
it multiplies must be of degree 1 whatever its value.

**Whole-voxel reference.** An optional SBML compartment
[`cells.volumes.voxel`](../../contracts.md#voxel-volumes-and-outputs) or the conventional
`Vvoxel` represents the entire cube, including any lumen. Its normalized size is one on
the CPU and CUDA. An initial assignment may size a compartment or extensive input
proportionally to this reference. The loader checks degree one with the whole voxel as
the only extensive input, then divides the initial value by the reference size in litres.
For example, a volume of 0.1 times `Vvoxel` stays 0.1 internally. Its physical volume is
1e-10 L at 100 um and 8e-10 L at 200 um. Transport supplies the sizes of the linked
phases. An explicit reference binding checks initial phase ratios against the tissue
shares before multiplication by the tissue fraction.

**Phases which do not fill the voxel.** Without the reference the hepatocytes are the rest of the
tissue beside the blood and the bile, \(1 - \phi - \beta\). With the explicit binding
`cells.volumes.voxel` the model states its phases as shares of its voxel, and they need not fill
it: the blood's and the bile's share must be the transport's (the field's `porosity`,
`bile.fraction`), and the hepatocytes' share \(\sigma\) is the model's, at most the rest. The
hepatocytes of a voxel are then \(\sigma\, \theta\, H\), in the model's sizes, the amounts and
means of the cells, the images weighted by the cells and the MRI and CT alike, on the CPU and in
the CUDA kernels. What remains of the tissue, \(1 - \phi - \beta - \sigma\), is no compartment
of the transport or of the cells: in a liver the erythrocytes and the cells which are no
hepatocytes, and volumes of the model beside the phases such as an interstitium, which is a
share of the whole voxel. A study whose model states the rest as its hepatocytes runs as before,
and a share above the rest is refused at load, naming it. The integrator's absolute tolerance
takes the lesser of \(\phi\) and \(\sigma\).

**The start.** The engine starts every voxel from the model's start at its default sizes, a
species at that concentration in its compartment of the voxel and any other state at that value.
Apart from the reference scaling above, a start which read a compartment's size or an amount, directly or through other starts and
assignment rules, would start the voxel elsewhere than the model at the voxel's sizes (an amount
of the hepatocytes set to twice the plasma's volume, a parameter or a compartment set from a
volume), so the load refuses it, naming the start and what it reads. Allowed are a species'
initial concentration, or an initial assignment of one from numbers and parameters, times its own
compartment, and an assignment rule, which the model evaluates at the voxel's sizes (its degree
checked as the rates' are). A parameter of `cells.parameters` takes the study's value in the
start too: the model's start is evaluated with it, its own start in the model replaced, so a
species whose initial concentration is such a parameter starts at the study's value. Each entry
of `cells.parameters` names a parameter of the model which no assignment rule sets: an id the
model does not have, a state of the model (of a rate rule, say) and a parameter an assignment
rule sets (the rule would override the study's value at every point) are refused at load, naming
the entry's key.

**One-dimensional sinusoid.** A perfused `avascular` channel one voxel wide on both
transverse axes accepts `cells.parameters` tables and replacements over the map
`zonation`. For N voxels between the two pressure faces, the centre of voxel i has
coordinate (i + 0.5) / N, counting from zero at the high-pressure inlet. Reversing
flow reverses this coordinate. The pressures must differ. A run using the map writes
it to `properties/zonation` in the Zarr store. A uniform channel needs no map.

**Parameters per voxel.** On a lobules scene a parameter of `cells.parameters` may be a table over
the lobules' zonation, and a `replace` may be over it too (`voxel::cells::CellParameterValue`).
Each cell takes it at the zonation of its voxel, the lobules' relative position at the voxel's
centre ([Lobules](geometry.md#lobules)): the table at that value, and `replace.value` at it where
the value is above `replace.above`. The finite elements take the mean of the map over an element
(`mean > above`); a voxel's value is its own. The SPT study's `position`, the table `[[0, 0], [1,
1]]`, is the zonation itself in every voxel, its `protein_ext`, `[[0, 0.1], [1, 1]]`, is \(0.1 +
0.9\,z\). The values are computed once, in double, when the cells are made (`Cells::new` takes the
zonation per voxel of the grid): on the CPU per cell in the cells' order, on a CUDA device per slot
rounded to the cells' `REAL`, 4 bytes per voxel and mapped parameter in single and 8 in double. The
point parameters take them in place of the study's number, so the device in double reads the
CPU's bits. All tables of the parameters name one map; a model with a table needs its map (a
voxels scene has none and refuses tables in the study). A mapped parameter has no one value for
the start: its own start in the model is dropped as for any study parameter, and a start which
reads it, directly or through an assignment rule, is refused at load, naming the start and what it
reads (every voxel starts from one start). An assignment rule which reads it is evaluated per
voxel and is allowed.

A species in an independent auxiliary compartment sits in a compartment of a fixed size, the model's default in
litres in every voxel, which the engine gives the model as that many litres over the voxel's,
\(V / (H \cdot 10^{-15})\): the plain model's bile `ged_bi` in `Vbi` = 1 L and its intestinal
lumen `ged_lumen` in `Vlumen` = 0.1 L. Their images `cells.ged_bi` and `cells.ged_lumen`
([result/5](../../contracts.md#result5)) are concentrations in those litres. The model of the
bile phase, `testdata/models/gdeobdtpa_liver_bile.xml` (generated from the plain model by
`scripts/models/bile_variant.py`), drops the pass-through of the bile into the intestinal lumen
(`GEDBIEX`, `ged_lumen`, `Vlumen`): its excreted gadoxetate stays in the bile, the voxel's
\(\beta\, \theta\), and `ged_ext`, `ged` and `ged_bi` are one conservation law, which lets the
cells link `ged_bi` to the bile's field ([The gadoxetate
model](gadoxetate.md#the-coupling-over-a-split-step)).

**Tolerances.** `cells.atol` is a concentration in mM. The integrator's absolute tolerance, one
number for every state of every voxel, is `cells.atol` times the lesser share of the blood and
the hepatocytes, \(m = \min(\phi, 1 - \phi - \beta)\). A state of a phase of the share \(s\) in a
voxel of the tissue fraction \(\theta\) is then controlled at the concentration tolerance
\(\text{atol}\, m / (s\, \theta)\): at most `cells.atol` \(/ \theta\) in the blood and the
hepatocytes (`cells.atol` itself in their lesser share of a voxel all tissue), and
\(\text{atol}\, m / (\beta\, \theta)\) in the bile, which the minimum leaves out: with \(\beta\)
far below the others (0.005 against 0.15 at the defaults) it would tighten every state by their
ratio, 30 times, for bile concentrations already controlled to \(3 \cdot 10^{-8}\) mM, far below
their values (the relative tolerance still binds). For the states of the blood, the hepatocytes
and the bile the error control does not depend on the voxel's size: a voxel of 100 um takes the
same steps to the same concentrations as one of 400 um, and in `float` one of 20 um (a blood of
about \(10^{-12}\) L) the steps of one of 400 um (the tests
`the_cells_take_the_same_steps_at_any_voxel_size` and `the_float_cells_hold_at_20_um`). A state
of a compartment of a fixed size is not: its size in units of the voxel's volume grows as the
voxel shrinks, so its concentration is controlled at `cells.atol` \(m\) over that size, tighter
in a smaller voxel (for the plain model's bile of 1 L at 100 um about \(10^{-19}\) mM). In the
gadoxetate model those compartments are sinks no rate reads back, so the steps do not change
with the voxel.

## Rodas3

Uptake models are stiff (fast transport across the membrane against slow export), so the
integrator is implicit: Rodas3, a Rosenbrock method of 4 stages, order 3 with an embedded
solution of order 2, stiffly accurate, with \(\gamma = \tfrac12\), in the formulation and with the
coefficients of the Kinetic PreProcessor ([Sandu et al. 1997](#references); Rosenbrock methods in
[Hairer and Wanner 1996](#references), section IV.7). A Rosenbrock method solves one linear system
per stage with one matrix per step, and no Newton iteration. A step of length \(\delta\) from
\(t\) computes

\[
\left( \frac{1}{\gamma \delta} I - J \right) \mathbf{K}_i
= \mathbf{f}\!\left( t + \alpha_i \delta,\; \mathbf{y} + \sum_{j<i} a_{ij}\, \mathbf{K}_j \right)
+ \sum_{j<i} \frac{c_{ij}}{\delta}\, \mathbf{K}_j + \delta\, \gamma_i\, \partial_t \mathbf{f},
\]

\[
\mathbf{y}_{\text{new}} = \mathbf{y} + \sum_i m_i\, \mathbf{K}_i,
\]

for the stages \(i = 1, \dots, 4\) with the method's coefficients \(\alpha_i\), \(a_{ij}\),
\(c_{ij}\), \(\gamma_i\), \(m_i\), with the Jacobian \(J = \partial \mathbf{f} / \partial
\mathbf{y}\) at the start of the step. The error of a step is the root mean square of the last
stage scaled by \(\text{atol} + \text{rtol} \max(|y|, |y_{\text{new}}|)\); a step is accepted at
an error of at most 1, and the next step is \(\delta \cdot 0.9\, \text{err}^{-1/3}\), bounded to
\([0.2\delta, 6\delta]\). A voxel near steady state takes about one step per coupling interval.

**Sparse LU in straight-line code.** The matrix \(I/(\gamma \delta) - J\) has the sparsity of the
model's Jacobian, which sbmlsim-core knows exactly from the SBML. The generator orders the states
by minimum degree on the symmetrized pattern, adds the fill of the elimination in that order and
writes the factorization and the triangular solves as straight-line code over the nonzero slots:
no loops over a pattern, no pivoting, no division in the solve (the factorization leaves the
reciprocals of the pivots). A zero pivot gives a step that is not finite and so a rejected step,
after which the diagonal \(1/(\gamma \delta)\) grows. Every work array has a size known at compile
time: no allocation and no shared memory, one thread per voxel.

**Precision.** The kernel is generated once in a floating type `REAL`, compiled at run time in
`float` or `double`. A throwaway spike on an RTX 4090 found that Rodas3 in `float` at rtol 1e-4
has the error of `double` at the same tolerance: the tolerance, not the rounding, sets it. CVODE
on the GPU was ruled out in that spike (3 to 6 times slower than Rodas3, about 94 KB per voxel,
and wrong in single precision). The release of sbmlsim-core measures a 7-state cell model of its
own test data at a million points in `float` at 6e-5 s per coupling interval of 5 s on that
GPU, and a 27-state glucose model at 1.2e-3 s.

## Coupling: Strang splitting

The cells and the transport are coupled by Strang splitting ([Strang 1968](#references)) over a
split step \(\tau\) (5 s, as in the finite element study): half a step of transport, a whole step
of the cell models, half a step of transport. The split steps keep to the multiples of \(\tau\)
from time 0; an output time inside one ends it there. The curve step of the totals is a whole
multiple of \(\tau\) (by default \(\tau\)), so curve times cut no split step.

<figure class="vx-figure">
--8<-- "methods/voxel/strang.svg"
<figcaption>One split step from t to t + τ. The transport moves the blood over the first half
step (1); the cell models then run over the whole step in every voxel, closed, from the blood the
transport left (2); the transport finishes the step (3). The next split step starts from its
result.</figcaption>
</figure>

During the cell step each voxel is closed: each linked species is a dynamic state of the model
holding the voxel's amount of its field (`ged_ext` its blood, with a bile link `ged_bi` its bile),
and the exchange with the cells is the change of each field's amount over the step, so the mass
balance closes by construction. With the voxel's volume \(H = h^3\), its blood volume
\(S_{\text{blood}} = \phi\, \theta\, H\), its bile volume \(S_{\text{bile}} = \beta\, \theta\, H\)
and the transport's concentration \(u_l\) of the field of the link \(l\), the field holds the
amount \(A_l = S_{\text{phase}(l)}\, u_l\) (in single precision on a device the transport's amount
of the voxel in fixed point, [Transport](transport.md#precision-balance-and-determinism), which
keeps what the rounding of \(u\) leaves out; a few units below 0 taken as 0). Each linked species
starts the step at \(y_l = A_l / H\), the other states where the voxel's last step left them, and
the total \(T_j = \sum_{k \in j} w_k\, x_k\) of every conservation law \(j\) of the model is taken
in double before the step, \(x_k = A_l / H\) in double for a linked state, else \(y_k\). In the
order of operations of `voxel::cells::coupling::couple`:

```text
per link l:  A_l = S_phase(l) * u_l + register_l (double);  y[state_l] = REAL(A_l / volume)
T_j        = sum_{k in law j} w_k * x_k, x_k = A_l / volume for a linked state, else y_k
integrate; species below 0 -> 0; each law j: scale its states but its closing link by T_j / s_j
links that do not close (in link order): A'_l = volume * y[state_l]; write back (single: rint)
closing link c of law j: A'_c = volume * (T_j - sum_{k in j, k != c} w_k * y'_k) / w_c,
  y'_k of another link the value its written-back amount gives (single: after the rint)
A' <= 0 -> u = 0, booked from the amount as it was
```

The closing link of a law is its first link of the blood phase, else its first link: it takes
what the law leaves for it,

\[
A_c' = H\, \frac{T_j - \sum_{k \in j,\, k \ne c} w_k\, y_k'}{w_c}, \qquad
u_c' = \frac{A_c'}{S_{\text{phase}(c)}} \quad (0 \text{ where } A_c' \le 0),
\]

and every other link of the law, and a link in no law, the model's species as the projection
leaves it, exactly,

\[
A_l' = H\, y_l, \qquad u_l' = \frac{A_l'}{S_{\text{phase}(l)}} \quad (0 \text{ where } A_l' \le 0).
\]

The voxel's exchange with its cells over the split step is \(A_l - A_l'\) per field, and its total
of each law is exact by construction to the rounding of double. The gadoxetate models link one
species of the blood, which closes its law, and in the bile variant one of the bile in the same law;
the SPT model links `S_ext` and `P_ext`, both in the law `S_ext + S + P + P_ext`, which `S_ext`
closes: `P` takes the model's `P_ext`, `S` the rest of the pool. The projection (below) scales every
state of the law but the closing link by \(T_j / s_j\), the links that do not close included, so the
remainder is \(A_c' = H\, T_j\, y_c / s_j \ge 0\) up to rounding, as with one link. A remainder
\(A_c' \le 0\) is that rounding where \(y_c\) is 0 (all of `S` converted to `P` in a voxel, or
`S_ext` clamped from below 0): it is read as 0, \(u_c' = 0\) and the exchange booked from the amount
as it was, so the field never goes below 0 and the law and the balance stay closed to that rounding
(the test `the_closing_link_at_0_keeps_the_law`: no `S` in the blood, a remainder of 0 mM um^3
against a pool of \(6.75 \cdot 10^8\); \(-1.1 \cdot 10^{-7}\) while the projection left `P_ext`
out). Scaling the cell's states alone would not: where the clamp of an undershoot raises \(s_j\)
above \(T_j\), `P_ext` would keep its share of the excess and the remainder be \((T_j\, y_c - w_P\,
y_P\, (s_j - T_j) / w_c) / s_j\), below 0 where `S` is used up in the blood, the lobule's usual
regime; read as 0 it would create `P`'s share of the excess every split step (the test
`a_closing_link_drained_below_0_keeps_the_law`: S at 1e-5 mM and a fast conversion, 1.1e-12 of the
law per voxel and split step; with the projection of every state but the closing link, 0 to the
rounding of double).

**Single precision.** On the CPU in `float` (`couple` of `f32`, the reference of the device's
operations) each field keeps a register of what the rounding of \(u'\) to `float` leaves out of
\(A'\), so the amount written back is \(A'\) exactly and \(y_k'\) of a link that does not close is
\(y_k\). On a device in single precision each field's amount is written back as
\(\text{rint}(2^{e_l} A_l')\) in its transport's fixed point and the exchange booked in its units,
so each transport's balance in fixed point stays exactly 0 with the cells; the closing link takes
\(y_k'\) of every other link from its amount after that write-back, so it takes their rounding and
the voxel's pool keeps it. An amount a few units below 0 (the rounding of a voxel's diffusion where
its value is 0) is read as 0: the exchange is still booked from the amount as it was, old less new,
so the transport's balance stays exact, and the fields and the cells together gain those few units,
some \(2^{-61}\) of the total amount each time. A field the cells feed (a link that does not close
its law) takes the scale of its fixed point from the largest initial or inflow concentration of the
other fields of its law in its own units, \(c_k\, |w_k / w_l|\) (for a link in no law, of every
other linked field in the units of the state of its law with the least coefficient), times 128 in
the bile phase: `P` of the SPT model takes `S`'s 5 mM, `P` of a law `2 S + P` 10 mM, the bile 128
times the blood's largest; an amount past its range fails the run naming the field ([The transport,
precision](transport.md#precision-balance-and-determinism)).

**The balance.** The closing field's totals count its law: `<id>.amount.cells` is the closing
field's amount in the cells, \(H \sum_v \sum_{k \in j,\, k \text{ not linked}} (w_k / w_c)\, y_k\),
and its `<id>.residual` counts every other linked field of the law at its amounts, boundaries and
continuity times \(w_l / w_c\) (`P`'s in `S`'s units, the bile's in the blood's). So
`S.amount.cells` of the SPT model, and its `region.<r>.S.amount.cells`, are not `S` alone: they hold
the law's states in the hepatocytes, `S` and `P` there, in `S`'s units. The other linked fields have
no `.amount.cells` and no residual of their own, and the summary gives them the closing field's. A
field linked in no law keeps a balance of its own: no law keeps what the cells take of it, so each
split step the cells book what they gave it in each voxel, \(S u' - S u\), summed per fixed brick of
the grid, and its `<id>.residual` is `amount - amount(0) - inflow + outflow - continuity -
exchanged` with `<id>.exchanged.cells` that amount since time 0 (below 0 where they took; a decaying
species: 1.4e-16, where the balance without the term is off by 6e-2).
On a CUDA device the cells read each linked field through a table of its arrays, 48 bytes per link:
the fields of the blood phase share the cells' flows and so their order of the tissue voxels, those
of the bile share the bile's flows, whose slot of each voxel the cells keep, 4 bytes per voxel once,
for all fields of the bile. A field linked in no law adds 8 bytes per voxel, what each cell gave it
in the split step, which the cells sum per fixed brick as the CPU does (in single precision the
units the cell wrote back less those it read, over the fixed point's scale, so the field's balance
in mM um^3 closes as its fixed point does). The cells on a CUDA device couple any number of links of
either phase, the CPU's model for model: in double within 1e-10 of the CPU (the SPT model on set 10
beads at 1000 um, a decaying species in no law on set 10 trees at 1000 um).

Bead voxels and voxels without tissue hold no cell. On the CPU the step is
`voxel::cells::coupling::couple`, which the CUDA kernel repeats operation for operation. The cells
of a run step in pieces on the threads of the pool, 16 pieces per thread whatever the number of
cells, each piece block after block of 16 cells: the points of a block are made as `couple` makes
a point, integrated in one call of the host build's loop over the points (which copies each point
out of the arrays and keeps its own step control, so a point's bits do not depend on its block)
and closed as `couple` closes a point. The fields are read and written in the rows of their
batches, the working arrays are made once per thread, and what every voxel shares (the tolerances,
the length of the step, the point parameters which are no phase, neighbourhood input or mapped
value) is computed once, so a split step allocates nothing per cell and does no serial work over
the cells. A cell's step does not depend on its piece, so the cells are the same bits on any number
of threads. No cell is skipped: the integration from a state is a function of the point alone, but
in a run no two cells hold the same point (the transport leaves every voxel its own
concentrations), and nothing in a model says that a state stays where it is. The time of the
step is the integration's: on set 10 with trees at 400 um (2.97e6 cells of the gadoxetate and ICG
model, split steps of 5 s at rtol 1e-4) a cell takes about 40 step attempts per split step, some
0.3 us of a core each, and the CPU time of the cells' steps is the same within 1 % for blocks of
1 to 256 cells (measured on 2026-12-29 on 16 threads of a shared Intel Core i7-12700). The stiff
uptake lives inside the implicit Rosenbrock step, which is why the driven coupling of the finite
elements (an implicit sink of the cells inside the transport solve, [Cell
models](../cells.md#driven-coupling)) is not needed here. Strang splitting is second order in
\(\tau\) for smooth problems and symmetric, and so it is in a run: on set 10 with trees at 1000 um,
an inflow rising over 2 s, the cells' amount at 20 s at the split steps 2, 1, 0.5 and 0.25 s differs
between successive ones by 1.39e10, 3.46e9 and 8.76e8 mM um^3, falling by 2^2.005 and 2^1.982 per
halving; Lie splitting (the cells after the whole step of the transport) falls by 2^0.960 and
2^0.979 (the test `the_split_error_falls_with_the_split_step` holds the order at 1.5 or more).

**Conservation.** In `float` at rtol 1e-4 the conserved pools of a model drift (about 3e-4 per hour
in the spike). After each split step every run, in either precision, projects the states of each
voxel back onto the model's linear conservation laws, the totals the closed voxel keeps ([Shampine
1999](#references) discusses such projections and when they help): the species states below 0 are
set to 0; for each law (the laws are disjoint, their coefficients \(\ge 0\), which the model's load
checks), with \(T\) its total before the split step and \(s\) its sum after, the law's states other
than its closing link (the other linked species included) are scaled by \(T / s\) where \(s > 0\);
and the rest of each law's total goes to its closing link, \(A_c'\) above. In double the projection
stays at the rounding; the double runs at rtol 1e-6 serve for validation. On the GPU in `float` at
rtol 1e-4 (a closed box of 400 um voxels, split steps of 5 s, an hour) each voxel's pool of the
coupled law, its blood's amount in fixed point and the law's states in the cells, moved by at most
2.3e-16 of itself: the blood's share is the rest of the total, so the pool closes to the rounding of
double; with the blood taken from the integrator's own linked species instead, it moved 1.5e-6.

## Neighborhood inputs

On an avascular CPU grid, a [study](../../contracts.md#neighborhood-inputs) can
pass local occupancy signals to the cell ODEs. The same SBML model runs in every
voxel. Its rate equations decide how a signal affects local dynamics. Omitting
`voxel.neighborhoods` leaves the original equations and inputs unchanged.

For each voxel, let \(N\) be the complete stencil around its centre, excluding
itself, and \(A\) the available part of that stencil inside the grid. For
`face_contact`, \(N\) contains the six touching neighbours, each weighted by
face area \(h^2\). Faces are fully open or fully blocked. Remove blocked contacts
from \(A\). Partial areas and heterogeneous tissue masks are unsupported.
For `radius_mean`, \(N\)
contains all lattice centres at positive distance at most the physical radius,
each weighted by voxel volume \(h^3\). This stencil has no barrier or path model.
Its discrete support changes as whole shells of centres enter the sphere.

For occupancy \(f_j\) the two inputs are

\[
  m = \frac{\sum_{j\in A} w_j f_j}{\sum_{j\in A} w_j},
  \qquad s = \frac{\sum_{j\in A} w_j}{\sum_{j\in N} w_j}.
\]

If \(A\) is empty both values are zero, including when the radius is smaller
than one voxel width. The equal weights cancel on this cubic grid. At an
unblocked box corner with three neighbours of occupancy 0.6, the face mean
is 0.6 and support is 0.5. A model needing the share of *all* faces exposed to
that occupancy can use \(m s = 0.3\). It can distinguish empty neighbours
from absent contacts using \(s\).

**Schedule.** After SBML initialization and spatial starts, a parallel pass reads
the immutable occupancy states and fills the input buffer before time-zero output.
Each split step runs transport for half a step, integrates the cells for a full
step with those inputs frozen, then refreshes the buffer after all reactions
finish and before the second half of transport. Transport leaves the occupancy
states unchanged. An assignment rule exposing an input therefore shows its
refreshed value at each output. This explicit lag generally gives first-order
neighbour coupling even with Strang splitting. Check convergence by reducing
`cells.split_step`, keeping output times fixed.

For a two-voxel check, let \(\dot f_0 = f_1 - f_0\) and
\(\dot f_1 = f_0 - f_1\) with initial values \((1,0)\), in seconds with a unit
rate constant. The simultaneous solution has \(f_0(t)=(1+\exp(-2t))/2\).
A frozen step of duration \(\tau\) multiplies the difference by
\(2\exp(-\tau)-1\). The integration test halves \(\tau\) from \(1/4\) to \(1/32\)
s at fixed transport step \(1/64\) s. Each halving reduces the absolute error
in \(f_0(1)\) by a factor between 1.9 and 2.2.

**Interpretation.** Use a physical occupancy with one declared basis across
neighbours. For example, a sensitive-cell fraction of tissue and a sensitive-cell
fraction of the whole voxel have different denominators. Only stored rate-rule
parameters can supply signals, which prevents feedback through a derived input.
The engine checks bounds at synchronization times. The model author must verify
the physical meaning of the source. Numeric bounds alone cannot distinguish
a posterior stored in a rate state from physical occupancy. A posterior
probability of tissue identity describes uncertainty. It cannot stand in for
occupied volume. The adapter leaves
occupancies intact, allocates no additional material volume and transports no
mass. Any actual inter-voxel transfer needs a conservative transport law.

**Cost.** The engine prepares one offset list per operator. For \(N_v\) voxels and
\(K\) offsets it visits \(O(N_v K)\) positions per refresh, with six offsets for
face contact. A physical radius covers more centres as the grid is refined.
For a long-range signal carried by a diffusing mediator, consider solving a
transport PDE for that mediator instead of increasing the direct stencil.

### Measured cost on a uniform grid

The toy SBML model in `crates/voxel/tests/common/neighborhood.xml` has
\(\dot f = m - f\) with a unit rate constant per second. Every voxel starts
at \(f=0.5\). The input \(m\) is either fixed at 0.5, the open face mean, or
the mean within 4 µm (32 offsets). Each voxel has a 2 µm edge. Both means
stay at 0.5 even at the boundary. All measured runs on each grid produced
byte-identical field chunks and equal counts of accepted and rejected ODE
steps. This comparison isolates the input calculation on a simple stationary
cell state. It does not predict HCC performance.

The CLI ran 32 one-second split steps with transport step 0.5 s, a diffusing
extracellular field at porosity 0.2 with a constant bath, and Zarr snapshots
at 0 and 32 s. Times in seconds are medians of three trials per case, rotating
the order after one warm-up per case. Cell time includes the synchronized
refresh after each reaction. Wall time includes CLI launch, setup, transport
and output.

| Grid | Input | Cell time (s) | Wall time (s) |
| --- | --- | ---: | ---: |
| 30³ | Fixed | 0.04520 | 0.65829 |
| 30³ | Face contact | 0.05384 | 0.67485 |
| 30³ | Radius | 0.05941 | 0.69124 |
| 60³ | Fixed | 0.25705 | 1.72031 |
| 60³ | Face contact | 0.30632 | 1.80634 |
| 60³ | Radius | 0.34632 | 1.78803 |

On this shared host, face contact added about 19% to cell time and the
radius stencil added 31–35%. Wall times varied across trials. Small differences
in wall time should be interpreted with that variation in mind.

Measurements on 2026-12-15 used a shared Intel Core i7-12700 with four
threads pinned to four physical cores (logical CPUs 0, 2, 4, 6), double
precision and a dirty release build from base `23ecb859` with the neighborhood
changes. The executable SHA-256 was
`3ae0f9b882d564432ae2b8405e2a31f1325620ebe4d3341803dd638daca9dfbf`.
The raw rows in `scripts/bench/neighborhood.csv` include warm-ups (`i=0`),
cell time (`cells`) and wall time (`elapsed`).

To repeat from the repository root on Linux, supply a release executable, a
new output directory and four CPU IDs appropriate for the host. The script
checks the field chunks and solver step counts before printing medians.

```bash
python3 scripts/bench/neighborhood.py target/release/voxstrata benchmark-output --cpus 0,2,4,6
```

## Performance

On one RTX 4090 in `float` (measured on 2026-12-07 with a release build and 32 host threads, in
one session on an idle card), the shipped cell studies of set 10 at 100 um (2e8 voxels, the
gadoxetate model in every tissue voxel, 300 s in 60 split steps of 5 s at rtol 1e-4, the MRI and
two regions observed, curves every 5 s) take 138 s with beads and 151 s with trees, 26.5 s and
25.9 s more than the field alone with the same curve times (111.5 s and 125.2 s; the design's
gate: 38 s). The cells' 60 split steps take 5.0 and 4.6 s, some 80 ms each for 2.6e10 and 2.5e10
accepted Rodas3 steps of the voxels (2 % and 1.4 % rejected); the observation 6.9 and 8.1 s; the
store of the images of the cells' three species and the MRI 13.9 and 13.3 s more, mostly the
store's writer finishing the last output time after the steps; the transport's own time is the
same as without the cells. The model's four stored states and the step add 20.0 and 18.9 bytes
per voxel to the steps' peak on the device (each stored state 4 bytes per voxel in `float`, the
bile's slots 4 bytes per voxel once, for all fields of the bile, each link in no law 8 bytes; a
link of the blood in a law adds nothing per voxel), and the observation's arrays 0.2 and 0.6 (with
both 20.2 and 19.5 against the gate's 30; 100.9 and 100.2 in all), which leaves at least 5.0 GB of
the card's 25.3 GB free, 20 %. The balance residual of the field stays at 2.2e-16 and 2.9e-16, the
largest projection onto the conservation laws is 5.8e-7 and 6.2e-7, and no stored value is negative.

These figures predate `cells.atol` as a concentration (the integrator's atol then `cells.atol`
per amount in units of the voxel's share). Remeasured on 2026-12-08 the same way, against a
build before the change in the same session, the integrator's atol of `cells.atol`
\(\min(\phi, 1 - \phi - \beta)\) gives 2.69e10 and 2.53e10 accepted steps (2.63e10 and 2.48e10
before, 2.3 % and 2.1 % more; 2.2 % and 1.5 % rejected), 5.04 and 4.61 s for the cells' split
steps (4.96 and 4.54 s before), and a largest projection of 6.6e-7 for both (5.8e-7 and 6.2e-7
before); the runs took 139 and 162 s in all (141 and 156 s before, the store's share of them
varying from run to run).

Several links per phase (2026-12-10, the same card, the shipped beads study at 100 um with outputs
at 0 and 300 s alone, three runs of each build alternating): the coupling reads its fields through
the table of the links and keeps what it holds per state and per link at indices the compiler
knows (`cells.cu`'s `cell_for` over the model's `constexpr` tables), so no kernel of the cells
takes local memory, with 1, 2 or 3 links in either precision (before several links: 0 bytes per
thread in `float`, 40 in double). The 60 split steps take 4.093 s against 4.269 s of the build
before several links, the same 2.676e10 accepted steps. A first form, which indexed those values
by the tables at run time, put 56 bytes per thread into local memory (144 with a bile link) and
took 4.851 s, 14 % longer.

## References

- Hairer E, Wanner G (1996). *Solving Ordinary Differential Equations II: Stiff and
  Differential-Algebraic Problems*, 2nd ed. Springer Series in Computational Mathematics 14.
  [doi:10.1007/978-3-642-05221-7](https://doi.org/10.1007/978-3-642-05221-7)
- Sandu A, Verwer JG, Blom JG, Spee EJ, Carmichael GR, Potra FA (1997). Benchmarking stiff ODE
  solvers for atmospheric chemistry problems II: Rosenbrock solvers. *Atmos. Environ.*
  31(20):3459-3472.
  [doi:10.1016/S1352-2310(97)83212-8](https://doi.org/10.1016/S1352-2310(97)83212-8)
- Shampine LF (1999). Conservation laws and the numerical solution of ODEs, II. *Comput. Math.
  Appl.* 38(2):61-72.
  [doi:10.1016/S0898-1221(99)00183-2](https://doi.org/10.1016/S0898-1221(99)00183-2)
- Strang G (1968). On the construction and comparison of difference schemes. *SIAM J. Numer.
  Anal.* 5(3):506-517. [doi:10.1137/0705041](https://doi.org/10.1137/0705041)
