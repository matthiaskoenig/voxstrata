//! The weighted graphs of a bisection, and their coarsening by heavy-edge matching.

use crate::Csr;

/// The local index of a cell outside the current set, and a vertex not yet matched.
pub(crate) const NONE: u32 = u32::MAX;

/// A graph with vertex and edge weights over the local ids `0..len()`: the cells of a split
/// (every weight 1), or a coarsening of a finer graph (a vertex weighs the cells it holds).
pub(crate) struct Graph<const D: usize> {
    /// The edges of vertex `v` are `neighbors[offsets[v]..offsets[v + 1]]`.
    offsets: Vec<usize>,
    neighbors: Vec<u32>,
    /// The weight of each edge, beside its entry of `neighbors`.
    edge_weight: Vec<u32>,
    /// The weight of each vertex: its number of cells.
    pub(crate) weight: Vec<u32>,
    /// The centroid of each vertex: that of its cells, weighted by their number.
    pub(crate) centroids: Vec<[f64; D]>,
}

impl<const D: usize> Graph<D> {
    /// An empty graph, whose buffers grow at their first use and are kept for the next.
    pub(crate) fn new() -> Graph<D> {
        Graph {
            offsets: vec![0],
            neighbors: Vec::new(),
            edge_weight: Vec::new(),
            weight: Vec::new(),
            centroids: Vec::new(),
        }
    }

    /// The number of vertices.
    pub(crate) fn len(&self) -> usize {
        self.weight.len()
    }

    /// The edges of `v`: each neighbor with the weight of the edge.
    pub(crate) fn edges(&self, v: usize) -> impl Iterator<Item = (usize, u32)> + '_ {
        let range = self.offsets[v]..self.offsets[v + 1];
        self.neighbors[range.clone()]
            .iter()
            .zip(&self.edge_weight[range])
            .map(|(&u, &w)| (u as usize, w))
    }

    /// Empties the graph and keeps its buffers.
    fn clear(&mut self) {
        self.offsets.clear();
        self.offsets.push(0);
        self.neighbors.clear();
        self.edge_weight.clear();
        self.weight.clear();
        self.centroids.clear();
    }

    /// Ends the row of the vertex of `weight` at `centroid`, whose edges are pushed.
    fn push_vertex(&mut self, weight: u32, centroid: [f64; D]) {
        self.offsets.push(self.neighbors.len());
        self.weight.push(weight);
        self.centroids.push(centroid);
    }

    /// Makes this the subgraph the ordered cells `set` induce in `adjacency`: vertex `i` is
    /// `set[i]`, with weight 1, and only the edges inside `set` count, each of weight 1.
    /// `local` maps each cell of the mesh to [`NONE`] and is left so.
    pub(crate) fn induce(
        &mut self,
        centroids: &[[f64; D]],
        adjacency: &Csr,
        set: &[u32],
        local: &mut [u32],
    ) {
        self.clear();
        for (i, &c) in set.iter().enumerate() {
            local[c as usize] = i as u32;
        }
        for &c in set {
            for &u in adjacency.neighbors(c as usize) {
                let j = local[u as usize];
                if j != NONE {
                    self.neighbors.push(j);
                    self.edge_weight.push(1);
                }
            }
            self.push_vertex(1, centroids[c as usize]);
        }
        for &c in set {
            local[c as usize] = NONE;
        }
    }
}

/// The buffers of a coarsening, kept between them.
pub(crate) struct Scratch {
    /// The fine vertices of each coarse vertex: the lower id first, both the same for a single.
    members: Vec<[u32; 2]>,
    /// The position of each coarse vertex in the row being built, [`NONE`] if not in it.
    slot: Vec<u32>,
}

impl Scratch {
    pub(crate) fn new() -> Scratch {
        Scratch {
            members: Vec::new(),
            slot: Vec::new(),
        }
    }
}

/// Coarsens `fine` into `coarse` by heavy-edge matching and writes the coarse vertex of each
/// fine vertex to `map`. In ascending id, an unmatched vertex matches the unmatched neighbor of
/// the heaviest edge, the lowest id on a tie, among those whose combined weight stays within
/// `cap`; with none it stays single. A coarse vertex sums the weights of its fine vertices, its
/// centroid is their weighted mean, its edges sum the weights of the parallel fine edges, and
/// the coarse ids follow the lowest fine id of each coarse vertex.
pub(crate) fn coarsen<const D: usize>(
    fine: &Graph<D>,
    cap: u64,
    map: &mut Vec<u32>,
    coarse: &mut Graph<D>,
    scratch: &mut Scratch,
) {
    let n = fine.len();
    map.clear();
    map.resize(n, NONE);
    let members = &mut scratch.members;
    members.clear();
    for v in 0..n {
        if map[v] != NONE {
            continue;
        }
        let wv = u64::from(fine.weight[v]);
        // (edge weight, id) of the best partner so far.
        let mut best: Option<(u32, usize)> = None;
        for (u, w) in fine.edges(v) {
            if map[u] != NONE || wv + u64::from(fine.weight[u]) > cap {
                continue;
            }
            if best.is_none_or(|(bw, bu)| w > bw || (w == bw && u < bu)) {
                best = Some((w, u));
            }
        }
        // Every lower vertex is matched or single already, so a partner is higher than `v`.
        let id = members.len() as u32;
        map[v] = id;
        let partner = best.map_or(v, |(_, u)| u);
        map[partner] = id;
        members.push([v as u32, partner as u32]);
    }

    coarse.clear();
    let slot = &mut scratch.slot;
    slot.clear();
    slot.resize(members.len(), NONE);
    for (id, &[a, b]) in members.iter().enumerate() {
        let start = coarse.neighbors.len();
        let both = if a == b { &[a][..] } else { &[a, b][..] };
        for &m in both {
            for (u, w) in fine.edges(m as usize) {
                let cu = map[u];
                if cu as usize == id {
                    continue;
                }
                let s = slot[cu as usize];
                if s == NONE {
                    slot[cu as usize] = (coarse.neighbors.len() - start) as u32;
                    coarse.neighbors.push(cu);
                    coarse.edge_weight.push(w);
                } else {
                    let e = &mut coarse.edge_weight[start + s as usize];
                    *e = e.saturating_add(w);
                }
            }
        }
        for &cu in &coarse.neighbors[start..] {
            slot[cu as usize] = NONE;
        }
        let (a, b) = (a as usize, b as usize);
        if a == b {
            coarse.push_vertex(fine.weight[a], fine.centroids[a]);
        } else {
            let (wa, wb) = (fine.weight[a], fine.weight[b]);
            let (fa, fb) = (f64::from(wa), f64::from(wb));
            let (ca, cb) = (&fine.centroids[a], &fine.centroids[b]);
            let centroid = std::array::from_fn(|d| (fa * ca[d] + fb * cb[d]) / (fa + fb));
            // At most `cap`, which is at most the cells of the split: no overflow.
            coarse.push_vertex(wa + wb, centroid);
        }
    }
}
