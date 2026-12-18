//! The importer of a raster source: a 2D Zarr v3 array (slideviz's maps of a slide field, such as
//! the zonation, the CYP2E1 stain and the necrosis) as the raster of the source on its own pixel
//! grid, placed in um in the frame of the model.
//!
//! The values are the ones `maps::Map::read` reads from the same array, bit for bit: a float32
//! pixel is widened to f64, a pixel equal to `no_value` (matched in the array's own precision)
//! and a NaN pixel are NaN. Integer arrays of up to 32 bits are widened exactly too. The pixels
//! are not resampled: a transform may only scale the grid uniformly and move it, so the raster
//! stays on its pixel grid in the model frame. The attributes of the array (the exporter's
//! provenance) are kept verbatim.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use contracts::GeometrySource;
use contracts::model::{Source, SourceKind};
use zarrs::array::{Array, ElementOwned, data_type};
use zarrs::filesystem::FilesystemStore;
use zarrs::plugin::ZarrVersion;

use crate::provenance::file_record;
use crate::units::Unit;
use crate::{Geometry, GeometryError, Raster, Transform};

/// Imports the raster source `source`, whose array is `path` (already resolved), into `into`:
/// the raster `<source id>` and the record of the source with the files it read.
///
/// A Zarr array has no physical pixel size of its own, so the source states it: `units.length`
/// `px` with `units.um_per_px`. `origin_um` is the centre of pixel (row 0, col 0) in um, rows
/// along y and columns along x, as the maps of a scene place it. The transform, if any, must be
/// a uniform positive scale and a translation (axis-aligned): it moves the origin and scales the
/// spacing; a rotation, a reflection, a shear or a non-uniform scale would take the pixels off
/// their grid and is refused. The values are converted from `value_unit` to the reference unit of
/// its dimension; a unit of factor 1 keeps their bits. A `.vti` file is refused, as no importer
/// reads one yet. Nothing is written into the geometry before the whole array is read.
pub fn import(source: &Source, path: &Path, into: &mut Geometry) -> Result<(), GeometryError> {
    let id = &source.id;
    let invalid = |message: String| GeometryError::Source {
        id: id.clone(),
        message,
    };
    let SourceKind::Raster {
        origin_um,
        no_value,
        value_unit,
        ..
    } = &source.kind
    else {
        return Err(invalid(format!(
            "kind {} is not a raster source",
            source.kind.name()
        )));
    };
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("vti"))
    {
        return Err(invalid(
            "kind raster from a .vti file is not imported yet".to_string(),
        ));
    }
    if into.dimension != 2 {
        return Err(invalid(format!(
            "a Zarr raster is 2D, the model is {}D",
            into.dimension
        )));
    }
    let length = &source.units.length;
    if length != "px" {
        return Err(invalid(format!(
            "a Zarr array has no physical pixel size of its own: units.length must be px with \
             units.um_per_px, got '{length}'"
        )));
    }
    let um_per_px = source.units.um_per_px.ok_or_else(|| {
        invalid("units.length px needs units.um_per_px, the size of a pixel".to_string())
    })?;
    if !(um_per_px.is_finite() && um_per_px > 0.0) {
        return Err(invalid(format!(
            "units.um_per_px must be > 0 and finite, got {um_per_px}"
        )));
    }
    let origin: [f64; 2] = match origin_um.as_slice() {
        &[x, y] if x.is_finite() && y.is_finite() => [x, y],
        other => {
            return Err(invalid(format!(
                "origin_um must be 2 finite values [x, y], got {other:?}"
            )));
        }
    };
    if let Some(v) = no_value
        && !v.is_finite()
    {
        return Err(invalid(format!("no_value must be finite, got {v}")));
    }
    let unit = Unit::parse(value_unit).map_err(|e| invalid(format!("value_unit: {e}")))?;
    let transform = (source.transform.as_ref())
        .map(|t| Transform::from_spec(t, into.dimension))
        .transpose()
        .map_err(|e| invalid(e.to_string()))?;
    let (origin_um, spacing_um) = match &transform {
        None => (origin, [um_per_px; 2]),
        Some(t) => {
            let scale = axis_aligned_scale(t).ok_or_else(|| {
                invalid(
                    "the transform of a raster must be axis-aligned: a uniform scale > 0 and a \
                     translation, without rotation, reflection or shear, so the pixels stay on \
                     their grid"
                        .to_string(),
                )
            })?;
            let q = t.apply([origin[0], origin[1], 0.0]);
            let placed = ([q[0], q[1]], [scale * um_per_px; 2]);
            if !(placed.0.iter().chain(&placed.1)).all(|v| v.is_finite()) {
                return Err(invalid(format!(
                    "the transform takes the raster to origin {:?} um and spacing {:?} um, \
                     which are not finite",
                    placed.0, placed.1
                )));
            }
            placed
        }
    };

    let dir = path.canonicalize().map_err(|e| {
        invalid(format!(
            "cannot read the Zarr array '{}': {e}",
            path.display()
        ))
    })?;
    let Pixels {
        shape,
        mut values,
        attributes,
    } = read(&dir, *no_value)
        .map_err(|message| invalid(format!("the Zarr array '{}': {message}", path.display())))?;
    let files = array_files(&dir).map_err(&invalid)?;

    if into.sources.iter().any(|s| &s.id == id) || into.rasters.contains_key(id) {
        return Err(invalid(
            "the geometry holds a source or raster of this id already".to_string(),
        ));
    }
    if unit.to_reference(1.0) != 1.0 {
        for v in &mut values {
            *v = unit.to_reference(*v);
        }
    }
    into.rasters.insert(
        id.clone(),
        Raster {
            source: id.clone(),
            shape,
            origin_um,
            spacing_um,
            unit: unit.reference_name().to_string(),
            values,
            attributes,
        },
    );
    into.sources.push(GeometrySource {
        id: id.clone(),
        kind: "raster".to_string(),
        files,
        length_unit: length.clone(),
        transform: transform.map(|t| t.to_matrix()),
        columns: None,
    });
    Ok(())
}

/// The factor `s` of a transform whose linear part on the plane is exactly `s` times the
/// identity with `s > 0` and finite, or `None`. Exact: the scale and translation of a `model/1`
/// transform without rotation give exact zeros off the diagonal.
fn axis_aligned_scale(t: &Transform) -> Option<f64> {
    let m = t.to_matrix();
    let s = m[0][0];
    (s.is_finite() && s > 0.0 && m[1][1] == s && m[0][1] == 0.0 && m[1][0] == 0.0).then_some(s)
}

/// What [`read`] takes from a Zarr array.
struct Pixels {
    /// The number of rows and of columns.
    shape: [usize; 2],
    /// The values, row after row; NaN for `no_value` and NaN pixels.
    values: Vec<f64>,
    /// The attributes of the array verbatim.
    attributes: serde_json::Map<String, serde_json::Value>,
}

/// The pixels of the 2D Zarr v3 array in `dir`, or what is wrong with it.
fn read(dir: &Path, no_value: Option<f64>) -> Result<Pixels, String> {
    let store = Arc::new(FilesystemStore::new(dir).map_err(|e| e.to_string())?);
    let array = Array::open(store, "/").map_err(|e| e.to_string())?;
    let shape = array.shape();
    let &[rows, cols] = shape else {
        return Err(format!("the array has shape {shape:?}, a raster is 2D"));
    };
    if rows == 0 || cols == 0 {
        return Err(format!("the array has shape {shape:?}, it holds no pixel"));
    }
    let size = |n: u64| usize::try_from(n).map_err(|_| format!("shape {shape:?} is too large"));
    let shape = [size(rows)?, size(cols)?];

    let dt = array.data_type().clone();
    // No-value pixels are matched in the array's own precision, before widening, as
    // `maps::Map::read` matches them: a float32 pixel against `no_value` as f32. An integer
    // pixel is matched widened, which is exact.
    let matches = |p: f64| no_value == Some(p);
    let values = if dt == data_type::float64() {
        widen::<f64>(&array, |p| p, matches)
    } else if dt == data_type::float32() {
        let nv = no_value.map(|v| v as f32);
        widen::<f32>(&array, f64::from, |p| Some(p) == nv)
    } else if dt == data_type::int8() {
        widen::<i8>(&array, f64::from, |p| matches(f64::from(p)))
    } else if dt == data_type::int16() {
        widen::<i16>(&array, f64::from, |p| matches(f64::from(p)))
    } else if dt == data_type::int32() {
        widen::<i32>(&array, f64::from, |p| matches(f64::from(p)))
    } else if dt == data_type::uint8() {
        widen::<u8>(&array, f64::from, |p| matches(f64::from(p)))
    } else if dt == data_type::uint16() {
        widen::<u16>(&array, f64::from, |p| matches(f64::from(p)))
    } else if dt == data_type::uint32() {
        widen::<u32>(&array, f64::from, |p| matches(f64::from(p)))
    } else {
        let name = (dt.name(ZarrVersion::V3)).map_or_else(|| dt.to_string(), |n| n.into_owned());
        return Err(format!(
            "data type {name} is not read: a raster is float32, float64, int8, int16, int32, \
             uint8, uint16 or uint32 (a wider integer is not exact as f64)"
        ));
    }?;
    Ok(Pixels {
        shape,
        values,
        attributes: array.attributes().clone(),
    })
}

/// Every pixel of `array` as f64 by `to_f64`, NaN where `no_value` holds.
fn widen<T: ElementOwned + Copy>(
    array: &Array<FilesystemStore>,
    to_f64: impl Fn(T) -> f64,
    no_value: impl Fn(T) -> bool,
) -> Result<Vec<f64>, String> {
    let pixels =
        (array.retrieve_array_subset::<Vec<T>>(&array.subset_all())).map_err(|e| e.to_string())?;
    Ok((pixels.into_iter())
        .map(|p| if no_value(p) { f64::NAN } else { to_f64(p) })
        .collect())
}

/// The records of the files of the array in `dir`: its `zarr.json` first, then its chunk files
/// (the ones that exist: a missing chunk is the fill value) in path order. The chunk files are
/// found by listing the directory that holds them (`c/` for the default chunk key encoding with
/// `/`, the array's own for the others), so the cost grows with the files, not with the chunk
/// grid; an entry is a chunk file if its name is the key of a chunk of the grid. Other files
/// beside them, such as a `.DS_Store`, are not part of the array and not recorded. An error is
/// the message of what failed with which file.
fn array_files(dir: &Path) -> Result<Vec<contracts::GeometryFile>, String> {
    let metadata = dir.join("zarr.json");
    let shown = |e: &dyn std::fmt::Display| format!("'{}': {e}", metadata.display());
    let bytes = std::fs::read(&metadata).map_err(|e| shown(&e))?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| shown(&e))?;
    let grid = ChunkGrid::of(&json).map_err(|e| shown(&e))?;
    let mut chunks = Vec::new();
    let (start, depth) = match (grid.prefix, grid.separator) {
        ("c", '/') => (dir.join("c"), grid.counts.len()),
        (_, '/') => (dir.to_path_buf(), grid.counts.len()),
        _ => (dir.to_path_buf(), 1),
    };
    grid.list(dir, &start, depth, &mut chunks)?;
    chunks.sort();
    std::iter::once(metadata.as_path())
        .chain(chunks.iter().map(PathBuf::as_path))
        .map(|p| file_record(p).map_err(|e| e.to_string()))
        .collect()
}

/// The regular chunk grid of an array and the keys of its chunks.
struct ChunkGrid {
    /// `c` for the default chunk key encoding, empty for `v2`.
    prefix: &'static str,
    /// `/` or `.`, the separator of the parts of a key.
    separator: char,
    /// The number of chunks along each axis.
    counts: Vec<u64>,
}

impl ChunkGrid {
    /// The chunk grid of the array of `metadata` (its `zarr.json`): the default chunk key
    /// encoding (`c/0/1` with `/`, `c.0.1` with `.`) or the `v2` encoding (`0.1` or `0/1`). A
    /// chunk grid or an encoding other than these is refused.
    fn of(metadata: &serde_json::Value) -> Result<Self, String> {
        let grid = &metadata["chunk_grid"];
        if grid["name"] != "regular" {
            return Err(format!(
                "chunk grid {} is not handled, only regular",
                grid["name"]
            ));
        }
        let shape = dims(&metadata["shape"]).ok_or("the shape is not a list of sizes")?;
        let chunk = dims(&grid["configuration"]["chunk_shape"]).ok_or("no regular chunk_shape")?;
        if chunk.len() != shape.len() || chunk.contains(&0) {
            return Err(format!(
                "chunk_shape {chunk:?} does not fit the shape {shape:?}"
            ));
        }
        let encoding = &metadata["chunk_key_encoding"];
        let name = encoding["name"].as_str().unwrap_or_default();
        let (prefix, default_separator) = match name {
            "default" => ("c", '/'),
            "v2" => ("", '.'),
            other => return Err(format!("chunk key encoding '{other}' is not handled")),
        };
        let separator = match encoding["configuration"]["separator"].as_str() {
            None => default_separator,
            Some("/") => '/',
            Some(".") => '.',
            Some(other) => return Err(format!("chunk key separator '{other}' is not handled")),
        };
        let counts = shape
            .iter()
            .zip(&chunk)
            .map(|(n, c)| n.div_ceil(*c))
            .collect();
        Ok(Self {
            prefix,
            separator,
            counts,
        })
    }

    /// Whether `key`, a path under the array's directory with `/` between its parts, is the key
    /// of a chunk of the grid: the prefix, then one index per axis inside the grid, each written
    /// as Zarr writes it (decimal, no leading zero).
    fn holds(&self, key: &str) -> bool {
        let indices = if self.prefix.is_empty() {
            Some(key)
        } else {
            (key.strip_prefix(self.prefix)).and_then(|rest| rest.strip_prefix(self.separator))
        };
        let Some(indices) = indices else {
            return false;
        };
        let parts: Vec<&str> = indices.split(self.separator).collect();
        parts.len() == self.counts.len()
            && (parts.iter().zip(&self.counts)).all(|(p, n)| {
                p.parse::<u64>()
                    .is_ok_and(|i| i < *n && i.to_string() == *p)
            })
    }

    /// Adds the chunk files in `dir` and in its directories down to `depth` levels (`root` the
    /// array's directory, which the keys are relative to) to `into`. A directory that does not
    /// exist holds none; a directory is followed through a link, as Zarr reads it.
    fn list(
        &self,
        root: &Path,
        dir: &Path,
        depth: usize,
        into: &mut Vec<PathBuf>,
    ) -> Result<(), String> {
        let shown = |e: std::io::Error| format!("'{}': {e}", dir.display());
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(shown(e)),
        };
        for entry in entries {
            let path = entry.map_err(shown)?.path();
            if depth > 1 && path.is_dir() {
                self.list(root, &path, depth - 1, into)?;
                continue;
            }
            let is_file = std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_dir());
            let key = (path.strip_prefix(root).ok())
                .and_then(Path::to_str)
                .is_some_and(|key| self.holds(key));
            if is_file && key {
                into.push(path);
            }
        }
        Ok(())
    }
}

/// The sizes of a JSON list of non-negative integers.
fn dims(value: &serde_json::Value) -> Option<Vec<u64>> {
    value
        .as_array()?
        .iter()
        .map(serde_json::Value::as_u64)
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    fn meta(encoding: serde_json::Value) -> serde_json::Value {
        json!({
            "shape": [3, 2],
            "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": [2, 2]}},
            "chunk_key_encoding": encoding,
        })
    }

    /// The relative paths of the files [`array_files`](super::array_files) records for the array
    /// of the metadata `meta` in a fresh directory holding the files `files` (`d/` a directory).
    fn recorded(meta: serde_json::Value, files: &[&str]) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(root.join("zarr.json"), meta.to_string()).unwrap();
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            if let Some(d) = file.strip_suffix('/') {
                std::fs::create_dir_all(root.join(d)).unwrap();
            } else {
                std::fs::write(path, b"chunk").unwrap();
            }
        }
        (super::array_files(&root).unwrap().into_iter())
            .map(|f| {
                let path = std::path::PathBuf::from(f.path);
                path.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    /// The chunk files of an array are found by listing its directory, not by trying every key
    /// of its grid: a grid of 2^80 chunks with two files takes no longer than one of four.
    #[test]
    fn chunk_files_listed_not_enumerated() {
        let huge = json!({
            "shape": [1u64 << 40, 1u64 << 40],
            "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": [1, 1]}},
            "chunk_key_encoding": {"name": "default"},
        });
        let files = [
            "c/0/0",
            "c/5/7",
            "c/0/07",
            "c/0/x",
            "c/1099511627776/0",
            "c/notes.txt",
            "c/2/2/",
            "c/3/",
            ".DS_Store",
        ];
        assert_eq!(recorded(huge, &files), ["zarr.json", "c/0/0", "c/5/7"]);
    }

    #[test]
    fn chunk_files_follow_the_encoding() {
        // a grid of 2 x 1 chunks; every encoding with a stray file, a key outside the grid and
        // the key of another encoding beside its two chunks
        let files = |e| {
            let mut paths = vec![
                "c/0/0", "c/1/0", "c.0.0", "c.1.0", "0.0", "1.0", "0/0", "1/0", "c/2/0", "c.0.1",
                "2.0", "0/1", "c/x", "x.y",
            ];
            paths.sort();
            recorded(meta(e), &paths)
        };
        assert_eq!(
            files(json!({"name": "default"})),
            ["zarr.json", "c/0/0", "c/1/0"]
        );
        assert_eq!(
            files(json!({"name": "default", "configuration": {"separator": "."}})),
            ["zarr.json", "c.0.0", "c.1.0"]
        );
        assert_eq!(files(json!({"name": "v2"})), ["zarr.json", "0.0", "1.0"]);
        assert_eq!(
            files(json!({"name": "v2", "configuration": {"separator": "/"}})),
            ["zarr.json", "0/0", "1/0"]
        );
        assert!(super::ChunkGrid::of(&meta(json!({"name": "other"}))).is_err());
    }
}
