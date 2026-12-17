//! The stores under the served directory ([`list_stores`]): each directory that holds
//! `result.zarr/zarr.json`, with its format, its output times written so far and its state.

use std::path::{Path, PathBuf};
use std::time::Duration;

use contracts::serve::{StoreEntry, StoreState};
use contracts::{RESULT_VERSION, RESULT_VOXEL_CONTRACT};
use serde_json::Value;

use crate::{RESULT_STORE, STATE_DIR, resolve_inside};

/// The stores under `dir`, at any depth, sorted by their path: each directory that holds
/// `result.zarr/zarr.json` of `result/4` or `result/5`. The server's own directory
/// `.voxstrata-serve` is skipped, so is every symbolic link to a directory (the walk never loops),
/// and a store's `result.zarr` is not searched further. Every file read is resolved inside `dir`
/// first ([`resolve_inside`]): a store whose `result.zarr` or metadata is a link out of `dir` is
/// not listed, and nothing outside `dir` is read.
///
/// `format` is the root attributes' `version` (result/4) or `voxstrata.contract` (result/5),
/// `times` the number of their output times and `written` the output times written so far: the
/// root attributes' `written` in result/4. A result/5 store holds none: every output time once
/// the record of its run says the run ended, before that the leading output times at which every
/// image the study writes there (`voxel.images` of the record's study; every image without one)
/// has a level with a `range`. `state` is `done` where `written == times`, else `failed`; that a
/// run of the server still writes it (`running`) only the server knows. A store whose root
/// attributes cannot be read or are of another format is left out.
pub fn list_stores(dir: &Path) -> Vec<StoreEntry> {
    let mut stores = Vec::new();
    walk(dir, "", &mut stores);
    stores.sort_by(|a, b| a.path.cmp(&b.path));
    stores
}

/// Adds the stores of the directory `<dir>/<rel>` and below to `stores`.
fn walk(dir: &Path, rel: &str, stores: &mut Vec<StoreEntry>) {
    let here = dir.join(rel);
    let Ok(entries) = std::fs::read_dir(&here) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name == RESULT_STORE || (rel.is_empty() && name == STATE_DIR) {
            continue;
        }
        let path = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if inside_file(dir, &format!("{path}/{RESULT_STORE}/zarr.json")).is_some()
            && let Some(store) = store_entry(dir, &path)
        {
            stores.push(store);
        }
        walk(dir, &path, stores);
    }
}

/// The entry of the store in the directory `<dir>/<path>`, `state` from its output times alone
/// (`done` or `failed`); `None` where its root attributes cannot be read or are of no format of
/// [`crate::FORMATS`].
pub(crate) fn store_entry(dir: &Path, path: &str) -> Option<StoreEntry> {
    let store = format!("{path}/{RESULT_STORE}");
    let root = read_json(&inside_file(dir, &format!("{store}/zarr.json"))?)?;
    let attributes = root.get("attributes")?;
    let (format, written, times) =
        if attributes.get("version").and_then(Value::as_str) == Some(RESULT_VERSION) {
            let times = attributes.get("times")?.as_array()?.len();
            let written = attributes.get("written")?.as_u64()?;
            (RESULT_VERSION, written, times)
        } else {
            let meta = attributes.get("voxstrata")?;
            if meta.get("contract")?.as_str()? != RESULT_VOXEL_CONTRACT {
                return None;
            }
            let times = meta.get("times")?.as_array()?;
            (
                RESULT_VOXEL_CONTRACT,
                voxel_written(dir, &store, meta, times),
                times.len(),
            )
        };
    let written = u32::try_from(written).ok()?;
    let times = u32::try_from(times).ok()?;
    let state = if written == times {
        StoreState::Done
    } else {
        StoreState::Failed
    };
    Some(StoreEntry {
        path: path.to_owned(),
        format: format.to_owned(),
        written,
        times,
        state,
    })
}

/// The output times written so far of the result/5 store `<dir>/<store>` (its `result.zarr`) of
/// the root attributes `meta`
/// (under `voxstrata`) and the output times `times`, which the store does not hold as a number:
/// every output time once the record of the run says it ended (`provenance.run.ended_utc`);
/// before, the leading output times at which every image the study writes there
/// ([`Schedule`]) has a level with a `range` (the attribute of the level's `zarr.json`, which
/// the writer sets after the level's shards). Where the record holds no study, every image of
/// `fields` counts at every time: stricter than a viewer, which takes any image, as the server
/// marks the shards below `written` immutable.
fn voxel_written(dir: &Path, store: &str, meta: &Value, times: &[Value]) -> u64 {
    let ended = meta
        .pointer("/provenance/run/ended_utc")
        .is_some_and(Value::is_string);
    let fields: Vec<&str> = (meta.get("fields").and_then(Value::as_array))
        .map(|f| f.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if ended || fields.is_empty() {
        return times.len() as u64;
    }
    let schedule = meta.pointer("/provenance/settings").and_then(Schedule::of);
    let held: Vec<Vec<bool>> = (fields.iter())
        .map(|name| held_times(dir, store, name, times.len()))
        .collect();
    let mut written = 0;
    for (t, time) in times.iter().enumerate() {
        let seconds = time.as_f64().unwrap_or(f64::NAN);
        let whole = (fields.iter().zip(&held)).all(|(name, held)| {
            let scheduled = schedule.as_ref().is_none_or(|s| s.writes(name, seconds));
            !scheduled || held[t]
        });
        if !whole {
            break;
        }
        written += 1;
    }
    written
}

/// Per output time of `times`, whether some level of the image `fields/<name>` of the store
/// `<dir>/<store>` (its `result.zarr`) has a range there; false for each where its levels cannot
/// be read, lie outside `dir` or `name` is no plain name.
fn held_times(dir: &Path, store: &str, name: &str, times: usize) -> Vec<bool> {
    let mut held = vec![false; times];
    if name.contains('/') {
        return held;
    }
    for level in 0.. {
        let Some(path) = inside_file(dir, &format!("{store}/fields/{name}/{level}/zarr.json"))
        else {
            break;
        };
        let Some(level) = read_json(&path) else {
            continue;
        };
        let Some(ranges) = level.pointer("/attributes/range").and_then(Value::as_array) else {
            continue;
        };
        for (held, range) in held.iter_mut().zip(ranges) {
            *held |= !range.is_null();
        }
    }
    held
}

/// The images a study writes at each output time: the entries of `voxel.images` of the study the
/// store's record holds, each `{images, times}` (absent: every image, every output time).
struct Schedule {
    entries: Vec<Entry>,
}

/// An entry of `voxel.images`: the images it writes and the output times in s it writes them at,
/// `None` for every one.
struct Entry {
    images: Option<Vec<String>>,
    times: Option<Vec<f64>>,
}

impl Schedule {
    /// The schedule of the study `settings`; `None` where it is of another shape.
    fn of(settings: &Value) -> Option<Schedule> {
        let voxel = match settings.as_object()?.get("voxel") {
            Some(voxel) => voxel.as_object()?,
            None => return Some(Schedule { entries: vec![] }),
        };
        let Some(images) = voxel.get("images") else {
            return Some(Schedule { entries: vec![] });
        };
        let mut entries = Vec::new();
        for entry in images.as_array()? {
            let entry = entry.as_object()?;
            let names = match entry.get("images") {
                Some(names) => Some(
                    (names.as_array()?.iter())
                        .map(|n| n.as_str().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()?,
                ),
                None => None,
            };
            let times = match entry.get("times") {
                Some(times) => Some(
                    (times.as_array()?.iter())
                        .map(Value::as_f64)
                        .collect::<Option<Vec<_>>>()?,
                ),
                None => None,
            };
            entries.push(Entry {
                images: names,
                times,
            });
        }
        Some(Schedule { entries })
    }

    /// Whether the image `name` is written at the output time `seconds`: no entries, every image
    /// at every time; else where an entry holds both.
    fn writes(&self, name: &str, seconds: f64) -> bool {
        self.entries.is_empty()
            || self.entries.iter().any(|Entry { images, times }| {
                images.as_ref().is_none_or(|n| n.iter().any(|n| n == name))
                    && times
                        .as_ref()
                        .is_none_or(|t| t.iter().any(|&t| same_time(t, seconds)))
            })
    }
}

/// Whether `a` and `b` are the same output time in s, as the study and the store each write it.
fn same_time(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(1.0)
}

/// The regular file `<dir>/<rel>`, resolved inside `dir` ([`resolve_inside`]); `None` where it is
/// missing, no regular file or out of `dir`.
fn inside_file(dir: &Path, rel: &str) -> Option<PathBuf> {
    resolve_inside(dir, rel).filter(|path| path.is_file())
}

/// The JSON of the file `path`; `None` where it is missing or is no JSON. A file that does not
/// parse is read again a few times: the writer of result/5 rewrites the metadata in place, and a
/// read can meet it half written.
fn read_json(path: &Path) -> Option<Value> {
    for attempt in 0..3 {
        let bytes = std::fs::read(path).ok()?;
        if let Ok(value) = serde_json::from_slice(&bytes) {
            return Some(value);
        }
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    None
}
