//! The steps of a time step: a fixed number, or steps which follow the error estimate.

use crate::{
    error::SolverError,
    radau::{Scheme, Swept},
};

/// How a time step `dt` of the simulation is divided into steps of the method.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SolverOptions {
    /// `steps` equal steps per time step. One step is enough where the time step is that of a
    /// coupling which is exchanged once per time step: its error is far below the error of the
    /// exchange.
    Fixed { steps: usize, scheme: Scheme },
    /// Steps of the Radau scheme which keep the estimated error of every edge below
    /// `abstol + reltol * |u|`; `max_steps`: largest number of steps (accepted and rejected)
    /// within one time step.
    Adaptive {
        abstol: f64,
        reltol: f64,
        max_steps: usize,
    },
}

impl SolverOptions {
    /// `steps` steps of the Radau scheme per time step.
    pub fn fixed(steps: usize) -> Self {
        Self::Fixed {
            steps,
            scheme: Scheme::Radau,
        }
    }

    pub fn check(&self) -> Result<(), SolverError> {
        let ok = match *self {
            Self::Fixed { steps, .. } => steps > 0,
            Self::Adaptive {
                abstol,
                reltol,
                max_steps,
            } => {
                abstol > 0.0
                    && reltol >= 0.0
                    && max_steps > 0
                    && abstol.is_finite()
                    && reltol.is_finite()
            }
        };
        if ok {
            Ok(())
        } else {
            Err(SolverError::InvalidInput(
                "steps > 0, or abstol > 0, reltol >= 0 and max_steps > 0 are needed".into(),
            ))
        }
    }

    pub(crate) fn scheme(&self) -> Scheme {
        match *self {
            Self::Fixed { scheme, .. } => scheme,
            Self::Adaptive { .. } => Scheme::Radau,
        }
    }

    pub(crate) fn is_adaptive(&self) -> bool {
        matches!(self, Self::Adaptive { .. })
    }
}

/// What the steps of a time step are taken on: one tree, or the system of all of them.
pub(crate) trait Sweep {
    /// Before the first step of a time step: forgets the amounts of the last one.
    fn begin(&mut self);
    /// One step `h` from `t`: the stage values, and without an error estimate (`tolerances`:
    /// `abstol` and `reltol`) the new values.
    fn sweep(&mut self, t: f64, h: f64, tolerances: Option<(f64, f64)>, parallel: bool) -> Swept;
    /// Keeps the step `h` just swept: with `adaptive` its last stage values are the new values.
    fn accept(&mut self, h: f64, adaptive: bool);
    /// The times which no step may contain: the kinks of the doses.
    fn kinks(&self, kinks: &mut Vec<f64>);
    /// Whether the inputs jump at the start of every time step.
    fn jumps(&self) -> bool;
    /// After the last step of a time step, which ends at `t_end`.
    fn finish(&mut self, t_end: f64);
}

/// The steps of the time steps of one tree or system.
pub(crate) struct Controller {
    options: SolverOptions,
    /// The step sizes proposed for the start of the next time step (adaptive steps): the one
    /// after the last step of this one, and the first step of this one, which the next one starts
    /// with where the inputs jump at every time step.
    h_next: f64,
    h_first: f64,
    pub(crate) n_steps: usize,
    pub(crate) n_rejected: usize,
    kinks: Vec<f64>,
}

impl Controller {
    pub(crate) fn new(options: SolverOptions) -> Result<Self, SolverError> {
        options.check()?;
        Ok(Self {
            options,
            h_next: f64::INFINITY,
            h_first: f64::INFINITY,
            n_steps: 0,
            n_rejected: 0,
            kinks: Vec::new(),
        })
    }

    /// Integrates `system` from `t` to `t_end`.
    pub(crate) fn advance(
        &mut self,
        system: &mut impl Sweep,
        t: f64,
        t_end: f64,
        parallel: bool,
    ) -> Result<(), SolverError> {
        system.begin();
        // a dose has a kink at its stop time: never step over it
        let margin = 1e-9 * (t_end - t);
        let mut kinks = std::mem::take(&mut self.kinks);
        kinks.clear();
        system.kinks(&mut kinks);
        kinks.retain(|&kink| t + margin < kink && kink < t_end - margin);
        kinks.sort_by(f64::total_cmp);
        kinks.dedup();
        kinks.push(t_end);
        let mut steps = 0;
        let mut start = t;
        let mut result = Ok(());
        for &end in &kinks {
            result = self.advance_smooth(system, start, end, &mut steps, parallel);
            if result.is_err() {
                break;
            }
            start = end;
        }
        self.kinks = kinks;
        result?;
        system.finish(t_end);
        Ok(())
    }

    fn advance_smooth(
        &mut self,
        system: &mut impl Sweep,
        t0: f64,
        t_end: f64,
        steps: &mut usize,
        parallel: bool,
    ) -> Result<(), SolverError> {
        let (abstol, reltol, max_steps) = match self.options {
            SolverOptions::Fixed { steps, .. } => {
                let h = (t_end - t0) / steps as f64;
                for k in 0..steps {
                    let t = t0 + k as f64 * h;
                    if !system.sweep(t, h, None, parallel).sum.is_finite() {
                        return Err(SolverError::NotFinite { t });
                    }
                    system.accept(h, false);
                    self.n_steps += 1;
                }
                return Ok(());
            }
            SolverOptions::Adaptive {
                abstol,
                reltol,
                max_steps,
            } => (abstol, reltol, max_steps),
        };
        let mut t = t0;
        let mut h = if system.jumps() {
            self.h_first
        } else {
            self.h_next
        };
        let mut first = true;
        // the first step after the inputs changed, or the step after a rejected one
        let mut unsettled = true;
        loop {
            let left = t_end - t;
            let last = h >= left * (1.0 - 1e-12);
            let step = if last { left } else { h.min(0.5 * left) };
            if *steps == max_steps {
                return Err(SolverError::TooManySteps { t, max_steps });
            }
            *steps += 1;

            let swept = system.sweep(t, step, Some((abstol, reltol)), parallel);
            if !swept.sum.is_finite() {
                return Err(SolverError::NotFinite { t });
            }
            let error = if unsettled && swept.error >= 1.0 {
                swept.error_moved
            } else {
                swept.error
            };
            // the embedded method has order 3
            let factor = if error > 0.0 {
                (0.9 * error.powf(-0.25)).clamp(0.2, 8.0)
            } else {
                8.0
            };
            if error > 1.0 {
                self.n_rejected += 1;
                h = step * factor.min(0.9);
                unsettled = true;
                continue;
            }
            system.accept(step, true);
            self.n_steps += 1;
            unsettled = false;
            h = step * factor;
            if first {
                self.h_first = step;
                first = false;
            }
            if last {
                self.h_next = h;
                return Ok(());
            }
            t += step;
        }
    }
}
