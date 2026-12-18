//! `model/1`: what a simulation is made of, before any discretization. The sources of geometry
//! (vessel trees, meshes, surfaces, rasters, analytic shapes) with their units and transforms
//! into the model frame, the domain the tissue fills, the tissues that partition it and the
//! selections that may overlap (both written as [`Rule`]s), the modules applied to the tissues,
//! the boundary conditions on tissues and selections, and the named parameters.
//!
//! Several names of this module are also names of the crate root (`Source`, `Condition`), so its
//! types are addressed as `contracts::model::...`; the crate root re-exports [`Model`],
//! [`MODEL_VERSION`] and [`schema_model`].

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::{
    ContractError, LobuleSpec, MesherKind, Slide, base_dir, check_version, read_json, resolve,
};

pub const MODEL_VERSION: &str = "model/1";

/// The grammar of the ids of a model: an ASCII letter, then ASCII letters, digits and `_`.
const ID_PATTERN: &str = "^[A-Za-z][A-Za-z0-9_]*$";

/// `model/1`: the sources, the domain, the tissues and selections, the modules, the boundaries
/// and the parameters of a simulation. Lengths are in um in the model frame unless a source
/// states otherwise in its `units`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Model {
    /// Contract version, exactly `model/1`.
    #[schemars(extend("const" = "model/1"))]
    pub version: String,
    /// Id of the model: an ASCII letter, then ASCII letters, digits and `_`.
    #[schemars(extend("pattern" = "^[A-Za-z][A-Za-z0-9_]*$"))]
    pub id: String,
    /// Spatial dimension of the model (2 or 3).
    #[schemars(range(min = 2, max = 3))]
    pub dimension: u8,
    /// The slide whose pixel frame the model's lengths are in um of, for a model imported from a
    /// slide: its name and the pixel size of its level 0. 2D only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<Slide>,
    /// The sources of geometry, each with a unique id.
    pub sources: Vec<Source>,
    /// What the tissue fills.
    pub domain: Domain,
    /// The tissues, in order: each point of the domain belongs to the first tissue whose rule
    /// holds, and a last tissue of rule `"rest"` takes what is left.
    #[schemars(length(min = 1))]
    pub tissues: Vec<Region>,
    /// Named rules that may overlap: the boundaries, the roots and terminals, the regions a study
    /// observes. Their ids and those of the tissues are one namespace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selections: Vec<Region>,
    /// The modules applied to tissues.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<ModuleUse>,
    /// The boundary conditions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boundaries: Vec<Boundary>,
    /// Named values with units, the ones the modules and boundaries refer to; a study overrides
    /// them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, Quantity>,
}

/// A source of geometry: where it is read from (or its parameters), its length unit and its
/// transform into the model frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[schemars(extend("unevaluatedProperties" = false))]
pub struct Source {
    /// Unique source id: an ASCII letter, then ASCII letters, digits and `_`. Rules and data paths
    /// name the source by it.
    #[schemars(extend("pattern" = "^[A-Za-z][A-Za-z0-9_]*$"))]
    pub id: String,
    /// The length unit of the source; required for a source read from files. A shape or lobules
    /// gives its lengths in um (its keys end in `_um`), so it takes `um` or leaves `units` out.
    #[serde(default)]
    pub units: SourceUnits,
    /// The transform into the model frame, applied after the conversion to um; absent for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<TransformSpec>,
    #[serde(flatten)]
    pub kind: SourceKind,
}

/// The length unit of a source.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceUnits {
    /// Length unit of the source's coordinates and lengths: `m`, `mm`, `um`, `nm`, or `px` with
    /// `um_per_px`. The importer refuses a unit its table does not know.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub length: String,
    /// Size of a pixel in um, for `length` `px` only; must be > 0 and finite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub um_per_px: Option<f64>,
}

/// The kind of a source and its own keys. Paths are relative to the directory of the model file
/// (`Model::load` stores the absolute path).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceKind {
    /// A vessel set: a directory of `graphs/{A,P,V,B,T}.arrow` (or the same files flat) and
    /// `build_info.toml` beside them if present. 3D only.
    Vessels {
        /// Path of the directory of the vessel set.
        path: PathBuf,
        /// The column set the lumen radius, the volumes and the conductances are taken from.
        #[serde(default)]
        columns: Columns,
    },
    /// A gmsh `.msh` v4 mesh; its physical groups are its labels.
    Gmsh {
        /// Path of the mesh file.
        path: PathBuf,
    },
    /// Tagged polygons, a `polygons/1` file.
    Polygons {
        /// Path of the `polygons/1` file.
        path: PathBuf,
    },
    /// A raster: a 2D Zarr v3 array or a VTK ImageData (`.vti`). A Zarr array takes its pixel
    /// size from `units` (`{"length": "px", "um_per_px": ..}`).
    Raster {
        /// Path of the array or the `.vti` file.
        path: PathBuf,
        /// Position in um of the centre of the first pixel, one value per axis of the model.
        origin_um: Vec<f64>,
        /// Pixel value that marks "no data", if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        no_value: Option<f64>,
        /// Unit of the pixel values (`1` for a dimensionless map, a tag or a probability), a unit
        /// of the unit table; required.
        value_unit: String,
    },
    /// A VTK XML UnstructuredGrid (`.vtu`) or PolyData (`.vtp`).
    Vtk {
        /// Path of the VTK file.
        path: PathBuf,
    },
    /// A PLY surface, ASCII or binary little-endian.
    Ply {
        /// Path of the PLY file.
        path: PathBuf,
    },
    /// An analytic shape, its parameters in the model.
    Shape { shape: Shape },
    /// Parametric hexagonal lobules, as `scene/1` describes them.
    Lobules { spec: LobuleSpec },
}

impl SourceKind {
    /// The kind's name, as `kind` writes it.
    pub fn name(&self) -> &'static str {
        match self {
            SourceKind::Vessels { .. } => "vessels",
            SourceKind::Gmsh { .. } => "gmsh",
            SourceKind::Polygons { .. } => "polygons",
            SourceKind::Raster { .. } => "raster",
            SourceKind::Vtk { .. } => "vtk",
            SourceKind::Ply { .. } => "ply",
            SourceKind::Shape { .. } => "shape",
            SourceKind::Lobules { .. } => "lobules",
        }
    }

    /// The file or directory the source reads, if it reads one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            SourceKind::Vessels { path, .. }
            | SourceKind::Gmsh { path }
            | SourceKind::Polygons { path }
            | SourceKind::Raster { path, .. }
            | SourceKind::Vtk { path }
            | SourceKind::Ply { path } => Some(path),
            SourceKind::Shape { .. } | SourceKind::Lobules { .. } => None,
        }
    }

    fn path_mut(&mut self) -> Option<&mut PathBuf> {
        match self {
            SourceKind::Vessels { path, .. }
            | SourceKind::Gmsh { path }
            | SourceKind::Polygons { path }
            | SourceKind::Raster { path, .. }
            | SourceKind::Vtk { path }
            | SourceKind::Ply { path } => Some(path),
            SourceKind::Shape { .. } | SourceKind::Lobules { .. } => None,
        }
    }
}

/// The column set of a vessel set the lumen radius, the volumes and the conductances are taken
/// from, all three together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Columns {
    /// The columns scaled to the hull and the liver parameters (`radius_scaled_mm`, ...) where a
    /// file carries them, the generator's otherwise.
    #[default]
    Scaled,
    /// The generator's columns (`radius_mm`, ...).
    Generator,
}

impl Columns {
    /// The set's name, as `columns` writes it.
    pub fn name(self) -> &'static str {
        match self {
            Columns::Scaled => "scaled",
            Columns::Generator => "generator",
        }
    }
}

/// The transform of a source into the model frame, applied after the conversion to um.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum TransformSpec {
    /// Scale, then rotate, then translate.
    Trs {
        /// Uniform scale, must be > 0 and finite (default 1).
        #[serde(default = "one")]
        #[schemars(extend("exclusiveMinimum" = 0))]
        scale: f64,
        /// Rotation in degrees: in 3D `[rx, ry, rz]` about the fixed x, then y, then z axes; in
        /// 2D one angle counter-clockwise about z. Absent for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotate_deg: Option<Rotation>,
        /// Translation in um, one value per axis of the model. Absent for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        translate_um: Option<Vec<f64>>,
    },
    /// An affine matrix acting on column vectors, row major: 4 x 4 in 3D, 3 x 3 in 2D, its last
    /// row `[0, .., 0, 1]`.
    Matrix { matrix: Vec<Vec<f64>> },
}

fn one() -> f64 {
    1.0
}

/// A rotation in degrees: one angle in 2D, three in 3D.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Rotation {
    /// Counter-clockwise about z, in 2D.
    Angle(f64),
    /// `[rx, ry, rz]` about the fixed x, then y, then z axes, in 3D.
    Axes(Vec<f64>),
}

/// An analytic shape. Points have one value per axis of the model; in 2D a sphere is a disc, a
/// cylinder a rectangle and a capsule a stadium.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    /// An axis-aligned box.
    Box {
        /// Lower corner in um.
        min_um: Vec<f64>,
        /// Upper corner in um, above `min_um` on every axis.
        max_um: Vec<f64>,
    },
    /// A ball.
    Sphere {
        /// Centre in um.
        centre_um: Vec<f64>,
        /// Radius in um, must be > 0.
        #[schemars(extend("exclusiveMinimum" = 0))]
        radius_um: f64,
    },
    /// An ellipsoid: semi-axes along x, y (and z), rotated about its centre.
    Ellipsoid {
        /// Centre in um.
        centre_um: Vec<f64>,
        /// Semi-axes in um, each > 0.
        semiaxes_um: Vec<f64>,
        /// Rotation about the centre in degrees, as a transform's `rotate_deg`; absent for none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotate_deg: Option<Rotation>,
    },
    /// A cylinder of the axis from `a_um` to `b_um`, flat at its ends.
    Cylinder {
        /// One end of the axis in um.
        a_um: Vec<f64>,
        /// The other end of the axis in um, not `a_um`.
        b_um: Vec<f64>,
        /// Radius in um, must be > 0.
        #[schemars(extend("exclusiveMinimum" = 0))]
        radius_um: f64,
    },
    /// The points within `radius_um` of the segment from `a_um` to `b_um`.
    Capsule {
        /// One end of the segment in um.
        a_um: Vec<f64>,
        /// The other end of the segment in um.
        b_um: Vec<f64>,
        /// Radius in um, must be > 0.
        #[schemars(extend("exclusiveMinimum" = 0))]
        radius_um: f64,
    },
}

/// What the tissue fills: a box or a rule. A rule of the domain cannot refer to a tissue or a
/// selection (`region`), which are parts of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum Domain {
    /// An axis-aligned box.
    Box {
        /// Lower and upper corners in um, one value per axis of the model.
        bounds_um: [Vec<f64>; 2],
    },
    Rule(Rule),
}

/// A tissue or a selection: an id and the rule of its points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Region {
    /// Unique id among the tissues and selections: an ASCII letter, then ASCII letters, digits and
    /// `_`.
    #[schemars(extend("pattern" = "^[A-Za-z][A-Za-z0-9_]*$"))]
    pub id: String,
    pub rule: Rule,
}

/// A rule: which points (or faces, or elements) of the domain a tissue or a selection holds.
/// Rules are evaluated at discretization, never at import. A rule with options is an object of
/// one key, its name, holding the options: `{"lumen": {"source": "trees", "trees": ["A"]}}`.
/// `source` names a source; `trees` (empty or absent for all) the trees of a vessels source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Rule {
    /// What no earlier tissue took: only the whole rule of the last tissue.
    Rest,
    /// A label of a source, `<source>.<tag>`: a physical group, a polygon tag, a tree id, a side
    /// of a box (`x_min`, ...).
    Label(String),
    /// Inside the source: a closed surface, a mesh, polygons, a shape or lobules.
    Inside(String),
    /// An axis-aligned box.
    Box {
        /// Lower corner in um.
        min_um: Vec<f64>,
        /// Upper corner in um, above `min_um` on every axis.
        max_um: Vec<f64>,
    },
    /// The lumen of a vessels source: the union of the capsules of its edges.
    Lumen {
        source: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        trees: Vec<String>,
        /// Edges of a radius below this (in um) are left out; > 0. Absent: none left out.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(extend("exclusiveMinimum" = 0))]
        radius_cutoff_um: Option<f64>,
    },
    /// Within a distance of a source (a graph, a surface, a point set); `trees` only for a
    /// vessels source.
    Near {
        source: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        trees: Vec<String>,
        /// The distance in um, must be > 0.
        #[schemars(extend("exclusiveMinimum" = 0))]
        within_um: f64,
    },
    /// The roots of the trees of a vessels source.
    Roots {
        source: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        trees: Vec<String>,
    },
    /// The terminals of the trees of a vessels source, as points or, with `bead_um`, as balls.
    Terminals {
        source: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        trees: Vec<String>,
        /// Radius of the bead about each terminal in um, must be > 0. Absent: the points.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(extend("exclusiveMinimum" = 0))]
        bead_um: Option<f64>,
    },
    /// Where data of a source (a raster, mesh data) sampled at the point is above `above`, below
    /// `below`, or between both (at least one of them).
    Data {
        /// The data path, `<source>.<primitive>.<name>` (dot-separated, starting with a source).
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        above: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        below: Option<f64>,
    },
    /// Where every rule holds (at least one).
    All(Vec<Rule>),
    /// Where any rule holds (at least one).
    Any(Vec<Rule>),
    /// Where the first rule holds and the second does not.
    Minus(Box<Rule>, Box<Rule>),
    /// Where the rule does not hold.
    Not(Box<Rule>),
    /// The points of a tissue or a selection, by its id; a rule may not refer to itself through
    /// `region`.
    Region(String),
}

/// A module applied to tissues. The module file (`module/1`) is read by the engines, not here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModuleUse {
    /// Path of the `module/1` file; relative paths resolve against the directory of the model
    /// file (`Model::load` stores the absolute path).
    #[serde(rename = "use")]
    pub use_: PathBuf,
    /// The tissues the module applies to, at least one.
    #[schemars(length(min = 1))]
    pub tissues: Vec<String>,
    /// Values overriding the module's parameters, by their names in the module.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, Quantity>,
}

/// A boundary condition on a tissue or a selection. Written as `on`, the condition's name with
/// its value, and for a field condition the field: `{"on": "A_root", "field": "ged",
/// "dirichlet": {"parameter": "ged_inflow"}}`, `{"on": "A_root", "pressure": {"value": 13,
/// "unit": "kPa"}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "BoundaryJson", into = "BoundaryJson")]
pub struct Boundary {
    /// Id of a tissue or a selection.
    pub on: String,
    pub condition: Condition,
}

/// The condition of a boundary.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    /// The value of a field.
    Dirichlet { field: String, value: Value },
    /// The flux of a field.
    Flux { field: String, value: Value },
    /// The pressure of the flow.
    Pressure { value: Value },
    /// The inflow of the flow.
    Inflow { value: Value },
}

/// A boundary as JSON writes it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(extend("oneOf" = [
    {"required": ["dirichlet", "field"],
     "not": {"anyOf": [{"required": ["flux"]}, {"required": ["pressure"]},
                       {"required": ["inflow"]}]}},
    {"required": ["flux", "field"],
     "not": {"anyOf": [{"required": ["dirichlet"]}, {"required": ["pressure"]},
                       {"required": ["inflow"]}]}},
    {"required": ["pressure"],
     "not": {"anyOf": [{"required": ["field"]}, {"required": ["dirichlet"]},
                       {"required": ["flux"]}, {"required": ["inflow"]}]}},
    {"required": ["inflow"],
     "not": {"anyOf": [{"required": ["field"]}, {"required": ["dirichlet"]},
                       {"required": ["flux"]}, {"required": ["pressure"]}]}},
]))]
struct BoundaryJson {
    /// Id of a tissue or a selection.
    on: String,
    /// The field of a `dirichlet` or a `flux` condition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    /// The value of the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dirichlet: Option<Value>,
    /// The flux of the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flux: Option<Value>,
    /// The pressure of the flow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pressure: Option<Value>,
    /// The inflow of the flow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inflow: Option<Value>,
}

impl TryFrom<BoundaryJson> for Boundary {
    type Error = String;

    fn try_from(b: BoundaryJson) -> Result<Boundary, String> {
        let on = b.on;
        let given = [
            ("dirichlet", b.dirichlet),
            ("flux", b.flux),
            ("pressure", b.pressure),
            ("inflow", b.inflow),
        ];
        let mut given = given.into_iter().filter_map(|(k, v)| v.map(|v| (k, v)));
        let (Some((name, value)), None) = (given.next(), given.next()) else {
            return Err(format!(
                "boundary on '{on}': give exactly one of dirichlet, flux, pressure, inflow"
            ));
        };
        let condition = match (name, b.field) {
            ("dirichlet", Some(field)) => Condition::Dirichlet { field, value },
            ("flux", Some(field)) => Condition::Flux { field, value },
            ("pressure", None) => Condition::Pressure { value },
            ("inflow", None) => Condition::Inflow { value },
            (_, None) => {
                return Err(format!(
                    "boundary on '{on}': {name} is a field condition, it needs a field"
                ));
            }
            (_, Some(field)) => {
                return Err(format!(
                    "boundary on '{on}': {name} is a condition of the flow, it takes no field \
                     ('{field}' given)"
                ));
            }
        };
        Ok(Boundary { on, condition })
    }
}

impl From<Boundary> for BoundaryJson {
    fn from(b: Boundary) -> BoundaryJson {
        let mut json = BoundaryJson {
            on: b.on,
            field: None,
            dirichlet: None,
            flux: None,
            pressure: None,
            inflow: None,
        };
        match b.condition {
            Condition::Dirichlet { field, value } => {
                json.field = Some(field);
                json.dirichlet = Some(value);
            }
            Condition::Flux { field, value } => {
                json.field = Some(field);
                json.flux = Some(value);
            }
            Condition::Pressure { value } => json.pressure = Some(value),
            Condition::Inflow { value } => json.inflow = Some(value),
        }
        json
    }
}

impl JsonSchema for Boundary {
    fn schema_name() -> Cow<'static, str> {
        "Boundary".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        BoundaryJson::json_schema(generator)
    }
}

/// The value of a boundary condition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum Value {
    /// A number with its unit.
    Quantity(Quantity),
    /// A parameter of the model, by its name.
    Parameter { parameter: String },
    /// Data of a source by its path: a scalar, or data on the selection's own elements (a
    /// terminal's own pressure).
    Data { data: String },
    /// A table over data of a source.
    Table { table: DataTable },
}

/// A piecewise linear function of data of a source: linear between the points, the end outputs
/// beyond them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DataTable {
    /// The data path the table reads.
    pub data: String,
    /// `[value, output]` points, at least 2, the values strictly increasing.
    #[schemars(length(min = 2))]
    pub points: Vec<[f64; 2]>,
}

/// A number with its unit; the importer and the engines convert it with the unit table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Quantity {
    /// The number, finite.
    pub value: f64,
    /// Its unit, not empty (`mM`, `mmHg`, `1/d`, ...).
    #[schemars(length(min = 1))]
    pub unit: String,
}

impl Model {
    /// Load and validate a model file; the paths of the sources and the modules are resolved to
    /// absolute paths.
    pub fn load(path: impl AsRef<Path>) -> Result<Model, ContractError> {
        let path = path.as_ref();
        Self::from_value(read_json(path)?, path)
    }

    /// Validate a parsed model; `origin` is the file it came from. Every refusal names the file,
    /// and the id or the entry it is about and where it was found.
    pub fn from_value(value: serde_json::Value, origin: &Path) -> Result<Model, ContractError> {
        Self::validate(value, origin).map_err(|e| match e {
            ContractError::Io { .. } | ContractError::Parse { .. } => e,
            other => ContractError::Parse {
                path: origin.to_path_buf(),
                message: other.to_string(),
            },
        })
    }

    fn validate(value: serde_json::Value, origin: &Path) -> Result<Model, ContractError> {
        check_version(&value, MODEL_VERSION)?;
        let parse_error = |message: String| ContractError::Parse {
            path: origin.to_path_buf(),
            message,
        };
        parse_entries::<Source>(&value, "sources").map_err(parse_error)?;
        parse_entries::<Region>(&value, "tissues").map_err(parse_error)?;
        parse_entries::<Region>(&value, "selections").map_err(parse_error)?;
        parse_entries::<ModuleUse>(&value, "modules").map_err(parse_error)?;
        parse_entries::<Boundary>(&value, "boundaries").map_err(parse_error)?;
        if let Some(domain) = value.get("domain") {
            serde_json::from_value::<Domain>(domain.clone())
                .map_err(|e| parse_error(format!("domain: {e}")))?;
        }
        let mut model: Model =
            serde_json::from_value(value).map_err(|e| parse_error(e.to_string()))?;
        model.check(&base_dir(origin))?;
        Ok(model)
    }

    fn check(&mut self, base: &Path) -> Result<(), ContractError> {
        if !(2..=3).contains(&self.dimension) {
            return Err(invalid(format!(
                "dimension must be 2 or 3, got {}",
                self.dimension
            )));
        }
        check_id(&self.id, "model id")?;
        let dim = usize::from(self.dimension);
        if let Some(slide) = &self.slide {
            if dim != 2 {
                return Err(invalid(format!(
                    "slide: a slide frame is 2D, this model has dimension {dim}"
                )));
            }
            slide.check()?;
        }

        let mut source_ids = HashSet::new();
        for source in &mut self.sources {
            check_id(&source.id, "source id")?;
            if !source_ids.insert(source.id.clone()) {
                return Err(invalid(format!("duplicate source id '{}'", source.id)));
            }
            source.check(dim)?;
            if let Some(path) = source.kind.path_mut() {
                *path = resolve(base, path);
            }
        }

        let mut region_ids = HashSet::new();
        for (what, regions) in [("tissue", &self.tissues), ("selection", &self.selections)] {
            for r in regions {
                check_id(&r.id, &format!("{what} id"))?;
                if !region_ids.insert(r.id.as_str()) {
                    return Err(invalid(format!(
                        "duplicate {what} id '{}': the ids of the tissues and the selections \
                         are one namespace",
                        r.id
                    )));
                }
            }
        }
        if self.tissues.is_empty() {
            return Err(invalid("tissues must not be empty".to_string()));
        }
        for name in self.parameters.keys() {
            check_id(name, "parameter")?;
        }

        let refs = Refs {
            dim,
            sources: self
                .sources
                .iter()
                .map(|s| (s.id.as_str(), &s.kind))
                .collect(),
            regions: region_ids,
        };
        match &self.domain {
            Domain::Box { bounds_um } => {
                check_box(&bounds_um[0], &bounds_um[1], dim, "domain: bounds_um")?;
            }
            Domain::Rule(rule) => refs.rule(rule, "domain", true)?,
        }
        let last = self.tissues.len() - 1;
        for (i, t) in self.tissues.iter().enumerate() {
            let place = format!("tissue '{}'", t.id);
            if i == last && t.rule == Rule::Rest {
                continue;
            }
            refs.rule(&t.rule, &place, false)?;
        }
        for s in &self.selections {
            refs.rule(&s.rule, &format!("selection '{}'", s.id), false)?;
        }
        self.check_cycles()?;

        let tissue_ids: HashSet<&str> = self.tissues.iter().map(|t| t.id.as_str()).collect();
        for (i, m) in self.modules.iter_mut().enumerate() {
            let place = format!("modules[{i}] ('{}')", m.use_.display());
            if m.use_.as_os_str().is_empty() {
                return Err(invalid(format!("modules[{i}]: use must not be empty")));
            }
            if m.tissues.is_empty() {
                return Err(invalid(format!("{place}: tissues must not be empty")));
            }
            for t in &m.tissues {
                if !tissue_ids.contains(t.as_str()) {
                    let what = if refs.regions.contains(t.as_str()) {
                        "is a selection, a module applies to tissues"
                    } else {
                        "is not a tissue"
                    };
                    return Err(invalid(format!("{place}: '{t}' {what}")));
                }
            }
            for (name, q) in &m.parameters {
                q.check(&format!("{place}: parameter '{name}'"))?;
            }
            m.use_ = resolve(base, &m.use_);
        }

        for (i, b) in self.boundaries.iter().enumerate() {
            let place = format!("boundaries[{i}] (on '{}')", b.on);
            if !refs.regions.contains(b.on.as_str()) {
                return Err(invalid(format!(
                    "{place}: '{}' is not a tissue or a selection",
                    b.on
                )));
            }
            let value = match &b.condition {
                Condition::Dirichlet { field, value } | Condition::Flux { field, value } => {
                    if field.is_empty() {
                        return Err(invalid(format!("{place}: field must not be empty")));
                    }
                    value
                }
                Condition::Pressure { value } | Condition::Inflow { value } => value,
            };
            refs.value(value, &self.parameters, &place)?;
        }

        for (name, q) in &self.parameters {
            q.check(&format!("parameter '{name}'"))?;
        }
        Ok(())
    }

    /// Refuse a tissue or selection that refers to itself through `region`, naming the cycle.
    fn check_cycles(&self) -> Result<(), ContractError> {
        let rules: Vec<(&str, &Rule)> = self
            .tissues
            .iter()
            .chain(&self.selections)
            .map(|r| (r.id.as_str(), &r.rule))
            .collect();
        let edges: HashMap<&str, Vec<&str>> = rules
            .iter()
            .map(|(id, rule)| {
                let mut out = Vec::new();
                region_refs(rule, &mut out);
                (*id, out)
            })
            .collect();
        // Depth-first; `path` holds the ids being visited, `done` those without a cycle.
        fn visit<'a>(
            id: &'a str,
            edges: &HashMap<&'a str, Vec<&'a str>>,
            path: &mut Vec<&'a str>,
            done: &mut HashSet<&'a str>,
        ) -> Result<(), ContractError> {
            if done.contains(id) {
                return Ok(());
            }
            if let Some(start) = path.iter().position(|p| *p == id) {
                let cycle: Vec<&str> = path[start..].iter().copied().chain([id]).collect();
                return Err(invalid(format!(
                    "the regions refer to themselves through region, a cycle: {}",
                    cycle.join(" -> ")
                )));
            }
            path.push(id);
            for next in edges.get(id).into_iter().flatten() {
                visit(next, edges, path, done)?;
            }
            path.pop();
            done.insert(id);
            Ok(())
        }
        let mut done = HashSet::new();
        for (id, _) in &rules {
            visit(id, &edges, &mut Vec::new(), &mut done)?;
        }
        Ok(())
    }
}

/// Parse each entry of the list `key` of the model on its own, so that a refusal names the entry
/// (`sources[1] ('hull'): unknown field ...`). A missing key or one that is not a list is left
/// to the parse of the whole model.
fn parse_entries<T: DeserializeOwned>(model: &serde_json::Value, key: &str) -> Result<(), String> {
    let Some(entries) = model.get(key).and_then(|v| v.as_array()) else {
        return Ok(());
    };
    for (i, entry) in entries.iter().enumerate() {
        if let Err(e) = serde_json::from_value::<T>(entry.clone()) {
            let name = ["id", "use", "on"]
                .iter()
                .find_map(|k| entry.get(k).and_then(|v| v.as_str()))
                .map(|n| format!(" ('{n}')"))
                .unwrap_or_default();
            return Err(format!("{key}[{i}]{name}: {e}"));
        }
    }
    Ok(())
}

impl Source {
    /// Check the units, the transform and the kind's own keys against the model's dimension.
    fn check(&mut self, dim: usize) -> Result<(), ContractError> {
        let id = &self.id;
        let kind = self.kind.name();
        let units = &mut self.units;
        if matches!(
            self.kind,
            SourceKind::Shape { .. } | SourceKind::Lobules { .. }
        ) {
            if !(units.length.is_empty() || units.length == "um") || units.um_per_px.is_some() {
                return Err(invalid(format!(
                    "source '{id}': a {kind} source gives its lengths in um (its keys end in \
                     _um), units.length must be um or left out"
                )));
            }
            units.length = "um".to_string();
        } else if units.length.is_empty() {
            return Err(invalid(format!(
                "source '{id}': units.length is required (m, mm, um, nm, or px with um_per_px)"
            )));
        }
        match (units.length.as_str(), units.um_per_px) {
            ("px", None) => {
                return Err(invalid(format!(
                    "source '{id}': units.length px needs units.um_per_px, the size of a pixel \
                     in um"
                )));
            }
            ("px", Some(v)) if !(v.is_finite() && v > 0.0) => {
                return Err(invalid(format!(
                    "source '{id}': units.um_per_px must be > 0 and finite, got {v}"
                )));
            }
            (length, Some(_)) if length != "px" => {
                return Err(invalid(format!(
                    "source '{id}': units.um_per_px is for units.length px, not {length}"
                )));
            }
            _ => {}
        }
        if let Some(transform) = &self.transform {
            check_transform(transform, dim).map_err(|e| invalid(format!("source '{id}': {e}")))?;
        }
        if self.kind.path().is_some_and(|p| p.as_os_str().is_empty()) {
            return Err(invalid(format!("source '{id}': path must not be empty")));
        }
        match &self.kind {
            SourceKind::Vessels { .. } if dim != 3 => {
                return Err(invalid(format!(
                    "source '{id}': vessels are 3D, this model has dimension {dim}"
                )));
            }
            SourceKind::Polygons { .. } if dim != 2 => {
                return Err(invalid(format!(
                    "source '{id}': polygons are 2D, this model has dimension {dim}"
                )));
            }
            SourceKind::Raster {
                origin_um,
                no_value,
                value_unit,
                ..
            } => {
                if value_unit.is_empty() {
                    return Err(invalid(format!(
                        "source '{id}': value_unit must not be empty (use 1 for a dimensionless \
                         map)"
                    )));
                }
                check_point(origin_um, dim, "origin_um")
                    .map_err(|e| invalid(format!("source '{id}': {e}")))?;
                if no_value.is_some_and(|v| !v.is_finite()) {
                    return Err(invalid(format!("source '{id}': no_value must be finite")));
                }
            }
            SourceKind::Shape { shape } => {
                check_shape(shape, dim).map_err(|e| invalid(format!("source '{id}': {e}")))?;
            }
            SourceKind::Lobules { spec } => {
                if spec.axial.is_some() && dim == 2 {
                    return Err(invalid(format!(
                        "source '{id}': spec.axial is for models of dimension 3, this model has \
                         dimension 2"
                    )));
                }
                if spec.mesher == Some(MesherKind::Mmg) && dim == 2 {
                    return Err(invalid(format!(
                        "source '{id}': spec.mesher \"mmg\" is for models of dimension 3, a 2D \
                         model is meshed by voxstrata's own mesher"
                    )));
                }
                spec.validate(&[])
                    .map_err(|e| invalid(format!("source '{id}': spec: {e}")))?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// What the rules of a model may refer to.
struct Refs<'a> {
    dim: usize,
    sources: HashMap<&'a str, &'a SourceKind>,
    regions: HashSet<&'a str>,
}

impl Refs<'_> {
    /// Check a rule found at `place` (`tissue 'x'`, `selection 'y'`, `domain`); `rest` is refused
    /// (the caller skips the whole rule of the last tissue), and in the domain so is `region`.
    fn rule(&self, rule: &Rule, place: &str, in_domain: bool) -> Result<(), ContractError> {
        let fail = |message: String| Err(invalid(format!("{place}: {message}")));
        match rule {
            Rule::Rest => {
                return fail("\"rest\" may only be the whole rule of the last tissue".to_string());
            }
            Rule::Label(label) => match label.split_once('.') {
                Some((source, tag)) if !source.is_empty() && !tag.is_empty() => {
                    self.source(source, "label", place)?;
                }
                _ => return fail(format!("label '{label}' must be <source>.<tag>")),
            },
            Rule::Inside(source) => {
                let kind = self.source(source, "inside", place)?;
                if matches!(kind, SourceKind::Vessels { .. } | SourceKind::Raster { .. }) {
                    return fail(format!(
                        "inside '{source}': a {} source has no inside (inside takes a surface, \
                         a mesh, polygons, a shape or lobules)",
                        kind.name()
                    ));
                }
            }
            Rule::Box { min_um, max_um } => {
                check_box(min_um, max_um, self.dim, &format!("{place}: box"))?;
            }
            Rule::Lumen {
                source,
                trees,
                radius_cutoff_um,
            } => {
                self.vessels(source, trees, "lumen", place)?;
                positive(*radius_cutoff_um, "lumen.radius_cutoff_um", place)?;
            }
            Rule::Near {
                source,
                trees,
                within_um,
            } => {
                if trees.is_empty() {
                    self.source(source, "near", place)?;
                } else {
                    self.vessels(source, trees, "near with trees", place)?;
                }
                positive(Some(*within_um), "near.within_um", place)?;
            }
            Rule::Roots { source, trees } => self.vessels(source, trees, "roots", place)?,
            Rule::Terminals {
                source,
                trees,
                bead_um,
            } => {
                self.vessels(source, trees, "terminals", place)?;
                positive(*bead_um, "terminals.bead_um", place)?;
            }
            Rule::Data { path, above, below } => {
                self.data_path(path, place)?;
                if above.is_none() && below.is_none() {
                    return fail(format!("data '{path}' needs above, below or both"));
                }
                if above.is_some_and(|v| !v.is_finite()) || below.is_some_and(|v| !v.is_finite()) {
                    return fail(format!("data '{path}': above and below must be finite"));
                }
                if let (Some(a), Some(b)) = (above, below)
                    && a >= b
                {
                    return fail(format!(
                        "data '{path}': above ({a}) must be < below ({b}) for the values between"
                    ));
                }
            }
            Rule::All(rules) | Rule::Any(rules) => {
                if rules.is_empty() {
                    return fail("all and any take at least one rule".to_string());
                }
                for r in rules {
                    self.rule(r, place, in_domain)?;
                }
            }
            Rule::Minus(a, b) => {
                self.rule(a, place, in_domain)?;
                self.rule(b, place, in_domain)?;
            }
            Rule::Not(r) => self.rule(r, place, in_domain)?,
            Rule::Region(id) if in_domain => {
                return fail(format!(
                    "region '{id}': the domain cannot refer to a tissue or a selection, they \
                     are parts of it"
                ));
            }
            Rule::Region(id) => {
                if !self.regions.contains(id.as_str()) {
                    return fail(format!("region '{id}' is not a tissue or a selection"));
                }
            }
        }
        Ok(())
    }

    /// The kind of the source `id`, which `what` at `place` refers to.
    fn source(&self, id: &str, what: &str, place: &str) -> Result<&SourceKind, ContractError> {
        self.sources.get(id).copied().ok_or_else(|| {
            invalid(format!(
                "{place}: {what} refers to '{id}', which is not a source"
            ))
        })
    }

    /// Check that `id` is a vessels source and its trees are not empty names.
    fn vessels(
        &self,
        id: &str,
        trees: &[String],
        what: &str,
        place: &str,
    ) -> Result<(), ContractError> {
        let kind = self.source(id, what, place)?;
        if !matches!(kind, SourceKind::Vessels { .. }) {
            return Err(invalid(format!(
                "{place}: {what} needs a vessels source, '{id}' is a {} source",
                kind.name()
            )));
        }
        if trees.iter().any(|t| t.is_empty()) {
            return Err(invalid(format!(
                "{place}: {what}: a tree id must not be empty"
            )));
        }
        Ok(())
    }

    /// Check a data path: dot-separated names, at least two, the first a source.
    fn data_path(&self, path: &str, place: &str) -> Result<(), ContractError> {
        let segments: Vec<&str> = path.split('.').collect();
        if segments.len() < 2 || segments.iter().any(|s| s.is_empty()) {
            return Err(invalid(format!(
                "{place}: data path '{path}' must be <source>.<name>[.<name>...]"
            )));
        }
        self.source(segments[0], &format!("data path '{path}'"), place)?;
        Ok(())
    }

    /// Check the value of a boundary condition.
    fn value(
        &self,
        value: &Value,
        parameters: &BTreeMap<String, Quantity>,
        place: &str,
    ) -> Result<(), ContractError> {
        match value {
            Value::Quantity(q) => q.check(place),
            Value::Parameter { parameter } => {
                if parameters.contains_key(parameter) {
                    Ok(())
                } else {
                    Err(invalid(format!(
                        "{place}: '{parameter}' is not a key of parameters"
                    )))
                }
            }
            Value::Data { data } => self.data_path(data, place),
            Value::Table { table } => {
                self.data_path(&table.data, place)?;
                let points = &table.points;
                if points.len() < 2 || points.iter().flatten().any(|v| !v.is_finite()) {
                    return Err(invalid(format!(
                        "{place}: table: points must be at least 2, finite"
                    )));
                }
                if points.windows(2).any(|w| w[0][0] >= w[1][0]) {
                    return Err(invalid(format!(
                        "{place}: table: the values of the points must increase strictly"
                    )));
                }
                Ok(())
            }
        }
    }
}

impl Quantity {
    fn check(&self, place: &str) -> Result<(), ContractError> {
        if !self.value.is_finite() {
            return Err(invalid(format!(
                "{place}: value must be finite, got {}",
                self.value
            )));
        }
        if self.unit.is_empty() {
            return Err(invalid(format!("{place}: unit must not be empty")));
        }
        Ok(())
    }
}

/// The ids a rule refers to through `region`.
fn region_refs<'a>(rule: &'a Rule, out: &mut Vec<&'a str>) {
    match rule {
        Rule::Region(id) => out.push(id),
        Rule::All(rules) | Rule::Any(rules) => rules.iter().for_each(|r| region_refs(r, out)),
        Rule::Minus(a, b) => {
            region_refs(a, out);
            region_refs(b, out);
        }
        Rule::Not(r) => region_refs(r, out),
        _ => {}
    }
}

fn invalid(message: String) -> ContractError {
    ContractError::Invalid(message)
}

fn check_id(id: &str, what: &str) -> Result<(), ContractError> {
    if crate::valid_id(id) {
        Ok(())
    } else {
        Err(invalid(format!("{what} '{id}' must match {ID_PATTERN}")))
    }
}

fn positive(v: Option<f64>, key: &str, place: &str) -> Result<(), ContractError> {
    match v {
        Some(v) if !(v.is_finite() && v > 0.0) => Err(invalid(format!(
            "{place}: {key} must be > 0 and finite, got {v}"
        ))),
        _ => Ok(()),
    }
}

/// A point of the model: one finite value per axis.
fn check_point(p: &[f64], dim: usize, key: &str) -> Result<(), String> {
    if p.len() != dim {
        return Err(format!(
            "{key} must have {dim} values (the dimension of the model), got {}",
            p.len()
        ));
    }
    if p.iter().any(|v| !v.is_finite()) {
        return Err(format!("{key} must be finite"));
    }
    Ok(())
}

/// A box: two points, the first below the second on every axis.
fn check_box(min: &[f64], max: &[f64], dim: usize, place: &str) -> Result<(), ContractError> {
    let check = || {
        check_point(min, dim, "min")?;
        check_point(max, dim, "max")?;
        if min.iter().zip(max).any(|(a, b)| a >= b) {
            return Err(format!(
                "min {min:?} must be below max {max:?} on every axis"
            ));
        }
        Ok(())
    };
    check().map_err(|e: String| invalid(format!("{place}: {e}")))
}

fn check_rotation(r: &Rotation, dim: usize, key: &str) -> Result<(), String> {
    let angles: &[f64] = match (r, dim) {
        (Rotation::Angle(a), 2) => std::slice::from_ref(a),
        (Rotation::Axes(axes), 3) if axes.len() == 3 => axes,
        (_, 2) => return Err(format!("{key} must be one angle in a model of dimension 2")),
        _ => {
            return Err(format!(
                "{key} must be three angles [rx, ry, rz] in a model of dimension 3"
            ));
        }
    };
    if angles.iter().any(|a| !a.is_finite()) {
        return Err(format!("{key} must be finite"));
    }
    Ok(())
}

fn check_transform(t: &TransformSpec, dim: usize) -> Result<(), String> {
    match t {
        TransformSpec::Trs {
            scale,
            rotate_deg,
            translate_um,
        } => {
            if !(scale.is_finite() && *scale > 0.0) {
                return Err(format!(
                    "transform.scale must be > 0 and finite, got {scale}"
                ));
            }
            if let Some(r) = rotate_deg {
                check_rotation(r, dim, "transform.rotate_deg")?;
            }
            if let Some(t) = translate_um {
                check_point(t, dim, "transform.translate_um")?;
            }
        }
        TransformSpec::Matrix { matrix } => {
            let n = dim + 1;
            if matrix.len() != n || matrix.iter().any(|row| row.len() != n) {
                return Err(format!(
                    "transform.matrix must be {n} x {n} in a model of dimension {dim}"
                ));
            }
            if matrix.iter().flatten().any(|v| !v.is_finite()) {
                return Err("transform.matrix must be finite".to_string());
            }
            let last = &matrix[dim];
            if last[..dim].iter().any(|v| *v != 0.0) || last[dim] != 1.0 {
                return Err(format!(
                    "transform.matrix must be affine, its last row [0, .., 0, 1], got {last:?}"
                ));
            }
        }
    }
    Ok(())
}

fn check_shape(shape: &Shape, dim: usize) -> Result<(), String> {
    let radius = |key: &str, r: f64| {
        if r.is_finite() && r > 0.0 {
            Ok(())
        } else {
            Err(format!("{key} must be > 0 and finite, got {r}"))
        }
    };
    match shape {
        Shape::Box { min_um, max_um } => {
            check_point(min_um, dim, "shape.box.min_um")?;
            check_point(max_um, dim, "shape.box.max_um")?;
            if min_um.iter().zip(max_um).any(|(a, b)| a >= b) {
                return Err(format!(
                    "shape.box.min_um {min_um:?} must be below max_um {max_um:?} on every axis"
                ));
            }
        }
        Shape::Sphere {
            centre_um,
            radius_um,
        } => {
            check_point(centre_um, dim, "shape.sphere.centre_um")?;
            radius("shape.sphere.radius_um", *radius_um)?;
        }
        Shape::Ellipsoid {
            centre_um,
            semiaxes_um,
            rotate_deg,
        } => {
            check_point(centre_um, dim, "shape.ellipsoid.centre_um")?;
            check_point(semiaxes_um, dim, "shape.ellipsoid.semiaxes_um")?;
            for &s in semiaxes_um {
                radius("shape.ellipsoid.semiaxes_um", s)?;
            }
            if let Some(r) = rotate_deg {
                check_rotation(r, dim, "shape.ellipsoid.rotate_deg")?;
            }
        }
        Shape::Cylinder {
            a_um,
            b_um,
            radius_um,
        } => {
            check_point(a_um, dim, "shape.cylinder.a_um")?;
            check_point(b_um, dim, "shape.cylinder.b_um")?;
            if a_um == b_um {
                return Err("shape.cylinder: a_um and b_um must differ".to_string());
            }
            radius("shape.cylinder.radius_um", *radius_um)?;
        }
        Shape::Capsule {
            a_um,
            b_um,
            radius_um,
        } => {
            check_point(a_um, dim, "shape.capsule.a_um")?;
            check_point(b_um, dim, "shape.capsule.b_um")?;
            radius("shape.capsule.radius_um", *radius_um)?;
        }
    }
    Ok(())
}

pub fn schema_model() -> serde_json::Value {
    serde_json::to_value(schemars::schema_for!(Model)).expect("schema is JSON")
}
