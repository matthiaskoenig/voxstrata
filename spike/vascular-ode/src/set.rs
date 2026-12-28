//! A vessel set as its Arrow files give it: the tables of the trees and of the terminals.

use std::fs::File;
use std::path::Path;

use arrow::array::{Array, AsArray, BooleanArray, Float64Array, Int16Array};
use arrow::datatypes::Int64Type;
use arrow::ipc::reader::FileReader;
use arrow::record_batch::RecordBatch;

/// One tree, in the row order of its table; the neighbours of edge `k` are
/// `idx[offset[k]..offset[k + 1]]`, from 1.
pub struct TreeTable {
    pub id: String,
    pub is_inflow: bool,
    pub flows: Vec<f64>,
    pub volumes: Vec<f64>,
    pub groups: Vec<i16>,
    pub predecessors: Vec<i64>,
    pub predecessors_offset: Vec<i64>,
    pub successors: Vec<i64>,
    pub successors_offset: Vec<i64>,
}

/// The terminal part: `(n_rows, n_terminals)` flows in column-major order, row 0 the summed
/// outflow of the terminal, then one row per inflow tree (`inflow_ids`).
pub struct TerminalTable {
    pub n_rows: usize,
    pub flows: Vec<f64>,
    pub volume: f64,
    pub inflow_ids: Vec<String>,
}

pub struct Set {
    pub trees: Vec<TreeTable>,
    pub terminals: TerminalTable,
}

fn read(path: &Path) -> Vec<RecordBatch> {
    let file = File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    FileReader::try_new(file, None)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .map(|batch| batch.expect("a record batch"))
        .collect()
}

fn floats(batches: &[RecordBatch], name: &str) -> Vec<f64> {
    let mut out = Vec::new();
    for batch in batches {
        let column = batch
            .column_by_name(name)
            .unwrap_or_else(|| panic!("column {name}"));
        let column = column.as_any().downcast_ref::<Float64Array>().expect("f64");
        out.extend(column.iter().flatten());
    }
    out
}

fn lists(batches: &[RecordBatch], name: &str) -> (Vec<i64>, Vec<i64>) {
    let (mut idx, mut offset) = (Vec::new(), vec![1i64]);
    for batch in batches {
        let column = batch
            .column_by_name(name)
            .unwrap_or_else(|| panic!("column {name}"));
        let column = column.as_list::<i32>();
        for row in 0..column.len() {
            if column.is_null(row) {
                continue;
            }
            let values = column.value(row);
            idx.extend(values.as_primitive::<Int64Type>().values().iter().copied());
            offset.push(idx.len() as i64 + 1);
        }
    }
    (idx, offset)
}

fn tree(dir: &Path, id: &str) -> Option<TreeTable> {
    let path = dir.join(format!("{id}.arrow"));
    if !path.exists() {
        return None;
    }
    let batches = read(&path);
    let is_inflow = batches[0]
        .column_by_name("is_inflow")
        .and_then(|c| {
            c.as_any()
                .downcast_ref::<BooleanArray>()
                .map(|c| c.value(0))
        })
        .expect("is_inflow");
    let mut groups = Vec::new();
    for batch in &batches {
        let column = batch.column_by_name("ODE_groups").expect("ODE_groups");
        let column = column.as_any().downcast_ref::<Int16Array>().expect("i16");
        groups.extend(column.iter().flatten());
    }
    let (predecessors, predecessors_offset) = lists(&batches, "predecessors");
    let (successors, successors_offset) = lists(&batches, "successors");
    Some(TreeTable {
        id: id.to_string(),
        is_inflow,
        flows: floats(&batches, "flows_L_per_min"),
        volumes: floats(&batches, "volumes_L"),
        groups,
        predecessors,
        predecessors_offset,
        successors,
        successors_offset,
    })
}

impl Set {
    /// Reads `<dir>/graphs/{A,P,V,B,T}.arrow`.
    pub fn load(dir: &Path) -> Set {
        let dir = dir.join("graphs");
        let trees: Vec<TreeTable> = ["A", "P", "V", "B"]
            .iter()
            .filter_map(|id| tree(&dir, id))
            .collect();
        let batches = read(&dir.join("T.arrow"));
        let n_inflow = trees.iter().filter(|t| t.is_inflow).count();
        let n_rows = n_inflow + 1;
        let rows: Vec<Vec<f64>> = (1..=n_rows)
            .map(|k| floats(&batches, &format!("flow_value_L_per_min_{k}")))
            .collect();
        let n_terminals = rows[0].len();
        let mut flows = Vec::with_capacity(n_rows * n_terminals);
        for terminal in 0..n_terminals {
            flows.extend(rows.iter().map(|row| row[terminal]));
        }
        // row k (from 2) is the inflow tree whose species `species_id_<k>` names: `<tree>_..`
        let inflow_ids = (2..=n_rows)
            .map(|k| {
                let column = batches[0]
                    .column_by_name(&format!("species_id_{k}"))
                    .expect("species id");
                let id = column.as_string::<i32>().value(0);
                id.split('_').next().expect("a tree id").to_string()
            })
            .collect();
        Set {
            trees,
            terminals: TerminalTable {
                n_rows,
                flows,
                volume: floats(&batches, "volume_L")[0],
                inflow_ids,
            },
        }
    }
}
