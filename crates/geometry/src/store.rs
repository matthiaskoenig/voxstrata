//! The geometry store `geometry/1`: a Zarr v3 directory the importer writes and the engines read.
//!
//! The root attribute `voxstrata` is the [`GeometryAttrs`]: the format, the dimension, the
//! frame, the bounds, the sources, the parameters and the provenance. The arrays:
//!
//! - `graphs/<id>/nodes/position` (f64, `[N, 3]`), `graphs/<id>/edges/nodes` (u32, `[E, 2]`),
//!   `graphs/<id>/edges/radius_um` (f64, `[E]`) and one f64 array `[N]` or `[E]` for every datum
//!   of the nodes and of the edges, beside them with the same name; the attributes of the group
//!   `graphs/<id>` hold the source, the tree, the inflow and the root;
//! - `points/<id>/position` (f64, `[P, 3]`), `points/<id>/label` (the label of every point, a
//!   code: u8, `[P]`, where the names number 256 or fewer, else u32) and one f64 array `[P]` for
//!   every datum; the attributes of the group `points/<id>` hold the source, those of
//!   `points/<id>/label` `label_names`, the names the codes index;
//! - `polygons/<id>/areas/points` (f64, `[P, 2]`, the vertices of every ring, ring after ring),
//!   `polygons/<id>/areas/ring_ends` (u64, `[R]`, the end of every ring in `areas/points`),
//!   `polygons/<id>/areas/ends` (u64, `[A]`, the end of every area in the rings),
//!   `polygons/<id>/areas/value` (u32, `[A]`), `polygons/<id>/edges/points` (f64, `[Q, 2]`),
//!   `polygons/<id>/edges/ends` (u64, `[C]`, the end of every chain in `edges/points`) and
//!   `polygons/<id>/edges/value` (u32, `[C]`), and `polygons/<id>/areas/tag` (`[A]`) and
//!   `polygons/<id>/edges/tag` (`[C]`), the tag of every area and of every chain as codes as
//!   the labels of points are, with their names in the array's `tag_names`; the attributes of
//!   the group `polygons/<id>` hold the source and the `meta` of the file;
//! - `rasters/<id>/values` (f64, `[rows, cols]`, rows along y), with the unit of the values as
//!   its `units`; the attributes of the group `rasters/<id>` hold the source, `origin_um` (the
//!   centre of pixel (0, 0)), `spacing_um` (`[dx, dy]`) and the attributes of the source's array.
//!
//! Every array has the attribute `units` (`1` for the codes). Arrays are chunked in 65536 rows,
//! sharded in chunks of 4096 rows, and the values of a raster in tiles of 1024 x 1024 pixels
//! sharded in tiles of 256 x 256; zstd level 3 with a crc32c checksum of the shard index, the
//! subchunks of a shard written in C order and no `_zarrs` attribute in the metadata: the same
//! values give the same files, whatever the threads' order.
//!
//! The root lists every group and array below it in Zarr v3 inline consolidated metadata, as
//! zarr-python writes it: `consolidated_metadata` beside the attributes, `{"kind": "inline",
//! "must_understand": false, "metadata": {...}}`, `metadata` holding each node's `zarr.json` by
//! its path relative to the root (no leading `/`), in the order of the paths. A reader that
//! cannot list a directory (a browser over HTTP) finds the whole store in one read; [`read()`]
//! refuses a store whose listing disagrees with its nodes.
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
use zarrs::group::{Group, GroupBuilder, GroupMetadata};
use zarrs::metadata::v3::{AdditionalFieldV3, AdditionalFieldsV3};
use zarrs::storage::store::MemoryStore;
use zarrs::storage::{ListableStorageTraits, ReadableStorageTraits};

use contracts::{AreaPolygon, EdgeChain};

use crate::{Data, Geometry, GeometryError, Graph, Params, PointSet, PolygonSet, Raster};

/// Rows of a chunk (a shard of the sharding codec).
const SHARD_ROWS: u64 = 65_536;
/// Rows of a subchunk, the unit of compression inside a shard.
const SUBCHUNK_ROWS: u64 = 4_096;
/// Pixels of the side of a chunk of a raster (a shard of the sharding codec): a raster of a whole
/// section (thousands of pixels each way) is tiled in both dimensions, not in rows of its width.
const SHARD_TILE: u64 = 1_024;
/// Pixels of the side of a subchunk of a raster, the unit of compression inside a shard.
const SUBCHUNK_TILE: u64 = 256;
/// The key of the root attributes.
const ROOT_KEY: &str = "voxstrata";
/// The field of the root metadata that lists every node below the root: Zarr v3 inline
/// consolidated metadata.
const LISTING_KEY: &str = "consolidated_metadata";
/// The end of the key of the metadata of a node below the root.
const META_SUFFIX: &str = "/zarr.json";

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

/// The attributes of the group of a point set; the labels of the points are the array `label`.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PointAttrs {
    source: String,
}

/// The attributes of the group of a polygon set: the `meta` of its file. The tags of its areas
/// and chains are the arrays `areas/tag` and `edges/tag`.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PolygonAttrs {
    source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    meta: Option<Value>,
}

/// The array of the labels of a point set, beside its positions.
const LABEL: &str = "label";
/// The attribute of the array of labels of a point set that names its codes.
const LABEL_NAMES: &str = "label_names";
/// The attribute of an array of tags of a polygon set that names its codes.
const TAG_NAMES: &str = "tag_names";
/// The most names whose codes are stored as u8.
const U8_NAMES: usize = 256;

/// The attributes of the group of a raster: its place in the frame and the attributes of the
/// source's array.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RasterAttrs {
    source: String,
    origin_um: [f64; 2],
    spacing_um: [f64; 2],
    attributes: Map<String, Value>,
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
            slide: g.slide.clone(),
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
    group(&storage, "/graphs", Map::new())?;
    group(&storage, "/points", Map::new())?;
    group(&storage, "/polygons", Map::new())?;
    group(&storage, "/rasters", Map::new())?;

    for (id, graph) in &g.graphs {
        write_graph(&storage, id, graph)?;
    }
    for (id, set) in &g.points {
        write_points(&storage, id, set)?;
    }
    for (id, set) in &g.polygons {
        write_polygons(&storage, id, set)?;
    }
    for (id, raster) in &g.rasters {
        write_raster(&storage, id, raster)?;
    }
    // the root last, as it lists every node written before it; the listing is built here
    // rather than by zarrs (`Node::consolidate_metadata`), whose map is a `HashMap`: its order,
    // and so the bytes of the root, would change from one write to the next
    let listing = AdditionalFieldV3::new(
        Map::from_iter([
            ("kind".to_string(), Value::String("inline".to_string())),
            (
                "metadata".to_string(),
                Value::Object(nodes(&*storage, "/")?.into_iter().collect()),
            ),
        ]),
        false,
    );
    GroupBuilder::new()
        .attributes(Map::from_iter([(ROOT_KEY.to_string(), value)]))
        .additional_fields(AdditionalFieldsV3::from([(
            LISTING_KEY.to_string(),
            listing,
        )]))
        .build(storage.clone(), "/")
        .and_then(|g| g.store_metadata().map_err(Into::into))
        .map_err(|e| store_error("/", e))?;
    publish(&storage, dir)
}

/// The metadata (`zarr.json`) of every node below the root of `storage`, by its path relative to
/// the root, in the order of the paths: what the root lists.
fn nodes<S: ?Sized + ReadableStorageTraits + ListableStorageTraits>(
    storage: &S,
    shown: &str,
) -> Result<std::collections::BTreeMap<String, Value>, GeometryError> {
    let mut nodes = std::collections::BTreeMap::new();
    for key in storage.list().map_err(|e| store_error(shown, e))? {
        let Some(node) = key.as_str().strip_suffix(META_SUFFIX) else {
            continue;
        };
        let bytes = storage
            .get(&key)
            .map_err(|e| store_error(key.as_str(), e))?
            .ok_or_else(|| store_error(key.as_str(), "key vanished from the store"))?;
        let meta = serde_json::from_slice(&bytes).map_err(|e| store_error(key.as_str(), e))?;
        nodes.insert(node.to_string(), meta);
    }
    Ok(nodes)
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

/// Reads the geometry store in `dir`. What [`write()`] refuses to store is refused on read too
/// (the same checks), so a store edited by hand, such as a raster with a spacing of 0, is not
/// taken.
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
    let mut polygons = std::collections::BTreeMap::new();
    for id in children(&storage, "/polygons", true)? {
        polygons.insert(id.clone(), read_polygons(&storage, &id)?);
    }
    let mut rasters = std::collections::BTreeMap::new();
    for id in children(&storage, "/rasters", true)? {
        rasters.insert(id.clone(), read_raster(&storage, &id)?);
    }
    let g = Geometry {
        dimension: attrs.dimension,
        bounds_um: attrs.bounds_um,
        sources: attrs.sources,
        graphs,
        points,
        polygons,
        rasters,
        slide: attrs.frame.slide,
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
    };
    check(&g)?;
    check_listing(&storage, &root, &shown)?;
    Ok(g)
}

/// Refuses a store whose root does not list its nodes as they are: a node whose metadata differs
/// from its listing, a node not listed, a listed node the store lacks, or no listing at all.
/// Checked after the nodes are read, so a node refused by itself is refused with its own reason.
fn check_listing(
    storage: &Storage,
    root: &Group<FilesystemStore>,
    shown: &str,
) -> Result<(), GeometryError> {
    let listed = match root.metadata() {
        GroupMetadata::V3(meta) => meta
            .additional_fields
            .get(LISTING_KEY)
            .and_then(|f| f.as_value().get("metadata"))
            .and_then(Value::as_object),
        GroupMetadata::V2(_) => None,
    }
    .ok_or_else(|| {
        invalid(format!(
            "'{shown}' lists no nodes in its root ('{LISTING_KEY}' with 'metadata')"
        ))
    })?;
    let nodes = nodes(&**storage, shown)?;
    for (node, meta) in &nodes {
        match listed.get(node) {
            None => {
                return Err(invalid(format!(
                    "'{shown}': the node '{node}' is not listed in the root"
                )));
            }
            Some(entry) if entry != meta => {
                return Err(invalid(format!(
                    "'{shown}': the node '{node}' differs from its listing in the root"
                )));
            }
            Some(_) => {}
        }
    }
    if let Some(node) = listed.keys().find(|k| !nodes.contains_key(k.as_str())) {
        return Err(invalid(format!(
            "'{shown}': the node '{node}' is listed in the root and not in the store"
        )));
    }
    Ok(())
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
/// data of the wrong length, indices outside the nodes, a raster whose values do not fill its
/// shape or whose place is no grid (an origin not finite, a spacing not finite and > 0).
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
        check_data(
            &format!("point set '{id}'"),
            &set.data,
            n,
            &["position", LABEL],
        )?;
    }
    for id in g.polygons.keys() {
        name(id, "polygon set id")?;
    }
    for (id, raster) in &g.rasters {
        name(id, "raster id")?;
        let [rows, cols] = raster.shape;
        if rows.checked_mul(cols) != Some(raster.values.len()) {
            return Err(invalid(format!(
                "raster '{id}' has {} values for {rows} x {cols} pixels",
                raster.values.len()
            )));
        }
        if !raster.origin_um.iter().all(|v| v.is_finite()) {
            return Err(invalid(format!(
                "raster '{id}' has the origin {:?} um, not finite",
                raster.origin_um
            )));
        }
        if !raster.spacing_um.iter().all(|v| v.is_finite() && *v > 0.0) {
            return Err(invalid(format!(
                "raster '{id}' has the spacing {:?} um, not finite and > 0",
                raster.spacing_um
            )));
        }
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
        units("1"),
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
    };
    group(storage, &base, to_map(&attrs, &base)?)?;
    write_rows(storage, &format!("{base}/position"), &set.points, "um")?;
    write_names(
        storage,
        &format!("{base}/{LABEL}"),
        LABEL_NAMES,
        &set.labels,
    )?;
    for (key, d) in &set.data {
        write_column(storage, &format!("{base}/{key}"), &d.values, &d.unit)?;
    }
    Ok(())
}

fn write_polygons(storage: &Mem, id: &str, set: &PolygonSet) -> Result<(), GeometryError> {
    let base = format!("/polygons/{id}");
    let attrs = PolygonAttrs {
        source: set.source.clone(),
        meta: set.meta.clone(),
    };
    group(storage, &base, to_map(&attrs, &base)?)?;
    group(storage, &format!("{base}/areas"), Map::new())?;
    group(storage, &format!("{base}/edges"), Map::new())?;

    let rings = set.areas.iter().flat_map(|a| &a.rings);
    let points: Vec<[f64; 2]> = rings.clone().flatten().copied().collect();
    let ring_ends = ends(rings.map(Vec::len));
    let area_ends = ends(set.areas.iter().map(|a| a.rings.len()));
    let area_values: Vec<u32> = set.areas.iter().map(|a| a.value).collect();
    write_points_2d(storage, &format!("{base}/areas/points"), &points)?;
    write_u64(storage, &format!("{base}/areas/ring_ends"), &ring_ends)?;
    write_u64(storage, &format!("{base}/areas/ends"), &area_ends)?;
    write_u32(storage, &format!("{base}/areas/value"), &area_values)?;
    let area_tags: Vec<String> = set.areas.iter().map(|a| a.tag.clone()).collect();
    write_names(storage, &format!("{base}/areas/tag"), TAG_NAMES, &area_tags)?;

    let points: Vec<[f64; 2]> = set.edges.iter().flat_map(|c| &c.points).copied().collect();
    let chain_ends = ends(set.edges.iter().map(|c| c.points.len()));
    let chain_values: Vec<u32> = set.edges.iter().map(|c| c.value).collect();
    write_points_2d(storage, &format!("{base}/edges/points"), &points)?;
    write_u64(storage, &format!("{base}/edges/ends"), &chain_ends)?;
    write_u32(storage, &format!("{base}/edges/value"), &chain_values)?;
    let chain_tags: Vec<String> = set.edges.iter().map(|c| c.tag.clone()).collect();
    write_names(
        storage,
        &format!("{base}/edges/tag"),
        TAG_NAMES,
        &chain_tags,
    )
}

/// Writes the name of every element, `names`, as the array `path` of codes: the index of each
/// name in the names sorted and each once, which the array's attribute `key` holds. The codes
/// are u8 where the names number [`U8_NAMES`] or fewer, else u32: the names are not repeated
/// per element in metadata, which the root lists ([`LISTING_KEY`]) and every reader parses.
fn write_names(
    storage: &Mem,
    path: &str,
    key: &str,
    names: &[String],
) -> Result<(), GeometryError> {
    let vocabulary: Vec<&String> = names
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let code = |name: &String| {
        vocabulary
            .binary_search(&name)
            .expect("a name of the names") as u32
    };
    let attributes = Map::from_iter([
        ("units".to_string(), Value::String("1".to_string())),
        (
            key.to_string(),
            Value::Array(
                vocabulary
                    .iter()
                    .map(|n| Value::String((*n).clone()))
                    .collect(),
            ),
        ),
    ]);
    let shape = [names.len() as u64];
    if vocabulary.len() <= U8_NAMES {
        let codes: Vec<u8> = names.iter().map(|n| code(n) as u8).collect();
        write_array(
            storage,
            path,
            &shape,
            data_type::uint8(),
            FillValue::from(0u8),
            attributes,
            &codes,
        )
    } else {
        let codes: Vec<u32> = names.iter().map(code).collect();
        write_array(
            storage,
            path,
            &shape,
            data_type::uint32(),
            FillValue::from(0u32),
            attributes,
            &codes,
        )
    }
}

/// The end of every part in the concatenation of parts of the lengths `lengths`.
fn ends(lengths: impl Iterator<Item = usize>) -> Vec<u64> {
    lengths
        .scan(0u64, |end, n| {
            *end += n as u64;
            Some(*end)
        })
        .collect()
}

fn write_raster(storage: &Mem, id: &str, raster: &Raster) -> Result<(), GeometryError> {
    let base = format!("/rasters/{id}");
    let attrs = RasterAttrs {
        source: raster.source.clone(),
        origin_um: raster.origin_um,
        spacing_um: raster.spacing_um,
        attributes: raster.attributes.clone(),
    };
    group(storage, &base, to_map(&attrs, &base)?)?;
    let [rows, cols] = raster.shape.map(|n| n as u64);
    write_chunked(
        storage,
        &format!("{base}/values"),
        &[rows, cols],
        vec![SHARD_TILE, SHARD_TILE],
        vec![SUBCHUNK_TILE, SUBCHUNK_TILE],
        data_type::float64(),
        FillValue::from(f64::NAN),
        units(&raster.unit),
        &raster.values,
    )
}

fn write_points_2d(storage: &Mem, path: &str, points: &[[f64; 2]]) -> Result<(), GeometryError> {
    let flat: Vec<f64> = points.iter().flatten().copied().collect();
    write_array(
        storage,
        path,
        &[points.len() as u64, 2],
        data_type::float64(),
        FillValue::from(f64::NAN),
        units("um"),
        &flat,
    )
}

fn write_u64(storage: &Mem, path: &str, values: &[u64]) -> Result<(), GeometryError> {
    write_array(
        storage,
        path,
        &[values.len() as u64],
        data_type::uint64(),
        FillValue::from(0u64),
        units("1"),
        values,
    )
}

fn write_u32(storage: &Mem, path: &str, values: &[u32]) -> Result<(), GeometryError> {
    write_array(
        storage,
        path,
        &[values.len() as u64],
        data_type::uint32(),
        FillValue::from(0u32),
        units("1"),
        values,
    )
}

fn write_rows(
    storage: &Mem,
    path: &str,
    rows: &[[f64; 3]],
    unit: &str,
) -> Result<(), GeometryError> {
    let flat: Vec<f64> = rows.iter().flatten().copied().collect();
    write_array(
        storage,
        path,
        &[rows.len() as u64, 3],
        data_type::float64(),
        FillValue::from(f64::NAN),
        units(unit),
        &flat,
    )
}

fn write_column(
    storage: &Mem,
    path: &str,
    values: &[f64],
    unit: &str,
) -> Result<(), GeometryError> {
    write_array(
        storage,
        path,
        &[values.len() as u64],
        data_type::float64(),
        FillValue::from(f64::NAN),
        units(unit),
        values,
    )
}

/// The attributes of an array whose values are in `units`.
fn units(units: &str) -> Map<String, Value> {
    Map::from_iter([("units".to_string(), Value::String(units.to_string()))])
}

/// Writes one array of shape `shape` with the attributes `attributes`, chunked in `SHARD_ROWS`
/// rows with the codec chain of the module, its values in C order.
fn write_array<T: Element>(
    storage: &Mem,
    path: &str,
    shape: &[u64],
    dtype: DataType,
    fill: FillValue,
    attributes: Map<String, Value>,
    values: &[T],
) -> Result<(), GeometryError> {
    let width: Vec<u64> = shape[1..].to_vec();
    let with_rows = |rows: u64| [vec![rows], width.clone()].concat();
    write_chunked(
        storage,
        path,
        shape,
        with_rows(SHARD_ROWS),
        with_rows(SUBCHUNK_ROWS),
        dtype,
        fill,
        attributes,
        values,
    )
}

/// Writes one array of shape `shape` with the attributes `attributes` in chunks (shards) of
/// `chunk` and subchunks of `subchunk` with the codec chain of the module, its values in C order.
#[allow(clippy::too_many_arguments)]
fn write_chunked<T: Element>(
    storage: &Mem,
    path: &str,
    shape: &[u64],
    chunk: Vec<u64>,
    subchunk: Vec<u64>,
    dtype: DataType,
    fill: FillValue,
    attributes: Map<String, Value>,
    values: &[T],
) -> Result<(), GeometryError> {
    // the subchunks of a shard in C order: by default zarrs places them in the order their
    // encoding ends, which depends on the threads
    let order = CodecSpecificOptions::default().with_option(
        ShardingCodecOptions::default().with_subchunk_write_order(SubchunkWriteOrder::C),
    );
    let array = ArrayBuilder::new(shape.to_vec(), chunk, dtype, fill)
        .subchunk_shape(subchunk)
        .bytes_to_bytes_codecs(vec![Arc::new(ZstdCodec::new(3, false))])
        .codec_specific_options(order)
        .attributes(attributes)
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
    let flat: Vec<u32> = read_array(storage, &edges_path, Some(2), None)?.0;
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
    let labels = read_names(
        storage,
        &format!("{base}/{LABEL}"),
        LABEL_NAMES,
        points.len(),
    )?;
    let mut data = std::collections::BTreeMap::new();
    for key in children(storage, &base, false)? {
        if key != "position" && key != LABEL {
            let d = read_column_any(storage, &format!("{base}/{key}"), points.len())?;
            data.insert(key, d);
        }
    }
    Ok(PointSet {
        source: attrs.source,
        points,
        labels,
        data,
    })
}

fn read_polygons(storage: &Storage, id: &str) -> Result<PolygonSet, GeometryError> {
    let base = format!("/polygons/{id}");
    let attrs: PolygonAttrs = group_attrs(storage, &base)?;

    let points = read_points_2d(storage, &format!("{base}/areas/points"))?;
    let ring_ends = read_ends(storage, &format!("{base}/areas/ring_ends"), points.len())?;
    let area_ends = read_ends(storage, &format!("{base}/areas/ends"), ring_ends.len())?;
    let areas_n = area_ends.len();
    let area_values: Vec<u32> =
        read_array(storage, &format!("{base}/areas/value"), None, Some(areas_n))?.0;
    let area_tags = read_names(storage, &format!("{base}/areas/tag"), TAG_NAMES, areas_n)?;
    let rings: Vec<Vec<[f64; 2]>> = parts(&ring_ends).map(|r| points[r].to_vec()).collect();
    let areas = parts(&area_ends)
        .zip(area_tags)
        .zip(area_values)
        .map(|((r, tag), value)| AreaPolygon {
            tag,
            value,
            rings: rings[r].to_vec(),
        })
        .collect();

    let points = read_points_2d(storage, &format!("{base}/edges/points"))?;
    let chain_ends = read_ends(storage, &format!("{base}/edges/ends"), points.len())?;
    let chains_n = chain_ends.len();
    let chain_values: Vec<u32> = read_array(
        storage,
        &format!("{base}/edges/value"),
        None,
        Some(chains_n),
    )?
    .0;
    let edge_tags = read_names(storage, &format!("{base}/edges/tag"), TAG_NAMES, chains_n)?;
    let edges = parts(&chain_ends)
        .zip(edge_tags)
        .zip(chain_values)
        .map(|((r, tag), value)| EdgeChain {
            tag,
            value,
            points: points[r].to_vec(),
        })
        .collect();
    Ok(PolygonSet {
        source: attrs.source,
        areas,
        edges,
        meta: attrs.meta,
    })
}

/// The name of every element of the array `path` of `len` codes ([`write_names`]): the names in
/// its attribute `key`, the codes u8 or u32, with the units `1`. A code past the names is an
/// error.
fn read_names(
    storage: &Storage,
    path: &str,
    key: &str,
    len: usize,
) -> Result<Vec<String>, GeometryError> {
    let array = Array::open(storage.clone(), path).map_err(|e| store_error(path, e))?;
    let names: Vec<String> = array
        .attributes()
        .get(key)
        .and_then(|names| serde_json::from_value(names.clone()).ok())
        .ok_or_else(|| {
            invalid(format!(
                "the array '{path}' has no attribute '{key}' of names"
            ))
        })?;
    let (codes, unit): (Vec<u32>, String) = if array.data_type().fixed_size() == Some(1) {
        let (codes, unit) = read_array::<u8>(storage, path, None, Some(len))?;
        (codes.into_iter().map(u32::from).collect(), unit)
    } else {
        read_array::<u32>(storage, path, None, Some(len))?
    };
    if unit != "1" {
        return Err(invalid(format!(
            "the array '{path}' has the units '{unit}', not '1'"
        )));
    }
    codes
        .into_iter()
        .map(|code| {
            names.get(code as usize).cloned().ok_or_else(|| {
                invalid(format!(
                    "the array '{path}' holds the code {code}, past its {} names",
                    names.len()
                ))
            })
        })
        .collect()
}

/// The ranges of the parts in a concatenation whose ends are `ends`.
fn parts(ends: &[u64]) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let starts = std::iter::once(0).chain(ends.iter().copied());
    starts.zip(ends).map(|(a, &b)| a as usize..b as usize)
}

/// The ends of the u64 array `path`, the ends of parts of a concatenation of `total` elements:
/// not decreasing, the last `total` (none if `total` is 0).
fn read_ends(storage: &Storage, path: &str, total: usize) -> Result<Vec<u64>, GeometryError> {
    let ends: Vec<u64> = read_array(storage, path, None, None)?.0;
    let increasing = ends.windows(2).all(|w| w[0] <= w[1]);
    let last = ends.last().copied().unwrap_or(0);
    if !increasing || last != total as u64 {
        return Err(invalid(format!(
            "the array '{path}' holds no ends of {total} elements: it decreases or ends at {last}"
        )));
    }
    Ok(ends)
}

fn read_points_2d(storage: &Storage, path: &str) -> Result<Vec<[f64; 2]>, GeometryError> {
    let (flat, units) = read_array::<f64>(storage, path, Some(2), None)?;
    if units != "um" {
        return Err(invalid(format!(
            "the array '{path}' has the units '{units}', not 'um'"
        )));
    }
    Ok(flat.as_chunks::<2>().0.to_vec())
}

fn read_raster(storage: &Storage, id: &str) -> Result<Raster, GeometryError> {
    let base = format!("/rasters/{id}");
    let attrs: RasterAttrs = group_attrs(storage, &base)?;
    let path = format!("{base}/values");
    let array = Array::open(storage.clone(), &path).map_err(|e| store_error(&path, e))?;
    let &[rows, cols] = array.shape() else {
        return Err(invalid(format!(
            "the array '{path}' has the shape {:?}, expected rows and columns",
            array.shape()
        )));
    };
    let (values, unit) = read_array::<f64>(storage, &path, Some(cols), Some(rows as usize))?;
    Ok(Raster {
        source: attrs.source,
        shape: [rows as usize, cols as usize],
        origin_um: attrs.origin_um,
        spacing_um: attrs.spacing_um,
        unit,
        values,
        attributes: attrs.attributes,
    })
}

/// The values of the array `path` of `width` columns (`None`: one-dimensional) and its units; a
/// length other than `len` (if given) is an error.
fn read_array<T: ElementOwned>(
    storage: &Storage,
    path: &str,
    width: Option<u64>,
    len: Option<usize>,
) -> Result<(Vec<T>, String), GeometryError> {
    let array = Array::open(storage.clone(), path).map_err(|e| store_error(path, e))?;
    let shape = array.shape().to_vec();
    let ok = match width {
        None => shape.len() == 1,
        Some(w) => shape.len() == 2 && shape[1] == w,
    };
    if !ok || len.is_some_and(|n| shape[0] != n as u64) {
        return Err(invalid(format!(
            "the array '{path}' has the shape {shape:?}, expected {} columns and {} rows",
            width.map_or("no".to_string(), |w| w.to_string()),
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
    let (flat, units) = read_array::<f64>(storage, path, Some(3), len)?;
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
    let (values, unit) = read_array::<f64>(storage, path, None, Some(len))?;
    Ok(Data { unit, values })
}
