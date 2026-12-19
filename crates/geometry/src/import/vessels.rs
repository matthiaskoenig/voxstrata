//! The importer of a vessels source: a vessel set of the Julia tree generator into graphs, a
//! point set and parameters in um, in the frame of the model.
//!
//! Every tree file present (`A`, `P`, `V`, `B`) becomes the graph `<source>.<tree>`: its nodes,
//! the segments the raw reader keeps ([`read_tree`]) as edges, the lumen radius of each, and
//! every other column of numbers as data on the nodes (`nodes_*`) or on the edges, converted to
//! its reference unit and named by its base name (`nodes_pressures_mmHg` is the node data
//! `pressures` in Pa, `flows_scaled_L_per_min` the edge data `flows_scaled` in um^3/s). The
//! terminals of `T.arrow` become the point set `<source>.terminals` with the data `pressure`,
//! `flow` (from `flow_value_*`), `flow_scaled` (from `flows_scaled_L_per_min_*`) and
//! `pressure_flow`, each where the set states it ([`RawTerminal`]), and the build record's
//! `liver_parameters`, per-tree `scaling` and hull corners the parameters `<source>`, in their
//! reference units under their keys without the unit suffixes ([`BuildInfo::params`]).
//!
//! The positions and radii are converted with the expressions of `vessels::Vessels::new`
//! (`x * 1000.0` for a position in mm, [`RawSegment::radius_um`] for a radius), so the capsules
//! the engines build from the store are the ones they build from the files, bit for bit.
//!
//! [`BuildInfo::params`]: crate::import::vessel_set::BuildInfo::params
//! [`RawTerminal`]: crate::import::vessel_files::RawTerminal

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use ::arrow::array::RecordBatch;
use contracts::GeometrySource;
use contracts::model::{Source, SourceKind};

use crate::arrow::{is_numeric, numbers, read_batches, require};
use crate::import::vessel_files::{
    Columns, RawSegment, RawTerminal, TreeId, TreeRead, mismatch, radius_um, read_terminals,
    read_tree,
};
use crate::import::vessel_set::VesselSet;
use crate::units::{Unit, unit_from_column};
use crate::{Data, Geometry, GeometryError, Graph, Params, PointSet, Transform};

/// The columns of a tree file that are not data: ids, strings and lists, and the columns the
/// graph itself is built from. The edge lists (`*_edges`) are not data either.
const NOT_DATA: &[&str] = &[
    "vascular_tree_id",
    "is_inflow",
    "nodes_ids",
    "nodes_coordinates",
    "start_edge",
    "species_ids",
    "flow_ids",
    "volume_ids",
    "predecessors",
    "successors",
];

/// The columns of numbers whose name states no unit, with the unit they are read with: the
/// dimensionless `ODE_groups`, and the names of the older sets for what the sets regenerated in
/// 2026 call `volumes_L` and `flows_L_per_min` (the raw reader reads `volumes` in place of
/// `volumes_L`, and `T.arrow`'s `flow_value_<k>` in litres per minute). Any other column of
/// numbers without a unit suffix is refused.
const WITHOUT_SUFFIX: &[(&str, &str)] =
    &[("ODE_groups", "1"), ("volumes", "L"), ("flows", "L/min")];

/// The prefix of the columns that hold one value per node.
const NODE_PREFIX: &str = "nodes_";

/// Imports the vessels source `source`, whose set `set` is, into `into`: the graph of every tree,
/// the terminals and the parameters, and the record of the source with the files it read.
///
/// The files are checked against the build record before any is read. The positions are
/// converted from the source's length unit to um and then transformed; a source without a
/// transform keeps the exact values of the conversion. A transform that is not a similarity (a
/// shear, a non-uniform scale) is refused, as a radius has no meaning under it; a similarity
/// scales the radii, and the lengths and volumes of the data, with its scale.
///
/// The radius is the one of the column set the source chooses (`columns`), scaled by default;
/// a set without the scaled columns is read with the generator's, and the record states the set
/// read. Every column of numbers is data, both sets included.
pub fn import(source: &Source, set: &VesselSet, into: &mut Geometry) -> Result<(), GeometryError> {
    let id = &source.id;
    let invalid = |message: String| GeometryError::Source {
        id: id.clone(),
        message,
    };
    let SourceKind::Vessels { columns, .. } = &source.kind else {
        return Err(invalid(format!(
            "kind {} is not a vessel set",
            source.kind.name()
        )));
    };
    if into.dimension != 3 {
        return Err(invalid(format!(
            "a vessel set is 3D, the model is {}D",
            into.dimension
        )));
    }
    let length = &source.units.length;
    if length.is_empty() {
        return Err(invalid(
            "a vessel set states the length unit of its coordinates (units.length)".to_string(),
        ));
    }
    let unit = Unit::parse(length).map_err(|e| invalid(e.to_string()))?;
    if unit.reference_name() != "um" {
        return Err(invalid(format!("units.length '{length}' is not a length")));
    }
    let transform = (source.transform.as_ref())
        .map(|t| Transform::from_spec(t, into.dimension))
        .transpose()
        .map_err(|e| invalid(e.to_string()))?;
    let scale = match &transform {
        None => None,
        Some(t) => Some(t.uniform_scale().ok_or_else(|| {
            invalid(
                "the transform is not a similarity (it shears or scales unevenly), and a vessel \
                 radius has no meaning under it"
                    .to_string(),
            )
        })?),
    };
    let frame = Frame {
        unit,
        in_mm: length == "mm",
        transform,
        scale,
    };

    let files = set.verify()?;

    let mut graphs = Vec::with_capacity(TreeId::ALL.len());
    let mut pressures = HashMap::with_capacity(TreeId::ALL.len());
    let mut leaf_flows = HashMap::with_capacity(TreeId::ALL.len());
    let mut read_with: Option<(Columns, PathBuf)> = None;
    for tree in TreeId::ALL {
        let path = set.arrow_dir.join(format!("{}.arrow", tree.letter()));
        if tree == TreeId::B && !path.is_file() {
            continue;
        }
        let batches = read_batches(&path)?;
        let read = read_tree(tree, &path, &batches, *columns)?;
        match &read_with {
            None => read_with = Some((read.columns, path.clone())),
            Some((first, first_path)) if *first != read.columns => {
                return Err(invalid(format!(
                    "'{}' is read with the {} columns and '{}' with the {}: the trees of a set \
                     are read with one column set",
                    first_path.display(),
                    first.name(),
                    path.display(),
                    read.columns.name()
                )));
            }
            Some(_) => {}
        }
        let graph = graph(id, &frame, &path, &batches, &read)?;
        graphs.push((format!("{id}.{}", tree.letter()), graph));
        pressures.insert(tree, read.pressures);
        leaf_flows.insert(tree, read.leaf_flows);
    }
    let read_with = read_with.map_or(Columns::Generator, |(columns, _)| columns);

    let path = set.arrow_dir.join("T.arrow");
    let batches = read_batches(&path)?;
    let raw = read_terminals(&path, &batches, &pressures, &leaf_flows)?;
    let terminal_data = |name: &str, unit: &str, value: fn(&RawTerminal) -> Option<f64>| {
        terminal_datum(&raw, name, unit, value)
    };
    let terminals = PointSet {
        source: id.clone(),
        points: raw.iter().map(|t| frame.place(t.at)).collect(),
        labels: raw.iter().map(|t| t.tree.letter().to_string()).collect(),
        data: [
            terminal_data("pressure", "Pa", |t| t.pressure_pa),
            terminal_data("flow", "um^3/s", |t| t.flow_um3_per_s),
            terminal_data("flow_scaled", "um^3/s", |t| t.flow_scaled_um3_per_s),
            terminal_data("pressure_flow", "um^3/s", |t| t.pressure_flow_um3_per_s),
        ]
        .into_iter()
        .flatten()
        .collect(),
    };

    let params = set.build_info.as_ref().map(|(_, info)| Params {
        source: id.clone(),
        values: info.params.clone(),
    });

    // Nothing is written into the geometry before every part of the source is read.
    let points_id = format!("{id}.terminals");
    let taken = into.sources.iter().any(|s| &s.id == id)
        || into.params.contains_key(id)
        || into.points.contains_key(&points_id)
        || graphs.iter().any(|(g, _)| into.graphs.contains_key(g));
    if taken {
        return Err(invalid(
            "the geometry holds a source, graph, point set or parameters of this id already"
                .to_string(),
        ));
    }
    into.graphs.extend(graphs);
    into.points.insert(points_id, terminals);
    if let Some(params) = params {
        into.params.insert(id.clone(), params);
    }
    into.sources.push(GeometrySource {
        id: id.clone(),
        kind: "vessels".to_string(),
        files,
        length_unit: length.clone(),
        transform: frame.transform.map(|t| t.to_matrix()),
        columns: Some(read_with),
    });
    Ok(())
}

/// How a source's positions and lengths reach the model frame.
struct Frame {
    /// The length unit of the source.
    unit: Unit,
    /// Whether that unit is mm, the unit of the vessel files, whose conversion is the one of
    /// `vessels::Vessels::new`.
    in_mm: bool,
    /// The transform of the source, if it has one.
    transform: Option<Transform>,
    /// Its uniform scale.
    scale: Option<f64>,
}

impl Frame {
    /// A position of the source in um in the model frame.
    fn place(&self, p: [f64; 3]) -> [f64; 3] {
        let p = p.map(|x| self.unit.to_reference(x));
        match &self.transform {
            Some(t) => t.apply(p),
            None => p,
        }
    }

    /// The lumen radius of a segment in um in the model frame. A radius column is in mm, as its
    /// name says; a radius derived from the volume takes the length in mm.
    fn radius(&self, segment: &RawSegment) -> f64 {
        let r = if self.in_mm {
            segment.radius_um()
        } else {
            match segment.radius_mm {
                Some(r) => r * 1000.0,
                None => radius_um(
                    segment.volume_l,
                    self.unit.to_reference(segment.length_mm()) / 1000.0,
                ),
            }
        };
        self.scale.map_or(r, |s| r * s)
    }

    /// A value of data in its reference unit, scaled with the transform where it is a length or
    /// a volume.
    fn data(&self, unit: Unit, x: f64) -> f64 {
        let x = unit.to_reference(x);
        match (self.scale, unit.reference_name()) {
            (Some(s), "um") => x * s,
            (Some(s), "um^3") => x * (s * s * s),
            _ => x,
        }
    }
}

/// The graph of one tree file.
fn graph(
    source: &str,
    frame: &Frame,
    path: &Path,
    batches: &[RecordBatch],
    read: &TreeRead,
) -> Result<Graph, GeometryError> {
    let index = |i: usize| {
        u32::try_from(i).map_err(|_| {
            GeometryError::Input(format!(
                "'{}': {} nodes, more than a graph indexes",
                path.display(),
                read.nodes.len()
            ))
        })
    };
    let (node_data, edge_data) = data(frame, path, batches, read)?;
    Ok(Graph {
        source: source.to_string(),
        tree: Some(read.tree.id.letter().to_string()),
        inflow: Some(read.tree.is_inflow),
        root: read.root.map(index).transpose()?,
        nodes: read.nodes.iter().map(|&p| frame.place(p)).collect(),
        edges: (read.kept.iter())
            .map(|k| Ok([index(k.nodes[0])?, index(k.nodes[1])?]))
            .collect::<Result<_, GeometryError>>()?,
        radius_um: (read.tree.segments.iter())
            .map(|s| frame.radius(s))
            .collect(),
        node_data,
        edge_data,
    })
}

type DataByName = BTreeMap<String, Data>;

/// The node data and the edge data of one tree file: every column of numbers but the ones the
/// graph is built from, the node columns (`nodes_*`) for every node and the edge columns for the
/// segments the reader keeps, in its order.
fn data(
    frame: &Frame,
    path: &Path,
    batches: &[RecordBatch],
    read: &TreeRead,
) -> Result<(DataByName, DataByName), GeometryError> {
    let mut node_data = DataByName::new();
    let mut edge_data = DataByName::new();
    // Which column each name came from, so two columns of one name are refused by both names.
    let mut from: HashMap<(bool, String), String> = HashMap::new();
    let schema = batches[0].schema();
    for field in schema.fields() {
        let name = field.name().as_str();
        if NOT_DATA.contains(&name) || name.ends_with("_edges") || !is_numeric(field.data_type()) {
            continue;
        }
        let (base, unit) = match WITHOUT_SUFFIX.iter().find(|(n, _)| *n == name) {
            Some(&(base, unit)) => (base, Unit::parse(unit)?),
            None => unit_from_column(name).ok_or_else(|| {
                GeometryError::Input(format!(
                    "'{}': column '{name}' states no unit (no unit suffix such as _mm or _L) and \
                     is not one of the columns without a unit ({})",
                    path.display(),
                    WITHOUT_SUFFIX
                        .iter()
                        .map(|(n, _)| *n)
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })?,
        };
        let values = numbers(&require(batches, name, path)?, name, path)?;
        let (on_nodes, base) = match base.strip_prefix(NODE_PREFIX) {
            Some(base) => (true, base),
            None => (false, base),
        };
        let values: Vec<f64> = if on_nodes {
            if values.len() < read.nodes.len() {
                return Err(mismatch(path, name, values.len(), read.nodes.len()).into());
            }
            values[..read.nodes.len()]
                .iter()
                .map(|&x| frame.data(unit, x))
                .collect()
        } else {
            if values.len() < read.all_edges {
                return Err(mismatch(path, name, values.len(), read.all_edges).into());
            }
            (read.kept.iter())
                .map(|k| frame.data(unit, values[k.row]))
                .collect()
        };
        if let Some(other) = from.insert((on_nodes, base.to_string()), name.to_string()) {
            return Err(GeometryError::Input(format!(
                "'{}': columns '{other}' and '{name}' are both the {} data '{base}'",
                path.display(),
                if on_nodes { "node" } else { "edge" }
            )));
        }
        let data = Data {
            unit: unit.reference_name().to_string(),
            values,
        };
        if on_nodes {
            node_data.insert(base.to_string(), data);
        } else {
            edge_data.insert(base.to_string(), data);
        }
    }
    Ok((node_data, edge_data))
}

/// The datum `name` in `unit` of the terminals `raw`: `value` of each, NaN where a terminal has
/// none (a biliary terminal's flow). `None` where no terminal has a finite value: a datum the set
/// states for no terminal, or as NaN throughout, is not written.
fn terminal_datum(
    raw: &[RawTerminal],
    name: &str,
    unit: &str,
    value: fn(&RawTerminal) -> Option<f64>,
) -> Option<(String, Data)> {
    raw.iter()
        .any(|t| value(t).is_some_and(f64::is_finite))
        .then(|| {
            (
                name.to_string(),
                Data {
                    unit: unit.to_string(),
                    values: raw.iter().map(|t| value(t).unwrap_or(f64::NAN)).collect(),
                },
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A terminal of the tree `tree` with the design flow `flow`.
    fn terminal(tree: TreeId, flow: Option<f64>) -> RawTerminal {
        RawTerminal {
            tree,
            row: 0,
            at: [0.0; 3],
            pressure_pa: None,
            flow_um3_per_s: flow,
            flow_scaled_um3_per_s: None,
            pressure_flow_um3_per_s: None,
        }
    }

    #[test]
    fn a_terminal_datum_of_no_finite_value_is_not_written() {
        let flow = |t: &RawTerminal| t.flow_um3_per_s;
        let absent = [terminal(TreeId::A, None), terminal(TreeId::B, None)];
        assert_eq!(terminal_datum(&absent, "flow", "um^3/s", flow), None);
        let nan = [
            terminal(TreeId::A, Some(f64::NAN)),
            terminal(TreeId::B, None),
        ];
        assert_eq!(terminal_datum(&nan, "flow", "um^3/s", flow), None);
        let some = [terminal(TreeId::A, Some(2.0)), terminal(TreeId::B, None)];
        let (name, datum) = terminal_datum(&some, "flow", "um^3/s", flow).expect("the datum");
        assert_eq!((name.as_str(), datum.unit.as_str()), ("flow", "um^3/s"));
        assert_eq!(datum.values[0], 2.0);
        assert!(datum.values[1].is_nan());
    }
}
