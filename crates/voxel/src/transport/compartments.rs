//! The vessel trees as compartment equations beside the sweep
//! ([`contracts::TreeTransport::Compartments`]).
//!
//! Every vessel segment is one well-mixed compartment of the lumen of its pieces, `V du/dt = sum
//! of Q_in (c_in - u)` with the flows of the perfusion, and the compartments of a tree are
//! integrated by `vascular` (Radau IIA of order 5, one step per step of the transport, in one
//! sweep along the flow). The pieces of the terminals, the nodes of the wells, are no part of a
//! compartment: they stay cells of the transport's sweep with their wells, so the tissue's side
//! of the coupling is the sweep's own.
//!
//! The transport is planned on the graph cut to those pieces ([`Cut`]): where an edge of the
//! graph joins a piece of a compartment and a kept piece, the kept piece has a boundary face with
//! the edge's flow, an interface. In a step from `t` by `h`:
//!
//! 1. the trees which feed an interface are integrated over the step, with the inflow
//!    concentrations of their roots ([`super::InflowTable`], sampled as the sweep samples them)
//!    and, where the tissue drains into such a tree, what the last step's sweep handed it;
//! 2. the amount `A` which left a tree at an interface of flow `Q` enters the sweep as the
//!    boundary's concentration `A / (Q h)`, so the sweep takes the amount the tree gave;
//! 3. the sweep steps the tissue and the kept pieces;
//! 4. the amount the sweep handed a tree at an interface is its inflow of the step, as the
//!    concentration `A / (Q h)`; the trees which feed no interface (the draining trees, as a
//!    rule) are integrated over the step with it, without a lag.
//!
//! Nothing is lost at an interface: an amount which left the one side entered the other, an
//! amount on its way for a step is counted in the lumen ([`Compartments::lumen`]), and what
//! rounding leaves is booked with the continuity ([`Compartments::continuity`]).

use std::sync::Arc;

use vascular::{Network, SolverOptions, Tree, TreeIntegrator};
use vessels::TreeId;

use super::batch::{Lane, Lanes};
use super::{Boundary, InflowTable, PhasePlan, invalid};
use crate::graph::{Edge, GraphTerminal, Node, Root};
use crate::perfusion::PerfusionSolution;
use crate::{PerfusionProblem, VesselGraph, VoxelError, Wells};

/// Where a piece of the graph is carried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// A cell of the sweep: the node of the cut graph.
    Kept(u32),
    /// A part of a compartment: the network and its compartment.
    Compartment(u32, u32),
}

/// The other side of an inlet or an outlet of a network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// A root of the graph, by its index in the graph's roots.
    Root(u32),
    /// An interface, by its boundary of the cut plan.
    Interface(u32),
}

/// The compartments of one tree.
#[derive(Debug, Clone)]
struct Net {
    tree: TreeId,
    /// The lumen of each compartment in um^3.
    volumes: Vec<f64>,
    /// The flows between compartments in um^3/s.
    edges: Vec<(u32, u32, f64)>,
    /// The flows into the compartments and where they come from.
    inlets: Vec<(u32, f64)>,
    inlet_ends: Vec<End>,
    /// The flows out of the compartments and where they go.
    outlets: Vec<(u32, f64)>,
    outlet_ends: Vec<End>,
    /// Whether an outlet is an interface: the tree is integrated before the sweep.
    feeds: bool,
}

/// What a root of the graph is in the cut plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RootPlace {
    /// A root of a kept piece: the boundary of the cut plan.
    Kept(u32),
    /// A root of a compartment: an inlet or an outlet of its network, or without flow.
    Compartment,
}

/// The graph of a phase cut to the pieces of its terminals, and the compartments of the rest.
#[derive(Debug, Clone)]
pub(crate) struct Cut {
    place: Vec<Place>,
    nets: Vec<Net>,
    roots: Vec<RootPlace>,
    /// The number of interfaces, the first boundaries of the cut plan.
    interfaces: usize,
    /// The root of the whole graph of each boundary of the cut plan after the interfaces.
    kept_roots: Vec<u32>,
    /// What [`Cut::swap`] exchanges with the problem's and the solution's.
    graph: VesselGraph,
    wells: Arc<Wells>,
    node_pa: Vec<f64>,
    edge_flow: Vec<f64>,
    root_flow: Vec<f64>,
}

/// The error of the integrator `e` for the compartments of `tree`.
fn failed(tree: TreeId, e: vascular::SolverError) -> VoxelError {
    VoxelError::Solver(format!("the compartments of tree {}: {e}", tree.letter()))
}

impl Cut {
    /// The cut of the graph of `problem` with the flows of `flow`.
    ///
    /// Errors: [`VoxelError::Contract`] for a problem with held voxels, whose plan numbers its
    /// boundaries otherwise.
    pub(crate) fn new(
        problem: &PerfusionProblem,
        flow: &PerfusionSolution,
    ) -> Result<Cut, VoxelError> {
        if !problem.held_tag.is_empty() {
            return Err(invalid(
                "the trees as compartments beside held voxels: voxel.trees \"compartments\" \
                 takes a scene of trees with wells"
                    .into(),
            ));
        }
        let graph = &problem.graph;
        let nodes = graph.nodes.len();
        let mut kept = vec![false; nodes];
        for well in problem.wells.wells() {
            kept[well.node as usize] = true;
        }
        for terminal in &graph.terminals {
            kept[terminal.node as usize] = true;
        }
        // the compartments: the pieces of a segment of a tree which are not kept
        let mut nets: Vec<Net> = Vec::new();
        let mut place = Vec::with_capacity(nodes);
        let mut cut_nodes: Vec<Node> = Vec::new();
        let mut node_pa = Vec::new();
        let mut of_segment = std::collections::HashMap::new();
        for (n, node) in graph.nodes.iter().enumerate() {
            if kept[n] {
                place.push(Place::Kept(cut_nodes.len() as u32));
                cut_nodes.push(*node);
                node_pa.push(flow.node_pa[n]);
                continue;
            }
            let net = match nets.iter().position(|net| net.tree == node.tree) {
                Some(net) => net,
                None => {
                    nets.push(Net {
                        tree: node.tree,
                        volumes: Vec::new(),
                        edges: Vec::new(),
                        inlets: Vec::new(),
                        inlet_ends: Vec::new(),
                        outlets: Vec::new(),
                        outlet_ends: Vec::new(),
                        feeds: false,
                    });
                    nets.len() - 1
                }
            };
            let volumes = &mut nets[net].volumes;
            let compartment = *of_segment.entry((net, node.segment)).or_insert_with(|| {
                volumes.push(0.0);
                volumes.len() as u32 - 1
            });
            volumes[compartment as usize] += node.volume_um3;
            place.push(Place::Compartment(net as u32, compartment));
        }

        // the edges: within a compartment, between two, between kept pieces, or an interface
        let mut cut_edges = Vec::new();
        let mut edge_flow = Vec::new();
        // the interfaces: the kept node, the flow into it, and the network's end
        let mut interfaces: Vec<(u32, f64)> = Vec::new();
        for (edge, &q) in graph.edges.iter().zip(&flow.edge_flow) {
            let flows = q.is_finite() && q != 0.0;
            match (place[edge.a as usize], place[edge.b as usize]) {
                (Place::Kept(a), Place::Kept(b)) => {
                    cut_edges.push(Edge { a, b, ..*edge });
                    edge_flow.push(q);
                }
                (Place::Compartment(net, a), Place::Compartment(other, b)) => {
                    debug_assert_eq!(net, other, "an edge within a tree");
                    if a != b && flows {
                        let edge = if q > 0.0 { (a, b, q) } else { (b, a, -q) };
                        nets[net as usize].edges.push(edge);
                    }
                }
                (Place::Compartment(net, c), Place::Kept(node))
                | (Place::Kept(node), Place::Compartment(net, c)) => {
                    // the flow into the kept piece
                    let into = if matches!(place[edge.b as usize], Place::Kept(_)) {
                        q
                    } else {
                        -q
                    };
                    let boundary = interfaces.len() as u32;
                    interfaces.push((node, if flows { into } else { 0.0 }));
                    let net = &mut nets[net as usize];
                    if flows && into > 0.0 {
                        net.outlets.push((c, into));
                        net.outlet_ends.push(End::Interface(boundary));
                        net.feeds = true;
                    } else if flows {
                        net.inlets.push((c, -into));
                        net.inlet_ends.push(End::Interface(boundary));
                    }
                }
            }
        }

        // the roots of the cut graph: the interfaces, then the roots of kept pieces
        let root_of = |tree: TreeId, node: u32| Root {
            tree,
            node,
            pressure_pa: None,
            conductance: 0.0,
        };
        let mut cut_roots: Vec<Root> = (interfaces.iter())
            .map(|&(node, _)| root_of(cut_nodes[node as usize].tree, node))
            .collect();
        let mut root_flow: Vec<f64> = interfaces.iter().map(|&(_, q)| q).collect();
        let mut kept_roots = Vec::new();
        let mut roots = Vec::with_capacity(graph.roots.len());
        for (r, root) in graph.roots.iter().enumerate() {
            let q = flow.root_flow[r];
            roots.push(match place[root.node as usize] {
                Place::Kept(node) => {
                    cut_roots.push(Root { node, ..*root });
                    root_flow.push(q);
                    kept_roots.push(r as u32);
                    RootPlace::Kept(cut_roots.len() as u32 - 1)
                }
                Place::Compartment(net, c) if q.is_finite() && q > 0.0 => {
                    let net_of = &mut nets[net as usize];
                    net_of.inlets.push((c, q));
                    net_of.inlet_ends.push(End::Root(r as u32));
                    RootPlace::Compartment
                }
                Place::Compartment(net, c) if q.is_finite() && q < 0.0 => {
                    let net_of = &mut nets[net as usize];
                    net_of.outlets.push((c, -q));
                    net_of.outlet_ends.push(End::Root(r as u32));
                    RootPlace::Compartment
                }
                Place::Compartment(..) => RootPlace::Compartment,
            });
        }
        let node_of = |n: u32| match place[n as usize] {
            Place::Kept(node) => node,
            Place::Compartment(..) => unreachable!("the piece of a terminal is kept"),
        };
        let terminals = (graph.terminals.iter())
            .map(|t| GraphTerminal {
                node: node_of(t.node),
                ..*t
            })
            .collect();
        Ok(Cut {
            interfaces: interfaces.len(),
            kept_roots,
            graph: VesselGraph {
                nodes: cut_nodes,
                edges: cut_edges,
                roots: cut_roots,
                terminals,
            },
            wells: Arc::new(problem.wells.with_nodes(node_of)),
            place,
            nets,
            roots,
            node_pa,
            edge_flow,
            root_flow,
        })
    }

    /// The plan of the transport on the cut graph: `problem` and `flow` hold the cut's graph,
    /// wells and flows along the graph while it is planned, and their own again after it; its
    /// sweep comes by the well links the way `links` ([`PhasePlan::with_well_links`]).
    ///
    /// Errors: those of [`PhasePlan::new`].
    pub(crate) fn plan(
        &mut self,
        problem: &mut PerfusionProblem,
        flow: &mut PerfusionSolution,
        advection: bool,
        links: contracts::VoxelWellLinks,
    ) -> Result<PhasePlan, VoxelError> {
        self.swap(problem, flow);
        let plan = PhasePlan::with_well_links(problem, flow, advection, links);
        self.swap(problem, flow);
        plan
    }

    fn swap(&mut self, problem: &mut PerfusionProblem, flow: &mut PerfusionSolution) {
        std::mem::swap(&mut self.graph, &mut problem.graph);
        std::mem::swap(&mut self.wells, &mut problem.wells);
        std::mem::swap(&mut self.node_pa, &mut flow.node_pa);
        std::mem::swap(&mut self.edge_flow, &mut flow.edge_flow);
        std::mem::swap(&mut self.root_flow, &mut flow.root_flow);
    }

    /// The numbers of compartments, of pieces kept as cells and of interfaces.
    pub(crate) fn sizes(&self) -> (usize, usize, usize) {
        let compartments = self.nets.iter().map(|net| net.volumes.len()).sum();
        let kept = (self.place.iter())
            .filter(|p| matches!(p, Place::Kept(_)))
            .count();
        (compartments, kept, self.interfaces)
    }
}

/// A sum with its compensation, added to in any order of magnitude.
#[derive(Debug, Clone, Copy, Default)]
struct Sum(crate::reduce::Neumaier);

impl Sum {
    fn add(&mut self, x: f64) {
        use crate::reduce::Accumulator;
        self.0.add(x);
    }

    fn value(&self) -> f64 {
        use crate::reduce::Accumulator;
        self.0.value()
    }
}

/// The compartments of one tree with their state.
struct Run {
    integrator: TreeIntegrator,
    /// The concentrations of the inlets of the next step, `(inlet, lane)`.
    inflow: Vec<f64>,
    /// The amounts which left at the outlets in the last step, `(outlet, lane)`.
    delivered: Vec<f64>,
    /// The amounts in the compartments, per lane.
    content: Vec<f64>,
    /// The state, `(row, lane)`: the inlets, then the compartments.
    state: Vec<f64>,
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run").finish_non_exhaustive()
    }
}

/// The compartments of the trees of a phase for the lanes of a batch.
#[derive(Debug)]
pub(crate) struct Compartments {
    cut: Arc<Cut>,
    lanes: usize,
    runs: Vec<Option<Run>>,
    /// The boundaries of each lane on the whole graph: its roots, each with the lane's inflow.
    whole: Vec<Vec<Boundary>>,
    /// The totals of the interfaces at the end of the last step, `(interface, lane)`.
    inflow_before: Vec<f64>,
    outflow_before: Vec<f64>,
    /// The amounts a tree gave at each interface in the step, `(interface, lane)`.
    given: Vec<f64>,
    /// The amounts which entered and left at each root of the whole graph within a
    /// compartment, `(root, lane)`.
    root_inflow: Vec<Sum>,
    root_outflow: Vec<Sum>,
    /// Per lane: the amount the sweep handed to the trees which they have not taken yet, and
    /// what the interfaces and the compartments added beyond what crossed them.
    on_the_way: Vec<Sum>,
    continuity: Vec<Sum>,
}

impl Compartments {
    /// The compartments of `cut` for `lanes`, each at its lane's initial concentration; the
    /// boundaries of `lanes`, those of the whole graph, become those of `plan`, the cut's.
    ///
    /// Errors: [`VoxelError::Solver`] where the flows of a tree are no network (a cycle).
    ///
    /// # Panics
    ///
    /// Where `plan` is not the cut's or the lanes are not those of the whole graph.
    pub(crate) fn new(
        cut: Arc<Cut>,
        plan: &PhasePlan,
        lanes: &mut Lanes,
    ) -> Result<Compartments, VoxelError> {
        let k = lanes.lanes.len();
        let boundaries = cut.interfaces + cut.kept_roots.len();
        assert_eq!(
            plan.boundary_tags().len(),
            boundaries,
            "the plan of the cut graph"
        );
        let mut whole = Vec::with_capacity(k);
        for lane in &mut lanes.lanes {
            assert_eq!(
                lane.boundaries.len(),
                cut.roots.len(),
                "a boundary per root"
            );
            let tags = plan.boundary_tags().iter().enumerate();
            let of_cut = tags
                .map(|(b, tag)| Boundary {
                    tag: tag.clone(),
                    inflow: match b.checked_sub(cut.interfaces) {
                        None => InflowTable::constant(lane.initial),
                        Some(kept) => lane.boundaries[cut.kept_roots[kept] as usize]
                            .inflow
                            .clone(),
                    },
                })
                .collect();
            whole.push(std::mem::replace(&mut lane.boundaries, of_cut));
        }
        let lanes = &lanes.lanes;
        let runs = (cut.nets.iter())
            .map(|net| {
                if net.volumes.is_empty() {
                    return Ok(None);
                }
                let tree = Tree::network(&Network {
                    volumes: &net.volumes,
                    edges: &net.edges,
                    inlets: &net.inlets,
                    outlets: &net.outlets,
                });
                let integrator = tree
                    .and_then(|tree| {
                        TreeIntegrator::with_substances(tree, k, SolverOptions::fixed(1))
                    })
                    .map_err(|e| failed(net.tree, e))?;
                let rows = net.inlets.len() + net.volumes.len();
                let state: Vec<f64> = (0..rows)
                    .flat_map(|_| lanes.iter().map(|lane| lane.initial))
                    .collect();
                let mut run = Run {
                    integrator,
                    // nothing is on its way from the sweep at the start
                    inflow: vec![0.0; net.inlets.len() * k],
                    delivered: vec![0.0; net.outlets.len() * k],
                    content: vec![0.0; k],
                    state,
                };
                run.integrator.set_state(&run.state);
                run.count(net, k);
                Ok(Some(run))
            })
            .collect::<Result<Vec<_>, VoxelError>>()?;
        let (roots, interfaces) = (cut.roots.len(), cut.interfaces);
        Ok(Compartments {
            lanes: k,
            runs,
            whole,
            inflow_before: vec![0.0; interfaces * k],
            outflow_before: vec![0.0; interfaces * k],
            given: vec![0.0; interfaces * k],
            root_inflow: vec![Sum::default(); roots * k],
            root_outflow: vec![Sum::default(); roots * k],
            on_the_way: vec![Sum::default(); k],
            continuity: vec![Sum::default(); k],
            cut,
        })
    }

    /// Integrates the trees which feed an interface (`feeding`), or the others, over the step
    /// from `t` by `h`.
    fn advance(&mut self, feeding: bool, t: f64, h: f64) -> Result<(), VoxelError> {
        let k = self.lanes;
        for (net, run) in self.cut.nets.iter().zip(&mut self.runs) {
            let Some(run) = run else { continue };
            if net.feeds != feeding {
                continue;
            }
            for (i, end) in net.inlet_ends.iter().enumerate() {
                if let End::Root(r) = *end {
                    for (lane, value) in run.inflow[i * k..(i + 1) * k].iter_mut().enumerate() {
                        *value = self.whole[lane][r as usize].inflow.for_step(t, h);
                    }
                }
            }
            run.integrator.write_coupling(&run.inflow);
            (run.integrator.advance_parallel(t, t + h)).map_err(|e| failed(net.tree, e))?;
            run.integrator.read_coupling_amounts(&mut run.delivered);
            run.integrator.write_state(&mut run.state);
            let before = run.count(net, k);
            // the books: what entered at the inlets and what left at the outlets
            for (lane, before) in before.into_iter().enumerate() {
                let mut entered = 0.0;
                for (i, (&(_, q), end)) in net.inlets.iter().zip(&net.inlet_ends).enumerate() {
                    let amount = q * run.inflow[i * k + lane] * h;
                    entered += amount;
                    match *end {
                        End::Root(r) => self.root_inflow[r as usize * k + lane].add(amount),
                        End::Interface(_) => self.on_the_way[lane].add(-amount),
                    }
                }
                let mut left = 0.0;
                for (o, end) in net.outlet_ends.iter().enumerate() {
                    let amount = run.delivered[o * k + lane];
                    left += amount;
                    match *end {
                        End::Root(r) => self.root_outflow[r as usize * k + lane].add(amount),
                        End::Interface(b) => self.given[b as usize * k + lane] = amount,
                    }
                }
                // what the compartments hold more than crossed their ends: what the flows of a
                // compartment do not carry on, and the rounding of the integration
                self.continuity[lane].add(run.content[lane] - before);
                self.continuity[lane].add(left - entered);
            }
        }
        Ok(())
    }

    /// Before the sweep's step from `t` by `h`: integrates the trees which feed the sweep and
    /// sets the inflow of their interfaces in `lanes` to what they give.
    ///
    /// Errors: [`VoxelError::Solver`] where the integration of a tree fails.
    pub(crate) fn before(&mut self, lanes: &mut [Lane], t: f64, h: f64) -> Result<(), VoxelError> {
        self.given.fill(0.0);
        self.advance(true, t, h)?;
        let k = self.lanes;
        for net in self.cut.nets.iter().filter(|net| net.feeds) {
            for (&(_, q), end) in net.outlets.iter().zip(&net.outlet_ends) {
                if let End::Interface(b) = *end {
                    for (lane, of) in lanes.iter_mut().enumerate() {
                        let value = self.given[b as usize * k + lane] / (q * h);
                        of.boundaries[b as usize]
                            .inflow
                            .set_constant(value.max(0.0));
                    }
                }
            }
        }
        Ok(())
    }

    /// After the sweep's step from `t` by `h`, with the totals `totals` of each lane's
    /// boundaries of the cut plan (inflow, outflow): hands what the sweep gave at the
    /// interfaces to the trees and integrates those which feed no interface.
    ///
    /// Errors: [`VoxelError::Solver`] where the integration of a tree fails.
    pub(crate) fn after(
        &mut self,
        totals: impl Fn(usize) -> (Vec<f64>, Vec<f64>),
        t: f64,
        h: f64,
    ) -> Result<(), VoxelError> {
        let k = self.lanes;
        let mut handed = vec![0.0; self.cut.interfaces * k];
        for lane in 0..k {
            let (inflow, outflow) = totals(lane);
            for b in 0..self.cut.interfaces {
                let at = b * k + lane;
                let took = inflow[b] - self.inflow_before[at];
                handed[at] = outflow[b] - self.outflow_before[at];
                (self.inflow_before[at], self.outflow_before[at]) = (inflow[b], outflow[b]);
                self.on_the_way[lane].add(handed[at]);
                self.continuity[lane].add(took - self.given[at]);
            }
        }
        for (net, run) in self.cut.nets.iter().zip(&mut self.runs) {
            let Some(run) = run else { continue };
            for (i, (&(_, q), end)) in net.inlets.iter().zip(&net.inlet_ends).enumerate() {
                if let End::Interface(b) = *end {
                    for lane in 0..k {
                        run.inflow[i * k + lane] = handed[b as usize * k + lane] / (q * h);
                    }
                }
            }
        }
        self.advance(false, t, h)
    }

    /// The boundaries of lane `k` on the whole graph: its roots, each with the lane's inflow.
    pub(crate) fn boundaries(&self, k: usize) -> &[Boundary] {
        &self.whole[k]
    }

    /// The concentration of lane `k` in the piece `n` of the whole graph, `kept` that of a node
    /// of the cut graph.
    #[inline]
    pub(crate) fn node(&self, n: usize, k: usize, kept: impl Fn(usize) -> f64) -> f64 {
        match self.cut.place[n] {
            Place::Kept(node) => kept(node as usize),
            Place::Compartment(net, c) => {
                let inlets = self.cut.nets[net as usize].inlets.len();
                let run = self.runs[net as usize]
                    .as_ref()
                    .expect("a tree with compartments");
                run.state[(inlets + c as usize) * self.lanes + k]
            }
        }
    }

    /// The number of pieces of the whole graph.
    pub(crate) fn nodes(&self) -> usize {
        self.cut.place.len()
    }

    /// The amount of lane `k` in the compartments and on its way from the sweep to them.
    pub(crate) fn lumen(&self, k: usize) -> f64 {
        let mut sum = self.on_the_way[k];
        for run in self.runs.iter().flatten() {
            sum.add(run.content[k]);
        }
        sum.value()
    }

    /// The totals of lane `k` at the roots of the whole graph, from those of the boundaries of
    /// the cut plan (`inflow`, `outflow`).
    pub(crate) fn totals(&self, k: usize, inflow: &[f64], outflow: &[f64]) -> (Vec<f64>, Vec<f64>) {
        let at = |r: usize, cut: &[f64], sums: &[Sum]| match self.cut.roots[r] {
            RootPlace::Kept(b) => cut[b as usize],
            RootPlace::Compartment => sums[r * self.lanes + k].value(),
        };
        let roots = 0..self.cut.roots.len();
        (
            roots
                .clone()
                .map(|r| at(r, inflow, &self.root_inflow))
                .collect(),
            roots.map(|r| at(r, outflow, &self.root_outflow)).collect(),
        )
    }

    /// What the interfaces and the compartments of lane `k` added beyond what crossed them: the
    /// rounding of the amounts handed over and of the integration, and what the flows of a
    /// compartment do not carry on.
    pub(crate) fn continuity(&self, k: usize) -> f64 {
        self.continuity[k].value()
    }
}

impl Run {
    /// Counts the amounts in the compartments of `net` for `k` lanes, and gives those counted
    /// before.
    fn count(&mut self, net: &Net, k: usize) -> Vec<f64> {
        let before = self.content.clone();
        let values = &self.state[net.inlets.len() * k..];
        for (lane, content) in self.content.iter_mut().enumerate() {
            let mut sum = Sum::default();
            for (volume, row) in net.volumes.iter().zip(values.chunks_exact(k)) {
                sum.add(volume * row[lane]);
            }
            *content = sum.value();
        }
        before
    }
}
