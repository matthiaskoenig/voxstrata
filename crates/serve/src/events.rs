//! The events of `GET /api/events` ([`events`]) and the watcher that feeds them ([`watch`]): a
//! `store` event goes out when a store gains an output time, appears, changes its generation or
//! disappears.
//!
//! The watcher keeps the stores of the served directory in [`ServeState`], as they were last
//! read. `notify` watches directories one by one, not recursively, so that the chunk directories
//! a run makes by the thousand take no watch (Linux allows a user `fs.inotify.max_user_watches`
//! of them): every directory outside the store directories (where new stores appear), each
//! `result.zarr` (whose root `zarr.json` the writer replaces by a rename), and for a result/5
//! store without `written` in its root, which has it derived from its levels' ranges, the
//! directories `fields`, `fields/<image>` and `fields/<image>/<level>` as well. The watches are
//! added and removed as the directories and stores come and go ([`Watches`]); a watch that
//! cannot be added (the limit reached) is warned of once, and that directory is left to the
//! listing every few seconds. A geometry store takes no watch of its own: it is written once,
//! into a directory renamed into place, and never changed in place; its directory made, removed
//! or moved (as its parent's watch reports) reads it again. A change of any `zarr.json` under a
//! store's `result.zarr` reads that store again, and an event goes out only where its entry
//! differs from the last one. A change anywhere else outside the stores' files (a new
//! directory, a directory removed or moved) lists the whole directory again, since the new
//! directory may hold stores that were made before its watch began. A file that cannot be read
//! or parsed leaves the entry as it was: the writer replaces metadata by rename, so this is a
//! file seen half-written by another writer, not a store gone. A store is gone only where its
//! store directory is. Where `notify` cannot be started, or on request ([`Watch::Poll`]),
//! the directory is listed again every second instead; with `notify` it is listed again every
//! few seconds as well, for a change the operating system did not report.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::convert::Infallible;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use contracts::serve::{ServeMessage, StoreEntry, StoreState};
use notify::event::{CreateKind, ModifyKind, RemoveKind};
use notify::{EventKind, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use crate::stores::{Root, entry_path, store_directory, store_entry};
use crate::{
    App, RESULT_STORE, STATE_DIR, ServeConfig, ServeState, is_store_name, list_stores,
    resolve_inside,
};

/// How the changes of the directory are found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Watch {
    /// With `notify`, and by polling where it cannot be started.
    #[default]
    Notify,
    /// By polling only, every second: for tests, and what `Notify` falls back to.
    Poll,
}

/// The time between two full listings of the directory when it is polled.
const POLL: Duration = Duration::from_secs(1);

/// The time between two full listings where `notify` reports the changes: a net for changes it
/// misses.
const SAFETY_NET: Duration = Duration::from_secs(5);

/// How long changes are gathered before they are read: a writer replaces several files at once.
const QUIET: Duration = Duration::from_millis(50);

/// The longest changes are gathered, however busy the directory is.
const LONGEST: Duration = Duration::from_millis(250);

/// The time between the comments that keep a stream open.
const KEEPALIVE: Duration = Duration::from_secs(15);

/// A running watcher: it stops when this is dropped.
#[derive(Debug)]
pub struct WatchHandle {
    /// The watches, held for as long as they are to run.
    watches: Arc<Mutex<Watches>>,
    /// The task that reads the changes.
    task: tokio::task::JoinHandle<()>,
}

impl WatchHandle {
    /// The directories watched now, sorted; none where the directory is polled. A test hook.
    pub fn watched(&self) -> Vec<PathBuf> {
        let watches = self.watches.lock().expect("the lock of the watches");
        watches.paths.keys().cloned().collect()
    }
}

/// The directories `notify` watches, each by itself, and the watcher.
struct Watches {
    /// The watcher; `None` where the directory is polled.
    watcher: Option<notify::RecommendedWatcher>,
    /// The directories watched, with their inode as the watch was added. A directory removed or
    /// moved is forgotten as its event comes ([`Watches::forget`]), so that one made again at its
    /// path is watched anew, even with the inode of the old one; another inode at a path watched
    /// (a directory moved there) is watched anew too.
    paths: BTreeMap<PathBuf, u64>,
    /// Whether a watch could not be added, which is warned of once.
    warned: bool,
}

impl std::fmt::Debug for Watches {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watches")
            .field("watching", &self.watcher.is_some())
            .field("paths", &self.paths.len())
            .finish()
    }
}

impl Watches {
    /// Whether `notify` watches: not where the directory is polled.
    fn watching(watches: &Mutex<Watches>) -> bool {
        (watches.lock().expect("the lock of the watches"))
            .watcher
            .is_some()
    }

    /// Stops watching the paths of `gone` and below: directories removed (whose watch the
    /// kernel dropped already) or moved (whose watch would follow them elsewhere).
    fn forget(&mut self, gone: &[&PathBuf]) {
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        self.paths.retain(|path, _| {
            let keep = !gone.iter().any(|g| path.starts_with(g));
            if !keep {
                let _ = watcher.unwatch(path);
            }
            keep
        });
    }

    /// Watches each directory of `wanted` not watched yet (or made again since), and stops
    /// watching those of `scope` that are not in `wanted`: the paths under `scope`, every path
    /// where `scope` is `None`.
    fn update(&mut self, wanted: &BTreeSet<PathBuf>, scope: Option<&Path>) {
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        let stale: Vec<PathBuf> = (self.paths.keys())
            .filter(|p| scope.is_none_or(|s| p.starts_with(s)) && !wanted.contains(*p))
            .cloned()
            .collect();
        for path in stale {
            // A directory removed has lost its watch already.
            let _ = watcher.unwatch(&path);
            self.paths.remove(&path);
        }
        for path in wanted {
            let Ok(inode) = std::fs::symlink_metadata(path).map(|m| m.ino()) else {
                continue;
            };
            if self.paths.get(path) == Some(&inode) {
                continue;
            }
            match watcher.watch(path, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.paths.insert(path.clone(), inode);
                }
                Err(error) => {
                    self.paths.remove(path);
                    if !self.warned {
                        self.warned = true;
                        log::warn!(
                            "cannot watch {} ({error}): changes there are found by the listing \
                             every {} s (raise fs.inotify.max_user_watches for more watches)",
                            path.display(),
                            SAFETY_NET.as_secs()
                        );
                    }
                }
            }
        }
    }
}

/// The directories to watch of `dir`: `dir` and every directory below it outside the store
/// directories (no symbolic link, not the server's own directory), and those of each result
/// store ([`store_watches`]).
fn wanted_watches(dir: &Path) -> BTreeSet<PathBuf> {
    let mut wanted = BTreeSet::from([dir.to_path_buf()]);
    let mut stack = vec![String::new()];
    while let Some(rel) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(dir.join(&rel)) else {
            continue;
        };
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if rel.is_empty() && name == STATE_DIR {
                continue;
            }
            let path = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if is_store_name(&name) {
                wanted.extend(store_watches(dir, &path));
                continue;
            }
            wanted.insert(dir.join(&path));
            stack.push(path);
        }
    }
    wanted
}

/// The directories to watch of the store directory `<dir>/<rel>`: for a `result.zarr`, itself,
/// and where it is a result/5 store without `written` in its root, `fields`, `fields/<image>`
/// and their levels; none for a geometry store.
fn store_watches(dir: &Path, rel: &str) -> BTreeSet<PathBuf> {
    let store = dir.join(rel);
    let mut wanted = BTreeSet::new();
    if rel.rsplit('/').next() != Some(RESULT_STORE) || !store.is_dir() {
        return wanted;
    }
    wanted.insert(store.clone());
    if !Root::read(dir, rel).is_some_and(|root| root.derives_written()) {
        return wanted;
    }
    let subdirectories = |dir: &Path| -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        (entries.flatten())
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect()
    };
    let fields = store.join("fields");
    if fields.is_dir() {
        wanted.insert(fields.clone());
        for image in subdirectories(&fields) {
            wanted.extend(subdirectories(&image));
            wanted.insert(image);
        }
    }
    wanted
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What a change asks for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Work {
    /// Forget the watches of this path and below: the directory was removed or moved, and the
    /// kernel dropped its watch. Done before the rest of the work, which watches what is there
    /// now, a directory made again at the path too, whatever its inode.
    Forget(PathBuf),
    /// Read the store in this store directory again.
    Store(String),
    /// List the whole directory again.
    Rescan,
}

/// Starts watching the directory of `config`: the stores found now are put in `state` (without an
/// event), and from then on its changes are, with an event each.
///
/// Where `notify` cannot be started, or `config.watch` is [`Watch::Poll`], the directory is
/// polled. Must be called on a Tokio runtime.
///
/// Errors: none today; the result is for a watcher that cannot fall back.
pub fn watch(config: Arc<ServeConfig>, state: Arc<ServeState>) -> anyhow::Result<WatchHandle> {
    // What the runs of earlier servers say of their stores, before the stores are put.
    if config.max_runs > 0 {
        crate::runs::load_runs(&config, &state);
    }
    let (sender, receiver) = mpsc::unbounded_channel();
    let watcher = match config.watch {
        Watch::Poll => None,
        Watch::Notify => match start_notify(&config.dir, sender) {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                log::warn!(
                    "{}: cannot watch for changes ({error}), polling every second",
                    config.dir.display()
                );
                None
            }
        },
    };
    let polling = watcher.is_none();
    let watches = Arc::new(Mutex::new(Watches {
        watcher,
        paths: BTreeMap::new(),
        warned: false,
    }));
    // The watches first, then the listing: a store made in between is listed.
    if !polling {
        let wanted = wanted_watches(&config.dir);
        (watches.lock().expect("the lock of the watches")).update(&wanted, None);
    }
    for entry in list_stores(&config.dir) {
        state.put(entry);
    }
    let task = tokio::spawn(run(config, state, watches.clone(), receiver, polling));
    Ok(WatchHandle { watches, task })
}

/// A `notify` watcher that sends the work the changes of `dir` ask for to `sender`; it watches
/// nothing yet ([`Watches::update`]).
fn start_notify(
    dir: &Path,
    sender: mpsc::UnboundedSender<Work>,
) -> notify::Result<notify::RecommendedWatcher> {
    let root = dir.to_path_buf();
    let watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        match result {
            Ok(event) => {
                if matches!(event.kind, EventKind::Access(_)) {
                    return;
                }
                let gone = matches!(
                    event.kind,
                    EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
                );
                for path in &event.paths {
                    if gone {
                        let _ = sender.send(Work::Forget(path.clone()));
                    }
                    if let Some(work) = classify(&root, path, &event.kind) {
                        let _ = sender.send(work);
                    }
                }
            }
            // The events may have been lost, removals among them: watch and list everything
            // again.
            Err(_) => {
                let _ = sender.send(Work::Forget(root.clone()));
                let _ = sender.send(Work::Rescan);
            }
        }
    })?;
    Ok(watcher)
}

/// The work a change of `path` asks for, `None` where it changes nothing a store entry holds:
/// the files of a store other than its `zarr.json`, the files of a geometry store, files
/// written elsewhere, and the server's own directory.
fn classify(dir: &Path, path: &Path, kind: &EventKind) -> Option<Work> {
    let Ok(rel) = path.strip_prefix(dir) else {
        return Some(Work::Rescan);
    };
    let parts: Vec<&str> = rel.iter().filter_map(|p| p.to_str()).collect();
    if parts.first() == Some(&STATE_DIR) {
        return None;
    }
    match parts.iter().position(|p| is_store_name(p)) {
        // A directory made, removed or moved elsewhere: perhaps a store with it. The writes of a
        // file there (a run's log) change no store.
        None => match kind {
            EventKind::Create(CreateKind::File)
            | EventKind::Remove(RemoveKind::File)
            | EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_)) => None,
            _ => Some(Work::Rescan),
        },
        Some(0) if parts[0] == RESULT_STORE => None,
        // A geometry store's directory made, removed or moved; nothing in it is watched.
        Some(at) if parts[at] != RESULT_STORE => {
            (at + 1 == parts.len()).then(|| Work::Store(parts.join("/")))
        }
        Some(at) => {
            let rest = &parts[at + 1..];
            // The root or a level's metadata; or a directory of an image or a level made, which
            // a store with `written` derived watches (`store_watches`).
            let level = rest.first() == Some(&"fields")
                && rest.len() <= 3
                && matches!(kind, EventKind::Create(_));
            if rest.is_empty() || rest.last() == Some(&"zarr.json") || level {
                Some(Work::Store(parts[..=at].join("/")))
            } else {
                None
            }
        }
    }
}

/// Reads the changes as they come, gathered for a moment, and the directory every so often.
async fn run(
    config: Arc<ServeConfig>,
    state: Arc<ServeState>,
    watches: Arc<Mutex<Watches>>,
    mut receiver: mpsc::UnboundedReceiver<Work>,
    polling: bool,
) {
    let mut tick = tokio::time::interval(if polling { POLL } else { SAFETY_NET });
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    tick.tick().await;
    loop {
        let mut work = BTreeSet::new();
        tokio::select! {
            got = receiver.recv(), if !polling => {
                let Some(first) = got else { return };
                work.insert(first);
                let started = tokio::time::Instant::now();
                while started.elapsed() < LONGEST {
                    match tokio::time::timeout(QUIET, receiver.recv()).await {
                        Ok(Some(more)) => {
                            work.insert(more);
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
            }
            _ = tick.tick() => {
                work.insert(Work::Rescan);
            }
        }
        let (config, state, watches) = (config.clone(), state.clone(), watches.clone());
        let _ =
            tokio::task::spawn_blocking(move || read(&config.dir, &state, &watches, &work)).await;
    }
}

/// Reads what `work` asks for: the whole directory once if any of it asks, else each store. The
/// watches are brought up to date first, so that what changes while the directory or a store is
/// read is seen.
fn read(dir: &Path, state: &ServeState, watches: &Mutex<Watches>, work: &BTreeSet<Work>) {
    let watching = Watches::watching(watches);
    let gone: Vec<&PathBuf> = (work.iter())
        .filter_map(|w| match w {
            Work::Forget(path) => Some(path),
            _ => None,
        })
        .collect();
    if !gone.is_empty() {
        (watches.lock().expect("the lock of the watches")).forget(&gone);
    }
    if work.contains(&Work::Rescan) {
        if watching {
            let wanted = wanted_watches(dir);
            (watches.lock().expect("the lock of the watches")).update(&wanted, None);
        }
        rescan(dir, state);
        return;
    }
    for item in work {
        if let Work::Store(store) = item {
            if watching {
                let wanted = store_watches(dir, store);
                (watches.lock().expect("the lock of the watches"))
                    .update(&wanted, Some(&dir.join(store)));
            }
            refresh(dir, state, store);
        }
    }
}

/// Reads the store in the store directory `store` again: its new entry, or its removal where the
/// directory is gone. An entry that cannot be read leaves the last one.
pub(crate) fn refresh(dir: &Path, state: &ServeState, store: &str) {
    match store_entry(dir, store) {
        Some(entry) => state.put(entry),
        None => {
            if !has_store_directory(dir, store) {
                state.remove(entry_path(store));
            }
        }
    }
}

/// Lists the directory again: every store found is put, every store known whose store directory
/// is gone is removed.
fn rescan(dir: &Path, state: &ServeState) {
    let listed = list_stores(dir);
    let found: BTreeSet<String> = listed.iter().map(|e| e.path.clone()).collect();
    for entry in listed {
        state.put(entry);
    }
    for (path, store) in state.known() {
        if !found.contains(&path) && !has_store_directory(dir, &store) {
            state.remove(&path);
        }
    }
}

/// Whether the store directory `store` is still there.
fn has_store_directory(dir: &Path, store: &str) -> bool {
    resolve_inside(dir, store).is_some_and(|p| p.is_dir())
}

impl ServeState {
    /// Records `entry`, as read from its store, as the last one of its store, with the state a
    /// run of this server gives it ([`ServeState::stated`]); an event goes out if it differs from
    /// the one before. An entry of the generation of the last one with fewer output times written
    /// is a read older than it, which came late: it is dropped, so that `written` never falls
    /// within a generation. Both happen under the lock of the stores, so that reads of a store
    /// and the end of its run are put in one order.
    pub(crate) fn put(&self, entry: StoreEntry) {
        let mut stores = self.stores.write().expect("the lock of the stores");
        let entry = self.stated(entry);
        if let Some(last) = stores.get(&entry.path)
            && (*last == entry
                || (last.generation == entry.generation && entry.written < last.written))
        {
            return;
        }
        stores.insert(entry.path.clone(), entry.clone());
        let _ = self.events.send(ServeMessage::Store(entry));
    }

    /// Forgets the store at `path`, with an event that says it `failed`, `written` as last seen.
    pub(crate) fn remove(&self, path: &str) {
        let mut stores = self.stores.write().expect("the lock of the stores");
        if let Some(mut entry) = stores.remove(path) {
            entry.state = StoreState::Failed;
            let _ = self.events.send(ServeMessage::Store(entry));
        }
    }

    /// The stores known: the path of each entry, and its store directory.
    fn known(&self) -> Vec<(String, String)> {
        let stores = self.stores.read().expect("the lock of the stores");
        (stores.iter())
            .map(|(path, entry)| (path.clone(), store_directory(entry)))
            .collect()
    }

    /// The messages a connection starts with: one `store` event per store known, then one `run`
    /// event per run.
    fn snapshot(&self) -> VecDeque<ServeMessage> {
        let stores = self.stores.read().expect("the lock of the stores");
        let mut messages: VecDeque<ServeMessage> =
            stores.values().cloned().map(ServeMessage::Store).collect();
        messages.extend(self.run_messages());
        messages
    }
}

/// `GET /api/events`: the stores now, then an event per change, and a comment every 15 seconds.
///
/// The connection subscribes before it reads the stores, so a change is never missed; one that
/// comes in between may be sent twice. The stream ends where the server shuts down, and where
/// the connection falls behind the broadcast: the stores known cannot say which were removed
/// meanwhile, so the client connects again and reads them anew.
pub(crate) async fn events(State(app): State<Arc<App>>) -> impl IntoResponse {
    let receiver = app.state.events.subscribe();
    let queue = app.state.snapshot();
    let stream = futures_util::stream::unfold(
        (queue, receiver, app.state.shutdown.clone()),
        |(mut queue, mut receiver, shutdown)| async move {
            if let Some(message) = queue.pop_front() {
                return Some((
                    Ok::<_, Infallible>(event_of(&message)),
                    (queue, receiver, shutdown),
                ));
            }
            tokio::select! {
                () = shutdown.cancelled() => None,
                got = receiver.recv() => match got {
                    Ok(message) => Some((Ok(event_of(&message)), (queue, receiver, shutdown))),
                    Err(_) => None,
                },
            }
        },
    );
    (
        [("x-accel-buffering", "no")],
        Sse::new(stream).keep_alive(KeepAlive::new().interval(KEEPALIVE).text("keepalive")),
    )
}

/// `message` as `data: <JSON>`.
fn event_of(message: &ServeMessage) -> Event {
    Event::default().data(serde_json::to_string(message).expect("a message as JSON"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    fn app(capacity: usize) -> Arc<App> {
        let dir = std::env::temp_dir();
        let config = ServeConfig {
            dir,
            bind: "127.0.0.1:0".parse().unwrap(),
            token: None,
            announce_token: false,
            max_runs: 0,
            cors: Vec::new(),
            runner: std::path::PathBuf::new(),
            watch: Watch::Poll,
        };
        Arc::new(App {
            config: Arc::new(config),
            state: Arc::new(ServeState::with_capacity(capacity)),
        })
    }

    fn entry(path: &str, written: u32) -> StoreEntry {
        StoreEntry {
            path: path.to_owned(),
            format: "result/5".to_owned(),
            written,
            times: 9,
            state: StoreState::Failed,
            generation: "0".repeat(12),
            href: String::new(),
        }
    }

    async fn drained(body: Body) -> Option<String> {
        let bytes =
            tokio::time::timeout(Duration::from_secs(2), axum::body::to_bytes(body, 1 << 20))
                .await
                .ok()?
                .expect("a body");
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test]
    async fn a_connection_that_falls_behind_is_ended() {
        let app = app(2);
        let response = events(State(app.clone())).await.into_response();
        for written in 0..6 {
            app.state.put(entry("a", written));
        }
        let text = drained(response.into_body())
            .await
            .expect("the stream ends");
        assert!(!text.contains("data:"), "no event after a lag: {text}");
    }

    #[tokio::test]
    async fn a_shutdown_ends_the_streams() {
        let app = app(8);
        let response = events(State(app.clone())).await.into_response();
        assert_eq!(response.headers()["x-accel-buffering"], "no");
        app.state.shutdown();
        assert!(drained(response.into_body()).await.is_some());
    }

    /// The entries of the store `path` known, and the events sent, of the state of `app`.
    fn known(app: &App, path: &str) -> Option<StoreEntry> {
        app.state.stores.read().unwrap().get(path).cloned()
    }

    #[test]
    fn a_late_older_entry_does_not_lower_written() {
        let app = app(16);
        let mut events = app.state.events.subscribe();
        app.state.put(entry("a", 3));
        app.state.put(entry("a", 2));
        assert_eq!(known(&app, "a").unwrap().written, 3);
        assert_eq!(events.try_recv().map(|_| ()), Ok(()));
        assert!(events.try_recv().is_err(), "no event of the older entry");
        // A new generation starts again from its own count.
        let mut again = entry("a", 1);
        again.generation = "1".repeat(12);
        app.state.put(again.clone());
        assert_eq!(known(&app, "a"), Some(again));
    }

    #[test]
    fn a_run_of_the_server_states_its_store_where_it_is_put() {
        let app = app(16);
        let generation = "0".repeat(12);
        app.state.set_writing("a", true);
        let mut waiting = entry("a", 2);
        waiting.state = StoreState::Running;
        app.state.put(entry("a", 2));
        assert_eq!(known(&app, "a").unwrap().state, StoreState::Running);
        // The run ended short of the output times: its store failed, whatever the store says.
        app.state.set_writing("a", false);
        app.state.set_run_ended("a", false, Some(&generation));
        app.state.put(waiting.clone());
        assert_eq!(known(&app, "a").unwrap().state, StoreState::Failed);
        // A store of another generation at the path is not the run's.
        let mut other = waiting.clone();
        other.generation = "1".repeat(12);
        app.state.put(other);
        assert_eq!(known(&app, "a").unwrap().state, StoreState::Running);
        // Nor where the run left no store.
        app.state.set_run_ended("a", false, None);
        app.state.put(waiting.clone());
        assert_eq!(known(&app, "a").unwrap().state, StoreState::Running);
        // A run that ended complete leaves the store's own state.
        app.state.set_run_ended("a", true, Some(&generation));
        app.state.put(waiting);
        assert_eq!(known(&app, "a").unwrap().state, StoreState::Running);
        let mut done = entry("a", 9);
        done.state = StoreState::Done;
        app.state.set_run_ended("a", false, Some(&generation));
        app.state.put(done);
        assert_eq!(
            known(&app, "a").unwrap().state,
            StoreState::Done,
            "all written"
        );
    }

    #[test]
    fn writes_of_files_outside_a_store_ask_for_nothing() {
        let dir = Path::new("/d");
        let log = Path::new("/d/out/run.log");
        let file = CreateKind::File;
        assert_eq!(classify(dir, log, &EventKind::Create(file)), None);
        let data = ModifyKind::Data(notify::event::DataChange::Any);
        assert_eq!(classify(dir, log, &EventKind::Modify(data)), None);
        let folder = EventKind::Create(CreateKind::Folder);
        assert_eq!(
            classify(dir, Path::new("/d/out"), &folder),
            Some(Work::Rescan)
        );
        let renamed = EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Any));
        assert_eq!(
            classify(dir, Path::new("/d/out"), &renamed),
            Some(Work::Rescan)
        );
    }

    #[test]
    fn a_change_of_a_store_reads_its_store_directory() {
        let dir = Path::new("/d");
        let folder = EventKind::Create(CreateKind::Folder);
        let renamed = EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Any));
        let store = |s: &str| Some(Work::Store(s.to_owned()));
        let root = Path::new("/d/a/result.zarr/zarr.json");
        assert_eq!(classify(dir, root, &renamed), store("a/result.zarr"));
        let geometry = Path::new("/d/cube/geometry.zarr");
        assert_eq!(
            classify(dir, geometry, &renamed),
            store("cube/geometry.zarr")
        );
        let top = Path::new("/d/m.geometry.zarr");
        assert_eq!(classify(dir, top, &folder), store("m.geometry.zarr"));
        let inside = Path::new("/d/cube/geometry.zarr/zarr.json");
        assert_eq!(classify(dir, inside, &renamed), None);
        assert_eq!(classify(dir, Path::new("/d/result.zarr"), &folder), None);
    }
}
