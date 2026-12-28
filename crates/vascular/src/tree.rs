//! Equations of one vascular tree.
//!
//! Every edge is a well-mixed compartment, and all equations are linear:
//! `du_i/dt = Σ_j c_ij u_j - d_i u_i` with the predecessors `j` of `i`. [`Tree`] stores the
//! coefficients `c_ij`, `d_i` with the edges sorted in flow order (predecessors first), so that an
//! implicit stage is solved in one sweep.
//!
//! The terminal part between the trees has equations of the same form ([`Tree::terminals`]), so
//! the whole system of the trees and the terminals is swept as one ([`crate::System`]).
//!
//! The values of a tree have positions: first the inputs, which no equation of the tree changes
//! (the dose of an inflow tree, then the terminal edges the coupling sets, in the order of the
//! terminals), then the integrated edges in flow order. The integrated edges are a trunk and
//! blocks: a block is a set of whole subtrees, so the blocks depend on the trunk alone (a tree
//! which branches along the flow) or the trunk on the blocks alone (a tree which converges), and
//! the blocks are swept at the same time.

use std::ops::Range;

use crate::error::SolverError;

/// Codes of the edges, `ODE_groups` in `definitions.jl`.
pub mod group {
    pub const MARGINAL: i16 = 0;
    pub const OTHER: i16 = 1;
    pub const PRETERMINAL: i16 = 2;
    pub const TERMINAL: i16 = 3;
}

/// Parameters of a tree in the row order of its table, `VascularTreeParameters` in
/// `definitions.jl`. The neighbours of edge `k` are `idx[offset[k]..offset[k + 1]]`; indices and
/// offsets start at `index_base` (1 for Julia arrays).
#[derive(Debug, Clone, Copy)]
pub struct TreeData<'a> {
    pub is_inflow: bool,
    pub flows: &'a [f64],
    pub volumes: &'a [f64],
    pub groups: &'a [i16],
    pub predecessors: &'a [i64],
    pub predecessors_offset: &'a [i64],
    pub successors: &'a [i64],
    pub successors_offset: &'a [i64],
    pub index_base: i64,
}

/// A network of compartments for [`Tree::network`]. The flows are above 0.
#[derive(Debug, Clone, Copy)]
pub struct Network<'a> {
    /// The volume of every compartment.
    pub volumes: &'a [f64],
    /// The flows between compartments: from, to, flow. Without a cycle.
    pub edges: &'a [(u32, u32, f64)],
    /// The flows into the network from outside: the compartment and the flow.
    pub inlets: &'a [(u32, f64)],
    /// The flows out of the network: the compartment and the flow.
    pub outlets: &'a [(u32, f64)],
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    /// Integrated.
    State,
    /// Constant within a time step: terminal edges, set by the coupling.
    Constant,
    /// Marginal edge of an inflow tree: the dose concentration.
    Dose,
}

/// Fewest edges of a block: below, a block costs more to hand to a thread than to sweep.
const MIN_BLOCK: usize = 512;
/// The blocks a tree is cut into at most, about: a block has `1 / BLOCKS` of the edges or more.
const BLOCKS: usize = 64;

/// The equations by row, before the rows have positions.
struct Rows {
    /// The row of the dose, and the rows the coupling sets, in the order of the terminals.
    dose: Option<usize>,
    coupling_in: Vec<usize>,
    /// The rows the coupling reads, in the order of the terminals.
    coupling_out: Vec<usize>,
    /// Of every row: whether it is integrated, `d_i`, its volume and its inputs `(row, c_ij)`.
    is_state: Vec<bool>,
    decay: Vec<f64>,
    volume: Vec<f64>,
    inputs: Vec<Vec<(usize, f64)>>,
    is_inflow: bool,
    root_flow: f64,
}

#[derive(Debug, Clone)]
pub struct Tree {
    /// Table row of every position.
    pub(crate) row: Vec<usize>,
    /// The inputs are the positions `0..n_inputs`.
    pub(crate) n_inputs: usize,
    /// The position of the dose of an inflow tree.
    pub(crate) dose_position: Option<usize>,
    /// `d_i` and the volume of every position (0 for an input).
    pub(crate) decay: Vec<f64>,
    pub(crate) volume: Vec<f64>,
    /// The inputs of position `i` are `offset[i]..offset[i + 1]` of `input` (the position of the
    /// predecessor) and `coefficient` (`c_ij`).
    pub(crate) offset: Vec<u32>,
    pub(crate) input: Vec<u32>,
    pub(crate) coefficient: Vec<f64>,
    /// The integrated positions which are swept one after the other.
    pub(crate) trunk: Range<usize>,
    /// The blocks, each a range of positions; all of them before the trunk or all after it.
    pub(crate) blocks: Vec<Range<usize>>,
    /// The positions the coupling sets (terminal edges; the inflows of the terminal part), in the
    /// order of the terminals, and whether an equation reads them.
    pub(crate) coupling_in: Range<usize>,
    pub(crate) coupling_in_used: bool,
    /// The positions the coupling reads, in the order of the terminals (the preterminal edges of
    /// an inflow tree; the terminals of the terminal part), and the flow which leaves the tree
    /// from each.
    pub(crate) coupling_out: Vec<usize>,
    pub(crate) coupling_flow: Vec<f64>,
    /// The flows which carry the inputs into the integrated edges, `(position of the input,
    /// c_ij V_i)`, and the flows which leave the integrated edges for no other one, but for those
    /// of `coupling_out`, `(position, d_j V_j - sum of c_ij V_i)`: the amounts in and out of the
    /// tree.
    pub(crate) intakes: Vec<(u32, f64)>,
    pub(crate) exits: Vec<(u32, f64)>,
    n_terminals: usize,
    pub(crate) is_inflow: bool,
    /// The flow the dose enters an inflow tree with.
    pub(crate) root_flow: f64,
}

impl Tree {
    /// `integrate_terminals`: the terminal edges of an inflow tree are integrated (independent
    /// simulation) instead of constant.
    pub fn new(data: &TreeData, integrate_terminals: bool) -> Result<Self, SolverError> {
        let invalid = |message: String| Err(SolverError::InvalidInput(message));
        let n = data.groups.len();
        if n == 0 || n > u32::MAX as usize {
            return invalid(format!("a tree with {n} edges"));
        }
        if data.flows.len() != n || data.volumes.len() != n {
            return invalid("flows, volumes and groups have different lengths".into());
        }
        if integrate_terminals && !data.is_inflow {
            return invalid("only inflow trees can be simulated independently".into());
        }
        if let Some(k) = (0..n).find(|&k| !(data.volumes[k] > 0.0 && data.volumes[k].is_finite())) {
            return invalid(format!("volume {} of edge {}", data.volumes[k], k + 1));
        }
        if data.flows.iter().any(|q| !q.is_finite()) {
            return invalid("a flow is not finite".into());
        }
        let pre = Neighbours::new(
            data.predecessors,
            data.predecessors_offset,
            data.index_base,
            n,
        )?;
        let post = Neighbours::new(data.successors, data.successors_offset, data.index_base, n)?;
        if (0..n).any(|k| pre.of(k).any(|p| !post.of(p).any(|s| s == k)))
            || pre.idx.len() != post.idx.len()
        {
            return invalid("predecessors and successors do not match".into());
        }

        // the equation of every row: its kind, the flow out of it and whether the flow of an input
        // is the flow of the predecessor or of this edge, see ode_trees.jl
        let mut kind = Vec::with_capacity(n);
        let mut decay = Vec::with_capacity(n);
        let mut inputs = Vec::with_capacity(n);
        for k in 0..n {
            let (q, v) = (data.flows[k], data.volumes[k]);
            let sum_flows = |edges: NeighbourIter| edges.map(|e| data.flows[e]).sum::<f64>();
            let n_post = post.of(k).count() as f64;
            let (edge_kind, out, flow_of_predecessor) = match (data.groups[k], data.is_inflow) {
                (group::MARGINAL, true) => (Kind::Dose, 0.0, false),
                (group::OTHER, true) => (Kind::State, sum_flows(post.of(k)), false),
                (group::PRETERMINAL, _) => (Kind::State, q * n_post, false),
                (group::TERMINAL, true) if integrate_terminals => {
                    (Kind::State, sum_flows(pre.of(k)), true)
                }
                (group::TERMINAL, _) => (Kind::Constant, 0.0, false),
                (group::MARGINAL, false) => (Kind::State, sum_flows(pre.of(k)), true),
                (group::OTHER, false) => (Kind::State, q * n_post, true),
                (other, _) => return invalid(format!("unknown ODE group {other}")),
            };
            kind.push(edge_kind);
            decay.push(out / v);
            inputs.push(if edge_kind == Kind::State {
                let flow = |p: usize| {
                    if flow_of_predecessor {
                        data.flows[p]
                    } else {
                        q
                    }
                };
                pre.of(k).map(|p| (p, flow(p) / v)).collect()
            } else {
                Vec::new()
            });
        }
        let mut root_flow = 1.0;
        let mut dose = None;
        if data.is_inflow {
            let mut marginal = (0..n).filter(|&k| data.groups[k] == group::MARGINAL);
            let (Some(k), None) = (marginal.next(), marginal.next()) else {
                return invalid("an inflow tree needs exactly one marginal edge".into());
            };
            root_flow = post.of(k).map(|e| data.flows[e]).sum();
            if root_flow == 0.0 {
                return invalid("no flow at the root of an inflow tree".into());
            }
            dose = Some(k);
        }
        let coupled = if data.is_inflow {
            group::PRETERMINAL
        } else {
            group::TERMINAL
        };
        let of_group =
            |group: i16| -> Vec<usize> { (0..n).filter(|&k| data.groups[k] == group).collect() };
        let constants: Vec<usize> = (0..n).filter(|&k| kind[k] == Kind::Constant).collect();
        Self::build(Rows {
            dose,
            coupling_in: constants,
            coupling_out: if data.is_inflow {
                of_group(coupled)
            } else {
                Vec::new()
            },
            is_state: kind.iter().map(|&kind| kind == Kind::State).collect(),
            decay,
            volume: data.volumes.to_vec(),
            inputs,
            is_inflow: data.is_inflow,
            root_flow,
        })
        .map(|tree| Self {
            n_terminals: of_group(coupled).len(),
            ..tree
        })
    }

    /// The terminal part between the trees as equations of the form of a tree: one well-mixed
    /// compartment per terminal, `dT/dt = (Σ Q_in c_in - Q_out T) / V`, `ode_terminal.jl`.
    /// `flows`: `(n_rows, n_terminals)` in column-major order, row 0 the summed outflow of the
    /// terminal, then one row per inflow tree. The rows of its state are the inflow
    /// concentrations (inflow tree `r`, terminal `k`: row `r n_terminals + k`), which the
    /// coupling sets, then the terminals.
    pub fn terminals(flows: &[f64], n_rows: usize, volume: f64) -> Result<Self, SolverError> {
        let ok = n_rows > 0
            && !flows.is_empty()
            && flows.len().is_multiple_of(n_rows)
            && volume > 0.0
            && volume.is_finite()
            && flows.iter().all(|q| q.is_finite());
        if !ok {
            return Err(SolverError::InvalidInput(
                "flows or volume of the terminals".into(),
            ));
        }
        let n_terminals = flows.len() / n_rows;
        let n_in = (n_rows - 1) * n_terminals;
        let n = n_in + n_terminals;
        let mut inputs = vec![Vec::new(); n];
        let mut decay = vec![0.0; n];
        for (k, q) in flows.chunks_exact(n_rows).enumerate() {
            decay[n_in + k] = q[0] / volume;
            inputs[n_in + k] = (1..n_rows)
                .map(|r| ((r - 1) * n_terminals + k, q[r] / volume))
                .collect();
        }
        Self::build(Rows {
            dose: None,
            coupling_in: (0..n_in).collect(),
            coupling_out: (n_in..n).collect(),
            is_state: (0..n).map(|k| k >= n_in).collect(),
            decay,
            volume: vec![volume; n],
            inputs,
            is_inflow: false,
            root_flow: 1.0,
        })
        .map(|tree| Self {
            n_terminals,
            ..tree
        })
    }

    /// A network of compartments with given flows: every compartment is well mixed and takes
    /// the concentrations of what flows into it, `V du/dt = Σ Q_in (c_in - u)`, so a constant
    /// stays constant where the flows into a compartment are not the flows out of it to
    /// rounding; what the flows out of a compartment carry less than its flows in is booked
    /// with what leaves ([`crate::Amounts::left`]) or, at an outlet, handed on with it.
    ///
    /// The rows of the state are the inlets, in their order, which the coupling sets
    /// ([`crate::TreeIntegrator::write_coupling`]), then the compartments; the coupling reads
    /// the outlets in their order ([`crate::TreeIntegrator::read_coupling_amounts`]).
    pub fn network(network: &Network) -> Result<Self, SolverError> {
        let invalid = |message: String| Err(SolverError::InvalidInput(message));
        let (n, n_in) = (network.volumes.len(), network.inlets.len());
        if n == 0 || n + n_in > u32::MAX as usize {
            return invalid(format!("a network of {n} compartments"));
        }
        if let Some(c) =
            (0..n).find(|&c| !(network.volumes[c] > 0.0 && network.volumes[c].is_finite()))
        {
            return invalid(format!("volume {} of compartment {c}", network.volumes[c]));
        }
        let flow_ok = |q: f64| q > 0.0 && q.is_finite();
        let in_range = |c: u32| (c as usize) < n;
        let edges_ok = (network.edges.iter())
            .all(|&(a, b, q)| in_range(a) && in_range(b) && a != b && flow_ok(q));
        let ends_ok =
            (network.inlets.iter().chain(network.outlets)).all(|&(c, q)| in_range(c) && flow_ok(q));
        if !edges_ok || !ends_ok {
            return invalid(
                "an edge, inlet or outlet of a network: its compartment or its flow".into(),
            );
        }
        let mut inputs = vec![Vec::new(); n_in + n];
        let mut flow_in = vec![0.0; n];
        for (i, &(c, q)) in network.inlets.iter().enumerate() {
            inputs[n_in + c as usize].push((i, q));
            flow_in[c as usize] += q;
        }
        for &(a, b, q) in network.edges {
            inputs[n_in + b as usize].push((n_in + a as usize, q));
            flow_in[b as usize] += q;
        }
        let mut decay = vec![0.0; n_in];
        for c in 0..n {
            let volume = network.volumes[c];
            decay.push(flow_in[c] / volume);
            inputs[n_in + c]
                .iter_mut()
                .for_each(|input| input.1 /= volume);
        }
        let mut volume = vec![1.0; n_in];
        volume.extend_from_slice(network.volumes);
        let mut tree = Self::build(Rows {
            dose: None,
            coupling_in: (0..n_in).collect(),
            coupling_out: (network.outlets.iter())
                .map(|&(c, _)| n_in + c as usize)
                .collect(),
            is_state: (0..n_in + n).map(|row| row >= n_in).collect(),
            decay,
            volume,
            inputs,
            is_inflow: false,
            root_flow: 1.0,
        })?;
        // the outlets of a compartment share what leaves it for no other compartment
        let mut out = vec![0.0; n];
        for &(c, q) in network.outlets {
            out[c as usize] += q;
        }
        for (flow, &(c, q)) in tree.coupling_flow.iter_mut().zip(network.outlets) {
            *flow *= q / out[c as usize];
        }
        Ok(tree)
    }

    /// Gives the rows their positions: the dose, the rows the coupling sets, then the integrated
    /// rows in flow order.
    fn build(rows: Rows) -> Result<Self, SolverError> {
        let n = rows.is_state.len();
        let mut row: Vec<usize> = rows.dose.into_iter().collect();
        let coupling_in = row.len()..row.len() + rows.coupling_in.len();
        row.extend(&rows.coupling_in);
        let n_inputs = row.len();
        let states: Vec<usize> = (0..n).filter(|&k| rows.is_state[k]).collect();
        let needs: Vec<Vec<usize>> = (0..n)
            .map(|k| {
                let inputs = rows.inputs[k].iter().map(|&(p, _)| p);
                inputs.filter(|&p| rows.is_state[p]).collect()
            })
            .collect();
        let order = Order::new(n, &states, &needs)?;
        row.extend(&order.rows);
        if row.len() != n {
            return Err(SolverError::InvalidInput(
                "an edge is neither integrated nor an input".into(),
            ));
        }
        let shift = |range: &Range<usize>| n_inputs + range.start..n_inputs + range.end;
        let mut position = vec![0u32; n];
        for (i, &k) in row.iter().enumerate() {
            position[k] = i as u32;
        }

        let mut decay = vec![0.0; n_inputs];
        let mut volume = vec![0.0; n_inputs];
        let mut offset = vec![0u32; n_inputs + 1];
        let mut input = Vec::new();
        let mut coefficient = Vec::new();
        // the flow every position gives to the integrated edges
        let mut given = vec![0.0; n];
        let mut intakes = Vec::new();
        for &k in &row[n_inputs..] {
            decay.push(rows.decay[k]);
            volume.push(rows.volume[k]);
            for &(p, c) in &rows.inputs[k] {
                input.push(position[p]);
                coefficient.push(c);
                let flow = c * rows.volume[k];
                given[position[p] as usize] += flow;
                if !rows.is_state[p] {
                    intakes.push((position[p], flow));
                }
            }
            offset.push(input.len() as u32);
        }
        let left = |i: usize| decay[i] * volume[i] - given[i];
        let coupling_out: Vec<usize> = rows
            .coupling_out
            .iter()
            .map(|&k| position[k] as usize)
            .collect();
        let mut read = vec![false; n];
        coupling_out.iter().for_each(|&i| read[i] = true);
        let exits = (n_inputs..n)
            .filter(|&i| !read[i] && left(i).abs() > 1e-12 * decay[i] * volume[i])
            .map(|i| (i as u32, left(i)))
            .collect();
        Ok(Self {
            coupling_in_used: intakes
                .iter()
                .any(|&(i, _)| coupling_in.contains(&(i as usize))),
            coupling_flow: coupling_out.iter().map(|&i| left(i)).collect(),
            coupling_out,
            coupling_in,
            row,
            n_inputs,
            dose_position: rows.dose.map(|k| position[k] as usize),
            decay,
            volume,
            offset,
            input,
            coefficient,
            trunk: shift(&order.trunk),
            blocks: order.blocks.iter().map(shift).collect(),
            intakes,
            exits,
            n_terminals: 0,
            is_inflow: rows.is_inflow,
            root_flow: rows.root_flow,
        })
    }

    pub fn len(&self) -> usize {
        self.row.len()
    }

    pub fn is_empty(&self) -> bool {
        self.row.is_empty()
    }

    pub fn is_inflow(&self) -> bool {
        self.is_inflow
    }

    /// Number of edges connected to terminals.
    pub fn n_terminals(&self) -> usize {
        self.n_terminals
    }

    /// The numbers of edges of the trunk and of every block.
    pub fn partition(&self) -> (usize, Vec<usize>) {
        (
            self.trunk.len(),
            self.blocks.iter().map(|block| block.len()).collect(),
        )
    }

    /// The inputs of position `i`.
    #[inline(always)]
    pub(crate) fn inputs_of(&self, i: usize) -> Range<usize> {
        self.offset[i] as usize..self.offset[i + 1] as usize
    }

    /// Whether the blocks are swept after the trunk (a tree which branches along the flow) or
    /// before it.
    pub(crate) fn blocks_follow_trunk(&self) -> bool {
        self.blocks
            .first()
            .is_none_or(|block| block.start >= self.trunk.end)
    }

    /// Right-hand side of one substance in the row order of the table (to check the equations),
    /// with the concentration `dose` of the marginal edge of an inflow tree.
    pub fn rhs(&self, dose: f64, u: &[f64], du: &mut [f64]) {
        let value = |i: usize| {
            if self.dose_position == Some(i) {
                dose
            } else {
                u[self.row[i]]
            }
        };
        for i in 0..self.len() {
            du[self.row[i]] = if i < self.n_inputs {
                0.0
            } else {
                let inflow: f64 = self
                    .inputs_of(i)
                    .map(|e| self.coefficient[e] * value(self.input[e] as usize))
                    .sum();
                inflow - self.decay[i] * value(i)
            };
        }
    }
}

type NeighbourIter<'a> = std::iter::Copied<std::slice::Iter<'a, usize>>;

/// Checked, 0-based neighbour lists.
struct Neighbours {
    idx: Vec<usize>,
    offset: Vec<usize>,
}

impl Neighbours {
    fn new(idx: &[i64], offset: &[i64], base: i64, n: usize) -> Result<Self, SolverError> {
        let invalid = |message: &str| Err(SolverError::InvalidInput(message.into()));
        if offset.len() != n + 1 {
            return invalid("wrong number of neighbour offsets");
        }
        let in_range = |x: i64, end: usize| x >= base && ((x - base) as usize) < end;
        if !idx.iter().all(|&x| in_range(x, n)) {
            return invalid("a neighbour index is out of range");
        }
        let increasing = offset.windows(2).all(|w| w[0] <= w[1]);
        if !increasing || offset[0] != base || offset[n] - base != idx.len() as i64 {
            return invalid("inconsistent neighbour offsets");
        }
        let shift = |v: &[i64]| v.iter().map(|&x| (x - base) as usize).collect();
        Ok(Self {
            idx: shift(idx),
            offset: shift(offset),
        })
    }

    fn of(&self, k: usize) -> NeighbourIter<'_> {
        self.idx[self.offset[k]..self.offset[k + 1]].iter().copied()
    }
}

/// The integrated edges in flow order (the predecessors of an edge come before it), depth first so
/// that neighbours are close in memory, cut into a trunk and blocks of whole subtrees.
struct Order {
    /// The rows, in the order of their positions.
    rows: Vec<usize>,
    /// Ranges of `rows`.
    trunk: Range<usize>,
    blocks: Vec<Range<usize>>,
}

impl Order {
    /// `needs`: the integrated rows every row of `states` reads.
    fn new(n: usize, states: &[usize], needs: &[Vec<usize>]) -> Result<Self, SolverError> {
        // the integrated predecessors of every edge, and the edges which depend on it
        let mut needed_by = vec![Vec::new(); n];
        for &k in states {
            for &p in &needs[k] {
                needed_by[p].push(k);
            }
        }
        let branches = states.iter().all(|&k| needs[k].len() <= 1);
        let converges = states.iter().all(|&k| needed_by[k].len() <= 1);
        if !branches && !converges {
            return Self::unordered(n, states, needs, &needed_by);
        }
        // a forest either way: `up` is the one edge towards the root, `down` the edges below
        let up = |k: usize| -> Option<usize> {
            if branches {
                needs[k].first().copied()
            } else {
                needed_by[k].first().copied()
            }
        };
        let down = |k: usize| -> &[usize] { if branches { &needed_by[k] } else { &needs[k] } };
        // depth first from the roots: an edge before the edges below it
        let mut walk = Vec::with_capacity(states.len());
        let mut stack: Vec<usize> = states
            .iter()
            .rev()
            .copied()
            .filter(|&k| up(k).is_none())
            .collect();
        while let Some(k) = stack.pop() {
            walk.push(k);
            stack.extend(down(k).iter().rev());
        }
        if walk.len() != states.len() {
            return Err(SolverError::InvalidInput(
                "the graph is not a tree: it has a cycle".into(),
            ));
        }
        let mut size = vec![1usize; n];
        for &k in walk.iter().rev() {
            if let Some(parent) = up(k) {
                size[parent] += size[k];
            }
        }
        // a subtree of at most `limit` edges below an edge of the trunk goes to a block; in the walk
        // it is one range, and so is every run of such subtrees
        let limit = (states.len() / BLOCKS).max(MIN_BLOCK);
        let in_trunk = |k: usize| size[k] > limit;
        let mut rows: Vec<usize> = walk.iter().copied().filter(|&k| in_trunk(k)).collect();
        let trunk = 0..rows.len();
        let mut blocks: Vec<Range<usize>> = Vec::new();
        let mut start = rows.len();
        for &k in walk.iter().filter(|&&k| !in_trunk(k)) {
            let starts_subtree = up(k).is_none_or(in_trunk);
            if starts_subtree && rows.len() - start >= limit {
                blocks.push(start..rows.len());
                start = rows.len();
            }
            rows.push(k);
        }
        if rows.len() > start {
            blocks.push(start..rows.len());
        }
        if branches {
            return Ok(Self {
                rows,
                trunk,
                blocks,
            });
        }
        // towards the root the order is the other way round: the blocks, then the trunk
        rows.reverse();
        let end = rows.len();
        let flip = |range: &Range<usize>| end - range.end..end - range.start;
        Ok(Self {
            trunk: flip(&trunk),
            blocks: blocks.iter().rev().map(flip).collect(),
            rows,
        })
    }

    /// The order of a graph which is no tree: one trunk, the predecessors of an edge before it.
    fn unordered(
        n: usize,
        states: &[usize],
        needs: &[Vec<usize>],
        needed_by: &[Vec<usize>],
    ) -> Result<Self, SolverError> {
        let mut missing = vec![0usize; n];
        for &k in states {
            missing[k] = needs[k].len();
        }
        let mut stack: Vec<usize> = states
            .iter()
            .rev()
            .copied()
            .filter(|&k| missing[k] == 0)
            .collect();
        let mut rows = Vec::with_capacity(states.len());
        while let Some(k) = stack.pop() {
            rows.push(k);
            for &s in &needed_by[k] {
                missing[s] -= 1;
                if missing[s] == 0 {
                    stack.push(s);
                }
            }
        }
        if rows.len() != states.len() {
            return Err(SolverError::InvalidInput(
                "the graph is not a tree: it has a cycle".into(),
            ));
        }
        Ok(Self {
            trunk: 0..rows.len(),
            rows,
            blocks: Vec::new(),
        })
    }
}
