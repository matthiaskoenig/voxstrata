use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::{Columns, Quantity};
use crate::{ContractError, Slide};

pub const GEOMETRY_VERSION: &str = "geometry/1";

/// `geometry/1`: the root attribute `voxstrata` of a geometry store, the Zarr v3 group the
/// importer writes from the sources of a `model/1`. Every length of the store is in um, in the
/// frame of the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeometryAttrs {
    /// Format of the store, exactly `geometry/1`.
    #[schemars(extend("const" = "geometry/1"))]
    pub format: String,
    /// Spatial dimension of the model the store was imported for (2 or 3).
    #[schemars(range(min = 2, max = 3))]
    pub dimension: u8,
    pub frame: GeometryFrame,
    /// Lower and upper corners in um of the box holding every source (z 0 in 2D).
    pub bounds_um: [[f64; 3]; 2],
    /// The sources, in the order of the model.
    pub sources: Vec<GeometrySource>,
    /// The parameters of the sources that are parameters (a shape's size, the lobule's radius),
    /// by the id of their source.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, GeometryParams>,
    pub provenance: GeometryProvenance,
}

/// The parameters of one source of the store, each in its reference unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeometryParams {
    /// Id of the source in the model.
    pub source: String,
    /// The values by their names.
    pub values: BTreeMap<String, Quantity>,
}

/// The frame of the store's coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeometryFrame {
    /// Length unit of every coordinate and length of the store, exactly `um`.
    #[schemars(extend("const" = "um"))]
    pub length: String,
    /// The slide the store's um are the pixel frame of, for a store imported from a slide (the
    /// `slide` of the model); absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<Slide>,
}

/// A source as it was imported: what was read and how it was placed in the frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeometrySource {
    /// Id of the source in the model.
    pub id: String,
    /// Kind of the source (`vessels`, `ply`, `shape`, ...).
    pub kind: String,
    /// The files read, in the order they were read; none for a shape or lobules.
    pub files: Vec<GeometryFile>,
    /// Length unit the source was given in, converted to um on import.
    pub length_unit: String,
    /// The transform into the model frame, a 4x4 affine matrix acting on column vectors, row
    /// major, applied after the unit conversion; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<[[f64; 4]; 4]>,
    /// The column set of a vessels source the lumen radius, the volumes and the conductances
    /// were taken from; absent for other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Columns>,
}

/// A file a source was imported from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeometryFile {
    /// Canonical absolute path of the file, as `std::fs::canonicalize` gives it when the source
    /// is imported.
    pub path: String,
    /// Size of the file in bytes.
    pub bytes: u64,
    /// SHA-256 of the file's bytes, lowercase hex.
    pub sha256: String,
}

/// The build of voxstrata that wrote the store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeometryProvenance {
    /// Version of voxstrata.
    pub voxstrata: String,
    /// Git commit of the build, empty if unknown.
    pub commit: String,
    /// Whether the working tree of the build had changes beyond the commit; absent where
    /// unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dirty: Option<bool>,
}

impl GeometryAttrs {
    /// Read and check the root attribute of a store: the format first (a message naming the one
    /// found and `geometry/1`), then the keys, the dimension and the frame, whose slide is checked
    /// as a model's is.
    pub fn from_value(value: serde_json::Value) -> Result<GeometryAttrs, ContractError> {
        match value.get("format").and_then(|v| v.as_str()) {
            Some(GEOMETRY_VERSION) => {}
            Some(found) => {
                return Err(ContractError::UnsupportedVersion {
                    found: found.to_string(),
                    expected: GEOMETRY_VERSION,
                });
            }
            None => {
                return Err(ContractError::Invalid(format!(
                    "missing string field 'format', expected '{GEOMETRY_VERSION}'"
                )));
            }
        }
        let attrs: GeometryAttrs = serde_json::from_value(value)
            .map_err(|e| ContractError::Invalid(format!("geometry/1 attributes: {e}")))?;
        if !(2..=3).contains(&attrs.dimension) {
            return Err(ContractError::Invalid(format!(
                "dimension must be 2 or 3, got {}",
                attrs.dimension
            )));
        }
        if attrs.frame.length != "um" {
            return Err(ContractError::Invalid(format!(
                "frame.length must be 'um', got '{}'",
                attrs.frame.length
            )));
        }
        if let Some(slide) = &attrs.frame.slide {
            slide.check()?;
        }
        Ok(attrs)
    }
}

pub fn schema_geometry() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(GeometryAttrs)).expect("schema is JSON")
}
