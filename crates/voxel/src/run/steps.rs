//! The steps of a run ([`steps`]): every batch of the study's fields driven together from stop
//! to stop ([`super::transport::stops`]), the cells coupled to their linked fields' batches by
//! Strang splitting, the totals of every field taken at every stop and the fields handed to the
//! store's writer at every output time.

use std::sync::Arc;
use std::time::{Duration, Instant};
use voxel_core::split_end;

use contracts::{
    CellsSpec, FieldSpec, Phase, VoxelCellLink, VoxelCellsSummary, VoxelCellsTimings,
    VoxelCoupling, VoxelDiffusionClass, VoxelDiffusionMethod, VoxelDiffusionSummary, VoxelPasses,
    VoxelPreconditioner, VoxelTransportBatch, VoxelTransportSummary, VoxelTransportTimings,
};

use super::output::{OutputJob, Writer};
use super::transport::{
    Balance, CellCurves, Curves, Held, PROGRESS_EVERY, Stop, cells_progress, field_totals,
    phase_tags, progress,
};
use crate::VoxelError;
use crate::cells::{CellModel, Cells};
use crate::observe::Observation;
use crate::store::{OutputPlan, Total, TotalWords};
use crate::transport::{DiffusionMethod, FieldRef, Preconditioner, Transport};

/// The transport of a batch of a run's fields, as [`steps`] takes it.
pub(super) struct BatchRun<'a> {
    /// Its fields, in the order of its lanes.
    pub(super) specs: Vec<&'a FieldSpec>,
    /// Its transport, at time 0.
    pub(super) transport: Transport,
    /// The wall time of its plan and its transport's construction in s.
    pub(super) plan: f64,
}

impl BatchRun<'_> {
    /// The ids of its fields in the order of its lanes, joined by commas: `f0, f2`.
    fn ids(&self) -> String {
        let ids: Vec<&str> = self.specs.iter().map(|f| f.id.as_str()).collect();
        ids.join(", ")
    }
}

/// The place of each of `fields`, a study's fields, among the batches `batches`: its batch and its
/// lane there ([`Transport::lane_of`]), in the order of `fields`.
///
/// # Panics
///
/// Where a field is in no batch.
pub(super) fn field_refs(fields: &[FieldSpec], batches: &[BatchRun<'_>]) -> Vec<FieldRef> {
    (fields.iter())
        .map(|field| {
            (batches.iter().enumerate())
                .find_map(|(batch, b)| {
                    let lane = b.transport.lane_of(&field.id)?;
                    Some(FieldRef { batch, lane })
                })
                .expect("every field of the study is in a batch")
        })
        .collect()
}

/// A batch of a run as [`steps`] advances it.
struct Batch<'a> {
    /// Its fields, its transport and its plan's wall time.
    run: BatchRun<'a>,
    /// Its ids joined by commas ([`BatchRun::ids`]), for its lines of progress.
    ids: String,
    /// Whether its fields are linked to the cells: stepped by the split steps, else from stop to
    /// stop.
    linked: bool,
    /// The wall time of its steps and its fields' totals.
    steps: Duration,
    /// The wall time it waited for its output at the output times in s.
    output: f64,
    /// When it last told its progress.
    reported: Instant,
}

impl Batch<'_> {
    /// Advances the transport to `t` s ([`Transport::advance_with`]), with a line of its progress
    /// on stderr at most every 30 s ([`PROGRESS_EVERY`]) of a run to `end` s.
    ///
    /// Errors: those of [`Transport::advance_with`].
    fn advance(&mut self, t: f64, end: f64) -> Result<(), VoxelError> {
        let stepping = Instant::now();
        let (ids, before, reported) = (&self.ids, self.steps, &mut self.reported);
        self.run.transport.advance_with(t, |t, steps, wait| {
            if reported.elapsed() >= PROGRESS_EVERY {
                // The device runs a few steps behind its queue: the line counts those it ran.
                wait()?;
                progress(ids, t, end, steps, before + stepping.elapsed());
                *reported = Instant::now();
            }
            Ok(())
        })?;
        self.steps += stepping.elapsed();
        Ok(())
    }

    /// Waits until the steps queued have run ([`Transport::synchronize`]), the wait counted in
    /// the batch's steps: on a CUDA device before the cells step with its blood, and at a stop
    /// before the cells' totals are read (after the cells' batches' last split step, and after
    /// each other batch's steps to the stop), so the batch's time, the host's wall time of its
    /// steps, holds the device's work they queued (the cells' time is their kernels' alone, from
    /// CUDA events, so a wait inside the cells' step or their totals would count nowhere). The
    /// wait costs about a launch's latency per split step and runs no work twice: the cells'
    /// step reads its counts back right after its kernel, a wait for the stream anyway. Timing
    /// the transport's steps by CUDA events as well would spare it, but would change how every
    /// phase on the device is timed (by the host's wall clock after a wait), which this does not.
    ///
    /// Errors: those of [`Transport::synchronize`].
    fn settle(&mut self) -> Result<(), VoxelError> {
        let waiting = Instant::now();
        self.run.transport.synchronize()?;
        self.steps += waiting.elapsed();
        Ok(())
    }
}

/// The cells of a run, coupled to the fields their model links.
pub(super) struct CellRun {
    exclusive: Option<super::exclusive::ExclusiveRun>,
    /// The cells.
    cells: Cells,
    /// Their model.
    model: Arc<CellModel>,
    /// The study's `cells` section.
    spec: CellsSpec,
    /// The field of each link of the model, by its place among the study's fields, in the order
    /// of the links.
    fields: Vec<usize>,
    /// The field of each link of the model by its batch and its lane ([`field_refs`]), in the
    /// order of the links.
    links: Vec<FieldRef>,
    /// The wall time of their setup in s: the model's code generated and compiled, the cells'
    /// states made.
    setup: f64,
    /// The wall time of their split steps and their totals on the host.
    steps: Duration,
}

impl CellRun {
    /// The cells `cells` of the model `model` of the study's `cells` section `spec`, coupled to
    /// the fields at the places `fields` among the study's fields, one per link of the model in
    /// their order, each at `links` among the run's batches, whose setup took `setup` s.
    pub(super) fn new(
        cells: Cells,
        model: Arc<CellModel>,
        spec: CellsSpec,
        fields: Vec<usize>,
        links: Vec<FieldRef>,
        setup: f64,
        exclusive: Option<super::exclusive::ExclusiveRun>,
    ) -> CellRun {
        CellRun {
            exclusive,
            cells,
            model,
            spec,
            fields,
            links,
            setup,
            steps: Duration::ZERO,
        }
    }

    /// The link whose field's totals carry the cells' species and whose progress line tells
    /// theirs: the first link which closes its law, else the first link.
    fn home(&self) -> usize {
        (0..self.model.links.len())
            .find(|&l| self.model.closes(l))
            .unwrap_or(0)
    }

    /// The link of the field at the place `field` among the study's fields, where it is linked.
    fn link_of(&self, field: usize) -> Option<usize> {
        self.fields.iter().position(|&f| f == field)
    }

    /// The closing link of the law of the link `link`, where it is in one.
    fn closing_of(&self, link: usize) -> Option<usize> {
        (self.model.links[link].law).and_then(|j| self.model.laws[j].closing)
    }

    /// The time of their split steps and their totals in s: on a CUDA device the time the
    /// device ran their kernels ([`Cells::device_time`], from CUDA events), on the CPU the wall
    /// time.
    fn steps_time(&self) -> f64 {
        (self.cells.device_time()).unwrap_or(self.steps.as_secs_f64())
    }

    /// The time of the cells in s: their setup and [`CellRun::steps_time`].
    fn time(&self) -> f64 {
        self.setup + self.steps_time()
    }
}

/// What [`steps`] needs of the run besides its batches and cells.
pub(super) struct Steps<'a> {
    /// The study's fields, in its order.
    pub(super) fields: &'a [FieldSpec],
    /// The place of each of the study's fields among the batches, its batch and its lane
    /// ([`field_refs`]).
    pub(super) refs: &'a [FieldRef],
    /// The images written at each output time and the level each is written from.
    pub(super) plan: &'a OutputPlan,
    /// The images of the movie written at each movie time, each from the movie's level, with
    /// `voxel.movie`.
    pub(super) movie: Option<&'a OutputPlan>,
    /// `time.end`.
    pub(super) end: f64,
    /// The times the run stops at ([`super::transport::stops`]).
    pub(super) stops: &'a [Stop],
    /// The tags the totals of a field of the blood phase have columns of: those of the terminal
    /// mode of a voxels scene, or a lobule's walls ([`phase_tags`]).
    pub(super) blood_tags: &'a [String],
    /// The store's vessel pieces where they are the transports' nodes (trees), whose lumen
    /// concentrations it writes ([`VesselRows`]); `None` with beads, whose vessels stay NaN.
    pub(super) vessels: Option<VesselRows>,
    /// The observation of the fields of both phases: its curves at every stop where it takes
    /// them, its images at every output time.
    pub(super) observation: Option<&'a Observation>,
    /// What the totals call the places they count ([`TotalWords`]).
    pub(super) words: TotalWords,
}

/// The vessel pieces of the store in the trees mode: the blood's graph's nodes and then, with the
/// bile phase, the bile's. A field's lumen concentrations are its own phase's nodes, NaN at the
/// other phase's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct VesselRows {
    /// The nodes of the blood's graph, the first rows.
    pub(super) blood: usize,
    /// The nodes of the bile's graph after them; 0 without the bile phase.
    pub(super) bile: usize,
}

impl VesselRows {
    /// The store's lumen concentrations of a field of `phase` whose nodes hold `nodes`: the rows
    /// of the other phase NaN.
    fn of(self, phase: Phase, nodes: Vec<f32>) -> Vec<f32> {
        let (before, after) = match phase {
            Phase::Blood => (0, self.bile),
            Phase::Bile => (self.blood, 0),
        };
        let mut rows = vec![f32::NAN; before];
        rows.extend(nodes);
        rows.resize(rows.len() + after, f32::NAN);
        rows
    }
}

/// What the steps of a run give: its batches' and its fields' summaries, the totals of the fields
/// and the cells, the summary of the cells, and the wall times of their phases.
pub(super) struct Stepped {
    /// The transport of each batch, in the run's order of its batches.
    pub(super) batches: Vec<VoxelTransportBatch>,
    /// The transport of each field, in the order of the study's fields.
    pub(super) transport: Vec<VoxelTransportSummary>,
    /// The totals of every field, in the order of the study's fields, those of the cells after
    /// their field's ([`field_totals`]), then the observation's curves
    /// ([`Observation::totals`]).
    pub(super) totals: Vec<Total>,
    /// The cells, where the study has them.
    pub(super) cells: Option<VoxelCellsSummary>,
    /// The wall time of the batches' plans, steps and totals in s.
    pub(super) transport_time: f64,
    /// The wall time of the cells in s, their setup, their split steps and their totals; 0
    /// without them.
    pub(super) cells_time: f64,
    /// The wall time the batches waited for their output at the output times in s, and the
    /// observation's images.
    pub(super) output_time: f64,
    /// The wall time of the observation's curves in s.
    pub(super) curves_time: f64,
    /// The wall time of the observation's images in s: made, not handed to the writer.
    pub(super) volumes_time: f64,
}

/// The steps of a run from time 0 to `time.end`: every batch of `batches` advanced together from
/// stop to stop of `run` (each stop ends the step before it, [`Transport::advance_with`]). With
/// `cells` the interval of the batches of their linked fields to a stop is cut into split steps
/// at the multiples of `cells.split_step` from time 0 ([`split_end`]), the stop ending the last
/// however short (an output time inside a split step ends it there; curve times, at multiples of
/// the split step, end none early): each split step from `t` to `t + tau` advances every linked
/// batch to `t + tau / 2`, steps the cells from `t` to `t + tau` with them ([`Cells::step`]), and
/// advances them to `t + tau` (Strang splitting), each half in whole steps of the transport's
/// step and its rest as [`Transport::advance`] does; every other batch (its fields free,
/// [`crate::transport::batch::Coupling::Free`]) advances from stop to stop, as without cells, so
/// the cells change no other field's numbers. At every stop it takes each field's totals from its
/// lane of its batch ([`field_refs`]), the linked fields which do not close their law first:
/// each field whose link closes a law counts its amount in the cells and the other linked fields
/// of its law in its balance, at the ratio of their coefficients ([`Curves::take`], [`Balance`],
/// the tags of its phase); it checks each batch's fixed point
/// ([`Transport::check_fixed_point`]) and takes the observation's curves where it takes them (of
/// the fields of both phases, [`Observation::at`], [`crate::observe::Snapshot::curves`]);
/// at each output time it submits the observation's images to `writer` one at a time
/// ([`crate::observe::Snapshot::images`]) and each field's levels ([`Transport::field_levels`],
/// each coarse level weighted by the volume of the field's phase in its voxels), each image from
/// the level the run's plan gives and none the plan does not write then ([`OutputPlan::first`]),
/// and in trees mode the lumen concentrations of the vessel pieces ([`VesselRows`]), and after
/// them that the output time is done ([`OutputJob::Written`]), and steps on while the writer
/// writes them, with a line of each batch's
/// progress and of the cells' on stderr. On a CUDA device the linked batches wait for their steps
/// queued before the cells step and after their last split step to a stop, and with cells every
/// other batch for its steps to the stop, each wait counted as the batch's own, since the
/// cells' time is the device's ([`Cells::device_time`]) and the wait of their totals at the
/// stop counts in no phase; the observation's sums and images are made there, its curves
/// copied from it at every stop.
///
/// Errors: those of [`Transport::advance_with`], [`Transport::amounts`],
/// [`Transport::boundary`], [`Transport::check_fixed_point`] (a [`VoxelError::FixedPoint`] where
/// a field's amounts in single precision left their range), [`Transport::field_levels`],
/// [`Transport::nodes`], of the cells
/// ([`Cells::step`], [`Cells::amounts`]: a [`VoxelError::CellStep`] where the cell model of a
/// voxel fails), of the observation ([`Observation::at`],
/// [`crate::observe::Snapshot::curves`], [`crate::observe::Snapshot::images`]) and of `writer`.
pub(super) fn steps(
    run: &Steps<'_>,
    batches: Vec<BatchRun<'_>>,
    mut cells: Option<CellRun>,
    writer: &Writer,
) -> Result<Stepped, VoxelError> {
    let refs = run.refs;
    let linked: Vec<usize> = cells.as_ref().map_or(Vec::new(), |c| c.fields.clone());
    let ids: Vec<&str> = run.fields.iter().map(|f| f.id.as_str()).collect();
    let mut batches: Vec<Batch<'_>> = (batches.into_iter().enumerate())
        .map(|(b, run_of)| Batch {
            ids: run_of.ids(),
            linked: (linked.iter()).any(|&i| refs[i].batch == b),
            run: run_of,
            steps: Duration::ZERO,
            output: 0.0,
            reported: Instant::now(),
        })
        .collect();
    let mut curves_of: Vec<Curves> = (run.fields.iter().enumerate())
        .map(|(i, spec)| {
            let link = cells.as_ref().and_then(|c| c.link_of(i));
            let (of_cells, balance) = match (&cells, link) {
                (Some(c), Some(l)) => {
                    let of_cells = CellCurves::new(&c.model, l, c.home() == l);
                    let balance = match (c.model.closes(l), c.model.links[l].law) {
                        (_, None) => Balance::Own,
                        (true, _) => Balance::Law(
                            (0..c.fields.len())
                                .filter(|&k| k != l && c.closing_of(k) == Some(l))
                                .map(|k| ids[c.fields[k]].to_string())
                                .collect(),
                        ),
                        (false, _) => Balance::Linked,
                    };
                    (Some(of_cells), balance)
                }
                _ => (None, Balance::Own),
            };
            Curves::new(
                phase_tags(run.blood_tags, spec.phase),
                spec.phase,
                of_cells,
                balance,
            )
        })
        .collect();
    for batch in &batches {
        log::info!("voxel run: transport of {}: steps", batch.ids);
    }
    let mut now = 0.0;
    let mut curves = Vec::new();
    let (mut curves_time, mut volumes_time, mut images_output) = (0.0, 0.0, 0.0);
    for stop in run.stops {
        if let Some(cells) = &mut cells {
            // The linked batches in split steps from the last stop to this one, ending at the
            // multiples of the split step between them; none at a stop at the time already
            // reached (time 0). Each split step: the batches to its half, the cells over the
            // whole of it, the batches to its end.
            let mut t = now;
            while t < stop.t {
                let t1 = split_end(t, stop.t, cells.spec.split_step);
                let half = t + 0.5 * (t1 - t);
                for batch in batches.iter_mut().filter(|b| b.linked) {
                    batch.advance(half, run.end)?;
                }
                for batch in batches.iter_mut().filter(|b| b.linked) {
                    batch.settle()?;
                }
                let stepping = Instant::now();
                let mut transports: Vec<&mut Transport> =
                    batches.iter_mut().map(|b| &mut b.run.transport).collect();
                (cells.cells).step(&mut transports, &cells.links, t, t1)?;
                if let Some(exclusive) = &mut cells.exclusive {
                    exclusive.advance(&mut cells.cells, t1)?;
                }
                cells.steps += stepping.elapsed();
                for batch in batches.iter_mut().filter(|b| b.linked) {
                    batch.advance(t1, run.end)?;
                }
                t = t1;
            }
            // The last half step's work waited for here, so it counts in the batches' time, not
            // in the wait of the cells' totals which follow at the stop (their time is their
            // kernels' alone).
            for batch in batches.iter_mut().filter(|b| b.linked) {
                batch.settle()?;
            }
        }
        // Every other batch (each one without cells) straight to the stop, as without cells:
        // the cells change none of its numbers.
        for batch in batches.iter_mut().filter(|b| !b.linked) {
            batch.advance(stop.t, run.end)?;
            if cells.is_some() {
                // Its work waited for here, in its own time, not in the wait of the cells'
                // totals which follow.
                batch.settle()?;
            }
        }
        now = stop.t;
        let in_cells = match &mut cells {
            Some(cells) => {
                let taking = Instant::now();
                if let (Some(exclusive), Some(index)) = (&mut cells.exclusive, stop.output) {
                    exclusive.snapshot(index)?;
                }
                let amounts = cells.cells.amounts()?;
                cells.steps += taking.elapsed();
                Some(amounts)
            }
            None => None,
        };
        // The linked fields which do not close their law first: the closing field's balance
        // holds what they hold, in its units, per field.
        let mut in_laws: Vec<Option<Held>> = vec![None; run.fields.len()];
        if let Some(c) = &cells {
            for (l, &i) in c.fields.iter().enumerate() {
                if c.model.closes(l) {
                    continue;
                }
                let FieldRef { batch, lane } = refs[i];
                let taking = Instant::now();
                let held = curves_of[i].take(
                    &batches[batch].run.transport,
                    lane,
                    in_cells.as_ref(),
                    None,
                )?;
                batches[batch].steps += taking.elapsed();
                if let Some(closing) = c.closing_of(l) {
                    let into = &mut in_laws[c.fields[closing]];
                    let weighted = held.times(c.model.link_weight(l));
                    *into = Some(into.unwrap_or_default().plus(weighted));
                }
            }
        }
        for (i, curves) in curves_of.iter_mut().enumerate() {
            let link = cells.as_ref().and_then(|c| c.link_of(i));
            let closes = cells
                .as_ref()
                .zip(link)
                .is_some_and(|(c, l)| c.model.closes(l));
            if link.is_some() && !closes {
                continue;
            }
            let FieldRef { batch, lane } = refs[i];
            let taking = Instant::now();
            let of_cells = in_cells.as_ref().filter(|_| link.is_some());
            let others = closes.then(|| in_laws[i].unwrap_or_default());
            curves.take(&batches[batch].run.transport, lane, of_cells, others)?;
            batches[batch].steps += taking.elapsed();
        }
        // Every batch's fixed point within its range up to the stop (its amounts summed for the
        // curves just above among the checks), else the run fails here naming the field: at
        // every stop, the output times and the end among them.
        for batch in &mut batches {
            let checking = Instant::now();
            batch.run.transport.check_fixed_point()?;
            batch.steps += checking.elapsed();
        }
        // The observation's fields are the study's, of both phases, each its lane of its batch.
        let lanes: Vec<(&Transport, usize)> = (refs.iter())
            .map(|r| (&batches[r.batch].run.transport, r.lane))
            .collect();
        let of_cells = cells.as_ref().map(|cells| &cells.cells);
        // The movie's plan and the index of its time, at a stop which is a movie time.
        let movie_at = run.movie.zip(stop.movie);
        let observing = run
            .observation
            .filter(|o| o.takes_curves() || stop.output.is_some() || movie_at.is_some());
        if let Some(observation) = observing {
            // The view of the states once for the curves and the images.
            let taking = Instant::now();
            let now = observation.at(&lanes, of_cells)?;
            if observation.takes_curves() {
                curves.push(now.curves()?);
            }
            curves_time += taking.elapsed().as_secs_f64();
            if let Some(i) = stop.output {
                // Each image handed to the writer once made, before the next is made.
                let (making, mut writing) = (Instant::now(), 0.0);
                now.images(run.plan, i, &mut |image| {
                    let submitting = Instant::now();
                    writer.submit(OutputJob::Image {
                        name: image.name,
                        time: i,
                        levels: image.levels,
                    })?;
                    writing += submitting.elapsed().as_secs_f64();
                    Ok(())
                })?;
                volumes_time += making.elapsed().as_secs_f64() - writing;
                images_output += writing;
            }
            if let Some((plan, m)) = movie_at {
                // The movie's images of the observation, as an output time's.
                let (making, mut writing) = (Instant::now(), 0.0);
                now.images(plan, m, &mut |image| {
                    let submitting = Instant::now();
                    writer.submit(OutputJob::Movie {
                        name: image.name,
                        time: m,
                        levels: image.levels,
                    })?;
                    writing += submitting.elapsed().as_secs_f64();
                    Ok(())
                })?;
                volumes_time += making.elapsed().as_secs_f64() - writing;
                images_output += writing;
            }
        }
        drop(lanes);
        if let Some((plan, m)) = movie_at {
            for batch in &mut batches {
                let transport = &mut batch.run.transport;
                let writing = Instant::now();
                for spec in &batch.run.specs {
                    let k = transport.lane_of(&spec.id).expect("its lane");
                    if let Some(first) = plan.first(&spec.id, m) {
                        writer.submit(OutputJob::Movie {
                            name: spec.id.clone(),
                            time: m,
                            levels: transport.field_levels(k, first)?,
                        })?;
                    }
                }
                batch.output += writing.elapsed().as_secs_f64();
            }
            // The movie time done, after its last image.
            writer.submit(OutputJob::MovieWritten { index: m })?;
        }
        if let Some(i) = stop.output {
            for batch in &mut batches {
                let transport = &mut batch.run.transport;
                progress(&batch.ids, stop.t, run.end, transport.steps(), batch.steps);
                batch.reported = Instant::now();
                let writing = Instant::now();
                for spec in &batch.run.specs {
                    let (id, k) = (&spec.id, transport.lane_of(&spec.id).expect("its lane"));
                    if let Some(first) = run.plan.first(id, i) {
                        writer.submit(OutputJob::Image {
                            name: id.clone(),
                            time: i,
                            levels: transport.field_levels(k, first)?,
                        })?;
                    }
                    if let Some(rows) = run.vessels {
                        writer.submit(OutputJob::Lumen {
                            name: id.clone(),
                            time: i,
                            values: rows.of(spec.phase, transport.nodes(k)?),
                        })?;
                    }
                }
                batch.output += writing.elapsed().as_secs_f64();
            }
            // The output time done: after its last job (the observation's images above, each
            // field's levels and lumen here), so the root counts it once all are written.
            writer.submit(OutputJob::Written { index: i })?;
            if let Some(cells) = &cells {
                let id = ids[cells.fields[cells.home()]];
                let split_steps = cells.cells.stats().split_steps;
                let time = Duration::from_secs_f64(cells.steps_time());
                cells_progress(id, stop.t, run.end, split_steps, time);
            }
        }
    }

    let mut stepped = Stepped {
        batches: Vec::with_capacity(batches.len()),
        transport: Vec::with_capacity(run.fields.len()),
        totals: Vec::new(),
        cells: cells.as_ref().map(cells_summary),
        transport_time: 0.0,
        cells_time: cells.as_ref().map_or(0.0, CellRun::time),
        output_time: images_output,
        curves_time,
        volumes_time,
    };
    for batch in &batches {
        let summary = batch_summary(batch)?;
        stepped.transport_time += summary.timings.plan + summary.timings.steps;
        stepped.output_time += summary.timings.output;
        stepped.batches.push(summary);
    }
    // A linked field which does not close its law reports the balance it is part of, its
    // closing field's.
    let shared: Vec<f64> = (0..run.fields.len())
        .map(|i| {
            let c = cells.as_ref();
            let closing = c.and_then(|c| c.link_of(i).and_then(|l| c.closing_of(l)));
            match (c, closing) {
                (Some(c), Some(closing)) => curves_of[c.fields[closing]].residual(),
                _ => curves_of[i].residual(),
            }
        })
        .collect();
    for (i, (spec, curves)) in run.fields.iter().zip(curves_of).enumerate() {
        let FieldRef { batch, lane } = refs[i];
        let transport = &batches[batch].run.transport;
        stepped.transport.push(VoxelTransportSummary {
            field: spec.id.clone(),
            phase: spec.phase,
            batch: batch as u32,
            diffusion: transport.diffusion(lane)?.map(|d| VoxelDiffusionSummary {
                kappa: d.kappa,
                class: d.class as u32,
                method: match d.method {
                    DiffusionMethod::Cg => VoxelDiffusionMethod::Cg,
                    DiffusionMethod::DirectionalImplicit => {
                        VoxelDiffusionMethod::DirectionalImplicit
                    }
                },
                preconditioner: match d.preconditioner {
                    Preconditioner::Jacobi => VoxelPreconditioner::Jacobi,
                    Preconditioner::None => VoxelPreconditioner::None,
                    Preconditioner::VCycle => VoxelPreconditioner::VCycle,
                },
                iterations_max: d.max_iterations,
                iterations_mean: d.mean_iterations,
            }),
            courant: transport.courant(lane),
            residual: shared[i],
        });
        stepped
            .totals
            .extend(field_totals(&spec.id, curves, &run.words));
    }
    if let Some(observation) = run.observation {
        stepped
            .totals
            .extend(observation.totals(&curves, &run.words));
    }
    Ok(stepped)
}

/// The summary of the batch `batch` after its steps: its fields, phase and coupling, its lanes
/// and tiles, its diffusion set and classes by their fields' ids, its step, steps and sweep, and
/// its timings.
///
/// Errors: those of [`Transport::diffusion_set`] and [`Transport::diffusion_tile`].
fn batch_summary(batch: &Batch<'_>) -> Result<VoxelTransportBatch, VoxelError> {
    let transport = &batch.run.transport;
    let id = |k: usize| transport.field(k).to_string();
    let set = transport.diffusion_set()?;
    let passes = transport.passes();
    Ok(VoxelTransportBatch {
        fields: (0..transport.lanes()).map(id).collect(),
        phase: batch.run.specs[0].phase,
        coupling: match batch.linked {
            true => VoxelCoupling::Cells,
            false => VoxelCoupling::Free,
        },
        lanes: transport.lanes() as u32,
        tile: transport.tile() as u32,
        diffusion_tile: transport.diffusion_tile()? as u32,
        diffuses: set.lanes.iter().map(|&k| id(k)).collect(),
        diffusion_classes: (set.classes.iter())
            .map(|class| VoxelDiffusionClass {
                porosity: class.porosity,
                diffusion: class.diffusion,
                fields: class.lanes.clone().map(id).collect(),
            })
            .collect(),
        dt: transport.dt(),
        steps: transport.steps(),
        depth: transport.depth() as u64,
        order: transport.sweep_order(),
        well_links: transport.well_links(),
        passes: transport.is_parted().then_some(VoxelPasses {
            min: passes.min,
            mean: passes.mean,
            max: passes.max,
        }),
        timings: VoxelTransportTimings {
            plan: batch.run.plan,
            steps: batch.steps.as_secs_f64(),
            output: batch.output,
        },
    })
}

/// The summary of the cells `cells`.
fn cells_summary(cells: &CellRun) -> VoxelCellsSummary {
    let model = &cells.model;
    let ids = &model.source.state_ids;
    let stats = cells.cells.stats();
    VoxelCellsSummary {
        model: cells.spec.model.display().to_string(),
        links: (model.links.iter().enumerate())
            .map(|(l, link)| VoxelCellLink {
                field: link.field.clone(),
                species: ids[link.state].clone(),
                phase: link.phase,
                closes: model.closes(l),
            })
            .collect(),
        states: model.stored.iter().map(|&k| ids[k].clone()).collect(),
        laws: (model.laws.iter())
            .map(|law| law.states.iter().map(|&(k, _)| ids[k].clone()).collect())
            .collect(),
        split_step: cells.spec.split_step,
        split_steps: stats.split_steps,
        rtol: model.rtol,
        atol: model.atol,
        steps_accepted: stats.accepted,
        steps_rejected: stats.rejected,
        projection: stats.projection,
        timings: VoxelCellsTimings {
            setup: cells.setup,
            steps: cells.steps_time(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::split_end;

    /// The split steps from `from` to `to` of `split`, as [`super::steps`] cuts them.
    fn split_steps(from: f64, to: f64, split: f64) -> Vec<(f64, f64)> {
        let mut steps = Vec::new();
        let mut t = from;
        while t < to {
            let t1 = split_end(t, to, split);
            steps.push((t, t1));
            t = t1;
        }
        steps
    }

    #[test]
    fn split_steps_keep_to_the_multiples_of_the_split_step_and_end_at_the_stops() {
        // Stops at 0.3 and 1.7 inside the first split step of 5 s: three split steps to 5 s,
        // the grid of 5 s kept after them.
        let mut steps = Vec::new();
        for (from, to) in [(0.0, 0.3), (0.3, 1.7), (1.7, 5.0), (5.0, 15.0)] {
            steps.extend(split_steps(from, to, 5.0));
        }
        assert_eq!(
            steps,
            [
                (0.0, 0.3),
                (0.3, 1.7),
                (1.7, 5.0),
                (5.0, 10.0),
                (10.0, 15.0)
            ]
        );
        // After a stop off the grid the next split step ends at the next multiple, not a split
        // step later.
        assert_eq!(
            split_steps(7.0, 20.0, 5.0),
            [(7.0, 10.0), (10.0, 15.0), (15.0, 20.0)]
        );
        // No stop at the time reached: no split step.
        assert!(split_steps(0.0, 0.0, 5.0).is_empty());
        // Within rounding of a multiple, no sliver: a stop just past one ends the split step
        // there, and a time just below one counts as it.
        let tiny = 5.0 * 1e-12;
        assert_eq!(split_steps(0.0, 5.0 + tiny, 5.0), [(0.0, 5.0 + tiny)]);
        assert_eq!(split_steps(5.0 - tiny, 10.0, 5.0), [(5.0 - tiny, 10.0)]);
        // A split step of 0.1, which floats do not hold: 30 split steps to 3 s.
        let tenths = split_steps(0.0, 3.0, 0.1);
        assert_eq!(tenths.len(), 30);
        assert!(tenths.iter().all(|(a, b)| (b - a - 0.1).abs() < 1e-12));
    }
}
