//! The stores under the served directory ([`list_stores`]): each directory that holds
//! `result.zarr/zarr.json`, with its format, its output times written so far and its state.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use contracts::serve::{StoreEntry, StoreState};
use contracts::{RESULT_VERSION, RESULT_VOXEL_CONTRACT};
use serde_json::Value;
use sha2::{Digest, Sha256};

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
/// root attributes' `written` where they hold it (result/4, and result/5 since its writer keeps
/// it). A result/5 store written before holds none: there it is every output time once the
/// record of its run says the run ended, before that the leading output times at which every
/// image the study writes there (`voxel.images` of the record's study; every image without one)
/// has its coarsest level with a `range`. `state` is `done` where `written == times`, `failed`
/// where the store's own record says its run ended short of that (result/4: `finished` in the
/// group `run`; result/5: `provenance.run.ended_utc`), else `running`: whoever writes it, the
/// run has not said it ended. `generation` is the
/// first 12 hex digits of the SHA-256 of its format, the start time of its run and the inode of
/// its `result.zarr` as they are now, and `href` the URL of its files under it. A store whose
/// root attributes cannot be read or are of another format is left out.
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

/// What the root of a store says, read once: its format, its output times, its root attributes
/// and its generation.
pub(crate) struct Root {
    /// The format, [`RESULT_VERSION`] or [`RESULT_VOXEL_CONTRACT`].
    pub(crate) format: &'static str,
    /// The output times, as the root attributes hold them.
    times: Vec<Value>,
    /// The root attributes (result/4), or those under `voxstrata` (result/5).
    attributes: Value,
    /// Whether the store's record says its run ended: `finished` in the group `run` (result/4),
    /// `provenance.run.ended_utc` (result/5).
    ended: bool,
    /// The generation of the store: the first 12 hex digits of the SHA-256 of its format, the
    /// start time of its run and the inode of its `result.zarr`, each followed by a newline but
    /// the last. The start time is the attribute `started` of the group `run` (result/4) or
    /// `provenance.run.started_utc` (result/5), empty where the store holds none. A run into the
    /// same directory makes the store again, with another start time and most often another
    /// inode, so its generation changes and the URLs of the earlier store's files with it.
    pub(crate) generation: String,
}

impl Root {
    /// The root of the store in the directory `<dir>/<path>`; `None` where its root attributes
    /// cannot be read or are of no format of [`crate::FORMATS`].
    pub(crate) fn read(dir: &Path, path: &str) -> Option<Root> {
        let store = format!("{path}/{RESULT_STORE}");
        let root = read_json(&inside_file(dir, &format!("{store}/zarr.json"))?)?;
        let attributes = root.get("attributes")?;
        let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
        let (format, attributes, started, ended) =
            if attributes.get("version").and_then(Value::as_str) == Some(RESULT_VERSION) {
                let run = inside_file(dir, &format!("{store}/run/zarr.json"))
                    .and_then(|run| read_json(&run));
                let run = run.as_ref();
                let started = text(run.and_then(|run| run.pointer("/attributes/started")));
                let ended = text(run.and_then(|run| run.pointer("/attributes/finished")));
                (RESULT_VERSION, attributes.clone(), started, ended.is_some())
            } else {
                let meta = attributes.get("voxstrata")?;
                if meta.get("contract")?.as_str()? != RESULT_VOXEL_CONTRACT {
                    return None;
                }
                let started = text(meta.pointer("/provenance/run/started_utc"));
                let ended = text(meta.pointer("/provenance/run/ended_utc"));
                (
                    RESULT_VOXEL_CONTRACT,
                    meta.clone(),
                    started,
                    ended.is_some(),
                )
            };
        let times = attributes.get("times")?.as_array()?.clone();
        let inode = std::fs::metadata(resolve_inside(dir, &store)?).ok()?.ino();
        let started = started.unwrap_or_default();
        let digest = Sha256::digest(format!("{format}\n{started}\n{inode}").as_bytes());
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        Some(Root {
            format,
            times,
            attributes,
            ended,
            generation: hex[..12].to_owned(),
        })
    }

    /// Whether the store's `written` is derived from its levels' ranges: a result/5 store whose
    /// root holds none.
    pub(crate) fn derives_written(&self) -> bool {
        self.format == RESULT_VOXEL_CONTRACT && self.attributes.get("written").is_none()
    }

    /// The output times written so far of the store in `<dir>/<path>` of this root, and whether
    /// the number is the root's attribute `written` (rather than derived, for a result/5 store
    /// written before its writer kept it, [`voxel_written`]); `None` where a result/4 root holds
    /// no `written`. Never more than the output times of the run.
    pub(crate) fn written(&self, dir: &Path, path: &str) -> Option<(u64, bool)> {
        let (written, recorded) = self.unclamped_written(dir, path)?;
        // The directory is not the server's own: never more output times than the run has.
        Some((written.min(self.times.len() as u64), recorded))
    }

    /// [`Root::written`] as the files hold it.
    fn unclamped_written(&self, dir: &Path, path: &str) -> Option<(u64, bool)> {
        if let Some(written) = self.attributes.get("written").and_then(Value::as_u64) {
            return Some((written, true));
        }
        if self.format == RESULT_VERSION {
            return None;
        }
        let store = format!("{path}/{RESULT_STORE}");
        Some((
            voxel_written(dir, &store, &self.attributes, &self.times),
            false,
        ))
    }
}

/// The entry of the store in the directory `<dir>/<path>`, `state` from the store alone (see
/// [`list_stores`]); `None` where its root attributes cannot be read or are of no format of
/// [`crate::FORMATS`].
pub(crate) fn store_entry(dir: &Path, path: &str) -> Option<StoreEntry> {
    let root = Root::read(dir, path)?;
    let (written, _) = root.written(dir, path)?;
    let written = u32::try_from(written).ok()?;
    let times = u32::try_from(root.times.len()).ok()?;
    let state = if written == times {
        StoreState::Done
    } else if root.ended {
        StoreState::Failed
    } else {
        StoreState::Running
    };
    Some(StoreEntry {
        path: path.to_owned(),
        format: root.format.to_owned(),
        written,
        times,
        state,
        href: href(&root.generation, path),
        generation: root.generation,
    })
}

/// The URL of the files of the store `path` of the generation `generation`, relative to the
/// server's root: `g/<generation>/stores/<path>/result.zarr`, each component of `path`
/// percent-encoded where it holds more than letters, digits and `-._~`.
fn href(generation: &str, path: &str) -> String {
    let encoded: Vec<String> = path.split('/').map(percent_encode).collect();
    format!("g/{generation}/stores/{}/{RESULT_STORE}", encoded.join("/"))
}

/// `part` with each byte but the unreserved ones of a URL (letters, digits, `-._~`) as `%XX`.
fn percent_encode(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for &b in part.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The output times written so far of the result/5 store `<dir>/<store>` (its `result.zarr`) of
/// the root attributes `meta` (under `voxstrata`) and the output times `times`, for a store
/// written before its writer kept `written` in the root: every output time once the record of
/// the run says it ended (`provenance.run.ended_utc`); before, the leading output times at which
/// every image the study writes there ([`Schedule`]) has its coarsest level with a `range` (the
/// attribute of the level's `zarr.json`, which the writer sets after the level's shards, and the
/// coarsest level after the finer ones: a time whose coarse shard is being written is not yet
/// written, though a finer level has its range). Where the record
/// holds no study, every image of `fields` counts at every time: stricter than a viewer, which
/// takes any image, as the server marks the shards below `written` immutable.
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

/// Per output time of `times`, whether the coarsest level of the image `fields/<name>` of the
/// store `<dir>/<store>` (its `result.zarr`; the last of the levels `0, 1, ...` there) has a range
/// there; false for each where that level cannot be read, the levels lie outside `dir` or `name`
/// is no plain name.
fn held_times(dir: &Path, store: &str, name: &str, times: usize) -> Vec<bool> {
    let mut held = vec![false; times];
    if name.contains('/') {
        return held;
    }
    let level =
        |level: usize| inside_file(dir, &format!("{store}/fields/{name}/{level}/zarr.json"));
    let Some(coarsest) = (0..).map_while(level).last() else {
        return held;
    };
    let ranges = read_json(&coarsest)
        .and_then(|level| level.pointer("/attributes/range").cloned())
        .and_then(|ranges| ranges.as_array().cloned())
        .unwrap_or_default();
    for (held, range) in held.iter_mut().zip(&ranges) {
        *held = !range.is_null();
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
/// parse is read again a few times: the writer of result/5 rewrote the metadata in place before
/// it replaced it by a rename, and a read of a store written then can meet it half written.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A result/4 root holding `written` of three output times, in a new directory's `a`.
    fn store_claiming(written: u64) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a directory");
        let store = dir.path().join("a/result.zarr");
        std::fs::create_dir_all(&store).expect("the store");
        let root = serde_json::json!({
            "zarr_format": 3,
            "node_type": "group",
            "attributes": {"version": "result/4", "times": [0.0, 1.0, 2.0], "written": written},
        });
        std::fs::write(store.join("zarr.json"), root.to_string()).expect("the root");
        dir
    }

    #[test]
    fn written_is_clamped_to_the_times_where_the_server_reads_it() {
        // The server reads directories it does not own: a root that claims more output times
        // than the run has must not make a store of more than all of them, nor files final that
        // are not.
        let dir = store_claiming(9);
        let stores = list_stores(dir.path());
        assert_eq!(
            (stores[0].written, stores[0].times, stores[0].state),
            (3, 3, StoreState::Done)
        );
        let root = Root::read(dir.path(), "a").expect("the root");
        assert_eq!(root.written(dir.path(), "a"), Some((3, true)));
        let honest = store_claiming(2);
        let root = Root::read(honest.path(), "a").expect("the root");
        assert_eq!(root.written(honest.path(), "a"), Some((2, true)));
    }
}
