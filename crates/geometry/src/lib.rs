//! Geometries of the tissue: vessel trees and tissue labels in one reference system, with the
//! units of their sources, the transforms between them and the Zarr v3 geometry store.

pub mod arrow;
mod error;
mod geometry;
pub mod import;
pub mod provenance;
#[cfg(feature = "store")]
pub mod store;
mod transform;
pub mod units;

pub use error::GeometryError;
pub use geometry::{Data, Geometry, Graph, Params, PointSet, PolygonSet, Raster};
pub use transform::Transform;
