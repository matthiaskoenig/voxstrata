//! The events of `GET /api/events` on a real socket: the stores as they are at the connection,
//! then one event per change, found by `notify` or, forced, by polling.
mod common;

use std::path::Path;
use std::time::Duration;

use common::live::{CONNECT, Live, SECOND, rewrite_written};
use common::{config, fem_store, geometry_store, temp_dir, voxel_store, write};
use contracts::serve::{ServeMessage, StoreState};
use serde_json::Value;
use serve::{ServeConfig, Watch};

/// A configuration of `dir` that finds changes by polling.
fn polling(dir: &Path) -> ServeConfig {
    ServeConfig {
        watch: Watch::Poll,
        ..config(dir)
    }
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

/// A store made again at its path, at once (a rerun into the same directory removes and makes
/// `result.zarr` again, which often takes the inode of the old one): its new output times are
/// announced as they come, not by the listing every few seconds.
#[tokio::test]
async fn a_store_made_again_at_its_path_is_followed() {
    use std::os::unix::fs::MetadataExt;
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "a", 1, 3);
    rewrite_written(&store, 1);
    let mut live = Live::connect(config(dir.path())).await;
    live.store("a", CONNECT, |_| true).await.expect("a store");
    let inode = std::fs::metadata(&store).unwrap().ino();
    std::fs::remove_dir_all(&store).unwrap();
    let store = voxel_store(dir.path(), "a", 1, 3);
    rewrite_written(&store, 1);
    let again = std::fs::metadata(&store).unwrap().ino();
    // Let the watcher read the store made again.
    tokio::time::sleep(Duration::from_millis(400)).await;
    rewrite_written(&store, 2);
    live.store("a", SECOND, |e| e.written == 2)
        .await
        .unwrap_or_else(|| {
            panic!("no event with written 2 within a second (inode {inode}, made again {again})")
        });
}

/// A directory outside the stores made again at its path, at once: a store made in it later is
/// announced as it comes.
#[tokio::test]
async fn a_directory_made_again_at_its_path_is_followed() {
    let dir = temp_dir();
    write(&dir.path().join("x/y/note.txt"), b"");
    let mut live = Live::connect(config(dir.path())).await;
    assert!(live.next(Duration::from_millis(300)).await.is_none());
    std::fs::remove_dir_all(dir.path().join("x")).unwrap();
    write(&dir.path().join("x/y/note.txt"), b"");
    // Let the watcher list the directory made again.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let store = voxel_store(&dir.path().join("x/y"), "s", 1, 3);
    rewrite_written(&store, 1);
    live.store("x/y/s", SECOND, |_| true)
        .await
        .expect("the new store within a second");
}

/// A geometry store written into a hidden directory and renamed into place, as `voxstrata import`
/// writes one: announced once, within `within`.
async fn announces_a_geometry_store(config: impl FnOnce(&Path) -> ServeConfig, within: Duration) {
    let dir = temp_dir();
    std::fs::create_dir(dir.path().join("cube")).unwrap();
    let mut live = Live::connect(config(dir.path())).await;
    assert!(live.next(Duration::from_millis(300)).await.is_none());
    let partial = geometry_store(dir.path(), ".cube.partial");
    std::fs::rename(&partial, dir.path().join("cube/geometry.zarr")).unwrap();
    let e = live
        .store("cube/geometry.zarr", within, |_| true)
        .await
        .expect("the geometry store in time");
    assert_eq!(
        (e.format.as_str(), e.written, e.times, e.state),
        ("geometry/1", 0, 0, StoreState::Done)
    );
    assert_eq!(e, common::entry(dir.path(), "cube/geometry.zarr"));
    assert!(
        live.next(Duration::from_millis(600)).await.is_none(),
        "one event of the store"
    );
}

#[tokio::test]
async fn a_geometry_store_renamed_into_place_is_announced() {
    announces_a_geometry_store(config, SECOND).await;
}

#[tokio::test]
async fn a_geometry_store_renamed_into_place_is_announced_by_polling() {
    announces_a_geometry_store(polling, Duration::from_millis(2500)).await;
}

#[tokio::test]
async fn a_removed_geometry_store_is_announced_as_failed() {
    let dir = temp_dir();
    let store = geometry_store(dir.path(), "cube/geometry.zarr");
    let mut live = Live::connect(config(dir.path())).await;
    let first = live
        .store("cube/geometry.zarr", CONNECT, |_| true)
        .await
        .expect("a store");
    std::fs::remove_dir_all(store).unwrap();
    let e = live
        .store("cube/geometry.zarr", SECOND, |e| {
            e.state == StoreState::Failed
        })
        .await
        .expect("a failed event within a second");
    assert_eq!(e.generation, first.generation, "the store as last seen");
}
