use std::collections::BTreeMap;

use contracts::model::Quantity;
use contracts::{GeometryProvenance, GeometrySource};

/// The geometry of a model as the importers fill it and the store holds it: the vessel graphs,
/// point sets and parameters of its sources, every length in um in the frame of the model.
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
    /// The parameters of the sources that are parameters, by the id of their source.
    pub params: BTreeMap<String, Params>,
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
