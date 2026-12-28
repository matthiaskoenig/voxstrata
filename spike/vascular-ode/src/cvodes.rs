//! One vascular tree as a native model of sbmlsim-engine: its tanks are the states, the values
//! the coupling sets (the terminal edges) are parameters, and the dose is a function of time.
//! The coefficients are built from the table here, independently of `vascular::Tree`.

use std::collections::BTreeMap;

use sbmlsim_abi::{
    Entity, EntityKind, JacobianKind, MODEL_CONTRACT, ModelDescription, ModelSizes, SparsityPattern,
};
use sbmlsim_engine::ModelFns;
use vascular::Dose;

use crate::set::TreeTable;

const MARGINAL: i16 = 0;
const OTHER: i16 = 1;
const PRETERMINAL: i16 = 2;
const TERMINAL: i16 = 3;

#[derive(Clone, Copy)]
enum Source {
    State(u32),
    Parameter(u32),
    Dose,
}

/// `y_i' = sum_j c_ij source_j - d_i y_i`.
pub struct TreeModel {
    decay: Vec<f64>,
    offset: Vec<usize>,
    inputs: Vec<(Source, f64)>,
    jacobian: Vec<f64>,
    dose: Dose,
    root_flow: f64,
    sizes: ModelSizes,
    /// The states of the edges connected to the terminals (inflow trees), in their order.
    pub coupling: Vec<usize>,
    pub n_parameters: usize,
    pub is_inflow: bool,
}

/// Whether row `k` of the table is integrated.
pub fn is_state(table: &TreeTable, k: usize) -> bool {
    !(table.groups[k] == TERMINAL || (table.groups[k] == MARGINAL && table.is_inflow))
}

impl TreeModel {
    pub fn new(table: &TreeTable, dose: Dose) -> (TreeModel, ModelDescription) {
        let n = table.groups.len();
        let of = |idx: &'_ [i64], offset: &'_ [i64], k: usize| -> Vec<usize> {
            idx[(offset[k] - 1) as usize..(offset[k + 1] - 1) as usize]
                .iter()
                .map(|&e| (e - 1) as usize)
                .collect()
        };
        let pre = |k| of(&table.predecessors, &table.predecessors_offset, k);
        let post = |k| of(&table.successors, &table.successors_offset, k);
        let mut source = Vec::with_capacity(n);
        let (mut n_states, mut n_parameters) = (0u32, 0u32);
        for k in 0..n {
            source.push(if is_state(table, k) {
                n_states += 1;
                Source::State(n_states - 1)
            } else if table.groups[k] == TERMINAL {
                n_parameters += 1;
                Source::Parameter(n_parameters - 1)
            } else {
                Source::Dose
            });
        }
        let (mut decay, mut offset, mut inputs) = (Vec::new(), vec![0], Vec::new());
        let mut columns: Vec<BTreeMap<u32, f64>> = vec![BTreeMap::new(); n_states as usize];
        let mut root_flow = 1.0;
        for k in 0..n {
            let (q, v) = (table.flows[k], table.volumes[k]);
            let sum = |edges: Vec<usize>| edges.iter().map(|&e| table.flows[e]).sum::<f64>();
            if table.groups[k] == MARGINAL && table.is_inflow {
                root_flow = sum(post(k));
            }
            let Source::State(i) = source[k] else {
                continue;
            };
            let n_post = post(k).len() as f64;
            let (out, flow_of_predecessor) = match (table.groups[k], table.is_inflow) {
                (OTHER, true) => (sum(post(k)), false),
                (PRETERMINAL, _) => (q * n_post, false),
                (MARGINAL, false) => (sum(pre(k)), true),
                (OTHER, false) => (q * n_post, true),
                (group, _) => panic!("ODE group {group}"),
            };
            decay.push(out / v);
            *columns[i as usize].entry(i).or_default() -= out / v;
            for p in pre(k) {
                let c = if flow_of_predecessor {
                    table.flows[p]
                } else {
                    q
                } / v;
                inputs.push((source[p], c));
                if let Source::State(j) = source[p] {
                    *columns[j as usize].entry(i).or_default() += c;
                }
            }
            offset.push(inputs.len());
        }
        let mut pattern = SparsityPattern {
            n: n_states,
            col_ptr: vec![0],
            row_idx: Vec::new(),
        };
        let mut jacobian = Vec::new();
        for column in &columns {
            for (&row, &value) in column {
                pattern.row_idx.push(row);
                jacobian.push(value);
            }
            pattern.col_ptr.push(pattern.row_idx.len() as u32);
        }
        let entity = |id: String| Entity {
            id,
            kind: EntityKind::Parameter,
            initial: 0.0,
            settable: true,
        };
        let description = ModelDescription {
            jacobian_p: None,
            contract: MODEL_CONTRACT.to_string(),
            compiler: "vascular tree".to_string(),
            id: format!("tree_{}", table.id),
            states: (0..n_states).map(|i| entity(format!("u{i}"))).collect(),
            parameters: (0..n_parameters).map(|i| entity(format!("c{i}"))).collect(),
            selections: Vec::new(),
            jacobian: JacobianKind::Analytic(pattern),
            events: vec![],
            n_roots: 0,
            n_discontinuity_roots: 0,
            time_roots: Vec::new(),
            n_algebraic: 0,
            n_delays: 0,
            max_delay: None,
            n_constants: 0,
            units: BTreeMap::new(),
            driven: Vec::new(),
            t_ref: None,
            unit_definitions: Default::default(),
            time_unit: None,
            initial_assignments: Vec::new(),
            time_dependent: table.is_inflow,
            autonomous: false,
            draws: Vec::new(),
            stochastic: None,
        };
        let coupling = (0..n)
            .filter(|&k| table.groups[k] == PRETERMINAL)
            .map(|k| match source[k] {
                Source::State(i) => i as usize,
                _ => unreachable!(),
            })
            .collect();
        let model = TreeModel {
            decay,
            offset,
            inputs,
            jacobian,
            dose,
            root_flow,
            sizes: ModelSizes::of(&description),
            coupling,
            n_parameters: n_parameters as usize,
            is_inflow: table.is_inflow,
        };
        (model, description)
    }
}

impl ModelFns for TreeModel {
    fn defaults(&self, p: &mut [f64], y: &mut [f64]) {
        p[..self.n_parameters].fill(0.0);
        y.fill(0.0);
    }
    fn init(&self, _t: f64, _p: &mut [f64], _y: &mut [f64], _fixed: &[u8]) {}
    fn rhs(&self, t: f64, y: &[f64], p: &[f64], ydot: &mut [f64]) {
        let dose = if self.is_inflow {
            self.dose.rate(t) / self.root_flow
        } else {
            0.0
        };
        for (i, out) in ydot.iter_mut().enumerate() {
            let mut sum = -self.decay[i] * y[i];
            for &(source, c) in &self.inputs[self.offset[i]..self.offset[i + 1]] {
                sum += c * match source {
                    Source::State(j) => y[j as usize],
                    Source::Parameter(j) => p[j as usize],
                    Source::Dose => dose,
                };
            }
            *out = sum;
        }
    }
    fn jac(&self, _t: f64, _y: &[f64], _p: &[f64], values: &mut [f64]) {
        values.copy_from_slice(&self.jacobian);
    }
    fn roots(&self, _t: f64, _y: &[f64], _p: &[f64], _g: &mut [f64]) {}
    fn trigger(&self, _i: u32, _t: f64, _y: &[f64], _p: &[f64]) -> bool {
        false
    }
    fn priority(&self, _i: u32, _t: f64, _y: &[f64], _p: &[f64]) -> f64 {
        0.0
    }
    fn delay(&self, _i: u32, _t: f64, _y: &[f64], _p: &[f64]) -> f64 {
        0.0
    }
    fn event_values(&self, _i: u32, _t: f64, _y: &[f64], _p: &[f64], _out: &mut [f64]) {}
    fn event_apply(&self, _i: u32, _t: f64, _values: &[f64], _y: &mut [f64], _p: &mut [f64]) {}
    fn selections(&self, _t: f64, _y: &[f64], _p: &[f64], _mask: &[u8], _out: &mut [f64]) {}
    fn assign(&self, _t: f64, _y: &mut [f64], _p: &mut [f64]) {}
    fn sizes(&self) -> ModelSizes {
        self.sizes.clone()
    }
}
