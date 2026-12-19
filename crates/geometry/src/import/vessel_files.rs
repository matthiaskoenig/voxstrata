//! Reading a vessel set's five Arrow files: the raw readers `vessels::VesselTrees::load` and the
//! vessel importer share, so the segments a tree keeps and the place of every terminal have one
//! rule.
//!
//! The four tree files are not row-wise tables: every column carries its own number of valid
//! entries and is padded to the longest with nulls, so each column is read by dropping its nulls
//! rather than by walking rows. `T.arrow` is row-wise and has a schema of its own.
//!
//! Lengths are in millimetres, as the vessel sets write them; volumes are in litres, which
//! [`VOLUME_UNIT_MM3`] converts.

use std::collections::HashMap;
use std::f64::consts::PI;
use std::path::Path;

use ::arrow::array::RecordBatch;
pub use contracts::model::Columns;

use crate::arrow::{
    ArrowReadError, column, first_bool, floats, ints, pairs, points, require, strings,
};
use crate::units::{PA_PER_MMHG, UM3_PER_S_PER_L_PER_MIN};

/// One litre in cubic millimetres. The vessel files give segment volumes in litres and
/// coordinates in millimetres, so a volume becomes a length cubed by multiplying with this.
pub const VOLUME_UNIT_MM3: f64 = 1e6;

/// Micrometres per millimetre, the scale of [`radius_um`].
const UM_PER_MM: f64 = 1000.0;

/// The scaled columns of a tree file, which are read together or not at all: the radius, the
/// volumes and the conductances.
const SCALED: [&str; 3] = [
    "radius_scaled_mm",
    "volumes_scaled_L",
    "conductances_scaled_L_per_mmHg_min",
];

/// Which of the four trees a segment or a terminal belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TreeId {
    /// Arterial, an inflow tree.
    A,
    /// Portal, an inflow tree.
    P,
    /// Hepatic vein, the draining tree.
    V,
    /// Biliary, closed: it only excludes volume.
    B,
}

impl TreeId {
    /// The four trees, in the order a vessel set is read.
    pub const ALL: [TreeId; 4] = [TreeId::A, TreeId::P, TreeId::V, TreeId::B];

    /// The letter that names the tree's file and its `affiliation` entries in `T.arrow`.
    pub fn letter(self) -> &'static str {
        match self {
            TreeId::A => "A",
            TreeId::P => "P",
            TreeId::V => "V",
            TreeId::B => "B",
        }
    }

    /// The tree a letter names, or `None` for anything else.
    pub fn from_letter(letter: &str) -> Option<TreeId> {
        TreeId::ALL.into_iter().find(|id| id.letter() == letter)
    }
}

/// One tree of a vessel set: its segments, which way it flows, and where it meets the rest of
/// the circulation.
#[derive(Clone, PartialEq, Debug)]
pub struct RawTree {
    /// Which tree this is.
    pub id: TreeId,
    /// Whether the tree carries blood into the tissue (`A` and `P`) or out of it (`V` and `B`).
    pub is_inflow: bool,
    /// Where the tree meets the rest of the circulation, in mm: the endpoint of `start_edge`
    /// which is a node of the tree. The other endpoint is not a node of it, which is what marks
    /// that edge as the inlet rather than a vessel. `None` where `start_edge` names no node of
    /// the tree, which leaves the tree without a root and so without a direction.
    pub root: Option<[f64; 3]>,
    /// The tree's vessels, each between two of its nodes.
    pub segments: Vec<RawSegment>,
}

/// One vessel segment, as the file gives it: the two node positions it runs between, in mm, and
/// its volume in litres. `radius_mm` is present only in the sets that carry a radius column;
/// for the others the radius is derived from the volume and the length.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RawSegment {
    /// The position of the segment's first node, in mm.
    pub a: [f64; 3],
    /// The position of the segment's second node, in mm.
    pub b: [f64; 3],
    /// The segment's lumen volume, in litres.
    pub volume_l: f64,
    /// The segment's radius in mm, when the file states one.
    pub radius_mm: Option<f64>,
}

impl RawSegment {
    /// The distance between the segment's two nodes, in mm.
    pub fn length_mm(&self) -> f64 {
        let d = [
            self.b[0] - self.a[0],
            self.b[1] - self.a[1],
            self.b[2] - self.a[2],
        ];
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    }

    /// The segment's radius in um: the one the file states, or else the one of a cylinder of its
    /// volume over its length ([`radius_um`]).
    pub fn radius_um(&self) -> f64 {
        match self.radius_mm {
            Some(r) => r * UM_PER_MM,
            None => radius_um(self.volume_l, self.length_mm()),
        }
    }
}

/// The radius in um of a cylinder of `volume_l` litres over `length_mm` millimetres.
///
/// The sets that do not carry a `radius_mm` column state only the volume, and the generator's own
/// radius is this one: the files that carry both agree with it to rounding.
pub fn radius_um(volume_l: f64, length_mm: f64) -> f64 {
    UM_PER_MM * (VOLUME_UNIT_MM3 * volume_l / (PI * length_mm)).sqrt()
}

/// One terminal of one tree, where that tree exchanges with the tissue.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RawTerminal {
    /// The tree the terminal belongs to.
    pub tree: TreeId,
    /// The row of `T.arrow` that lists the terminal, its terminal unit (from 0): the terminals
    /// of the trees of one unit share it.
    pub row: usize,
    /// The terminal's position, in mm.
    pub at: [f64; 3],
    /// The pressure in Pa of the node of its tree the terminal sits on, where that tree's graph
    /// states one. A terminal whose position is no node of its tree has none, and so has one whose
    /// tree carries no pressure column or leaves that node's entry as NaN.
    pub pressure_pa: Option<f64>,
    /// The generator's design flow in um^3/s through the terminal, as `T.arrow` states it in
    /// `flow_value_L_per_min_<k>` (`flow_value_<k>` in the older sets), where it does. The
    /// biliary terminal of a unit has none.
    ///
    /// These are the generator's design flows (an equal flow per terminal of a tree), not the
    /// flows its stored node pressures drive: those are [`RawTerminal::pressure_flow_um3_per_s`].
    pub flow_um3_per_s: Option<f64>,
    /// The generator's design flow in um^3/s through the terminal scaled to the hull, as `T.arrow`
    /// states it in `flows_scaled_L_per_min_<k>`, where it does: the design flow times the
    /// `flow_factor` of its tree in the build record, the terminal's counterpart of the edges'
    /// `flows_scaled_L_per_min` as [`RawTerminal::flow_um3_per_s`] is of their `flows_L_per_min`.
    /// The newer sets of 2026 (`testdata/vessels/Cube_quad_10` among them) state this one and no
    /// `flow_value_*`. The biliary terminal of a unit has none.
    pub flow_scaled_um3_per_s: Option<f64>,
    /// The flow in um^3/s through the segment ending at the terminal in the generator's own
    /// pressure solution, the tree file's `pressure_flows_L_per_min`: the flow its node
    /// pressures (`nodes_pressures_mmHg`, [`RawTerminal::pressure_pa`]) drive through its
    /// conductances, which conserves mass at every node. Positive where it flows along the tree
    /// into the terminal (an inflow tree's terminal feeding its unit), negative where it flows
    /// out of the terminal into the tree (a draining tree's): the file states it along the
    /// segment's own orientation in `all_edges`, which the reader turns to the terminal's. `None`
    /// where the tree file has no such column, or the terminal's position is no leaf of its tree.
    pub pressure_flow_um3_per_s: Option<f64>,
}

/// The key a node position is looked up by: its bits, so that a terminal of `T.arrow` matches the
/// node of its tree holding exactly the same position. Both tables are read through
/// [`points`], so both are snapped the same way before they are compared.
pub fn node_key(at: [f64; 3]) -> [u64; 3] {
    at.map(f64::to_bits)
}

/// A segment [`read_tree`] keeps: the row of `all_edges` it is, and the indices of its two nodes
/// in the tree's nodes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeptEdge {
    /// The row of `all_edges` (and of every per-edge column) of the segment.
    pub row: usize,
    /// The indices of its first and second node in [`TreeRead::nodes`].
    pub nodes: [usize; 2],
}

/// What [`read_tree`] reads from one tree file.
#[derive(Clone, Debug)]
pub struct TreeRead {
    /// The tree, its segments in the order of `all_edges`.
    pub tree: RawTree,
    /// The pressure in Pa of each node by position, for the trees whose file states one.
    pub pressures: HashMap<[u64; 3], f64>,
    /// The pressure solution's flow in um^3/s into each leaf by position, where the file has
    /// `pressure_flows_L_per_min`.
    pub leaf_flows: HashMap<[u64; 3], f64>,
    /// Every node of the file in the order of `nodes_coordinates`, in mm, snapped.
    pub nodes: Vec<[f64; 3]>,
    /// The row and the nodes of each of `tree.segments`, in the same order.
    pub kept: Vec<KeptEdge>,
    /// The number of rows of `all_edges`, which every per-edge column has at least.
    pub all_edges: usize,
    /// The index in `nodes` of `tree.root`.
    pub root: Option<usize>,
    /// The column set the radius and the volume were read from: [`Columns::Scaled`] only where
    /// the choice was the scaled one and the file carries the scaled columns.
    pub columns: Columns,
}

/// One tree file: its inflow flag and the segments of `all_edges` that are real vessels, with
/// the pressure in Pa of each of its nodes beside it, which only the inflow trees state, and the
/// flow in um^3/s of the pressure solution (`pressure_flows_L_per_min`) through the one segment
/// at each leaf, where the file has that column, positive into the leaf.
///
/// `columns` chooses the radius and the volume: the generator's `radius_mm` and `volumes_L` (or
/// `volumes` in the older sets), or the scaled `radius_scaled_mm` and `volumes_scaled_L`. A file
/// without the scaled columns is read with the generator's whatever the choice; one that carries
/// some of the scaled columns but not all three (`conductances_scaled_L_per_mmHg_min` with
/// them) is an error, as the radius, the volumes and the conductances are never mixed.
///
/// A column shorter than `all_edges` (`volumes`, `radius_mm`, `pressure_flows_L_per_min`) or
/// than the nodes (`nodes_pressures_mmHg`) is an error: the real files pad every column to the
/// longest, so a short one is a corrupt file, not a set that leaves values out.
pub fn read_tree(
    id: TreeId,
    path: &Path,
    batches: &[RecordBatch],
    columns: Columns,
) -> Result<TreeRead, ArrowReadError> {
    let is_inflow = first_bool(&require(batches, "is_inflow", path)?, "is_inflow", path)?;
    let node_ids = ints(&require(batches, "nodes_ids", path)?, "nodes_ids", path)?;
    let nodes = points(
        &require(batches, "nodes_coordinates", path)?,
        "nodes_coordinates",
        path,
    )?;
    let edges = pairs(&require(batches, "all_edges", path)?, "all_edges", path)?;
    let start = pairs(&require(batches, "start_edge", path)?, "start_edge", path)?;

    let columns = columns_read(columns, batches, path)?;
    let (volumes, volume_name, radii, radius_name) = match columns {
        Columns::Scaled => (
            floats(&require(batches, SCALED[1], path)?, SCALED[1], path)?,
            SCALED[1],
            Some(floats(
                &require(batches, SCALED[0], path)?,
                SCALED[0],
                path,
            )?),
            SCALED[0],
        ),
        // The sets regenerated in 2026 name the units in the column; the older ones do not. Both
        // shapes are read, and only the volume is required: a radius the file does not state is
        // derived from the volume later.
        Columns::Generator => {
            let volumes = match column(batches, "volumes_L") {
                Some(arrays) => floats(&arrays, "volumes_L", path)?,
                None => match column(batches, "volumes") {
                    Some(arrays) => floats(&arrays, "volumes", path)?,
                    None => {
                        return Err(ArrowReadError::MissingColumn {
                            path: path.to_path_buf(),
                            column: "volumes_L".to_string(),
                        });
                    }
                },
            };
            let radii = match column(batches, "radius_mm") {
                Some(arrays) => Some(floats(&arrays, "radius_mm", path)?),
                None => None,
            };
            (volumes, "volumes", radii, "radius_mm")
        }
    };
    let pressure_flows = match column(batches, "pressure_flows_L_per_min") {
        Some(arrays) => Some(floats(&arrays, "pressure_flows_L_per_min", path)?),
        None => None,
    };
    // Only `A` and `P` carry pressures; `V` and `B` have no such column at all. The column holds
    // one value per row of the file rather than one per node, and the nodes come first, so the
    // first `nodes.len()` of them are the nodes' own.
    let pressures: HashMap<[u64; 3], f64> = match column(batches, "nodes_pressures_mmHg") {
        Some(arrays) => {
            let values = floats(&arrays, "nodes_pressures_mmHg", path)?;
            if values.len() < nodes.len() {
                return Err(mismatch(
                    path,
                    "nodes_pressures_mmHg",
                    values.len(),
                    nodes.len(),
                ));
            }
            // Past the last node the column is padded with NaN, and a NaN is the file saying
            // nothing: it must not reach a terminal as a pressure that is not a number.
            (nodes.iter().zip(&values))
                .filter(|&(_, &mmhg)| mmhg.is_finite())
                .map(|(&at, &mmhg)| (node_key(at), mmhg * PA_PER_MMHG))
                .collect()
        }
        None => HashMap::new(),
    };

    if node_ids.len() != nodes.len() {
        return Err(mismatch(
            path,
            "nodes_coordinates",
            nodes.len(),
            node_ids.len(),
        ));
    }
    if volumes.len() < edges.len() {
        return Err(mismatch(path, volume_name, volumes.len(), edges.len()));
    }
    if let Some(radii) = &radii
        && radii.len() < edges.len()
    {
        return Err(mismatch(path, radius_name, radii.len(), edges.len()));
    }
    if let Some(flows) = &pressure_flows
        && flows.len() < edges.len()
    {
        return Err(mismatch(
            path,
            "pressure_flows_L_per_min",
            flows.len(),
            edges.len(),
        ));
    }

    let index: HashMap<i64, usize> = node_ids.iter().copied().zip(0..).collect();
    let mut segments = Vec::with_capacity(edges.len());
    let mut kept = Vec::with_capacity(edges.len());
    let mut degree: HashMap<usize, usize> = HashMap::new();
    // The pressure solution's flow of each segment, by its two nodes.
    let mut segment_flows = Vec::new();
    for (i, edge) in edges.iter().enumerate() {
        // `all_edges` carries one self-loop per terminal and one inlet edge whose outer node is
        // not a node of the tree. Neither is a vessel.
        if edge[0] == edge[1] {
            continue;
        }
        let (Some(&a), Some(&b)) = (index.get(&edge[0]), index.get(&edge[1])) else {
            continue;
        };
        *degree.entry(a).or_default() += 1;
        *degree.entry(b).or_default() += 1;
        if let Some(flows) = &pressure_flows {
            segment_flows.push((a, b, flows[i] * UM3_PER_S_PER_L_PER_MIN));
        }
        segments.push(RawSegment {
            a: nodes[a],
            b: nodes[b],
            volume_l: volumes[i],
            radius_mm: radii.as_ref().map(|radii| radii[i]),
        });
        kept.push(KeptEdge {
            row: i,
            nodes: [a, b],
        });
    }

    // `start_edge` names the vessel where the tree meets the rest of the circulation. Its outer
    // end is the root: the one leaf of the tree which exchanges with nothing, and the node every
    // other one is reached from. Of its two nodes that is the one of the lower degree, which is
    // the leaf against the bifurcation at the other end; a set whose start edge names only one
    // node of the tree, as the test fixture's does, leaves that node.
    let root = (start.iter().flatten())
        .filter_map(|id| index.get(id).copied())
        .filter(|i| degree.contains_key(i))
        .min_by_key(|i| degree[i]);
    // The file's flow runs from `a` to `b`: into `b`, out of `a`.
    let leaf_flows = (segment_flows.iter())
        .flat_map(|&(a, b, flow)| [(a, -flow), (b, flow)])
        .filter(|&(node, _)| degree[&node] == 1)
        .map(|(node, flow)| (node_key(nodes[node]), flow))
        .collect();
    Ok(TreeRead {
        tree: RawTree {
            id,
            is_inflow,
            root: root.map(|i| nodes[i]),
            segments,
        },
        pressures,
        leaf_flows,
        nodes,
        kept,
        all_edges: edges.len(),
        root,
        columns,
    })
}

/// The column set a tree file is read with: the generator's where that is the choice or the file
/// carries none of the scaled columns, the scaled ones where it carries all three, and an error
/// naming the file and the missing column where it carries some.
fn columns_read(
    columns: Columns,
    batches: &[RecordBatch],
    path: &Path,
) -> Result<Columns, ArrowReadError> {
    if columns == Columns::Generator {
        return Ok(Columns::Generator);
    }
    let (present, missing): (Vec<&str>, Vec<&str>) = SCALED
        .into_iter()
        .partition(|name| column(batches, name).is_some());
    match (present.is_empty(), missing.is_empty()) {
        (true, _) => Ok(Columns::Generator),
        (false, true) => Ok(Columns::Scaled),
        (false, false) => Err(ArrowReadError::Arrow {
            path: path.to_path_buf(),
            message: format!(
                "carries {} but not {}: the scaled radius, volumes and conductances are read \
                 together or not at all",
                present.join(", "),
                missing.join(", ")
            ),
        }),
    }
}

/// `T.arrow`: four coordinate columns and four affiliation columns, one terminal unit per row,
/// with three flows beside them. `pressures` holds each tree's nodes by position, `leaf_flows`
/// the pressure solution's flow of the segment at each of its leaves by position.
pub fn read_terminals(
    path: &Path,
    batches: &[RecordBatch],
    pressures: &HashMap<TreeId, HashMap<[u64; 3], f64>>,
    leaf_flows: &HashMap<TreeId, HashMap<[u64; 3], f64>>,
) -> Result<Vec<RawTerminal>, ArrowReadError> {
    let mut columns = Vec::with_capacity(TreeId::ALL.len());
    for k in 1..=TreeId::ALL.len() {
        let coordinates = format!("coordinates_{k}");
        let at = points(&require(batches, &coordinates, path)?, &coordinates, path)?;
        let affiliation = format!("affiliation_{k}");
        let trees = strings(&require(batches, &affiliation, path)?, &affiliation, path)?;
        if trees.len() != at.len() {
            return Err(mismatch(path, &affiliation, trees.len(), at.len()));
        }
        columns.push((at, trees));
    }

    let rows = columns[0].0.len();
    let flows = read_flows(path, batches, rows, &FLOW)?;
    let flows_scaled = read_flows(path, batches, rows, &FLOW_SCALED)?;
    let mut terminals = Vec::with_capacity(rows * columns.len());
    for row in 0..rows {
        for (k, (at, trees)) in columns.iter().enumerate() {
            if at.len() != rows {
                return Err(mismatch(
                    path,
                    &format!("coordinates_{}", k + 1),
                    at.len(),
                    rows,
                ));
            }
            let tree = TreeId::from_letter(&trees[row]).ok_or_else(|| ArrowReadError::Arrow {
                path: path.to_path_buf(),
                message: format!(
                    "affiliation_{} row {row} is {:?}, not one of A, P, V, B",
                    k + 1,
                    trees[row]
                ),
            })?;
            terminals.push(RawTerminal {
                tree,
                row,
                at: at[row],
                pressure_pa: (pressures.get(&tree))
                    .and_then(|of_tree| of_tree.get(&node_key(at[row])))
                    .copied(),
                flow_um3_per_s: flows[row].get(&tree).copied(),
                flow_scaled_um3_per_s: flows_scaled[row].get(&tree).copied(),
                pressure_flow_um3_per_s: (leaf_flows.get(&tree))
                    .and_then(|of_tree| of_tree.get(&node_key(at[row])))
                    .copied(),
            });
        }
    }
    Ok(terminals)
}

/// The names of the columns of `T.arrow` with the generator's design flows, `<name>_<k>` for the
/// flows `k` 1 to 3, the first present of each read: the sets regenerated in 2026 name the unit in
/// the column, the older ones do not.
const FLOW: [&str; 2] = ["flow_value_L_per_min", "flow_value"];

/// The name of the columns of `T.arrow` with the design flows scaled to the hull,
/// `flows_scaled_L_per_min_<k>`, which the newer sets of 2026 state in place of the columns of
/// [`FLOW`].
const FLOW_SCALED: [&str; 1] = ["flows_scaled_L_per_min"];

/// The three flows of each row of `T.arrow` in the columns `names` (one of [`FLOW`] and
/// [`FLOW_SCALED`]), in um^3/s, by the tree each belongs to.
///
/// Which flow belongs to which tree is read from the row rather than assumed from the column
/// number: the one whose `flow_id` is `Outflow` drains the unit, and the others are named after
/// their species. A set that states none of these columns leaves every row empty.
fn read_flows(
    path: &Path,
    batches: &[RecordBatch],
    rows: usize,
    names: &[&str],
) -> Result<Vec<HashMap<TreeId, f64>>, ArrowReadError> {
    let mut flows = vec![HashMap::new(); rows];
    for k in 1..=3 {
        let found = (names.iter())
            .map(|name| format!("{name}_{k}"))
            .find_map(|name| column(batches, &name).map(|arrays| (arrays, name)));
        let Some((arrays, name)) = found else {
            continue;
        };
        let values = floats(&arrays, &name, path)?;
        let species_name = format!("species_id_{k}");
        let flow_name = format!("flow_id_{k}");
        let species = strings(&require(batches, &species_name, path)?, &species_name, path)?;
        let ids = strings(&require(batches, &flow_name, path)?, &flow_name, path)?;
        for (column, length) in [
            (&name, values.len()),
            (&species_name, species.len()),
            (&flow_name, ids.len()),
        ] {
            if length < rows {
                return Err(mismatch(path, column, length, rows));
            }
        }
        for (row, flow) in flows.iter_mut().enumerate() {
            // `Outflow` is the unit draining into the venous tree; the inflows name their tree in
            // the species, as `A_3_2` does.
            let tree = if ids[row] == "Outflow" {
                Some(TreeId::V)
            } else {
                species[row].split('_').next().and_then(TreeId::from_letter)
            };
            if let Some(tree) = tree {
                flow.insert(tree, values[row] * UM3_PER_S_PER_L_PER_MIN);
            }
        }
    }
    Ok(flows)
}

/// The error of a column with fewer values than the reader needs, naming the file and the column.
pub fn mismatch(path: &Path, name: &str, got: usize, want: usize) -> ArrowReadError {
    ArrowReadError::Arrow {
        path: path.to_path_buf(),
        message: format!("{name} has {got} values where {want} are needed"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ::arrow::array::{ArrayRef, Float64Array, StringArray};
    use ::arrow::datatypes::{Field, Schema};

    use super::*;

    /// A `T.arrow` of two units with the flows of the older sets, `flow_value_<k>`: the draining
    /// tree under `Outflow`, the inflows named after their species.
    fn older_flows() -> Vec<RecordBatch> {
        let mut fields = Vec::new();
        let mut arrays: Vec<ArrayRef> = Vec::new();
        for (k, species, id, value) in [
            (1, "T_1", "Outflow", 0.48),
            (2, "A_3_2", "Q_3_2", 0.096),
            (3, "P_3_2", "Q_3_2", 0.384),
        ] {
            for (name, array) in [
                (
                    format!("species_id_{k}"),
                    Arc::new(StringArray::from(vec![species; 2])) as ArrayRef,
                ),
                (
                    format!("flow_id_{k}"),
                    Arc::new(StringArray::from(vec![id; 2])),
                ),
                (
                    format!("flow_value_{k}"),
                    Arc::new(Float64Array::from(vec![value; 2])),
                ),
            ] {
                fields.push(Field::new(name, array.data_type().clone(), true));
                arrays.push(array);
            }
        }
        vec![RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays).unwrap()]
    }

    #[test]
    fn the_older_flow_values_are_read_under_their_short_name() {
        let flows = read_flows(Path::new("T.arrow"), &older_flows(), 2, &FLOW).unwrap();
        for row in flows {
            assert_eq!(
                row,
                HashMap::from([
                    (TreeId::V, 0.48 * UM3_PER_S_PER_L_PER_MIN),
                    (TreeId::A, 0.096 * UM3_PER_S_PER_L_PER_MIN),
                    (TreeId::P, 0.384 * UM3_PER_S_PER_L_PER_MIN),
                ])
            );
        }
    }

    #[test]
    fn flows_a_set_does_not_state_leave_every_row_empty() {
        let flows = read_flows(Path::new("T.arrow"), &older_flows(), 2, &FLOW_SCALED).unwrap();
        assert!(flows.iter().all(HashMap::is_empty));
    }
}
