//! What changed since a pass last looked: the vertices whose stars changed. A pass after the
//! first round scores only the elements with such a vertex, and takes the others from the list
//! of its last run: an element no vertex of which was touched is as it was then.

use super::work::Work;

#[cfg(test)]
thread_local! {
    /// Whether every pass scores every element (for the tests, which compare the meshes with and
    /// without the lists of the last runs).
    pub(super) static FULL_PASSES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the passes run in full (`FULL_PASSES`, in the tests only).
pub(super) fn full_passes() -> bool {
    #[cfg(test)]
    return FULL_PASSES.with(std::cell::Cell::get);
    #[cfg(not(test))]
    false
}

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
    /// its last start, since which the touched vertices are those whose elements it scores
    /// again (0, everything, at the first run).
    pub(super) fn start(&mut self, kind: usize) -> u64 {
        self.clock += 1;
        let since = std::mem::replace(&mut self.since[kind], self.clock);
        if full_passes() { 0 } else { since }
    }

    /// Whether the vertex `v` is live and untouched since the pass `since`.
    pub(super) fn clean(&self, v: u32, since: u64) -> bool {
        !self.gone[v as usize] && self.touched[v as usize] < since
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
