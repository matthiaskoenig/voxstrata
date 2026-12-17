//! The importers of the sources of a geometry.

pub mod vessel_files;
pub mod vessel_set;
pub mod vessels;

use std::path::Path;
use std::time::{Duration, Instant};

use contracts::model::{Rotation, Source, SourceKind, TransformSpec};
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
/// box of the nodes of the graphs and the points of the point sets; a model whose sources hold
/// no node and no point is refused, as there is nothing to import. The kinds the later importers
/// will read are refused by name.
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
        params: Default::default(),
        provenance,
    };
    for source in &model.sources {
        let started = Instant::now();
        match &source.kind {
            SourceKind::Vessels { path, .. } => {
                if model.dimension != 3 {
                    return Err(GeometryError::Invalid(format!(
                        "source {}: a vessel set is 3D, the model is {}D",
                        source.id, model.dimension
                    )));
                }
                check_transform_shape(source, model.dimension)?;
                let dir = canonical(path, &source.id)?;
                let set = VesselSet::locate(&dir)?;
                vessels::import(source, &set, &mut geometry)?;
            }
            other => {
                return Err(GeometryError::Invalid(format!(
                    "source {}: kind {} is not imported yet",
                    source.id,
                    other.name()
                )));
            }
        }
        done(source, started.elapsed());
    }
    geometry.bounds_um = bounds(&geometry)
        .ok_or_else(|| GeometryError::Invalid("nothing to import: no node and no point".into()))?;
    Ok(geometry)
}

/// The absolute path of `path` with the links resolved, or an error naming the source.
fn canonical(path: &Path, source: &str) -> Result<std::path::PathBuf, GeometryError> {
    path.canonicalize().map_err(|e| {
        GeometryError::Invalid(format!(
            "source {source}: cannot read the path '{}': {e}",
            path.display()
        ))
    })
}

/// Refuses a transform whose shape is not the one of the model's dimension (3D: three angles,
/// three translations, a 4 x 4 matrix; 2D: one angle, two translations, a 3 x 3 matrix).
/// `Transform::from_spec` embeds or panics on any other.
fn check_transform_shape(source: &Source, dimension: u8) -> Result<(), GeometryError> {
    let d = usize::from(dimension);
    let wrong = |what: &str, found: usize, expected: usize| {
        Err(GeometryError::Invalid(format!(
            "source {}: the transform has {found} {what}, a {dimension}D model takes {expected}",
            source.id
        )))
    };
    match &source.transform {
        None => Ok(()),
        Some(TransformSpec::Trs {
            rotate_deg,
            translate_um,
            ..
        }) => {
            let angles = match rotate_deg {
                None => None,
                Some(Rotation::Angle(_)) => Some(1),
                Some(Rotation::Axes(axes)) => Some(axes.len()),
            };
            let expected = if d == 3 { 3 } else { 1 };
            if let Some(n) = angles
                && n != expected
            {
                return wrong("rotation angles", n, expected);
            }
            match translate_um {
                Some(t) if t.len() != d => wrong("translation values", t.len(), d),
                _ => Ok(()),
            }
        }
        Some(TransformSpec::Matrix { matrix }) => {
            let n = d + 1;
            if matrix.len() != n || matrix.iter().any(|row| row.len() != n) {
                return Err(GeometryError::Invalid(format!(
                    "source {}: the transform matrix is not {n} x {n}, as a {dimension}D model \
                     takes",
                    source.id
                )));
            }
            Ok(())
        }
    }
}

/// The box of the nodes of every graph and every point, or `None` without any.
fn bounds(geometry: &Geometry) -> Option<[[f64; 3]; 2]> {
    let mut found = false;
    let mut b = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    let points = (geometry.graphs.values().flat_map(|g| g.nodes.iter()))
        .chain(geometry.points.values().flat_map(|p| p.points.iter()));
    for p in points {
        found = true;
        for k in 0..3 {
            b[0][k] = b[0][k].min(p[k]);
            b[1][k] = b[1][k].max(p[k]);
        }
    }
    found.then_some(b)
}
