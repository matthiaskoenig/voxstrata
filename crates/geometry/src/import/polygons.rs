//! The importer of a polygons source: the tagged areas and edge chains of a `polygons/1` file
//! (slideviz's export of a slide field) as the polygon set of the source, in um in the frame of
//! the model.
//!
//! The file is read once. Its `meta` object (the exporter's provenance and checks) is kept
//! verbatim (a `meta` of `null` is none), and the rest is validated and split into areas and
//! chains by [`contracts::Polygons::from_value`], the reader the engines use. A source in um
//! without a transform keeps the bits of the file, so the set equals `Polygons::load` of it
//! exactly.

use std::path::Path;

use contracts::model::{Source, SourceKind};
use contracts::{AreaPolygon, EdgeChain, GeometrySource, Polygons};

use crate::provenance::file_record;
use crate::units::Unit;
use crate::{Geometry, GeometryError, PolygonSet, Transform};

/// Imports the polygons source `source`, whose file is `path` (already resolved), into `into`:
/// the polygon set `<source id>` and the record of the source with the file it read.
///
/// The vertices are converted from the source's length unit (`px` with its `um_per_px`) to um
/// and then transformed. A conversion from um and a missing transform are skipped, so those
/// vertices keep the exact values of the file. A transform that is not invertible on the plane
/// is refused: it would fold the areas onto a line. Nothing is written into the geometry before
/// the whole file is read. Every error, the file's included, is one of the source, by its id.
pub fn import(source: &Source, path: &Path, into: &mut Geometry) -> Result<(), GeometryError> {
    let id = &source.id;
    let invalid = |message: String| GeometryError::Source {
        id: id.clone(),
        message,
    };
    if !matches!(source.kind, SourceKind::Polygons { .. }) {
        return Err(invalid(format!(
            "kind {} is not a polygons source",
            source.kind.name()
        )));
    }
    if into.dimension != 2 {
        return Err(invalid(format!(
            "polygons are 2D, the model is {}D",
            into.dimension
        )));
    }
    let length = &source.units.length;
    if length.is_empty() {
        return Err(invalid(
            "polygons state the length unit of their coordinates (units.length)".to_string(),
        ));
    }
    let unit = if length == "px" {
        let um_per_px = source.units.um_per_px.ok_or_else(|| {
            invalid("units.length px needs units.um_per_px, the size of a pixel".to_string())
        })?;
        if !(um_per_px.is_finite() && um_per_px > 0.0) {
            return Err(invalid(format!(
                "units.um_per_px must be > 0 and finite, got {um_per_px}"
            )));
        }
        Unit::pixel(um_per_px)
    } else {
        Unit::parse(length).map_err(|e| invalid(e.to_string()))?
    };
    if unit.reference_name() != "um" {
        return Err(invalid(format!("units.length '{length}' is not a length")));
    }
    let transform = (source.transform.as_ref())
        .map(|t| Transform::from_spec(t, into.dimension))
        .transpose()
        .map_err(|e| invalid(e.to_string()))?;
    if let Some(t) = &transform
        && !t.is_invertible_2d()
    {
        return Err(invalid(
            "the transform is not invertible on the plane (its linear part has a zero or \
             non-finite determinant)"
                .to_string(),
        ));
    }
    let scaled = length != "um";
    let place = |p: [f64; 2]| -> [f64; 2] {
        let p = if scaled {
            p.map(|x| unit.to_reference(x))
        } else {
            p
        };
        match &transform {
            Some(t) => {
                let q = t.apply([p[0], p[1], 0.0]);
                [q[0], q[1]]
            }
            None => p,
        }
    };

    let bytes = std::fs::read(path).map_err(|e| invalid(format!("'{}': {e}", path.display())))?;
    let mut value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| invalid(format!("'{}' is not JSON: {e}", path.display())))?;
    let meta = (value.get_mut("meta").map(serde_json::Value::take)).filter(|m| !m.is_null());
    let polygons = Polygons::from_value(value, path).map_err(|e| invalid(e.to_string()))?;
    let file = file_record(path).map_err(|e| invalid(e.to_string()))?;

    if into.sources.iter().any(|s| &s.id == id) || into.polygons.contains_key(id) {
        return Err(invalid(
            "the geometry holds a source or polygon set of this id already".to_string(),
        ));
    }
    let areas = (polygons.areas.into_iter())
        .map(|a| AreaPolygon {
            rings: (a.rings.into_iter())
                .map(|ring| ring.into_iter().map(place).collect())
                .collect(),
            ..a
        })
        .collect();
    let edges = (polygons.edges.into_iter())
        .map(|e| EdgeChain {
            points: e.points.into_iter().map(place).collect(),
            ..e
        })
        .collect();
    into.polygons.insert(
        id.clone(),
        PolygonSet {
            source: id.clone(),
            areas,
            edges,
            meta,
        },
    );
    into.sources.push(GeometrySource {
        id: id.clone(),
        kind: "polygons".to_string(),
        files: vec![file],
        length_unit: length.clone(),
        transform: transform.map(|t| t.to_matrix()),
        columns: None,
    });
    Ok(())
}
