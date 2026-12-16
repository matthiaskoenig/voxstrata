//! The weighted graphs of a bisection, and their coarsening by heavy-edge matching.

use crate::Csr;

/// The local index of a cell outside the current set, and a vertex not yet matched.
pub(crate) const NONE: u32 = u32::MAX;

/// A graph with vertex and edge weights over the local ids `0..len()`, each row in ascending
/// neighbor id: the cells of a split (every weight 1), or a coarsening of a finer graph (a vertex
/// weighs the cells it holds).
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
    /// The fine vertices in the order of the matching.
    order: Vec<u32>,
    /// The partner of each fine vertex: itself when single, [`NONE`] while unmatched.
    mate: Vec<u32>,
    /// Per fine vertex, how many of the first entries of its row are matched vertices, which the
    /// two-hop matching skips (a matched vertex stays matched).
    skip: Vec<u32>,
    /// The fine vertices of each coarse vertex: the lower id first, both the same for a single.
    members: Vec<[u32; 2]>,
    /// The position of each coarse vertex in the row being built, [`NONE`] if not in it.
    slot: Vec<u32>,
    /// The edges of the row being built, to sort them by neighbor.
    row: Vec<(u32, u32)>,
}

impl Scratch {
    pub(crate) fn new() -> Scratch {
        Scratch {
            order: Vec::new(),
            mate: Vec::new(),
            skip: Vec::new(),
            members: Vec::new(),
            slot: Vec::new(),
            row: Vec::new(),
        }
    }
}

/// The murmur3 32-bit finalizer: a fixed bijection of `u32` of integer operations only, the
/// key of the matching order.
pub(crate) fn mix(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2_ae35);
    x ^= x >> 16;
    x
}

/// Coarsens `fine` into `coarse` and writes the coarse vertex of each fine vertex to `map`.
///
/// The matching visits the vertices in ascending `mix(id ^ seed)`. An unmatched vertex matches
/// the unmatched neighbor of the heaviest edge, the lowest id on a tie, among those whose
/// combined weight stays within `cap`. Then the two-hop matching visits the vertices still
/// unmatched in the same order: each matches the first other unmatched vertex it reaches through
/// one shared neighbor (the neighbors in ascending id, then theirs in ascending id) within `cap`;
/// with none it stays single. A coarse vertex sums the weights of its fine vertices, its centroid
/// is their weighted mean, its edges (ascending neighbor) sum the weights of the parallel fine
/// edges, and the coarse ids follow the lowest fine id of each coarse vertex.
pub(crate) fn coarsen<const D: usize>(
    fine: &Graph<D>,
    cap: u64,
    seed: u32,
    map: &mut Vec<u32>,
    coarse: &mut Graph<D>,
    scratch: &mut Scratch,
) {
    let n = fine.len();
    let Scratch {
        order,
        mate,
        skip,
        members,
        slot,
        row,
    } = scratch;
    order.clear();
    order.extend(0..n as u32);
    // `mix` is a bijection, so the keys are distinct and the order total.
    order.sort_unstable_by_key(|&v| mix(v ^ seed));
    mate.clear();
    mate.resize(n, NONE);
    let fits = |a: usize, b: usize| u64::from(fine.weight[a]) + u64::from(fine.weight[b]) <= cap;

    for &v in order.iter() {
        let v = v as usize;
        if mate[v] != NONE {
            continue;
        }
        // (edge weight, id) of the best partner so far.
        let mut best: Option<(u32, usize)> = None;
        for (u, w) in fine.edges(v) {
            if mate[u] != NONE || !fits(v, u) {
                continue;
            }
            if best.is_none_or(|(bw, bu)| w > bw || (w == bw && u < bu)) {
                best = Some((w, u));
            }
        }
        if let Some((_, u)) = best {
            mate[v] = u as u32;
            mate[u] = v as u32;
        }
    }

    skip.clear();
    skip.resize(n, 0);
    for &v in order.iter() {
        let v = v as usize;
        if mate[v] != NONE {
            continue;
        }
        let mut partner = None;
        'search: for (u, _) in fine.edges(v) {
            let start = fine.offsets[u];
            let entries = &fine.neighbors[start..fine.offsets[u + 1]];
            // Skip the matched prefix of the row of `u` for good.
            let mut k = skip[u] as usize;
            while k < entries.len() && mate[entries[k] as usize] != NONE {
                k += 1;
            }
            skip[u] = k as u32;
            for &x in &entries[k..] {
                let x = x as usize;
                if x != v && mate[x] == NONE && fits(v, x) {
                    partner = Some(x);
                    break 'search;
                }
            }
        }
        let partner = partner.unwrap_or(v);
        mate[v] = partner as u32;
        mate[partner] = v as u32;
    }

    // The coarse ids in the order of the lowest fine id.
    map.clear();
    map.resize(n, NONE);
    members.clear();
    for v in 0..n {
        let m = mate[v] as usize;
        if m >= v {
            map[v] = members.len() as u32;
            map[m] = members.len() as u32;
            members.push([v as u32, m as u32]);
        }
    }

    coarse.clear();
    slot.clear();
    slot.resize(members.len(), NONE);
    for (id, &[a, b]) in members.iter().enumerate() {
        row.clear();
        let both = if a == b { &[a][..] } else { &[a, b][..] };
        for &m in both {
            for (u, w) in fine.edges(m as usize) {
                let cu = map[u];
                if cu as usize == id {
                    continue;
                }
                let s = slot[cu as usize];
                if s == NONE {
                    slot[cu as usize] = row.len() as u32;
                    row.push((cu, w));
                } else {
                    let e = &mut row[s as usize].1;
                    *e = e.saturating_add(w);
                }
            }
        }
        row.sort_unstable_by_key(|&(cu, _)| cu);
        for &(cu, w) in row.iter() {
            slot[cu as usize] = NONE;
            coarse.neighbors.push(cu);
            coarse.edge_weight.push(w);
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
