//! What changed since a pass last looked: the vertices whose stars changed, so that the passes
//! after the first round look at those only.

use super::work::Work;

impl Work<'_> {
    /// Marks the vertex `v` and its neighbours: their stars changed.
    pub(super) fn mark(&mut self, v: u32) {
        self.touch(v);
        for k in 0..self.of[v as usize].len() {
            let t = self.of[v as usize][k];
            for u in self.triangles[t] {
                self.touch(u);
            }
        }
    }

    /// Marks the vertex `v`: its star changed.
    pub(super) fn touch(&mut self, v: u32) {
        self.stale[v as usize] = true;
        self.touched[v as usize] = self.clock;
    }

    /// Starts a pass of the kind `kind` (0 split, 1 collapse, 2 quality): returns the number of
    /// its last start, since which the touched vertices are those it looks at.
    pub(super) fn start(&mut self, kind: usize) -> u64 {
        self.clock += 1;
        std::mem::replace(&mut self.since[kind], self.clock)
    }

    /// The edges of the live triangles of the vertices touched in or after the pass `since`,
    /// sorted: every edge, at `since` 0.
    pub(super) fn edges_since(&self, since: u64) -> Vec<[u32; 2]> {
        if since == 0 {
            return self.edges();
        }
        let mut edges: Vec<[u32; 2]> = (0..self.vertices.len())
            .filter(|&v| !self.gone[v] && self.touched[v] >= since)
            .flat_map(|v| &self.of[v])
            .flat_map(|&t| {
                let p = self.triangles[t];
                (0..3).map(move |k| {
                    let (a, b) = (p[k], p[(k + 1) % 3]);
                    [a.min(b), a.max(b)]
                })
            })
            .collect();
        edges.sort_unstable();
        edges.dedup();
        edges
    }
}
