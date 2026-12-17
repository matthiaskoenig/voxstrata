//! The events of `GET /api/events` on a real socket: the stores as they are at the connection,
//! then one event per change, found by `notify` or, forced, by polling.
mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{config, fem_store, temp_dir, voxel_store, write};
use contracts::serve::{ServeMessage, StoreEntry, StoreState};
use serde_json::Value;
use serve::{ServeConfig, ServeState, Watch, WatchHandle};

/// A server on a socket of its own, its watcher, and the stream of its events.
struct Live {
    watcher: WatchHandle,
    response: reqwest::Response,
    buffer: String,
}

impl Live {
    /// Starts the server of `config` and connects to its events.
    async fn connect(config: ServeConfig) -> Live {
        let config = Arc::new(config);
        let state = Arc::new(ServeState::default());
        let watcher = serve::watch(config.clone(), state.clone()).expect("the watcher");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a socket");
        let address = listener.local_addr().expect("its address");
        let app = serve::router(config, state);
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("the server");
        });
        let response = reqwest::get(format!("http://{address}/api/events"))
            .await
            .expect("the connection");
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.headers()["content-type"],
            "text/event-stream",
            "the type of the stream"
        );
        Live {
            watcher,
            response,
            buffer: String::new(),
        }
    }

    /// The next message, or `None` where none arrives within `within`.
    async fn next(&mut self, within: Duration) -> Option<ServeMessage> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            while let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                if let Some(data) = block.trim().strip_prefix("data: ") {
                    return Some(common::message(data.as_bytes()));
                }
            }
            let chunk = tokio::time::timeout_at(deadline, self.response.chunk())
                .await
                .ok()?
                .expect("the stream")?;
            self.buffer.push_str(&String::from_utf8_lossy(&chunk));
        }
    }

    /// The next `store` event of the store `path` for which `accept` holds, within `within`;
    /// the events before it are dropped.
    async fn store(
        &mut self,
        path: &str,
        within: Duration,
        accept: impl Fn(&StoreEntry) -> bool,
    ) -> Option<StoreEntry> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            match self.next(left).await? {
                ServeMessage::Store(e) if e.path == path && accept(&e) => return Some(e),
                _ => {}
            }
        }
    }
}

const SECOND: Duration = Duration::from_millis(1000);
const CONNECT: Duration = Duration::from_secs(5);

/// A configuration of `dir` that finds changes by polling.
fn polling(dir: &Path) -> ServeConfig {
    ServeConfig {
        watch: Watch::Poll,
        ..config(dir)
    }
}

/// Rewrites the root `zarr.json` of the result/5 store `store` as the writer does: a new file,
/// renamed over the old one, with `written` set.
fn rewrite_written(store: &Path, written: u32) {
    let path = store.join("zarr.json");
    let mut root: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    root["attributes"]["voxstrata"]["written"] = written.into();
    let tmp = store.join("zarr.json.tmp");
    std::fs::write(&tmp, root.to_string()).unwrap();
    std::fs::rename(&tmp, &path).unwrap();
}

/// Polling lists the directory once a second, so it is given more than a second to announce.
async fn announces_a_new_output_time(config: impl FnOnce(&Path) -> ServeConfig, within: Duration) {
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "a", 1, 3);
    rewrite_written(&store, 1);
    let mut live = Live::connect(config(dir.path())).await;
    let first = live.store("a", CONNECT, |_| true).await.expect("a store");
    assert_eq!(first.written, 1);
    rewrite_written(&store, 2);
    let e = live
        .store("a", within, |e| e.written == 2)
        .await
        .expect("an event with written 2 in time");
    assert_eq!((e.times, e.state), (3, StoreState::Running));
}

#[tokio::test]
async fn connect_gives_the_current_stores() {
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "a", 1, 3);
    rewrite_written(&store, 1);
    fem_store(dir.path(), "b/c", 2, 2);
    let mut live = Live::connect(config(dir.path())).await;
    let ServeMessage::Store(first) = live.next(CONNECT).await.expect("an event") else {
        panic!("a store event first");
    };
    assert_eq!((first.path.as_str(), first.written), ("a", 1));
    let ServeMessage::Store(second) = live.next(CONNECT).await.expect("an event") else {
        panic!("a store event");
    };
    assert_eq!(
        (second.path.as_str(), second.state),
        ("b/c", StoreState::Done)
    );
}

#[tokio::test]
async fn a_new_output_time_is_announced_within_a_second() {
    announces_a_new_output_time(config, SECOND).await;
}

#[tokio::test]
async fn a_new_output_time_of_a_store_without_written_in_its_root_is_announced() {
    // A result/5 store written before the root held `written`: it is derived from the ranges of
    // the level, so a change of the level's metadata must be seen.
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "a", 1, 3);
    let mut live = Live::connect(config(dir.path())).await;
    let first = live.store("a", CONNECT, |_| true).await.expect("a store");
    assert_eq!(first.written, 1);
    let level = store.join("fields/c/0/zarr.json");
    let mut meta: Value = serde_json::from_slice(&std::fs::read(&level).unwrap()).unwrap();
    meta["attributes"]["range"][1] = serde_json::json!([0.0, 1.0]);
    let tmp = store.join("fields/c/0/zarr.json.tmp");
    std::fs::write(&tmp, meta.to_string()).unwrap();
    std::fs::rename(&tmp, &level).unwrap();
    live.store("a", SECOND, |e| e.written == 2)
        .await
        .expect("an event with written 2 within a second");
}

#[tokio::test]
async fn a_removed_store_is_announced_as_failed() {
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "a", 1, 3);
    rewrite_written(&store, 1);
    let mut live = Live::connect(config(dir.path())).await;
    live.store("a", CONNECT, |_| true).await.expect("a store");
    std::fs::remove_dir_all(dir.path().join("a")).unwrap();
    let e = live
        .store("a", SECOND, |e| e.state == StoreState::Failed)
        .await
        .expect("a failed event within a second");
    assert_eq!(e.written, 1, "written as last seen");
}

#[tokio::test]
async fn a_store_written_by_another_process_is_seen() {
    let dir = temp_dir();
    let mut live = Live::connect(config(dir.path())).await;
    assert!(live.next(Duration::from_millis(300)).await.is_none());
    let store = voxel_store(&dir.path().join("deep/er"), "run", 1, 3);
    rewrite_written(&store, 1);
    let e = live
        .store("deep/er/run", SECOND, |_| true)
        .await
        .expect("an event for the new store within a second");
    assert_eq!(e.written, 1);
}

#[tokio::test]
async fn polling_works_without_notify() {
    announces_a_new_output_time(polling, Duration::from_millis(2500)).await;
    let dir = temp_dir();
    let mut live = Live::connect(polling(dir.path())).await;
    write(&dir.path().join("x/note.txt"), b"not a store");
    let store = voxel_store(dir.path(), "x/y", 2, 2);
    rewrite_written(&store, 2);
    let e = live
        .store("x/y", Duration::from_millis(2500), |_| true)
        .await
        .expect("the new store");
    assert_eq!(e.state, StoreState::Done);
}

#[tokio::test]
async fn an_unreadable_root_is_not_a_removed_store() {
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "a", 1, 3);
    rewrite_written(&store, 1);
    let mut live = Live::connect(config(dir.path())).await;
    live.store("a", CONNECT, |_| true).await.expect("a store");
    let good = std::fs::read(store.join("zarr.json")).unwrap();
    std::fs::write(store.join("zarr.json"), b"{ not json").unwrap();
    assert!(
        live.store("a", Duration::from_millis(600), |_| true)
            .await
            .is_none(),
        "no event while the root cannot be read"
    );
    std::fs::write(store.join("zarr.json"), good).unwrap();
    rewrite_written(&store, 2);
    live.store("a", SECOND, |e| e.written == 2)
        .await
        .expect("the repaired store");
}

#[tokio::test]
async fn a_shutdown_ends_open_event_streams() {
    let dir = temp_dir();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(serve::serve_on(listener, config(dir.path()), async move {
        let _ = stopped.await;
    }));
    let mut response = reqwest::get(format!("http://{address}/api/events"))
        .await
        .unwrap();
    assert_eq!(response.headers()["x-accel-buffering"], "no");
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), server)
        .await
        .expect("the server returns while a stream is open")
        .unwrap()
        .unwrap();
    assert!(response.chunk().await.ok().flatten().is_none());
}

/// The inotify watches of this process, as the kernel counts them (`inotify wd:` lines of the
/// descriptors of `/proc/self/fdinfo`): nextest runs each test in a process of its own.
fn kernel_watches() -> usize {
    let mut watches = 0;
    for entry in std::fs::read_dir("/proc/self/fdinfo").unwrap().flatten() {
        if let Ok(info) = std::fs::read_to_string(entry.path()) {
            watches += info
                .lines()
                .filter(|l| l.starts_with("inotify wd:"))
                .count();
        }
    }
    watches
}

/// Waits up to a second for the kernel's count of watches to be `expected`, and returns it.
async fn watches_settle(expected: usize) -> usize {
    for _ in 0..50 {
        if kernel_watches() == expected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    kernel_watches()
}

/// The watch is not recursive: the directories outside the stores and each `result.zarr` are
/// watched, not the directories of the chunks, which a run makes by the thousand.
#[tokio::test]
async fn the_chunk_directories_of_a_store_are_not_watched() {
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "a", 2, 3);
    rewrite_written(&store, 2);
    write(&dir.path().join("notes/old/x.txt"), b"");
    let mut live = Live::connect(config(dir.path())).await;
    live.store("a", CONNECT, |_| true).await.expect("a store");
    // The directory, `a`, `a/result.zarr`, `notes`, `notes/old`.
    assert_eq!(watches_settle(5).await, 5);
    let names = ["", "a", "a/result.zarr", "notes", "notes/old"];
    let expected: Vec<_> = names.iter().map(|n| dir.path().join(n)).collect();
    let mut watched = live.watcher.watched();
    watched.sort();
    let mut expected = expected;
    expected.sort();
    assert_eq!(watched, expected);
    for t in 2..3 {
        write(&store.join(format!("fields/c/0/c/{t}/0/0/0")), b"shard");
        write(&store.join(format!("fields/c/1/c/{t}/0/0/0")), b"shard");
    }
    rewrite_written(&store, 3);
    live.store("a", SECOND, |e| e.written == 3)
        .await
        .expect("the new output time");
    assert_eq!(watches_settle(5).await, 5, "no watch of a chunk directory");
    // A store in new directories: those and its result.zarr are watched; gone, they are not.
    let deep = voxel_store(&dir.path().join("x/y"), "z", 1, 3);
    rewrite_written(&deep, 1);
    live.store("x/y/z", SECOND, |_| true)
        .await
        .expect("the new store");
    assert_eq!(watches_settle(9).await, 9);
    std::fs::remove_dir_all(dir.path().join("x")).unwrap();
    live.store("x/y/z", SECOND, |e| e.state == StoreState::Failed)
        .await
        .expect("the store removed");
    assert_eq!(watches_settle(5).await, 5);
}

/// A result/5 store without `written` in its root has it derived from its levels' ranges: the
/// directories of its levels are watched too, not those of their chunks.
#[tokio::test]
async fn the_levels_of_a_store_without_written_are_watched() {
    let dir = temp_dir();
    voxel_store(dir.path(), "a", 1, 3);
    let mut live = Live::connect(config(dir.path())).await;
    live.store("a", CONNECT, |_| true).await.expect("a store");
    // The directory, `a`, `a/result.zarr`, `fields`, `fields/c`, `fields/c/0`.
    assert_eq!(watches_settle(6).await, 6);
}
