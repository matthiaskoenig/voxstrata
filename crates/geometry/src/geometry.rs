use std::collections::BTreeMap;

use contracts::model::Quantity;
use contracts::{AreaPolygon, EdgeChain, GeometryProvenance, GeometrySource, Slide};

/// The geometry of a model as the importers fill it and the store holds it: the vessel graphs,
/// point sets, polygon sets, rasters and parameters of its sources, every length in um in the
/// frame of the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    /// Spatial dimension of the model (2 or 3).
    pub dimension: u8,
    /// Lower and upper corners in um of the box holding every source, as the importer computed
    /// them (z 0 in 2D).
    pub bounds_um: [[f64; 3]; 2],
    /// The sources as they were imported, in the order of the model.
    pub sources: Vec<GeometrySource>,
    /// The vessel graphs by id, `<source>.<tree>` for a tree of a vessels source.
    pub graphs: BTreeMap<String, Graph>,
    /// The point sets by id, `<source>.terminals` for the terminals of a vessels source.
    pub points: BTreeMap<String, PointSet>,
    /// The polygon sets by id, the id of their source.
    pub polygons: BTreeMap<String, PolygonSet>,
    /// The rasters by id, the id of their source.
    pub rasters: BTreeMap<String, Raster>,
    /// The parameters of the sources that are parameters, by the id of their source.
    pub params: BTreeMap<String, Params>,
    /// The slide the frame of the model is the pixel frame of (the model's `slide`), for a 2D
    /// model of a slide.
    pub slide: Option<Slide>,
    /// The build of voxstrata that imported the geometry.
    pub provenance: GeometryProvenance,
}

/// A vessel graph: nodes with positions, edges between them with a lumen radius, and data on
/// either.
#[derive(Debug, Clone, PartialEq)]
pub struct Graph {
    /// Id of the source the graph was imported from.
    pub source: String,
    /// The tree of the source this graph is (`A`, `V`), if the source has trees.
    pub tree: Option<String>,
    /// Whether the tree carries the inflow (an arterial tree) or the outflow, if known.
    pub inflow: Option<bool>,
    /// Index of the root node, if the graph has one.
    pub root: Option<u32>,
    /// Positions of the nodes in um.
    pub nodes: Vec<[f64; 3]>,
    /// The edges as the indices of their two nodes.
    pub edges: Vec<[u32; 2]>,
    /// Lumen radius in um of every edge.
    pub radius_um: Vec<f64>,
    /// Data per node by name.
    pub node_data: BTreeMap<String, Data>,
    /// Data per edge by name.
    pub edge_data: BTreeMap<String, Data>,
}

/// Points with a label each, and data on them.
#[derive(Debug, Clone, PartialEq)]
pub struct PointSet {
    /// Id of the source the points were imported from.
    pub source: String,
    /// Positions of the points in um.
    pub points: Vec<[f64; 3]>,
    /// The label of every point.
    pub labels: Vec<String>,
    /// Data per point by name.
    pub data: BTreeMap<String, Data>,
}

/// The tagged areas and edges of a `polygons` source, in the order and orientation of its file.
/// A MultiPolygon of the file is one area per polygon, a MultiLineString one chain per line, with
/// the tag and value of the feature.
#[derive(Debug, Clone, PartialEq)]
pub struct PolygonSet {
    /// Id of the source the polygons were imported from.
    pub source: String,
    /// The areas: an outer ring and its holes each, every vertex `[x, y]` in um.
    pub areas: Vec<AreaPolygon>,
    /// The edge chains, every point `[x, y]` in um.
    pub edges: Vec<EdgeChain>,
    /// The `meta` of the file verbatim (the exporter's provenance and checks), if it has one.
    pub meta: Option<serde_json::Value>,
}

/// A 2D raster of a `raster` source on a grid of the frame's axes: one value per pixel, rows
/// along y and columns along x.
#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    /// Id of the source the raster was imported from.
    pub source: String,
    /// The number of rows and of columns.
    pub shape: [usize; 2],
    /// Position `[x, y]` in um of the centre of pixel (row 0, col 0).
    pub origin_um: [f64; 2],
    /// Size `[dx, dy]` in um of a pixel along x (the columns) and y (the rows).
    pub spacing_um: [f64; 2],
    /// Unit of the values: the reference unit of their dimension, which the importer converted
    /// them to.
    pub unit: String,
    /// The values, row after row; NaN where the source has no value.
    pub values: Vec<f64>,
    /// The attributes of the source's array verbatim (the exporter's provenance).
    pub attributes: serde_json::Map<String, serde_json::Value>,
}

/// One scalar per element (node, edge or point) with its unit; NaN where the source has no
/// value.
#[derive(Debug, Clone, PartialEq)]
pub struct Data {
    /// Unit of the values: the reference unit of their dimension, which the importer converted
    /// them to.
    pub unit: String,
    /// The values, one per element.
    pub values: Vec<f64>,
}

/// The parameters of a source that is given by parameters (a shape's size, a lobule's radius).
#[derive(Debug, Clone, PartialEq)]
pub struct Params {
    /// Id of the source the parameters belong to.
    pub source: String,
    /// The values by their names.
    pub values: BTreeMap<String, Quantity>,
}
