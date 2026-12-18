//! Reading a vessel set's five Arrow files, through the raw readers the vessel importer of
//! `geometry` shares (`geometry::import::vessel_files`), with the generator's columns.
//!
//! The four tree files are not row-wise tables: every column carries its own number of valid
//! entries and is padded to the longest with nulls, so each column is read by dropping its nulls
//! rather than by walking rows. `T.arrow` is row-wise and has a schema of its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use geometry::arrow::{ArrowReadError, read_batches};
pub(crate) use geometry::import::vessel_files::node_key;
use geometry::import::vessel_files::{Columns, read_terminals, read_tree};
pub use geometry::import::vessel_files::{
    RawSegment, RawTerminal, RawTree, TreeId, VOLUME_UNIT_MM3,
};
pub use geometry::units::{PA_PER_MMHG, UM3_PER_S_PER_L_PER_MIN};

/// A whole vessel set: its trees with their segments, and every tree's terminals.
#[derive(Clone, Debug)]
pub struct VesselTrees {
    /// The trees in the order of [`TreeId::ALL`]: A, P and V, and B where the set has
    /// `B.arrow` ([`VesselTrees::load`]).
    pub trees: Vec<RawTree>,
    /// Every terminal of every tree, as `T.arrow` lists them.
    pub terminals: Vec<RawTerminal>,
    /// The pressure in Pa at each node of each tree, by the node's position in mm, for the trees
    /// whose graph states one. A tree that carries no pressure column has no node here, and
    /// neither has a node the column leaves as NaN.
    pub node_pressures_pa: HashMap<(TreeId, [u64; 3]), f64>,
}

/// What can go wrong reading a vessel set.
#[derive(Debug, thiserror::Error)]
pub enum VesselError {
    /// A file could not be opened or written.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// A file is not a well formed Arrow IPC file, or its contents do not fit together.
    #[error("{path}: {message}")]
    Arrow {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        message: String,
    },
    /// A file does not have a column the reader needs.
    #[error("{path}: no column {column}")]
    Column {
        /// The file.
        path: PathBuf,
        /// The column that is missing, or that has the wrong type.
        column: String,
    },
    /// The geometry of a vessel set does not make sense.
    #[error("{message}")]
    Geometry {
        /// What is wrong.
        message: String,
    },
    /// A file holds no rows at all.
    #[error("{path}: no rows")]
    Empty {
        /// The file.
        path: PathBuf,
    },
}

impl From<ArrowReadError> for VesselError {
    fn from(error: ArrowReadError) -> VesselError {
        match error {
            ArrowReadError::Io { path, source } => VesselError::Io { path, source },
            ArrowReadError::Arrow { path, message } => VesselError::Arrow { path, message },
            ArrowReadError::MissingColumn { path, column }
            | ArrowReadError::WrongType { path, column, .. } => {
                VesselError::Column { path, column }
            }
            ArrowReadError::Empty { path } => VesselError::Empty { path },
        }
    }
}

impl VesselTrees {
    /// Reads `<dir>/graphs/{A,P,V}.arrow`, `<dir>/graphs/B.arrow` where the set has it, and
    /// `<dir>/graphs/T.arrow`. A set without `B.arrow` is one of the blood alone: it has no tree
    /// B, and its terminals of B are those `T.arrow` lists.
    pub fn load(dir: &Path) -> Result<VesselTrees, VesselError> {
        let graphs = dir.join("graphs");
        let mut trees = Vec::with_capacity(TreeId::ALL.len());
        let mut pressures = HashMap::with_capacity(TreeId::ALL.len());
        let mut leaf_flows = HashMap::with_capacity(TreeId::ALL.len());
        for id in TreeId::ALL {
            let path = graphs.join(format!("{}.arrow", id.letter()));
            if id == TreeId::B && !path.exists() {
                continue;
            }
            let batches = read_batches(&path)?;
            let read = read_tree(id, &path, &batches, Columns::Generator)?;
            trees.push(read.tree);
            pressures.insert(id, read.pressures);
            leaf_flows.insert(id, read.leaf_flows);
        }
        let path = graphs.join("T.arrow");
        let batches = read_batches(&path)?;
        let terminals = read_terminals(&path, &batches, &pressures, &leaf_flows)?;
        // Kept beyond the terminals: the walls carry the same pressures to the file a viewer
        // draws the trees from, which is where the gradient down a tree can be seen at all.
        let node_pressures_pa = (pressures.iter())
            .flat_map(|(&id, of_tree)| of_tree.iter().map(move |(&at, &pa)| ((id, at), pa)))
            .collect();
        Ok(VesselTrees {
            trees,
            terminals,
            node_pressures_pa,
        })
    }
}
