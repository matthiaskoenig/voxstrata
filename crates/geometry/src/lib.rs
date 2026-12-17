//! Geometries of the tissue: vessel trees and tissue labels in one reference system, with the
//! units of their sources, the transforms between them and the Zarr v3 geometry store.

mod error;
mod transform;
pub mod units;

pub use error::GeometryError;
pub use transform::Transform;
