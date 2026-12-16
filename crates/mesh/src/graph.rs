//! The coarse cells as our partitioner sees them: a centroid per cell, and the dual graph, in
//! which two cells are neighbours when they share a face.

use partition::Csr;
use petsc::Dm;

use crate::MeshError;

/// The centroids and the dual graph of the local cells of the interpolated DMPlex `dm` of
/// dimension `dim` (its points of height 0, numbered from 0 in their order): the centroid of a
/// cell is the mean of the coordinates of the vertices in its closure (the first `dim` of them,
/// the rest 0), and two cells are adjacent when they share a face, a point of height 1 whose
/// support holds both. A process without cells gets empty results. Not collective: it needs the
/// local coordinates set up ([`Dm::set_up_local_coordinates`]).
///
/// Errors: [`MeshError::Partition`] for more cells than the partitioner numbers
/// ([`partition::PartitionError::TooManyCells`]); [`MeshError::Petsc`] if PETSc fails.
pub(crate) fn coarse_graph(dm: &Dm, dim: usize) -> Result<(Vec<[f64; 3]>, Csr), MeshError> {
    let cells = dm.height_stratum(0)?;
    if cells.is_empty() {
        let empty = Csr::from_edges(0, &[]).expect("the graph of no cells");
        return Ok((Vec::new(), empty));
    }
    let id = |cell: petsc::Point| -> Result<u32, MeshError> {
        let index = usize::try_from(cell - cells.start).expect("a cell of the stratum");
        u32::try_from(index).map_err(|_| {
            let cells = cells.len();
            MeshError::Partition(partition::PartitionError::TooManyCells { cells }.to_string())
        })
    };
    // The last cell first: more cells than a u32 numbers are refused before anything is built.
    id(cells.end - 1)?;

    let vertices = dm.depth_stratum(0)?;
    let coordinate_dm = dm.coordinate_dm()?;
    let coordinates = dm.local_coordinates()?;
    let axes = dim.min(3).min(dm.coordinate_dimension()?);
    let mut centroids = Vec::with_capacity(cells.len());
    for cell in cells.clone() {
        let mut sum = [0.0; 3];
        let mut corners = 0usize;
        for point in dm.closure(cell)? {
            if !vertices.contains(&point) {
                continue;
            }
            let at = coordinate_dm.local_dofs(point)?.start;
            for (s, x) in sum.iter_mut().zip(&coordinates[at..at + axes]) {
                *s += x;
            }
            corners += 1;
        }
        // A cell has vertices; the guard keeps a broken one finite.
        let n = corners.max(1) as f64;
        centroids.push(sum.map(|s| s / n));
    }

    let mut edges = Vec::new();
    for face in dm.height_stratum(1)? {
        let support = dm.support(face)?;
        if let [a, b] = support[..]
            && cells.contains(&a)
            && cells.contains(&b)
        {
            edges.push((id(a)?, id(b)?));
        }
    }
    let adjacency =
        Csr::from_edges(cells.len(), &edges).map_err(|e| MeshError::Partition(e.to_string()))?;
    Ok((centroids, adjacency))
}
