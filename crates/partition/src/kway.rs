//! The k-way boundary refinement of a partition, on the dual graph of the cells.

use crate::Csr;

/// The most passes of the refinement.
const MAX_PASSES: usize = 8;

/// Refines `part` over `parts` parts: in ascending cell id, moves each cell with a neighbor in
/// another part to the neighboring part of the largest positive gain (its neighbors there less
/// those in its own part), the lowest part id on a tie, among the parts which stay within
/// `part_cap` cells with it, if its own part keeps a cell. Passes run until one moves nothing,
/// at most 8.
pub(crate) fn refine(adjacency: &Csr, part: &mut [u32], parts: usize, part_cap: usize) {
    let mut size = vec![0usize; parts];
    for &p in part.iter() {
        size[p as usize] += 1;
    }
    // The neighbors of the current cell in each other part, and those parts.
    let mut count = vec![0usize; parts];
    let mut touched: Vec<u32> = Vec::new();
    for _ in 0..MAX_PASSES {
        let mut moved = false;
        for c in 0..part.len() {
            let own = part[c];
            let mut internal = 0usize;
            for &u in adjacency.neighbors(c) {
                let q = part[u as usize];
                if q == own {
                    internal += 1;
                } else {
                    if count[q as usize] == 0 {
                        touched.push(q);
                    }
                    count[q as usize] += 1;
                }
            }
            // (gain, part) of the best destination.
            let mut best: Option<(usize, u32)> = None;
            if size[own as usize] > 1 {
                for &q in &touched {
                    let n = count[q as usize];
                    if n <= internal || size[q as usize] >= part_cap {
                        continue;
                    }
                    let gain = n - internal;
                    if best.is_none_or(|(g, b)| gain > g || (gain == g && q < b)) {
                        best = Some((gain, q));
                    }
                }
            }
            for &q in &touched {
                count[q as usize] = 0;
            }
            touched.clear();
            if let Some((_, q)) = best {
                part[c] = q;
                size[own as usize] -= 1;
                size[q as usize] += 1;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}
