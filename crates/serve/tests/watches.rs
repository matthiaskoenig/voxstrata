//! The directories the watcher watches, as its own map holds them and as the kernel counts them.
//! The kernel counts the inotify watches of the whole process, so this binary holds one test: no
//! other watcher runs beside it, under nextest (a process per test) or `cargo test` (threads).
mod common;

use std::path::Path;
use std::time::Duration;

use common::live::{CONNECT, Live, SECOND, rewrite_written};
use common::{config, geometry_store, temp_dir, voxel_started, voxel_store, write};
use contracts::serve::StoreState;

/// The inotify watches of this process, as the kernel counts them (`inotify wd:` lines of the
/// descriptors of `/proc/self/fdinfo`).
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

/// The directories `live` watches, relative to `dir` (`""` for `dir`), once the kernel holds as
/// many watches as its map (within a second), sorted.
async fn watched(live: &Live, dir: &Path) -> Vec<String> {
    for _ in 0..50 {
        if kernel_watches() == live.watcher.watched().len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let paths = live.watcher.watched();
    assert_eq!(
        kernel_watches(),
        paths.len(),
        "the kernel's watches are the map's: {paths:?}"
    );
    let mut names: Vec<String> = (paths.iter())
        .map(|p| p.strip_prefix(dir).unwrap().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The watch is not recursive: the directories outside the stores and each `result.zarr` are
/// watched, not the directories of the chunks, which a run makes by the thousand; a result/5
/// store without `written` in its root has its level directories watched too. A store made
/// again at its path is watched again, also where its directory has the inode of the old one.
/// A geometry store, never changed in place, takes no watch.
#[tokio::test]
async fn the_watches_are_the_directories_that_tell_of_stores() {
    let dir = temp_dir();
    let store = voxel_store(dir.path(), "a", 2, 3);
    rewrite_written(&store, 2);
    write(&dir.path().join("notes/old/x.txt"), b"");
    let mut live = Live::connect(config(dir.path())).await;
    live.store("a", CONNECT, |_| true).await.expect("a store");
    let base = ["", "a", "a/result.zarr", "notes", "notes/old"];
    assert_eq!(watched(&live, dir.path()).await, base);

    // Chunk directories take no watch.
    for t in 2..3 {
        write(&store.join(format!("fields/c/0/c/{t}/0/0/0")), b"shard");
        write(&store.join(format!("fields/c/1/c/{t}/0/0/0")), b"shard");
    }
    rewrite_written(&store, 3);
    live.store("a", SECOND, |e| e.written == 3)
        .await
        .expect("the new output time");
    assert_eq!(watched(&live, dir.path()).await, base);

    // A store in new directories: those and its result.zarr are watched; gone, they are not.
    let deep = voxel_store(&dir.path().join("x/y"), "z", 1, 3);
    rewrite_written(&deep, 1);
    live.store("x/y/z", SECOND, |_| true)
        .await
        .expect("the new store");
    let mut more: Vec<String> = base.iter().map(|s| (*s).to_owned()).collect();
    more.extend(["x", "x/y", "x/y/z", "x/y/z/result.zarr"].map(str::to_owned));
    more.sort();
    assert_eq!(watched(&live, dir.path()).await, more);
    std::fs::remove_dir_all(dir.path().join("x")).unwrap();
    live.store("x/y/z", SECOND, |e| e.state == StoreState::Failed)
        .await
        .expect("the store removed");
    assert_eq!(watched(&live, dir.path()).await, base);

    // The store made again at its path, at once, as a rerun into the same directory does: of
    // another run, so of another generation.
    std::fs::remove_dir_all(&store).unwrap();
    let store = voxel_store(dir.path(), "a", 1, 3);
    voxel_started(&store, "2026-12-17T11:00:00Z");
    rewrite_written(&store, 1);
    live.store("a", SECOND, |e| e.written == 1)
        .await
        .expect("the store made again");
    assert_eq!(watched(&live, dir.path()).await, base);

    // A store without `written` in its root: its levels too.
    let derived = voxel_store(dir.path(), "d", 1, 3);
    live.store("d", SECOND, |_| true)
        .await
        .expect("the store d");
    let mut levels: Vec<String> = base.iter().map(|s| (*s).to_owned()).collect();
    levels.extend(
        [
            "d",
            "d/result.zarr",
            "d/result.zarr/fields",
            "d/result.zarr/fields/c",
            "d/result.zarr/fields/c/0",
        ]
        .map(str::to_owned),
    );
    levels.sort();
    assert_eq!(watched(&live, dir.path()).await, levels);
    drop(derived);

    // A geometry store renamed into place: its parent is watched, nothing in it.
    std::fs::create_dir(dir.path().join("cube")).unwrap();
    let partial = geometry_store(dir.path(), ".cube.partial");
    std::fs::rename(&partial, dir.path().join("cube/m.geometry.zarr")).unwrap();
    live.store("cube/m.geometry.zarr", SECOND, |_| true)
        .await
        .expect("the geometry store");
    levels.push("cube".to_owned());
    levels.sort();
    assert_eq!(watched(&live, dir.path()).await, levels);
}
