//! The importers of the sources of a geometry.

pub mod polygons;
#[cfg(feature = "store")]
pub mod raster;
pub mod vessel_files;
pub mod vessel_set;
pub mod vessels;

use std::path::Path;
use std::time::{Duration, Instant};

use contracts::model::{Source, SourceKind};
use contracts::{GeometryProvenance, Model};

use crate::import::vessel_set::VesselSet;
use crate::{Geometry, GeometryError};

/// Imports every source of `model`, in its order, into one geometry that carries `provenance`
/// (the build of voxstrata that imports). See [`import_model_with`].
pub fn import_model(
    model: &Model,
    provenance: GeometryProvenance,
) -> Result<Geometry, GeometryError> {
    import_model_with(model, provenance, &mut |_, _| {})
}

/// Imports every source of `model` like [`import_model`] and tells `done` each source as it is
/// imported, with the time its import took.
///
/// The paths of the sources are the ones [`Model::load`] resolved against the model file; a
/// vessel set's directory is canonicalized before it is read, so the store does not depend on
/// how the path was spelled (relative, absolute, through a symbolic link). `bounds_um` is the
/// box of the nodes of the graphs, the points of the point sets, the vertices of the areas and
/// edges of the polygon sets and the extents of the rasters (a pixel reaches half its size
/// beyond its centre, so a raster spans `origin - spacing / 2` to `origin + (n - 1/2) * spacing`
/// along each axis); a model whose sources hold none of these is refused, as there is nothing to
/// import. The kinds the later importers will read are refused by name. The geometry carries the
/// slide of the model.
pub fn import_model_with(
    model: &Model,
    provenance: GeometryProvenance,
    done: &mut dyn FnMut(&Source, Duration),
) -> Result<Geometry, GeometryError> {
    let mut geometry = Geometry {
        dimension: model.dimension,
        bounds_um: [[0.0; 3]; 2],
        sources: Vec::new(),
        graphs: Default::default(),
        points: Default::default(),
        polygons: Default::default(),
        rasters: Default::default(),
        params: Default::default(),
        slide: model.slide.clone(),
        provenance,
    };
    for source in &model.sources {
        let started = Instant::now();
        match &source.kind {
            SourceKind::Vessels { path, .. } => {
                let dir = canonical(path, &source.id)?;
                let set = VesselSet::locate(&dir)?;
                vessels::import(source, &set, &mut geometry)?;
            }
            SourceKind::Polygons { path } => {
                let file = canonical(path, &source.id)?;
                polygons::import(source, &file, &mut geometry)?;
            }
            #[cfg(feature = "store")]
            SourceKind::Raster { path, .. } => {
                let array = canonical(path, &source.id)?;
                raster::import(source, &array, &mut geometry)?;
            }
            #[cfg(not(feature = "store"))]
            SourceKind::Raster { .. } => {
                return Err(GeometryError::Source {
                    id: source.id.clone(),
                    message: "a raster source needs the feature store of geometry, which reads \
                              the Zarr array"
                        .into(),
                });
            }
            other => {
                return Err(GeometryError::Source {
                    id: source.id.clone(),
                    message: format!("kind {} is not imported yet", other.name()),
                });
            }
        }
        done(source, started.elapsed());
    }
    geometry.bounds_um = bounds(&geometry)
        .ok_or_else(|| GeometryError::Input("nothing to import: no node and no point".into()))?;
    Ok(geometry)
}

/// The absolute path of `path` with the links resolved, or an error naming the source.
fn canonical(path: &Path, source: &str) -> Result<std::path::PathBuf, GeometryError> {
    path.canonicalize().map_err(|e| GeometryError::Source {
        id: source.to_string(),
        message: format!("cannot read the path '{}': {e}", path.display()),
    })
}

/// The box of everything the geometry holds (see [`import_model_with`]), z 0 for the 2D
/// primitives, or `None` without any.
fn bounds(geometry: &Geometry) -> Option<[[f64; 3]; 2]> {
    let mut found = false;
    let mut b = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    let mut add = |p: [f64; 3]| {
        found = true;
        for k in 0..3 {
            b[0][k] = b[0][k].min(p[k]);
            b[1][k] = b[1][k].max(p[k]);
        }
    };
    (geometry.graphs.values().flat_map(|g| g.nodes.iter())).for_each(|p| add(*p));
    (geometry.points.values().flat_map(|p| p.points.iter())).for_each(|p| add(*p));
    for set in geometry.polygons.values() {
        let areas = set.areas.iter().flat_map(|a| a.rings.iter().flatten());
        let edges = set.edges.iter().flat_map(|e| e.points.iter());
        areas.chain(edges).for_each(|p| add([p[0], p[1], 0.0]));
    }
    for r in geometry.rasters.values() {
        let [rows, cols] = r.shape;
        let [ox, oy] = r.origin_um;
        let [dx, dy] = r.spacing_um;
        add([ox - dx / 2.0, oy - dy / 2.0, 0.0]);
        add([
            ox + (cols as f64 - 0.5) * dx,
            oy + (rows as f64 - 0.5) * dy,
            0.0,
        ]);
    }
    found.then_some(b)
}
