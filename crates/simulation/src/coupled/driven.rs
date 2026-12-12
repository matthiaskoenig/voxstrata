//! The driven coupling of the cells to their blood: the linked species of the cell model are
//! driven species (sbmlsim-core), the fields own the blood, and the transport carries what the
//! cells exchange, corrected exactly.
//!
//! Per split step `[t0, t1]` of length `h` (see `docs/methods/cells.md`, "Driven coupling"):
//!
//! 1. the cells and the linked fields are kept ([`CellSolver::checkpoint`],
//!    [`Problem::checkpoint`], taken right after the correction of the step before, where the
//!    time integration of the fields starts afresh, so that a repeat is exact);
//! 2. each linked field steps to `t1` with the exchange of the cells as element terms
//!    ([`Problem::set_element_terms`]): per cell `i` the implicit sink `-kappa_i u` with the
//!    clearance coefficient `kappa_i` (1/s) and the explicit source `f_i` (an amount rate), of
//!    the pass before (of the split step before in the first pass, zero in the first split step);
//! 3. the cells advance driven along a linear path of the blood ([`CellSolver::advance_driven`],
//!    [`driven::drive`]):
//!    the path has the mean of the field over the element and the step as the transport
//!    integrated it, `mbar_i` ([`Problem::time_means`], the time mean of [`Exchange::means`] by
//!    the weights of the BDF steps; with a sink `(f_i h - Etilde_i) / (kappa_i V_i h)`,
//!    `Etilde_i` the amount the transport carried, [`Problem::carried`]), and ends at the mean at
//!    `t1`, `m1` (it starts at `2 mbar_i - m1`; where that is negative, it runs from 0 to
//!    `2 mbar_i`): the cells see the blood the transport had, so that at the fixed point their
//!    exchange is what the transport carried, also for steps long against the time in which the
//!    flow refills an element, and the means of two passes, whose secant gives the slope of the
//!    exchange in the blood, are of the same kind. The exchange of the cells `E_i` (model amounts
//!    times `V_i / Vb_i`) gives the coefficients of the next pass ([`driven::coefficients`]):
//!    with the exchange linear in the blood, `E_i = a_i - b_i m` (`b_i` from the secant through
//!    two passes, kept from pass to pass and step to step), the clearance `b_i / (h V_i)` and the
//!    release `a_i / h` together; else (no `b_i` yet, or `a_i < 0`) the chord, `kappa_i = -E_i /
//!    (h V_i cbar_i)` for an uptake (`cbar_i` the mean of the path), `f_i = E_i / h` for a
//!    release. The secant is taken only where the blood of the element holds more than the cells
//!    resolve and its slope is finite, and the coefficients only where they are finite (the
//!    guard of `driven`): without it, in the voxel engine's spike of this coupling, a secant
//!    from means near zero gave a slope which overflowed and took the field to NaN (the finite
//!    elements never met it in their tests);
//! 4. the coefficients are at their fixed point when ([`driven::distance`])
//!    `|E_i - P_i| <= ACCEPT_TOL max(|E_i|, G_i) + a_i` for every cell and linked species, `P_i =
//!    (f_i - kappa_i V_i cbar_i) h` the exchange the coefficients of the pass give along its path,
//!    `G_i` the amount the element holds at `t1` and `a_i = atol V_i / Vb_i` what the cells resolve
//!    of an amount (their absolute tolerance). The step is accepted at the fixed point, or after
//!    [`MAX_PASSES`] passes without it, unless giving the remainder back would take more than
//!    the element holds (`Etilde_i - E_i > G_i + a_i`, [`driven::safety_ratio`]): then the passes
//!    go on, up to [`SAFE_PASSES`], until it would not; if it still would, the safe pass nearest
//!    to the fixed point is repeated (with the coefficients it used, which give it again
//!    exactly) and accepted, and if no pass was safe, the fields and the cells go back to `t0`
//!    and the split step is halved (on every process alike), down to `time.dt`, where such a step
//!    is an error naming the element, the species and the time. A pass at its fixed point ends the
//!    passes whatever its remainder (more passes would repeat it): an unsafe one gives way to the
//!    safe pass nearest to the fixed point, or, if no pass was safe, the step is halved at once;
//! 5. the remainder `E_i - Etilde_i` goes into the field at `t1` ([`Exchange::give_back`]): mass
//!    stays exact, and the remainder is the coupling error of the step; where it would take more
//!    than the element holds by less than the floor `a_i` (what the cells resolve), it takes what
//!    the element holds, so that the field stays non-negative (the field gets what it got, the
//!    cells differ from it by at most their absolute tolerance).
//!
//! The drive is the mean of the field, which the transport keeps non-negative; it and the time
//! mean are clamped at zero as a last guard, counted ([`Driven::clamped`]) where below zero
//! beyond the rounding of the values they come from ([`driven::beyond_rounding`]), which never
//! fires; the means at the end of a pass count at any value below zero. A remainder which empties
//! an element leaves its mean below zero by rounding (at most 2.6e-16 of what it held, measured):
//! the next steps clamp it at zero without counting it, against what the element held last.
//! At an output the cells show the blood as the field has it, the mean over their element after
//! the remainder ([`Driven::blood`]).
//!
//! The arithmetic (the drive, the coefficients with their guard, the distance and the safety
//! ratio) is the crate `driven`'s, written for the voxel engine as well; the halvings and the
//! repeat of the safe pass nearest to the fixed point are this module's own. A pass at its fixed
//! point whose remainder is unsafe, which [`driven::verdict`] accepts, is never accepted here:
//! this module repeats its best safe pass or halves the step.
//!
//! [`ACCEPT_TOL`], [`MAX_PASSES`] and [`SAFE_PASSES`] are internal constants, not settings of a
//! study; tests and benchmarks set others with [`driven::set_limits`].
//!
//! [`ACCEPT_TOL`]: driven::ACCEPT_TOL
//! [`MAX_PASSES`]: driven::MAX_PASSES
//! [`SAFE_PASSES`]: driven::SAFE_PASSES

use ::driven::{Before, Limits};
use anyhow::{Context, Result, anyhow};
use cells::CellSolver;
use contracts::{CellsSpec, Passes, Study};
use pde::{Checkpoint, Exchange, Problem};
use petsc::Comm;
use petsc::sys::PetscInt;

use super::{CELLS, Coupled, step_to};
use crate::OnEveryProcess;
use crate::phases::Phases;
use crate::solver_counts::SolverCounts;

/// The state of the driven coupling: the coefficients of the next pass, the vectors of a pass
/// and the counts of the passes.
pub(super) struct Driven {
    /// The smallest split step, `time.dt` (s).
    dt: f64,
    max_passes: usize,
    /// At least `max_passes`.
    safe_passes: usize,
    accept_tol: f64,
    /// The absolute tolerance of the cells.
    atol: f64,
    /// The linked species of the model, in the order of the links.
    species: Vec<String>,
    /// Per linked species and cell: the clearance coefficients (1/s) and the releases
    /// (mM*um^2/s; mM*um^3/s in 3D) of the next pass.
    kappa: Vec<Vec<f64>>,
    release: Vec<Vec<f64>>,
    /// Per linked species and cell: the means of the field at the start and at the end of the
    /// step (mM), and the amount the transport carried (mM*um^2; mM*um^3 in 3D).
    means0: Vec<Vec<f64>>,
    means1: Vec<Vec<f64>>,
    carried: Vec<Vec<f64>>,
    /// Per linked species and cell: the rounding scale of the element's values at the start of
    /// the next step (mM; 0 before the first step), the magnitude of what they were computed from
    /// ([`driven::beyond_rounding`]): the mean over the element at the end of the step accepted
    /// last, before its remainder, or, where that is 0 (the element holds nothing), the scale it
    /// had (what it held last). A remainder which empties an element leaves its values below zero
    /// by the rounding of what it held, also in the steps after it while it stays empty, which
    /// are clamped at zero without being counted ([`means`], the drive's scale).
    scale: Vec<Vec<f64>>,
    /// Per linked species and cell: the time mean of the field over the element and the step as
    /// the transport integrated it (mM).
    mbar: Vec<Vec<f64>>,
    /// Per cell and linked species: the paths of the drive and the exchange of the cells (model
    /// amounts, then amounts of the fields).
    path: Vec<[f64; 2]>,
    exchange: Vec<f64>,
    /// Per cell and linked species: the mean of the path of the drive, the time mean of the
    /// blood the cells saw (mM).
    mean: Vec<f64>,
    /// Per cell and linked species, of the pass before: the mean of its drive and the exchange
    /// it found, for the secant of the exchange in the blood ([`driven::coefficients`]).
    history: Vec<Option<Before>>,
    /// The split steps of the grid to the outputs, a halved one counted once (the same on every
    /// process).
    pub(super) split_steps: u64,
    /// The passes of the split steps (the same on every process).
    pub(super) passes: Passes,
    /// The halvings of a split step (the same on every process).
    pub(super) halvings: u64,
    /// The steps accepted after the most passes without the fixed point (the same on every
    /// process).
    pub(super) unconverged: u64,
    /// The tries of a step which needed passes beyond the most for a safe remainder
    /// ([`SAFE_PASSES`]; the same on every process).
    pub(super) guarded: u64,
    /// The means and the time means of this process clamped at zero for the drive below zero
    /// beyond rounding ([`driven::beyond_rounding`]).
    pub(super) clamped: u64,
    /// Per cell and linked species: how much less the cells take up (or more they give) per
    /// mM more blood, per s (mM*um^2/(mM*s); mM*um^3/(mM*s) in 3D), from the secant of their
    /// exchange over two passes; 0 where none is known yet. Kept from pass to pass and from step
    /// to step ([`driven::coefficients`]).
    slope: Vec<f64>,
    /// Per cell and linked species: the mean of the field over the element after the step
    /// accepted last (its remainder given back), the blood of the cells at an output (mM).
    pub(super) blood: Vec<f64>,
    /// Per pass number (the first pass of a try first): the passes of that number, and per linked
    /// species the work of the solver of its field in them, its restore included (the same on
    /// every process). For the measurements of the solver ([`crate::PassCounters`]).
    pub(super) per_pass: Vec<(u64, Vec<SolverCounts>)>,
}

/// The cell and linked species whose remainder takes the most from its element, against the
/// bound: the ratio's [`driven::reduction_key`] (infinite for a NaN ratio), and the values there.
#[derive(Debug, Default, Clone, Copy)]
struct Worst {
    ratio: f64,
    /// The index of the cell, of this process.
    cell: usize,
    species: usize,
    exchanged: f64,
    carried: f64,
    held: f64,
}

/// A safe pass of a try: how far it is from the fixed point (relative to the tolerance, the
/// largest over the cells and species) and the coefficients it used, which repeat it exactly.
struct Best {
    distance: f64,
    kappa: Vec<Vec<f64>>,
    release: Vec<Vec<f64>>,
}

/// How a try of a split step ended.
enum Try {
    Accepted { passes: u64 },
    Rejected { passes: u64, worst: Worst },
}

impl Driven {
    /// The driven coupling of `n` cells of this process with the species of `spec`, whose
    /// smallest split step is `dt` (`time.dt`), with the limits of [`driven::set_limits`].
    pub(super) fn new(n: usize, spec: &CellsSpec, dt: f64) -> Driven {
        let Limits {
            max_passes,
            safe_passes,
            accept_tol,
        } = ::driven::limits();
        let safe_passes = safe_passes.max(max_passes);
        let ns = spec.species.len();
        let per_cell = || vec![vec![0.0; n]; ns];
        Driven {
            dt,
            max_passes,
            safe_passes,
            accept_tol,
            atol: spec.atol,
            species: spec.species.iter().map(|l| l.species.clone()).collect(),
            kappa: per_cell(),
            release: per_cell(),
            means0: per_cell(),
            means1: per_cell(),
            carried: per_cell(),
            scale: per_cell(),
            mbar: per_cell(),
            path: vec![[0.0; 2]; n * ns],
            exchange: vec![0.0; n * ns],
            mean: vec![0.0; n * ns],
            history: vec![None; n * ns],
            split_steps: 0,
            passes: Passes::default(),
            halvings: 0,
            unconverged: 0,
            guarded: 0,
            clamped: 0,
            slope: vec![0.0; n * ns],
            blood: vec![0.0; n * ns],
            per_pass: Vec::new(),
        }
    }
}

/// The means of the field of `problem` over the cells of `exchange` into `out`, clamped at zero.
/// A mean below zero is counted in `clamped` where it is [`driven::beyond_rounding`] of
/// `scale[i]`, the magnitude of the values it was computed from; without a scale (`None`, the
/// means at the end of a pass, which the transport keeps non-negative) every mean below zero is
/// counted. Collective.
fn means(
    exchange: &Exchange,
    problem: &Problem,
    out: &mut [f64],
    scale: Option<&[f64]>,
    clamped: &mut u64,
) -> Result<()> {
    exchange.means(problem, out)?;
    for (i, m) in out.iter_mut().enumerate() {
        if *m < 0.0 {
            if ::driven::beyond_rounding(*m, scale.map_or(0.0, |s| s[i])) {
                *clamped += 1;
            }
            *m = 0.0;
        }
    }
    Ok(())
}

/// The larger of `acc` (a reduction so far) and the [`driven::reduction_key`] of `x`: a NaN `x`
/// makes it infinite, which is neither at the fixed point nor safe (`f64::max` would drop it).
fn larger(acc: f64, x: f64) -> f64 {
    acc.max(::driven::reduction_key(x))
}

/// The amount of a remainder `remainder` given back to an element which holds `held`: the
/// remainder, or `-held` where it would take more (the element emptied). A NaN remainder stays
/// NaN, so that `Exchange::give_back` refuses it with an error on every process, instead of
/// emptying the element as `remainder.max(-held)` would.
fn given_back(remainder: f64, held: f64) -> f64 {
    if remainder < -held { -held } else { remainder }
}

/// The error of the restore of the cells of this process, on every process: `local` if no
/// process has an error. Collective.
fn agreed(comm: &Comm, local: cells::Result<()>) -> Result<()> {
    let failed = comm.max_int(local.is_err().into())?;
    match local {
        Err(e) => Err(anyhow::Error::new(e).context(CELLS)),
        Ok(()) if failed > 0 => {
            Err(anyhow!("another process cannot restore its cells").context(CELLS))
        }
        Ok(()) => Ok(()),
    }
}

impl Coupled {
    /// One split step of the driven coupling from where the cells and the fields are to `t1`:
    /// tries of the whole step, halved where the remainder would take too much from an element,
    /// until the cells and the fields reach `t1`. Collective.
    ///
    /// Errors: those of the fields and the cells, and a try of a step of `time.dt` (or shorter)
    /// whose remainder takes too much (the error names the element, the species and the time;
    /// on every process).
    pub(super) fn driven_split_step(
        &mut self,
        study: &Study,
        problems: &mut [Problem],
        t1: f64,
        phases: &mut Phases<'_>,
    ) -> Result<()> {
        let mut t = self.t;
        let mut h = t1 - t;
        let mut spent = 0;
        while t < t1 {
            // The rest of the split step in one if it is (up to rounding) no longer than `h`.
            let end = if t1 - t <= h * (1.0 + 1e-12) {
                t1
            } else {
                t + h
            };
            match self.try_step(study, problems, end, phases)? {
                Try::Accepted { passes } => {
                    spent += passes;
                    for (f, (field, problem)) in study.fields.iter().zip(&mut *problems).enumerate()
                    {
                        if !self.links.iter().any(|(linked, _)| *linked == f) {
                            step_to(field, problem, end)?;
                        }
                    }
                    phases.end("transport")?;
                    t = end;
                }
                Try::Rejected { passes, worst } => {
                    spent += passes;
                    let d = &mut self.driven;
                    let dt = d.dt;
                    if end - t <= dt * (1.0 + 1e-9) {
                        return Err(self.unaccepted(study, t, end, worst));
                    }
                    h = (0.5 * (end - t)).max(dt);
                    d.halvings += 1;
                }
            }
        }
        let d = &mut self.driven;
        d.split_steps += 1;
        d.passes.total += spent;
        d.passes.max = d.passes.max.max(spent);
        Ok(())
    }

    /// The error of a step from `t0` to `t1` whose remainder takes too much, whose worst cell and
    /// species of this process is `worst`, on every process: the worst of every process.
    /// Collective.
    fn unaccepted(&self, study: &Study, t0: f64, t1: f64, worst: Worst) -> anyhow::Error {
        let agree = || -> Result<anyhow::Error> {
            let comm = self.comm.comm();
            let d = &self.driven;
            let best = comm.max_real(worst.ratio)?;
            let rank = PetscInt::try_from(comm.rank())?;
            let root = comm.max_int(if worst.ratio == best { rank } else { -1 })?;
            let mine = rank == root;
            // The values of the root, on every process.
            let of_root = |x: f64| comm.max_real(if mine { x } else { f64::NEG_INFINITY });
            let element = self.setup.elements.get(worst.cell).copied().unwrap_or(0);
            // Element ids are far below 2^53: exact as floats.
            let element = of_root(element as f64)? as u64;
            let centroid = self
                .setup
                .centroids
                .get(worst.cell)
                .copied()
                .unwrap_or([0.0; 3]);
            let dim = self.setup.dim;
            let mut agreed = [0.0; 3];
            for (a, x) in agreed.iter_mut().zip(&centroid[..dim]) {
                *a = of_root(*x)?;
            }
            let at = cells::coordinates(&agreed, dim);
            let amount = format!("mM*{}", pde::measure_unit(dim));
            let species = of_root(worst.species as f64)? as usize;
            let (exchanged, carried, held) = (
                of_root(worst.exchanged)?,
                of_root(worst.carried)?,
                of_root(worst.held)?,
            );
            let field = &study.fields[self.links[species].0].id;
            Ok(anyhow!(
                "element {element} at ({at}) um, species '{}' (field '{field}'), from t = {t0} s \
                 to t = {t1} s at the smallest split step (time.dt = {} s): the cells exchanged \
                 {exchanged} {amount} and the transport carried {carried} {amount}, so that \
                 giving the remainder back would take more than the {held} {amount} the element \
                 holds",
                d.species[species],
                d.dt
            ))
        };
        match agree() {
            Ok(e) => e.context(OnEveryProcess("the driven coupling cannot take a step")),
            Err(e) => e.context("the driven coupling cannot take a step"),
        }
    }

    /// Tries the step of the driven coupling from where the cells and the linked fields are to
    /// `t1`: passes until the coefficients reach their fixed point, at most the most passes; then
    /// the remainder is given back and the cells and the linked fields are at `t1`, unless it
    /// would take too much from an element (then both are back where they were). Collective.
    fn try_step(
        &mut self,
        study: &Study,
        problems: &mut [Problem],
        t1: f64,
        phases: &mut Phases<'_>,
    ) -> Result<Try> {
        let d = &mut self.driven;
        let comm = self.comm.comm();
        let t0 = self.t;
        let h = t1 - t0;
        let n = self.solver.n_cells();
        let ns = self.links.len();
        agreed(&comm, self.solver.checkpoint())?;
        let mut checkpoints: Vec<Checkpoint> = Vec::with_capacity(ns);
        for (s, (field, exchange)) in self.links.iter().enumerate() {
            let problem = &mut problems[*field];
            problem.start_carried()?;
            checkpoints.push(problem.checkpoint()?);
            means(
                exchange,
                problem,
                &mut d.means0[s],
                Some(&d.scale[s]),
                &mut d.clamped,
            )?;
        }
        d.history.fill(None);
        phases.end("exchange")?;
        // The blood volumes of the cells, the same for every linked species: `linked_fields`
        // refuses linked fields of different porosities, and every exchange has the cells of the
        // setup.
        let volumes = self.links[0].1.volumes();
        debug_assert!(
            self.links.iter().all(|(_, e)| e.volumes() == volumes),
            "the blood volumes of the linked fields differ"
        );
        let mut pass = 0;
        // The safe pass nearest to the fixed point so far; `redo` while it is repeated.
        let mut best: Option<Best> = None;
        let mut redo = false;
        let (fixed, safe, worst) = loop {
            pass += 1;
            let used = (!redo).then(|| (d.kappa.clone(), d.release.clone()));
            let before = self
                .links
                .iter()
                .map(|(field, _)| SolverCounts::of(&problems[*field]))
                .collect::<Result<Vec<_>>>()?;
            if pass > 1 {
                for ((field, _), checkpoint) in self.links.iter().zip(&checkpoints) {
                    problems[*field].restore(checkpoint)?;
                }
                agreed(&comm, self.solver.restore())?;
                phases.end("exchange")?;
            }
            for (s, (field, exchange)) in self.links.iter().enumerate() {
                let problem = &mut problems[*field];
                problem.set_element_terms(&d.kappa[s], &d.release[s], exchange)?;
                step_to(&study.fields[*field], problem, t1)?;
                problem.carried(exchange, &mut d.carried[s])?;
                problem.time_means(exchange, &mut d.mbar[s])?;
            }
            if d.per_pass.len() < pass {
                d.per_pass.push((0, vec![SolverCounts::default(); ns]));
            }
            let (count, fields) = &mut d.per_pass[pass - 1];
            *count += 1;
            for (((field, _), before), sum) in self.links.iter().zip(&before).zip(fields) {
                sum.add(&SolverCounts::of(&problems[*field])?.since(before));
            }
            phases.end("transport")?;
            for (s, (field, exchange)) in self.links.iter().enumerate() {
                means(
                    exchange,
                    &problems[*field],
                    &mut d.means1[s],
                    None,
                    &mut d.clamped,
                )?;
                for i in 0..n {
                    // The magnitude of the values the time mean comes from: those at the start
                    // (what they came from where a remainder left them at rounding) and at the end.
                    let scale = d.means0[s][i].max(d.scale[s][i]).max(d.means1[s][i]);
                    let drive = ::driven::drive(d.means1[s][i], d.mbar[s][i], h, scale);
                    d.clamped += u64::from(drive.clamped);
                    d.path[i * ns + s] = [drive.start, drive.slope];
                    d.mean[i * ns + s] = drive.mean;
                }
            }
            phases.end("exchange")?;
            let stats = self
                .solver
                .advance_driven(t0, t1, &d.path, &mut d.exchange)
                .context(CELLS)?;
            self.work.add(&comm, stats)?;
            phases.end("cells")?;
            // Per cell and species: the exchange in the units of the fields, its distance from
            // the fixed point, the remainder against its bound, and the coefficients of the next
            // pass.
            let (mut distance, mut worst) = (0.0_f64, Worst::default());
            for s in 0..ns {
                for i in 0..n {
                    let k = i * ns + s;
                    let exchanged = d.exchange[k] * self.scale[i];
                    d.exchange[k] = exchanged;
                    let v = volumes[i];
                    // What the cells resolve of an amount: their absolute tolerance.
                    let floor = d.atol * self.scale[i];
                    let held = d.means1[s][i] * v;
                    let carried = d.carried[s][i];
                    let mean = d.mean[k];
                    let used = ::driven::Coefficients {
                        kappa: d.kappa[s][i],
                        source: d.release[s][i],
                    };
                    let given = ::driven::history(used, v, mean, h);
                    distance = larger(
                        distance,
                        ::driven::distance(exchanged, given, held, floor, d.accept_tol),
                    );
                    let ratio = ::driven::reduction_key(::driven::safety_ratio(
                        carried, exchanged, held, floor,
                    ));
                    if ratio > worst.ratio {
                        worst = Worst {
                            ratio,
                            cell: i,
                            species: s,
                            exchanged,
                            carried,
                            held,
                        };
                    }
                    let next = ::driven::coefficients(
                        d.history[k],
                        &mut d.slope[k],
                        mean,
                        exchanged,
                        h,
                        v,
                        floor,
                    );
                    [d.kappa[s][i], d.release[s][i]] = [next.kappa, next.source];
                    d.history[k] = Some(Before { mean, exchanged });
                }
            }
            // On every process alike.
            let distance = comm.max_real(distance)?;
            let fixed = distance <= 1.0;
            let safe = comm.max_real(worst.ratio)? <= 1.0;
            if redo {
                break (fixed, safe, worst);
            }
            if let Some((kappa, release)) = used
                && safe
                && best.as_ref().is_none_or(|b| distance < b.distance)
            {
                best = Some(Best {
                    distance,
                    kappa,
                    release,
                });
            }
            // After the most passes: accepted with a remainder the element can give, else more
            // passes up to the most for a safe remainder; after those, the safe pass nearest to
            // the fixed point repeated (the last pass need not be safe where the passes do not
            // contract), else the step is halved.
            if fixed || (pass >= d.max_passes && (safe || pass >= d.safe_passes)) {
                if !safe && let Some(b) = best.take() {
                    d.kappa = b.kappa;
                    d.release = b.release;
                    redo = true;
                    continue;
                }
                break (fixed, safe, worst);
            }
        };
        let passes = pass as u64;
        if pass > d.max_passes {
            d.guarded += 1;
        }
        if !safe {
            // Back to t0 for a shorter try.
            for ((field, _), checkpoint) in self.links.iter().zip(&checkpoints) {
                problems[*field].restore(checkpoint)?;
            }
            agreed(&comm, self.solver.restore())?;
            phases.end("exchange")?;
            return Ok(Try::Rejected { passes, worst });
        }
        if !fixed {
            d.unconverged += 1;
        }
        // The remainder into the fields at t1, exactly, but where it would take more than the
        // element holds by less than what the cells resolve (the floor of the guard): there it
        // takes what the element holds, so that no value of the field falls below zero. A NaN
        // remainder stays NaN, which `give_back` refuses on every process.
        for (s, (field, exchange)) in self.links.iter().enumerate() {
            let delta: Vec<f64> = (0..n)
                .map(|i| {
                    let remainder = d.exchange[i * ns + s] - d.carried[s][i];
                    given_back(remainder, d.means1[s][i] * volumes[i]) / volumes[i]
                })
                .collect();
            exchange.give_back(&mut problems[*field], &delta)?;
            // What the field received from the cells.
            let local: f64 = (0..n)
                .map(|i| d.carried[s][i] + delta[i] * volumes[i])
                .sum();
            self.exchanged[s] += comm.sum_real(local)?;
            // The rounding scale of the next step's values at its start: the means before the
            // remainder, where the element holds something; else what it held last.
            for (scale, &m) in d.scale[s].iter_mut().zip(&d.means1[s]) {
                if m > 0.0 {
                    *scale = m;
                }
            }
            // The blood of the cells at t1: the field with the remainder.
            exchange.means(&problems[*field], &mut d.means1[s])?;
            for i in 0..n {
                d.blood[i * ns + s] = d.means1[s][i];
            }
        }
        self.t = t1;
        phases.end("exchange")?;
        Ok(Try::Accepted { passes })
    }
}

#[cfg(test)]
mod tests {
    use super::{given_back, larger};

    /// A NaN distance or ratio of one cell makes the reduction infinite: the pass is neither at
    /// its fixed point nor safe (`f64::max` would have dropped the NaN and read the pass by its
    /// other cells). A NaN remainder is not an emptied element: it stays NaN for `give_back` to
    /// refuse. Finite values reduce and give back as before.
    #[test]
    fn a_nan_distance_ratio_or_remainder_is_never_converged_safe_or_emptied() {
        assert_eq!(f64::NAN.max(0.5), 0.5);
        let reduced = [0.5, f64::NAN, 0.25].iter().fold(0.0, |m, x| larger(m, *x));
        assert_eq!(reduced, f64::INFINITY);
        assert!(reduced > 1.0, "not at the fixed point, not safe: {reduced}");
        assert_eq!(
            [0.5, -2.0, 0.25].iter().fold(0.0, |m, x| larger(m, *x)),
            0.5
        );
        assert!(given_back(f64::NAN, 1.0).is_nan());
        assert_eq!(given_back(-3.0, 1.0), -1.0);
        assert_eq!(given_back(-0.5, 1.0), -0.5);
        assert_eq!(given_back(2.0, 0.0), 2.0);
    }
}
