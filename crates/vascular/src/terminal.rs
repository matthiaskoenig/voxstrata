use crate::{error::SolverError, integrator::copy_values};

/// The terminal part between the inflow and the outflow trees. The trees see only this trait, so
/// another model of the tissue can replace [`SinusoidTerminals`].
///
/// Terminals are numbered `0..n_terminals()`, in the order of the edges of the trees connected to
/// them. Trees are numbered within their direction: inflow trees in the order of the rows of
/// `T.arrow`, outflow trees in the order in which they are passed to the simulation.
pub trait TerminalPart: Send {
    fn n_terminals(&self) -> usize;

    fn n_inflow_trees(&self) -> usize;

    /// The number of substances.
    fn substances(&self) -> usize {
        1
    }

    /// Concentration flowing into every terminal from `inflow_tree`, constant during the next
    /// [`advance`](Self::advance), `(terminal, substance)`.
    fn set_inflow(&mut self, inflow_tree: usize, concentrations: &[f64]);

    /// Integrate from `t` to `t_end`.
    fn advance(&mut self, t: f64, t_end: f64) -> Result<(), SolverError>;

    /// Concentration flowing from every terminal into `outflow_tree` at the end of the last
    /// time step, `(terminal, substance)`; may differ between the outflow trees.
    fn outflow(&self, outflow_tree: usize, concentrations: &mut [f64]);

    /// The concentration which, constant over the last time step, carries the amount which
    /// flowed from every terminal into `outflow_tree`: its mean over the step.
    fn outflow_mean(&self, outflow_tree: usize, concentrations: &mut [f64]) {
        self.outflow(outflow_tree, concentrations);
    }

    /// All values to save, in the order of the rows of the solution.
    fn state(&self) -> &[f64];
}

/// The terminal part of `ode_terminal.jl`: one well-mixed compartment per terminal,
/// `dT/dt = (Σ Q_in c_in - Q_out T) / V`. All outflow trees get the same concentration `T`.
///
/// The inflow is constant during a time step, so the equation is solved exactly.
pub struct SinusoidTerminals {
    n_rows: usize,
    substances: usize,
    /// `(n_rows, n_terminals)` blocks in column-major order: row 0 the terminal (flow: summed
    /// outflow), then one row per inflow tree.
    flows: Vec<f64>,
    /// `(terminal, row, substance)`: row 0 the terminal, then the inflow concentrations.
    state: Vec<f64>,
    /// The means of the terminals over the last time step, `(terminal, substance)`.
    mean: Vec<f64>,
    volume: f64,
    /// Of every terminal, for the time step `factors_dt`: `exp(-k dt)` and
    /// `(1 - exp(-k dt)) / (k V)`, with `k` its outflow over its volume.
    factors: Vec<(f64, f64)>,
    factors_dt: f64,
}

impl SinusoidTerminals {
    /// One substance.
    pub fn new(flows: &[f64], n_rows: usize, volume: f64) -> Result<Self, SolverError> {
        Self::with_substances(flows, n_rows, volume, 1)
    }

    pub fn with_substances(
        flows: &[f64],
        n_rows: usize,
        volume: f64,
        substances: usize,
    ) -> Result<Self, SolverError> {
        let ok = n_rows > 0
            && substances > 0
            && flows.len().is_multiple_of(n_rows)
            && volume > 0.0
            && volume.is_finite()
            && flows.iter().all(|q| q.is_finite());
        if !ok {
            return Err(SolverError::InvalidInput(
                "flows or volume of the terminals".into(),
            ));
        }
        Ok(Self {
            n_rows,
            substances,
            flows: flows.to_vec(),
            state: vec![0.0; flows.len() * substances],
            mean: vec![0.0; flows.len() / n_rows * substances],
            volume,
            factors: Vec::new(),
            factors_dt: f64::NAN,
        })
    }
}

impl TerminalPart for SinusoidTerminals {
    fn n_terminals(&self) -> usize {
        self.flows.len() / self.n_rows
    }

    fn n_inflow_trees(&self) -> usize {
        self.n_rows - 1
    }

    fn substances(&self) -> usize {
        self.substances
    }

    fn set_inflow(&mut self, inflow_tree: usize, concentrations: &[f64]) {
        let k = self.substances;
        let blocks = self.state.chunks_exact_mut(self.n_rows * k);
        for (block, c) in blocks.zip(concentrations.chunks_exact(k)) {
            let row = &mut block[(inflow_tree + 1) * k..(inflow_tree + 2) * k];
            copy_values(row, c);
        }
    }

    fn advance(&mut self, t: f64, t_end: f64) -> Result<(), SolverError> {
        let dt = t_end - t;
        let k = self.substances;
        let volume = self.volume;
        // the factors of the time step, unless it is the last one (to the last bits of a grid)
        if (dt - self.factors_dt).abs() > 1e-10 * dt || self.factors.is_empty() {
            self.factors.clear();
            self.factors
                .extend(self.flows.chunks_exact(self.n_rows).map(|q| {
                    let rate = q[0] / volume;
                    // (1 - exp(-rate dt)) / rate
                    let phi = if rate == 0.0 {
                        dt
                    } else {
                        -(-rate * dt).exp_m1() / rate
                    };
                    (1.0 - rate * phi, phi / volume)
                }));
            self.factors_dt = dt;
        }
        let blocks = self.state.chunks_exact_mut(self.n_rows * k);
        let flows = self.flows.chunks_exact(self.n_rows);
        let means = self.mean.chunks_exact_mut(k);
        let mut sum = 0.0;
        for (((block, q), mean), &(decay, weight)) in
            blocks.zip(flows).zip(means).zip(&self.factors)
        {
            let (terminal, inflows) = block.split_at_mut(k);
            for (s, (u, mean)) in terminal.iter_mut().zip(mean).enumerate() {
                let rows = inflows.chunks_exact(k).zip(&q[1..]);
                let inflow: f64 = rows.map(|(c, q)| c[s] * q).sum();
                let u0 = *u;
                *u = decay * u0 + weight * inflow;
                // what flowed in less what stayed is what flowed out, Q_out dt times the mean
                *mean = if q[0] == 0.0 {
                    0.5 * (u0 + *u)
                } else {
                    (inflow * dt - volume * (*u - u0)) / (q[0] * dt)
                };
                sum += *u;
            }
        }
        if !sum.is_finite() {
            return Err(SolverError::NotFinite { t });
        }
        Ok(())
    }

    fn outflow(&self, _outflow_tree: usize, concentrations: &mut [f64]) {
        let k = self.substances;
        let blocks = self.state.chunks_exact(self.n_rows * k);
        for (c, block) in concentrations.chunks_exact_mut(k).zip(blocks) {
            copy_values(c, &block[..k]);
        }
    }

    fn outflow_mean(&self, _outflow_tree: usize, concentrations: &mut [f64]) {
        let n = concentrations.len().min(self.mean.len());
        concentrations[..n].copy_from_slice(&self.mean[..n]);
    }

    fn state(&self) -> &[f64] {
        &self.state
    }
}
