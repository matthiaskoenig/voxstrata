//! The events of `GET /api/events` ([`events`]) and the watcher that feeds them ([`watch`]): a
//! `store` event goes out when a store gains an output time, appears, changes its generation or
//! disappears.
//!
//! The watcher keeps the stores of the served directory in [`ServeState`], as they were last
//! read. `notify` watches the directory recursively. A change of any `zarr.json` under a store's
//! `result.zarr` (the root, or a level: a result/5 store written before the root held `written`
//! has it derived from the levels) reads that store again, and an event goes out only where its
//! entry differs from the last one. A change anywhere else outside the stores' files (a new
//! directory, a directory removed or moved) lists the whole directory again, since the new
//! directory may hold stores that were made before its watch began. A file that cannot be read
//! or parsed leaves the entry as it was: the writer replaces metadata by rename, so this is a
//! file seen half-written by another writer, not a store gone. A store is gone only where its
//! `result.zarr` directory is. Where `notify` cannot be started, or on request ([`Watch::Poll`]),
//! the directory is listed again every second instead; with `notify` it is listed again every
//! few seconds as well, for a change the operating system did not report.

use std::collections::{BTreeSet, VecDeque};
use std::convert::Infallible;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use contracts::serve::{ServeMessage, StoreEntry, StoreState};
use futures_util::Stream;
use notify::{EventKind, RecursiveMode, Watcher};
use tokio::sync::mpsc;

use crate::stores::store_entry;
use crate::{App, RESULT_STORE, STATE_DIR, ServeConfig, ServeState, list_stores, resolve_inside};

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
    /// The `notify` watcher, held for as long as it is to run.
    _watcher: Option<notify::RecommendedWatcher>,
    /// The task that reads the changes.
    task: tokio::task::JoinHandle<()>,
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What a change asks for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Work {
    /// Read the store at this path again.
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
    for entry in list_stores(&config.dir) {
        state.put(state.with_state(entry));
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
    let task = tokio::spawn(run(config, state, receiver, polling));
    Ok(WatchHandle {
        _watcher: watcher,
        task,
    })
}

/// A `notify` watcher of `dir`, recursive, that sends the work its changes ask for to `sender`.
fn start_notify(
    dir: &Path,
    sender: mpsc::UnboundedSender<Work>,
) -> notify::Result<notify::RecommendedWatcher> {
    let root = dir.to_path_buf();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        match result {
            Ok(event) => {
                if matches!(event.kind, EventKind::Access(_)) {
                    return;
                }
                for path in &event.paths {
                    if let Some(work) = classify(&root, path) {
                        let _ = sender.send(work);
                    }
                }
            }
            // The events may have been lost: list everything again.
            Err(_) => {
                let _ = sender.send(Work::Rescan);
            }
        }
    })?;
    watcher.watch(dir, RecursiveMode::Recursive)?;
    Ok(watcher)
}

/// The work a change of `path` asks for, `None` where it changes nothing a store entry holds:
/// the files of a store other than its `zarr.json`, and the server's own directory.
fn classify(dir: &Path, path: &Path) -> Option<Work> {
    let Ok(rel) = path.strip_prefix(dir) else {
        return Some(Work::Rescan);
    };
    let parts: Vec<&str> = rel.iter().filter_map(|p| p.to_str()).collect();
    if parts.first() == Some(&STATE_DIR) {
        return None;
    }
    match parts.iter().position(|p| *p == RESULT_STORE) {
        // A directory or a file elsewhere: perhaps a store made or removed with it.
        None => Some(Work::Rescan),
        Some(0) => None,
        Some(at) => {
            let rest = &parts[at + 1..];
            if rest.is_empty() || rest.last() == Some(&"zarr.json") {
                Some(Work::Store(parts[..at].join("/")))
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
        let (config, state) = (config.clone(), state.clone());
        let _ = tokio::task::spawn_blocking(move || read(&config.dir, &state, &work)).await;
    }
}

/// Reads what `work` asks for: the whole directory once if any of it asks, else each store.
fn read(dir: &Path, state: &ServeState, work: &BTreeSet<Work>) {
    if work.contains(&Work::Rescan) {
        rescan(dir, state);
        return;
    }
    for item in work {
        if let Work::Store(path) = item {
            refresh(dir, state, path);
        }
    }
}

/// Reads the store at `path` again: its new entry, or its removal where its `result.zarr` is
/// gone. An entry that cannot be read leaves the last one.
fn refresh(dir: &Path, state: &ServeState, path: &str) {
    match store_entry(dir, path) {
        Some(entry) => state.put(state.with_state(entry)),
        None => {
            if !has_store_directory(dir, path) {
                state.remove(path);
            }
        }
    }
}

/// Lists the directory again: every store found is put, every store known whose `result.zarr` is
/// gone is removed.
fn rescan(dir: &Path, state: &ServeState) {
    let listed = list_stores(dir);
    let found: BTreeSet<String> = listed.iter().map(|e| e.path.clone()).collect();
    for entry in listed {
        state.put(state.with_state(entry));
    }
    for path in state.paths() {
        if !found.contains(&path) && !has_store_directory(dir, &path) {
            state.remove(&path);
        }
    }
}

/// Whether the store at `path` still has its `result.zarr` directory.
fn has_store_directory(dir: &Path, path: &str) -> bool {
    resolve_inside(dir, &format!("{path}/{RESULT_STORE}")).is_some_and(|p| p.is_dir())
}

impl ServeState {
    /// Records `entry` as the last one of its store; an event goes out if it differs from the one
    /// before.
    pub(crate) fn put(&self, entry: StoreEntry) {
        let mut stores = self.stores.write().expect("the lock of the stores");
        if stores.get(&entry.path) != Some(&entry) {
            stores.insert(entry.path.clone(), entry.clone());
            let _ = self.events.send(ServeMessage::Store(entry));
        }
    }

    /// Forgets the store at `path`, with an event that says it `failed`, `written` as last seen.
    pub(crate) fn remove(&self, path: &str) {
        let mut stores = self.stores.write().expect("the lock of the stores");
        if let Some(mut entry) = stores.remove(path) {
            entry.state = StoreState::Failed;
            let _ = self.events.send(ServeMessage::Store(entry));
        }
    }

    /// The paths of the stores known.
    fn paths(&self) -> Vec<String> {
        let stores = self.stores.read().expect("the lock of the stores");
        stores.keys().cloned().collect()
    }

    /// The messages a connection starts with: one `store` event per store known.
    fn snapshot(&self) -> VecDeque<ServeMessage> {
        let stores = self.stores.read().expect("the lock of the stores");
        stores.values().cloned().map(ServeMessage::Store).collect()
    }
}

/// `GET /api/events`: the stores now, then an event per change, and a comment every 15 seconds.
///
/// The connection subscribes before it reads the stores, so a change is never missed; one that
/// comes in between may be sent twice. A connection that falls behind the broadcast is sent the
/// stores again.
pub(crate) async fn events(
    State(app): State<Arc<App>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let receiver = app.state.events.subscribe();
    let queue = app.state.snapshot();
    let stream = futures_util::stream::unfold(
        (queue, receiver, app.state.clone()),
        |(mut queue, mut receiver, state)| async move {
            loop {
                if let Some(message) = queue.pop_front() {
                    return Some((Ok(event_of(&message)), (queue, receiver, state)));
                }
                match receiver.recv().await {
                    Ok(message) => {
                        return Some((Ok(event_of(&message)), (queue, receiver, state)));
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        queue = state.snapshot();
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }
            }
        },
    );
    Sse::new(stream).keep_alive(KeepAlive::new().interval(KEEPALIVE).text("keepalive"))
}

/// `message` as `data: <JSON>`.
fn event_of(message: &ServeMessage) -> Event {
    Event::default().data(serde_json::to_string(message).expect("a message as JSON"))
}
