//! The stores under the served directory ([`list_stores`]): each directory that holds
//! `result.zarr/zarr.json`, with its format, its output times written so far and its state, and
//! each geometry store directory.
//!
//! A store is known here by its store directory relative to the served directory
//! (`a/result.zarr`, `a/geometry.zarr`, `a/m.geometry.zarr`); its entry's `path` is the
//! directory holding `result.zarr` for a result store ([`entry_path`]), the store directory
//! itself for a geometry store.

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use contracts::serve::{StoreEntry, StoreState};
use contracts::{GEOMETRY_VERSION, RESULT_VERSION, RESULT_VOXEL_CONTRACT};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{RESULT_STORE, STATE_DIR, is_store_name, resolve_inside};

/// The stores under `dir`, at any depth, sorted by their path: each directory that holds
/// `result.zarr/zarr.json` of `result/4` or `result/5`, and each directory named `geometry.zarr`
/// or `<name>.geometry.zarr` whose `zarr.json` has `attributes.voxstrata.format` `geometry/1`.
/// The server's own directory `.voxstrata-serve` is skipped, so is every symbolic link to a
/// directory (the walk never loops), and no directory of a store's name ([`is_store_name`]) is
/// searched further: a store inside a store is not listed. Every file read is resolved inside
/// `dir` first ([`resolve_inside`]): a store whose directory or metadata is a link out of `dir`
/// is not listed, and nothing outside `dir` is read.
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
///
/// A geometry store is written once and never changed in place (a new import is a new
/// directory): its `format` is `geometry/1`, `written` and `times` 0, `state` `done`, and its
/// `generation` the first 12 hex digits of the SHA-256 of its format, its root `zarr.json` (the
/// SHA-256 of its bytes and its modification time in ns since the epoch, a space between) and
/// the inode of the store directory, each followed by a newline but the last.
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
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if rel.is_empty() && (name == STATE_DIR || name == RESULT_STORE) {
            continue;
        }
        let path = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        // A store's directory, a link too where it stays inside `dir`: read, never searched.
        if is_store_name(&name) {
            if let Some(store) = store_entry(dir, &path) {
                stores.push(store);
            }
            continue;
        }
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            walk(dir, &path, stores);
        }
    }
}

/// What the root of a store says, read once: its format, its output times, its root attributes
/// and its generation.
pub(crate) struct Root {
    /// The format, [`RESULT_VERSION`], [`RESULT_VOXEL_CONTRACT`] or [`GEOMETRY_VERSION`].
    pub(crate) format: &'static str,
    /// The output times, as the root attributes hold them; none of a geometry store.
    times: Vec<Value>,
    /// The root attributes (result/4), or those under `voxstrata` (result/5); null for a geometry
    /// store, whose root says no more than its format and generation.
    attributes: Value,
    /// Whether the store's record says its run ended: `finished` in the group `run` (result/4),
    /// `provenance.run.ended_utc` (result/5).
    ended: bool,
    /// The generation of the store: the first 12 hex digits of the SHA-256 of its format, the
    /// start time of its run and the inode of its `result.zarr`, each followed by a newline but
    /// the last. The start time is the attribute `started` of the group `run` (result/4) or
    /// `provenance.run.started_utc` (result/5), empty where the store holds none. A run into the
    /// same directory makes the store again, with another start time and most often another
    /// inode, so its generation changes and the URLs of the earlier store's files with it. A
    /// geometry store has no run: in place of the start time it has its root `zarr.json` (see
    /// [`list_stores`]), since a directory removed and made again at once most often takes the
    /// inode of the old one.
    pub(crate) generation: String,
}

impl Root {
    /// The root of the store in the store directory `<dir>/<store>`: a result store where its
    /// name is `result.zarr`, else a geometry store; `None` where its root attributes cannot be
    /// read or are of no format of [`crate::FORMATS`] (a result store's) or not `geometry/1` (a
    /// geometry store's).
    pub(crate) fn read(dir: &Path, store: &str) -> Option<Root> {
        if store.rsplit('/').next() != Some(RESULT_STORE) {
            return Root::read_geometry(dir, store);
        }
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
        let inode = std::fs::metadata(resolve_inside(dir, store)?).ok()?.ino();
        let started = started.unwrap_or_default();
        Some(Root {
            format,
            times,
            attributes,
            ended,
            generation: generation(format, &started, inode),
        })
    }

    /// The root of the geometry store in the store directory `<dir>/<store>`; `None` where its
    /// `zarr.json` cannot be read or its `attributes.voxstrata.format` is not `geometry/1`. What
    /// the root says (its format and generation) is read once per state of the file
    /// ([`RootStat`]) and kept ([`MEMO`]): a store is never changed in place, and a root that is
    /// changed or replaced has another state, so it is read again.
    fn read_geometry(dir: &Path, store: &str) -> Option<Root> {
        let file = inside_file(dir, &format!("{store}/zarr.json"))?;
        // `file` is resolved: its parent is the store directory, links resolved
        let inode = std::fs::metadata(file.parent()?).ok()?.ino();
        let stat = RootStat::of(&std::fs::metadata(&file).ok()?, inode);
        let known = (MEMO.lock().expect("the lock of the roots").get(&file))
            .filter(|memo| memo.stat == stat)
            .map(|memo| memo.generation.clone());
        let generation = match known {
            Some(generation) => generation,
            None => {
                let (stat, generation) = read_geometry_root(&file, inode)?;
                if let Some(stat) = stat {
                    let mut memo = MEMO.lock().expect("the lock of the roots");
                    if memo.len() >= MEMO_SIZE {
                        memo.retain(|path, _| path.exists());
                    }
                    if memo.len() >= MEMO_SIZE {
                        memo.clear();
                    }
                    let generation = generation.clone();
                    memo.insert(file, Memo { stat, generation });
                }
                generation
            }
        }?;
        Some(Root {
            format: GEOMETRY_VERSION,
            times: Vec::new(),
            attributes: Value::Null,
            ended: false,
            generation,
        })
    }

    /// The root of the store in the store directory `<dir>/<store>` where [`list_stores`] lists
    /// the store: [`Root::read`], and no directory on the way from `dir` to the store directory
    /// is a symbolic link or other than a directory (the walk follows none), and a result/4 root
    /// holds `written`. The server serves the files of no other store.
    pub(crate) fn listed(dir: &Path, store: &str) -> Option<Root> {
        let parts: Vec<&str> = store.split('/').collect();
        let mut path = dir.to_path_buf();
        for part in &parts[..parts.len() - 1] {
            path.push(part);
            if !std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                return None;
            }
        }
        let root = Root::read(dir, store)?;
        let written = root.format != RESULT_VERSION || root.attributes.get("written").is_some();
        let times = u32::try_from(root.times.len()).is_ok();
        (written && times).then_some(root)
    }

    /// Whether the store's `written` is derived from its levels' ranges: a result/5 store whose
    /// root holds none.
    pub(crate) fn derives_written(&self) -> bool {
        self.format == RESULT_VOXEL_CONTRACT && self.attributes.get("written").is_none()
    }

    /// The output times written so far of the store in the store directory `<dir>/<store>` of
    /// this root, and whether the number is the root's attribute `written` (rather than derived,
    /// for a result/5 store written before its writer kept it, [`voxel_written`]); `None` where a
    /// result/4 root holds no `written`. Never more than the output times of the run: 0 for a
    /// geometry store, which has none.
    pub(crate) fn written(&self, dir: &Path, store: &str) -> Option<(u64, bool)> {
        let (written, recorded) = self.unclamped_written(dir, store)?;
        // The directory is not the server's own: never more output times than the run has.
        Some((written.min(self.times.len() as u64), recorded))
    }

    /// [`Root::written`] as the files hold it.
    fn unclamped_written(&self, dir: &Path, store: &str) -> Option<(u64, bool)> {
        if self.format == GEOMETRY_VERSION {
            return Some((0, true));
        }
        if let Some(written) = self.attributes.get("written").and_then(Value::as_u64) {
            return Some((written, true));
        }
        if self.format == RESULT_VERSION {
            return None;
        }
        Some((
            voxel_written(dir, store, &self.attributes, &self.times),
            false,
        ))
    }
}

/// The generation of a store of `format` made at `made` (the start time of its run, or what
/// stands for it) with the inode `inode`: the first 12 hex digits of the SHA-256 of the three,
/// each followed by a newline but the last.
fn generation(format: &str, made: &str, inode: u64) -> String {
    let digest = Sha256::digest(format!("{format}\n{made}\n{inode}").as_bytes());
    hex(&digest)[..12].to_owned()
}

/// The most roots of geometry stores kept ([`MEMO`]); past it the roots of directories gone are
/// dropped, and all where none is.
const MEMO_SIZE: usize = 4096;

/// What the root `zarr.json` of each geometry store said when it was read, by the resolved path
/// of the file ([`Root::read_geometry`]).
static MEMO: LazyLock<Mutex<HashMap<PathBuf, Memo>>> = LazyLock::new(Mutex::default);

/// What the root of a geometry store said: its generation, `None` where it is of no store of
/// `geometry/1`; of the file in the state `stat`.
struct Memo {
    stat: RootStat,
    generation: Option<String>,
}

/// The state of the root `zarr.json` of a geometry store: the device, inode, size, modification
/// and change times (s and ns) of the file, and the inode of its store directory. A root
/// written, replaced by a rename or touched changes its inode or its change time; a store
/// directory made again most often keeps the inode of the one removed, which its root's times
/// tell apart.
#[derive(Clone, Copy, PartialEq, Eq)]
struct RootStat {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
    directory: u64,
}

impl RootStat {
    /// The state of the file of the metadata `meta` in the directory of the inode `directory`.
    fn of(meta: &std::fs::Metadata, directory: u64) -> RootStat {
        RootStat {
            dev: meta.dev(),
            ino: meta.ino(),
            size: meta.size(),
            mtime: (meta.mtime(), meta.mtime_nsec()),
            ctime: (meta.ctime(), meta.ctime_nsec()),
            directory,
        }
    }
}

/// Reads the root `zarr.json` `file` of a geometry store in the store directory of the inode
/// `inode`, through one handle: its generation where it is of `geometry/1` (see
/// [`list_stores`]), and the state it was read in, `None` where it changed while it was read
/// (then it is not kept). `None` where it cannot be opened or read.
fn read_geometry_root(file: &Path, inode: u64) -> Option<(Option<RootStat>, Option<String>)> {
    #[cfg(test)]
    tests::count_read(file);
    let mut handle = std::fs::File::open(file).ok()?;
    let before = handle.metadata().ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(before.len()).unwrap_or(0));
    handle.read_to_end(&mut bytes).ok()?;
    let after = handle.metadata().ok()?;
    let (before_stat, after_stat) = (RootStat::of(&before, inode), RootStat::of(&after, inode));
    let stat = (before_stat == after_stat).then_some(before_stat);
    let root: Option<Value> = serde_json::from_slice(&bytes).ok();
    let format = root
        .as_ref()
        .and_then(|root| root.pointer("/attributes/voxstrata/format"))
        .and_then(Value::as_str);
    if format != Some(GEOMETRY_VERSION) {
        return Some((stat, None));
    }
    let nanos = (before.modified().ok())
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let made = format!("{} {nanos}", hex(&Sha256::digest(&bytes)));
    Some((stat, Some(generation(GEOMETRY_VERSION, &made, inode))))
}

/// `bytes` as lowercase hex digits.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The path of the entry of the store directory `store`: the directory holding it for a
/// `result.zarr`, `store` itself for a geometry store.
pub(crate) fn entry_path(store: &str) -> &str {
    store
        .strip_suffix(RESULT_STORE)
        .and_then(|path| path.strip_suffix('/'))
        .unwrap_or(store)
}

/// The store directory of `entry`, as [`entry_path`] gives the entry's path of it.
pub(crate) fn store_directory(entry: &StoreEntry) -> String {
    if entry.format == GEOMETRY_VERSION {
        entry.path.clone()
    } else {
        format!("{}/{RESULT_STORE}", entry.path)
    }
}

/// The entry of the store in the store directory `<dir>/<store>`, `state` from the store alone
/// (see [`list_stores`]); `None` where its root attributes cannot be read or are of no format of
/// [`crate::FORMATS`].
pub(crate) fn store_entry(dir: &Path, store: &str) -> Option<StoreEntry> {
    let root = Root::read(dir, store)?;
    let (written, _) = root.written(dir, store)?;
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
        path: entry_path(store).to_owned(),
        format: root.format.to_owned(),
        written,
        times,
        state,
        href: href(&root.generation, store),
        generation: root.generation,
    })
}

/// The URL of the files of the store directory `store` of the generation `generation`, relative
/// to the server's root: `g/<generation>/stores/<store>`, each component of `store`
/// percent-encoded where it holds more than letters, digits and `-._~`.
fn href(generation: &str, store: &str) -> String {
    let encoded: Vec<String> = store.split('/').map(percent_encode).collect();
    format!("g/{generation}/stores/{}", encoded.join("/"))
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
pub(crate) mod tests {
    use super::*;

    /// The reads of the root `zarr.json` of each geometry store, by its resolved path.
    static READS: LazyLock<Mutex<HashMap<PathBuf, usize>>> = LazyLock::new(Mutex::default);

    /// Counts a read of the root `file` of a geometry store.
    pub(super) fn count_read(file: &Path) {
        *(READS.lock().expect("the reads"))
            .entry(file.to_path_buf())
            .or_default() += 1;
    }

    /// The reads so far of the root `zarr.json` of the geometry store in `store`.
    pub(crate) fn root_reads(store: &Path) -> usize {
        let file = store.join("zarr.json").canonicalize().expect("the root");
        (READS.lock().expect("the reads"))
            .get(&file)
            .copied()
            .unwrap_or(0)
    }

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
        let root = Root::read(dir.path(), "a/result.zarr").expect("the root");
        assert_eq!(root.written(dir.path(), "a/result.zarr"), Some((3, true)));
        let honest = store_claiming(2);
        let root = Root::read(honest.path(), "a/result.zarr").expect("the root");
        assert_eq!(
            root.written(honest.path(), "a/result.zarr"),
            Some((2, true))
        );
    }

    /// Writes `json` to `<dir>/<rel>`, its directories made.
    fn write(dir: &Path, rel: &str, json: &Value) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("the directories");
        std::fs::write(path, json.to_string()).expect("the file");
    }

    /// A store of the format `format` in the store directory `<dir>/<rel>`: its root and a chunk.
    fn geometry_of(dir: &Path, rel: &str, format: &str) {
        let root = serde_json::json!({
            "zarr_format": 3,
            "node_type": "group",
            "attributes": {"voxstrata": {"format": format}},
        });
        write(dir, &format!("{rel}/zarr.json"), &root);
        let chunk = dir.join(rel).join("graphs/trees.A/edges/radius_um/c/0");
        std::fs::create_dir_all(chunk.parent().expect("a parent")).expect("the directories");
        std::fs::write(chunk, b"radii").expect("the chunk");
    }

    /// A result/4 store of one output time, all written, in `<dir>/<rel>/result.zarr`.
    fn result_in(dir: &Path, rel: &str) {
        let root = serde_json::json!({
            "zarr_format": 3,
            "node_type": "group",
            "attributes": {"version": "result/4", "times": [0.0], "written": 1},
        });
        write(dir, &format!("{rel}/result.zarr/zarr.json"), &root);
    }

    #[test]
    fn a_geometry_store_is_listed_by_its_store_directory() {
        let dir = tempfile::tempdir().expect("a directory");
        geometry_of(dir.path(), "cube/geometry.zarr", "geometry/1");
        geometry_of(dir.path(), "m.geometry.zarr", "geometry/1");
        result_in(dir.path(), "run");
        let stores = list_stores(dir.path());
        let paths: Vec<&str> = stores.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths, ["cube/geometry.zarr", "m.geometry.zarr", "run"]);
        for store in &stores[..2] {
            assert_eq!(
                (
                    store.format.as_str(),
                    store.written,
                    store.times,
                    store.state
                ),
                ("geometry/1", 0, 0, StoreState::Done),
                "{}",
                store.path
            );
            assert_eq!(store.generation.len(), 12);
            assert!(store.generation.bytes().all(|b| b.is_ascii_hexdigit()));
            assert_eq!(
                store.href,
                format!("g/{}/stores/{}", store.generation, store.path)
            );
        }
        assert_eq!(
            stores[2].href,
            format!("g/{}/stores/run/result.zarr", stores[2].generation)
        );
    }

    #[test]
    fn a_directory_named_like_a_geometry_store_of_another_format_is_not_listed() {
        let dir = tempfile::tempdir().expect("a directory");
        geometry_of(dir.path(), "x/geometry.zarr", "geometry/9");
        std::fs::create_dir_all(dir.path().join("y/geometry.zarr")).expect("y");
        std::fs::write(dir.path().join("z.geometry.zarr"), b"a file").expect("z");
        geometry_of(dir.path(), ".geometry.zarr", "geometry/1");
        assert_eq!(list_stores(dir.path()), []);
    }

    #[test]
    fn a_store_inside_a_store_is_not_listed() {
        let dir = tempfile::tempdir().expect("a directory");
        geometry_of(dir.path(), "g/geometry.zarr", "geometry/1");
        result_in(dir.path(), "g/geometry.zarr/inner");
        result_in(dir.path(), "r");
        geometry_of(
            dir.path(),
            "r/result.zarr/inner.geometry.zarr",
            "geometry/1",
        );
        let paths: Vec<String> = (list_stores(dir.path()).into_iter())
            .map(|s| s.path)
            .collect();
        assert_eq!(paths, ["g/geometry.zarr", "r"]);
    }

    #[test]
    fn the_generation_of_a_geometry_store_changes_when_it_is_made_again() {
        let dir = tempfile::tempdir().expect("a directory");
        geometry_of(dir.path(), "cube/geometry.zarr", "geometry/1");
        let before = list_stores(dir.path())[0].generation.clone();
        // Made again later, as a second import is: the same bytes, and most often the inode of
        // the directory removed (the clock of the file times ticks every few ms).
        std::fs::remove_dir_all(dir.path().join("cube/geometry.zarr")).expect("removed");
        std::thread::sleep(Duration::from_millis(20));
        geometry_of(dir.path(), "cube/geometry.zarr", "geometry/1");
        let after = list_stores(dir.path())[0].generation.clone();
        assert_eq!((before.len(), after.len()), (12, 12));
        assert_ne!(before, after);
    }

    #[test]
    fn the_root_of_a_geometry_store_is_read_again_only_when_it_changed() {
        let dir = tempfile::tempdir().expect("a directory");
        geometry_of(dir.path(), "cube/geometry.zarr", "geometry/1");
        let store = dir.path().join("cube/geometry.zarr");
        let first = list_stores(dir.path())[0].generation.clone();
        for _ in 0..10 {
            let root = Root::listed(dir.path(), "cube/geometry.zarr").expect("the root");
            assert_eq!(root.generation, first);
            assert_eq!(list_stores(dir.path())[0].generation, first);
        }
        assert_eq!(root_reads(&store), 1);
        // The root written again, its bytes the same: a new modification time, a new generation.
        std::thread::sleep(Duration::from_millis(20));
        let bytes = std::fs::read(store.join("zarr.json")).expect("the root");
        std::fs::write(store.join("zarr.json"), bytes).expect("the root again");
        let second = list_stores(dir.path())[0].generation.clone();
        assert_ne!(second, first);
        assert_eq!(root_reads(&store), 2);
        assert_eq!(list_stores(dir.path())[0].generation, second);
        assert_eq!(root_reads(&store), 2);
        // Of another format now: no longer listed.
        std::thread::sleep(Duration::from_millis(20));
        geometry_of(dir.path(), "cube/geometry.zarr", "geometry/9");
        assert_eq!(list_stores(dir.path()), []);
        assert_eq!(root_reads(&store), 3);
    }

    #[test]
    fn only_a_store_the_listing_lists_is_listed_for_its_files() {
        let dir = tempfile::tempdir().expect("a directory");
        geometry_of(dir.path(), "real/g.geometry.zarr", "geometry/1");
        std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link"))
            .expect("the link");
        geometry_of(dir.path(), "x/geometry.zarr", "geometry/9");
        std::fs::create_dir_all(dir.path().join("y/geometry.zarr")).expect("y");
        let fem = store_claiming(1);
        let fem_dir = fem.path().join("a/result.zarr");
        let mut root: Value =
            serde_json::from_slice(&std::fs::read(fem_dir.join("zarr.json")).expect("the root"))
                .expect("JSON");
        root["attributes"]
            .as_object_mut()
            .expect("attributes")
            .remove("written");
        std::fs::write(fem_dir.join("zarr.json"), root.to_string()).expect("the root");
        assert!(Root::listed(dir.path(), "real/g.geometry.zarr").is_some());
        for store in ["link/g.geometry.zarr", "x/geometry.zarr", "y/geometry.zarr"] {
            assert!(Root::listed(dir.path(), store).is_none(), "{store}");
        }
        assert!(Root::listed(fem.path(), "a/result.zarr").is_none());
        let paths: Vec<String> = (list_stores(dir.path()).into_iter())
            .map(|s| s.path)
            .collect();
        assert_eq!(paths, ["real/g.geometry.zarr"]);
        assert_eq!(list_stores(fem.path()), []);
    }
}
