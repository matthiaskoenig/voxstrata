//! The geometry store `geometry/1`: a Zarr v3 directory the importer writes and the engines read.
//!
//! The root attribute `voxstrata` is the [`GeometryAttrs`]: the format, the dimension, the
//! frame, the bounds, the sources, the parameters and the provenance. The arrays:
//!
//! - `graphs/<id>/nodes/position` (f64, `[N, 3]`), `graphs/<id>/edges/nodes` (u32, `[E, 2]`),
//!   `graphs/<id>/edges/radius_um` (f64, `[E]`) and one f64 array `[N]` or `[E]` for every datum
//!   of the nodes and of the edges, beside them with the same name; the attributes of the group
//!   `graphs/<id>` hold the source, the tree, the inflow and the root;
//! - `points/<id>/position` (f64, `[P, 3]`) and one f64 array `[P]` for every datum; the
//!   attributes of the group `points/<id>` hold the source and the labels.
//!
//! Every array has the attribute `units`. Arrays are chunked in 65536 rows, sharded in chunks
//! of 4096 rows, zstd level 3 with a crc32c checksum of the shard index, the subchunks of a shard
//! written in C order and no `_zarrs` attribute in the metadata: the same values give the same
//! files, whatever the threads' order.
//!
//! A store is written beside its target and renamed to it ([`write()`]): it appears complete or
//! not at all, and a failed write leaves neither the target nor a part of it. Durability across
//! a power loss is not promised, as no file is synced.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use contracts::{GEOMETRY_VERSION, GeometryAttrs, GeometryFrame, GeometryParams};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use zarrs::array::codec::{ShardingCodecOptions, SubchunkWriteOrder, ZstdCodec};
use zarrs::array::{
    Array, ArrayBuilder, ArrayMetadataOptions, CodecOptions, CodecSpecificOptions, DataType,
    Element, ElementOwned, FillValue, data_type,
};
use zarrs::filesystem::FilesystemStore;
use zarrs::group::{Group, GroupBuilder};
use zarrs::storage::store::MemoryStore;
use zarrs::storage::{ListableStorageTraits, ReadableStorageTraits};

use crate::{Data, Geometry, GeometryError, Graph, Params, PointSet};

/// Rows of a chunk (a shard of the sharding codec).
const SHARD_ROWS: u64 = 65_536;
/// Rows of a subchunk, the unit of compression inside a shard.
const SUBCHUNK_ROWS: u64 = 4_096;
/// The key of the root attributes.
const ROOT_KEY: &str = "voxstrata";

type Storage = Arc<FilesystemStore>;
/// The store a geometry is written into before its keys are written to files.
type Mem = Arc<MemoryStore>;

/// The attributes of the group of a graph: what is not array data.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GraphAttrs {
    source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tree: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inflow: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    root: Option<u32>,
}

/// The attributes of the group of a point set.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PointAttrs {
    source: String,
    labels: Vec<String>,
}

fn store_error(path: &str, e: impl std::fmt::Display) -> GeometryError {
    GeometryError::Store {
        path: path.to_string(),
        message: e.to_string(),
    }
}

fn invalid(message: String) -> GeometryError {
    GeometryError::Invalid(message)
}

/// Writes `g` as a geometry store in `dir`: created if absent, refused if it exists and holds
/// anything ([`check_target`]). The store is written into a hidden directory beside `dir` and
/// renamed to `dir`, so it appears complete or not at all.
pub fn write(g: &Geometry, dir: &Path) -> Result<(), GeometryError> {
    check(g)?;
    check_target(dir)?;
    let storage: Mem = Arc::new(MemoryStore::new());

    let attrs = GeometryAttrs {
        format: GEOMETRY_VERSION.to_string(),
        dimension: g.dimension,
        frame: GeometryFrame {
            length: "um".to_string(),
            slide: None,
        },
        bounds_um: g.bounds_um,
        sources: g.sources.clone(),
        params: g
            .params
            .iter()
            .map(|(id, p)| {
                (
                    id.clone(),
                    GeometryParams {
                        source: p.source.clone(),
                        values: p.values.clone(),
                    },
                )
            })
            .collect(),
        provenance: g.provenance.clone(),
    };
    let value = serde_json::to_value(&attrs).map_err(|e| invalid(format!("attributes: {e}")))?;
    group(
        &storage,
        "/",
        Map::from_iter([(ROOT_KEY.to_string(), value)]),
    )?;
    group(&storage, "/graphs", Map::new())?;
    group(&storage, "/points", Map::new())?;

    for (id, graph) in &g.graphs {
        write_graph(&storage, id, graph)?;
    }
    for (id, set) in &g.points {
        write_points(&storage, id, set)?;
    }
    publish(&storage, dir)
}

/// The number of the next temporary directory of this process, so two stores written at once
/// by one process never share one.
static PARTIAL: AtomicU64 = AtomicU64::new(0);

/// Writes the store `mem` into a temporary directory beside `dir` and renames it to `dir`, so
/// the store appears complete or not at all. The temporary directory is
/// `.<name>.partial-<pid>-<n>` in the parent of `dir`: hidden, and no name a store is given. On
/// any error it is removed, and `dir` is left as it was. An empty directory at `dir` is replaced
/// by the rename itself where the platform's rename does that (Unix), and removed just before
/// it elsewhere; a directory filled since [`check_target`] makes the rename fail.
///
/// Nothing is synced to the disk: a power loss after the rename may lose files of the store
/// (durability is not promised), and a process killed while writing leaves its temporary
/// directory, which can be removed.
fn publish(mem: &Mem, dir: &Path) -> Result<(), GeometryError> {
    let shown = dir.display().to_string();
    let name = dir
        .file_name()
        .ok_or_else(|| store_error(&shown, "names no directory"))?
        .to_string_lossy()
        .into_owned();
    let parent = match dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent).map_err(|e| store_error(&parent.display().to_string(), e))?;
    let temp = loop {
        let n = PARTIAL.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".{name}.partial-{}-{n}", std::process::id()));
        match std::fs::create_dir(&temp) {
            Ok(()) => break temp,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(store_error(&temp.display().to_string(), e)),
        }
    };
    let published = flush(mem, &temp).and_then(|()| rename(&temp, dir));
    if published.is_err() {
        let _ = std::fs::remove_dir_all(&temp);
    }
    published
}

/// Renames the written store `temp` to `dir`, over an empty directory at `dir`.
fn rename(temp: &Path, dir: &Path) -> Result<(), GeometryError> {
    let io = |e: std::io::Error| store_error(&dir.display().to_string(), e);
    // Unix's rename replaces an empty directory; elsewhere it is removed first (`remove_dir`
    // removes no directory that holds anything).
    #[cfg(not(unix))]
    if dir.is_dir() {
        std::fs::remove_dir(dir).map_err(io)?;
    }
    std::fs::rename(temp, dir).map_err(io)
}

/// Writes every key of `mem` as a file under `dir`, in the order of the keys, one plain write
/// each. The filesystem store of zarrs syncs every file it writes, which for the many small
/// files of a store costs about 5 ms each.
fn flush(mem: &Mem, dir: &Path) -> Result<(), GeometryError> {
    let shown = dir.display().to_string();
    let keys = mem.list().map_err(|e| store_error(&shown, e))?;
    for key in keys {
        let bytes = mem
            .get(&key)
            .map_err(|e| store_error(key.as_str(), e))?
            .ok_or_else(|| store_error(key.as_str(), "key vanished from the memory store"))?;
        let file = dir.join(key.as_str());
        let io = |e: std::io::Error| store_error(&file.display().to_string(), e);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        std::fs::write(&file, &bytes).map_err(io)?;
    }
    Ok(())
}

/// Reads the geometry store in `dir`.
pub fn read(dir: &Path) -> Result<Geometry, GeometryError> {
    let shown = dir.display().to_string();
    if !dir.is_dir() {
        return Err(store_error(&shown, "not a directory"));
    }
    let storage: Storage = Arc::new(FilesystemStore::new(dir).map_err(|e| store_error(&shown, e))?);
    let root = Group::open(storage.clone(), "/").map_err(|e| store_error(&shown, e))?;
    let value = root.attributes().get(ROOT_KEY).cloned().ok_or_else(|| {
        invalid(format!(
            "'{shown}' has no attribute '{ROOT_KEY}', it is no geometry store"
        ))
    })?;
    let attrs = GeometryAttrs::from_value(value).map_err(|e| invalid(format!("'{shown}': {e}")))?;

    let mut graphs = std::collections::BTreeMap::new();
    for id in children(&storage, "/graphs", true)? {
        graphs.insert(id.clone(), read_graph(&storage, &id)?);
    }
    let mut points = std::collections::BTreeMap::new();
    for id in children(&storage, "/points", true)? {
        points.insert(id.clone(), read_points(&storage, &id)?);
    }
    Ok(Geometry {
        dimension: attrs.dimension,
        bounds_um: attrs.bounds_um,
        sources: attrs.sources,
        graphs,
        points,
        params: attrs
            .params
            .into_iter()
            .map(|(id, p)| {
                (
                    id,
                    Params {
                        source: p.source,
                        values: p.values,
                    },
                )
            })
            .collect(),
        provenance: attrs.provenance,
    })
}

/// Refuses a target a store cannot be written to: a path that exists and is not a directory, or
/// a directory that holds anything. An absent target or an empty directory is taken.
/// [`write()`] checks it before it writes; a caller checks it before the work that makes the
/// geometry.
pub fn check_target(dir: &Path) -> Result<(), GeometryError> {
    let shown = dir.display().to_string();
    if !dir.exists() {
        return Ok(());
    }
    if !dir.is_dir() {
        return Err(store_error(&shown, "exists and is not a directory"));
    }
    let mut entries = std::fs::read_dir(dir).map_err(|e| store_error(&shown, e))?;
    if entries.next().is_some() {
        return Err(GeometryError::NotEmpty(dir.to_path_buf()));
    }
    Ok(())
}

/// Refuses a geometry the store cannot hold or read back: names that are no Zarr node names,
/// data of the wrong length, indices outside the nodes.
fn check(g: &Geometry) -> Result<(), GeometryError> {
    for (id, graph) in &g.graphs {
        name(id, "graph id")?;
        let (n, e) = (graph.nodes.len(), graph.edges.len());
        if graph.radius_um.len() != e {
            return Err(invalid(format!(
                "graph '{id}' has {e} edges and {} radii",
                graph.radius_um.len()
            )));
        }
        if let Some(edge) = graph
            .edges
            .iter()
            .find(|ed| ed.iter().any(|&i| i as usize >= n))
        {
            return Err(invalid(format!(
                "graph '{id}' has an edge {edge:?} outside its {n} nodes"
            )));
        }
        if let Some(root) = graph.root.filter(|&r| r as usize >= n) {
            return Err(invalid(format!(
                "graph '{id}' has the root {root} outside its {n} nodes"
            )));
        }
        check_data(
            &format!("graph '{id}' node"),
            &graph.node_data,
            n,
            &["position"],
        )?;
        check_data(
            &format!("graph '{id}' edge"),
            &graph.edge_data,
            e,
            &["nodes", "radius_um"],
        )?;
    }
    for (id, set) in &g.points {
        name(id, "point set id")?;
        let n = set.points.len();
        if set.labels.len() != n {
            return Err(invalid(format!(
                "point set '{id}' has {n} points and {} labels",
                set.labels.len()
            )));
        }
        check_data(&format!("point set '{id}'"), &set.data, n, &["position"])?;
    }
    for id in g.params.keys() {
        name(id, "params id")?;
    }
    Ok(())
}

fn check_data(
    what: &str,
    data: &std::collections::BTreeMap<String, Data>,
    n: usize,
    reserved: &[&str],
) -> Result<(), GeometryError> {
    for (key, d) in data {
        name(key, &format!("{what} data name"))?;
        if reserved.contains(&key.as_str()) {
            return Err(invalid(format!("{what} data name '{key}' is reserved")));
        }
        if d.values.len() != n {
            return Err(invalid(format!(
                "{what} data '{key}' has {} values for {n} elements",
                d.values.len()
            )));
        }
    }
    Ok(())
}

/// A name of a Zarr node: not empty, no `/`, not `.` or `..`, not starting with `__`.
fn name(s: &str, what: &str) -> Result<(), GeometryError> {
    if s.is_empty() || s.contains('/') || s == "." || s == ".." || s.starts_with("__") {
        return Err(invalid(format!("the {what} '{s}' is no valid store name")));
    }
    Ok(())
}

fn group(storage: &Mem, path: &str, attributes: Map<String, Value>) -> Result<(), GeometryError> {
    GroupBuilder::new()
        .attributes(attributes)
        .build(storage.clone(), path)
        .and_then(|g| g.store_metadata().map_err(Into::into))
        .map_err(|e| store_error(path, e))
}

fn to_map<T: Serialize>(attrs: &T, path: &str) -> Result<Map<String, Value>, GeometryError> {
    match serde_json::to_value(attrs).map_err(|e| store_error(path, e))? {
        Value::Object(map) => Ok(map),
        _ => Err(store_error(path, "attributes are no object")),
    }
}

fn write_graph(storage: &Mem, id: &str, graph: &Graph) -> Result<(), GeometryError> {
    let base = format!("/graphs/{id}");
    let attrs = GraphAttrs {
        source: graph.source.clone(),
        tree: graph.tree.clone(),
        inflow: graph.inflow,
        root: graph.root,
    };
    group(storage, &base, to_map(&attrs, &base)?)?;
    group(storage, &format!("{base}/nodes"), Map::new())?;
    group(storage, &format!("{base}/edges"), Map::new())?;
    write_rows(
        storage,
        &format!("{base}/nodes/position"),
        &graph.nodes,
        "um",
    )?;
    let edges: Vec<u32> = graph.edges.iter().flatten().copied().collect();
    write_array(
        storage,
        &format!("{base}/edges/nodes"),
        &[graph.edges.len() as u64, 2],
        data_type::uint32(),
        FillValue::from(0u32),
        "1",
        &edges,
    )?;
    write_column(
        storage,
        &format!("{base}/edges/radius_um"),
        &graph.radius_um,
        "um",
    )?;
    for (key, d) in &graph.node_data {
        write_column(storage, &format!("{base}/nodes/{key}"), &d.values, &d.unit)?;
    }
    for (key, d) in &graph.edge_data {
        write_column(storage, &format!("{base}/edges/{key}"), &d.values, &d.unit)?;
    }
    Ok(())
}

fn write_points(storage: &Mem, id: &str, set: &PointSet) -> Result<(), GeometryError> {
    let base = format!("/points/{id}");
    let attrs = PointAttrs {
        source: set.source.clone(),
        labels: set.labels.clone(),
    };
    group(storage, &base, to_map(&attrs, &base)?)?;
    write_rows(storage, &format!("{base}/position"), &set.points, "um")?;
    for (key, d) in &set.data {
        write_column(storage, &format!("{base}/{key}"), &d.values, &d.unit)?;
    }
    Ok(())
}

fn write_rows(
    storage: &Mem,
    path: &str,
    rows: &[[f64; 3]],
    units: &str,
) -> Result<(), GeometryError> {
    let flat: Vec<f64> = rows.iter().flatten().copied().collect();
    write_array(
        storage,
        path,
        &[rows.len() as u64, 3],
        data_type::float64(),
        FillValue::from(f64::NAN),
        units,
        &flat,
    )
}

fn write_column(
    storage: &Mem,
    path: &str,
    values: &[f64],
    units: &str,
) -> Result<(), GeometryError> {
    write_array(
        storage,
        path,
        &[values.len() as u64],
        data_type::float64(),
        FillValue::from(f64::NAN),
        units,
        values,
    )
}

/// Writes one array of shape `shape`, chunked in `SHARD_ROWS` rows with the codec chain of the
/// module, its values in C order.
fn write_array<T: Element>(
    storage: &Mem,
    path: &str,
    shape: &[u64],
    dtype: DataType,
    fill: FillValue,
    units: &str,
    values: &[T],
) -> Result<(), GeometryError> {
    let width: Vec<u64> = shape[1..].to_vec();
    let with_rows = |rows: u64| [vec![rows], width.clone()].concat();
    // the subchunks of a shard in C order: by default zarrs places them in the order their
    // encoding ends, which depends on the threads
    let order = CodecSpecificOptions::default().with_option(
        ShardingCodecOptions::default().with_subchunk_write_order(SubchunkWriteOrder::C),
    );
    let array = ArrayBuilder::new(shape.to_vec(), with_rows(SHARD_ROWS), dtype, fill)
        .subchunk_shape(with_rows(SUBCHUNK_ROWS))
        .bytes_to_bytes_codecs(vec![Arc::new(ZstdCodec::new(3, false))])
        .codec_specific_options(order)
        .attributes(Map::from_iter([(
            "units".to_string(),
            Value::String(units.to_string()),
        )]))
        .build(storage.clone(), path)
        .map_err(|e| store_error(path, e))?;
    // without the attribute `_zarrs`, whose version would tie the bytes to the writer's build
    let options = ArrayMetadataOptions::default().with_include_zarrs_metadata(false);
    array
        .store_metadata_opt(&options)
        .map_err(|e| store_error(path, e))?;
    if shape.contains(&0) {
        return Ok(());
    }
    // chunks equal to the fill value (all NaN) are written, so that the NaN read back are the
    // NaN written
    let codec = CodecOptions::default().with_store_empty_chunks(true);
    array
        .store_array_subset_opt(&array.subset_all(), values, &codec)
        .map_err(|e| store_error(path, e))
}

/// The names of the child groups (`groups`) or arrays of the group `path`, sorted.
fn children(storage: &Storage, path: &str, groups: bool) -> Result<Vec<String>, GeometryError> {
    let g = Group::open(storage.clone(), path).map_err(|e| store_error(path, e))?;
    let paths = if groups {
        g.child_group_paths()
    } else {
        g.child_array_paths()
    }
    .map_err(|e| store_error(path, e))?;
    let mut names: Vec<String> = paths
        .iter()
        .filter_map(|p| p.as_str().rsplit('/').next().map(str::to_string))
        .collect();
    names.sort();
    Ok(names)
}

fn group_attrs<T: for<'a> Deserialize<'a>>(
    storage: &Storage,
    path: &str,
) -> Result<T, GeometryError> {
    let g = Group::open(storage.clone(), path).map_err(|e| store_error(path, e))?;
    serde_json::from_value(Value::Object(g.attributes().clone()))
        .map_err(|e| invalid(format!("attributes of '{path}': {e}")))
}

fn read_graph(storage: &Storage, id: &str) -> Result<Graph, GeometryError> {
    let base = format!("/graphs/{id}");
    let attrs: GraphAttrs = group_attrs(storage, &base)?;
    let nodes = read_rows(storage, &format!("{base}/nodes/position"), None)?;
    let n = nodes.len();
    let edges_path = format!("{base}/edges/nodes");
    let flat: Vec<u32> = read_array(storage, &edges_path, 2, None)?.0;
    let edges: Vec<[u32; 2]> = flat.as_chunks::<2>().0.to_vec();
    let radius_um = read_column(
        storage,
        &format!("{base}/edges/radius_um"),
        edges.len(),
        "um",
    )?
    .values;
    let data = |part: &str, len: usize, own: &[&str]| -> Result<_, GeometryError> {
        let mut out = std::collections::BTreeMap::new();
        for key in children(storage, &format!("{base}/{part}"), false)? {
            if !own.contains(&key.as_str()) {
                let d = read_column_any(storage, &format!("{base}/{part}/{key}"), len)?;
                out.insert(key, d);
            }
        }
        Ok(out)
    };
    let node_data = data("nodes", n, &["position"])?;
    let edge_data = data("edges", edges.len(), &["nodes", "radius_um"])?;
    Ok(Graph {
        source: attrs.source,
        tree: attrs.tree,
        inflow: attrs.inflow,
        root: attrs.root,
        nodes,
        edges,
        radius_um,
        node_data,
        edge_data,
    })
}

fn read_points(storage: &Storage, id: &str) -> Result<PointSet, GeometryError> {
    let base = format!("/points/{id}");
    let attrs: PointAttrs = group_attrs(storage, &base)?;
    let points = read_rows(storage, &format!("{base}/position"), None)?;
    if attrs.labels.len() != points.len() {
        return Err(invalid(format!(
            "point set '{id}' has {} points and {} labels",
            points.len(),
            attrs.labels.len()
        )));
    }
    let mut data = std::collections::BTreeMap::new();
    for key in children(storage, &base, false)? {
        if key != "position" {
            let d = read_column_any(storage, &format!("{base}/{key}"), points.len())?;
            data.insert(key, d);
        }
    }
    Ok(PointSet {
        source: attrs.source,
        points,
        labels: attrs.labels,
        data,
    })
}

/// The values of the array `path` of `width` columns (0: one-dimensional) and its units; a
/// length other than `len` (if given) is an error.
fn read_array<T: ElementOwned>(
    storage: &Storage,
    path: &str,
    width: u64,
    len: Option<usize>,
) -> Result<(Vec<T>, String), GeometryError> {
    let array = Array::open(storage.clone(), path).map_err(|e| store_error(path, e))?;
    let shape = array.shape().to_vec();
    let ok = match width {
        0 => shape.len() == 1,
        w => shape.len() == 2 && shape[1] == w,
    };
    if !ok || len.is_some_and(|n| shape[0] != n as u64) {
        return Err(invalid(format!(
            "the array '{path}' has the shape {shape:?}, expected {} columns and {} rows",
            width,
            len.map_or("any".to_string(), |n| n.to_string())
        )));
    }
    let units = array
        .attributes()
        .get("units")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(format!("the array '{path}' has no attribute 'units'")))?
        .to_string();
    if shape.contains(&0) {
        return Ok((Vec::new(), units));
    }
    let values = array
        .retrieve_array_subset::<Vec<T>>(&array.subset_all())
        .map_err(|e| store_error(path, e))?;
    Ok((values, units))
}

fn read_rows(
    storage: &Storage,
    path: &str,
    len: Option<usize>,
) -> Result<Vec<[f64; 3]>, GeometryError> {
    let (flat, units) = read_array::<f64>(storage, path, 3, len)?;
    if units != "um" {
        return Err(invalid(format!(
            "the array '{path}' has the units '{units}', not 'um'"
        )));
    }
    Ok(flat.as_chunks::<3>().0.to_vec())
}

fn read_column(
    storage: &Storage,
    path: &str,
    len: usize,
    units: &str,
) -> Result<Data, GeometryError> {
    let d = read_column_any(storage, path, len)?;
    if d.unit != units {
        return Err(invalid(format!(
            "the array '{path}' has the units '{}', not '{units}'",
            d.unit
        )));
    }
    Ok(d)
}

fn read_column_any(storage: &Storage, path: &str, len: usize) -> Result<Data, GeometryError> {
    let (values, unit) = read_array::<f64>(storage, path, 0, Some(len))?;
    Ok(Data { unit, values })
}
