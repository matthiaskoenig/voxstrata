//! Run control on a real socket: a run started through the API with a stand-in for the runner
//! (`tests/fake-run.sh`), followed through its events, stopped, and loaded again by a new server.
//! The study file is a script of assignments the stand-in reads (`FAKE_EXIT=1`, `FAKE_REMOVE=1`,
//! `FAKE_HANG=1`).
mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use common::{config, temp_dir, write};
use contracts::serve::{RunRecord, RunState, ServeMessage, StoreState};
use serve::{ServeConfig, ServeState, WatchHandle};
use tower::ServiceExt;

const WAIT: Duration = Duration::from_secs(10);

/// The configuration of a server of `dir` whose runner is the stand-in.
fn faking(dir: &Path, max_runs: u32) -> ServeConfig {
    ServeConfig {
        runner: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fake-run.sh"),
        max_runs,
        ..config(dir)
    }
}

/// A server on a socket of its own.
struct Live {
    _watcher: WatchHandle,
    base: String,
    client: reqwest::Client,
    events: Option<reqwest::Response>,
    buffer: String,
}

impl Live {
    async fn start(config: ServeConfig) -> Live {
        let config = Arc::new(config);
        let state = Arc::new(ServeState::default());
        let watcher = serve::watch(config.clone(), state.clone()).expect("the watcher");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a socket");
        let base = format!("http://{}", listener.local_addr().expect("its address"));
        let app = serve::router(config, state);
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("the server");
        });
        Live {
            _watcher: watcher,
            base,
            client: reqwest::Client::new(),
            events: None,
            buffer: String::new(),
        }
    }

    /// Connects to the events.
    async fn follow(&mut self) {
        let response = self
            .client
            .get(format!("{}/api/events", self.base))
            .send()
            .await
            .expect("the connection");
        assert_eq!(response.status(), 200);
        self.events = Some(response);
    }

    /// The next message of the events within `within`.
    async fn next(&mut self, within: Duration) -> Option<ServeMessage> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            while let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                if let Some(data) = block.trim().strip_prefix("data: ") {
                    return Some(common::message(data.as_bytes()));
                }
            }
            let events = self.events.as_mut().expect("followed");
            let chunk = tokio::time::timeout_at(deadline, events.chunk())
                .await
                .ok()?
                .expect("the stream")?;
            self.buffer.push_str(&String::from_utf8_lossy(&chunk));
        }
    }

    /// The messages up to and including the first `run` event of `id` that is in `state`.
    async fn until(&mut self, id: &str, state: RunState) -> Vec<ServeMessage> {
        let mut seen = Vec::new();
        loop {
            let message = self
                .next(WAIT)
                .await
                .unwrap_or_else(|| panic!("run {id} did not reach {state:?}; saw {seen:#?}"));
            let end = matches!(&message, ServeMessage::Run(r) if r.id == id && r.state == state);
            seen.push(message);
            if end {
                return seen;
            }
        }
    }

    /// The first `store` event of the store `path` with `written` output times.
    async fn written(&mut self, path: &str, written: u32) -> contracts::serve::StoreEntry {
        loop {
            match self.next(WAIT).await {
                Some(ServeMessage::Store(e)) if e.path == path && e.written == written => {
                    return e;
                }
                Some(_) => {}
                None => panic!("no store {path} with {written} output times written"),
            }
        }
    }

    /// A request, answered with its status and its message.
    async fn call(&self, method: reqwest::Method, path: &str, body: &str) -> (u16, ServeMessage) {
        let response = self
            .client
            .request(method, format!("{}{path}", self.base))
            .header("content-type", "application/json")
            .body(body.to_owned())
            .send()
            .await
            .expect("an answer");
        let status = response.status().as_u16();
        let text = response.text().await.expect("a body");
        let message = if text.starts_with('{') {
            common::message(text.as_bytes())
        } else {
            ServeMessage::Error { message: text }
        };
        (status, message)
    }

    /// Starts a run of `study` into `out`.
    async fn post(&self, study: &str, out: &str) -> (u16, ServeMessage) {
        let body = serde_json::json!({"study": study, "out": out}).to_string();
        self.call(reqwest::Method::POST, "/api/runs", &body).await
    }

    async fn run(&self, id: &str) -> RunRecord {
        match self
            .call(reqwest::Method::GET, &format!("/api/runs/{id}"), "")
            .await
        {
            (200, ServeMessage::Run(record)) => record,
            other => panic!("a run: {other:?}"),
        }
    }

    async fn stores(&self) -> Vec<contracts::serve::StoreEntry> {
        match self.call(reqwest::Method::GET, "/api/stores", "").await {
            (200, ServeMessage::Stores { stores }) => stores,
            other => panic!("stores: {other:?}"),
        }
    }
}

fn started(answer: (u16, ServeMessage)) -> RunRecord {
    match answer {
        (201, ServeMessage::Run(record)) => record,
        other => panic!("a run started: {other:?}"),
    }
}

fn states_of(messages: &[ServeMessage], id: &str) -> Vec<RunState> {
    messages
        .iter()
        .filter_map(|m| match m {
            ServeMessage::Run(r) if r.id == id => Some(r.state),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_run_starts_streams_and_ends_done() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"");
    let mut live = Live::start(faking(dir.path(), 1)).await;
    live.follow().await;
    let record = started(live.post("study.json", "out/a").await);
    assert_eq!(record.state, RunState::Starting);
    assert_eq!(
        (record.study.as_str(), record.out.as_str()),
        ("study.json", "out/a")
    );
    assert!(
        record.id.len() > 15 && record.id.as_bytes()[8] == b'T',
        "{}",
        record.id
    );
    let seen = live.until(&record.id, RunState::Done).await;
    assert_eq!(
        states_of(&seen, &record.id),
        [RunState::Starting, RunState::Running, RunState::Done]
    );
    let stores: Vec<_> = seen
        .iter()
        .filter_map(|m| match m {
            ServeMessage::Store(e) if e.path == "out/a" => Some((e.written, e.state)),
            _ => None,
        })
        .collect();
    for written in [1, 2] {
        assert!(
            stores.iter().any(|(w, _)| *w == written),
            "written {written} in {stores:?}"
        );
    }
    assert!(
        stores.iter().any(|(_, s)| *s == StoreState::Running),
        "{stores:?}"
    );
    assert_eq!(stores.last(), Some(&(2, StoreState::Done)));
    let done = live.run(&record.id).await;
    assert_eq!((done.state, done.exit), (RunState::Done, Some(0)));
    assert_eq!(done.store.as_deref(), Some("out/a"));
    assert!(
        done.log_tail.iter().any(|l| l == "finished"),
        "{:?}",
        done.log_tail
    );
    assert_eq!(done.states.len(), 3);
    let on_disk = dir
        .path()
        .join(format!(".voxstrata-serve/runs/{}/run.json", record.id));
    let saved: RunRecord = serde_json::from_slice(&std::fs::read(on_disk).unwrap()).unwrap();
    assert_eq!(saved, done);
    assert!(
        matches!(live.call(reqwest::Method::GET, "/api/runs", "").await,
            (200, ServeMessage::Runs { runs }) if runs == [done.clone()])
    );
    assert_eq!(live.stores().await[0].state, StoreState::Done);
    // A connection later starts with the run.
    let mut later = Live::start(faking(dir.path(), 1)).await;
    later.follow().await;
    let first = later.next(WAIT).await.expect("an event");
    let second = later.next(WAIT).await.expect("an event");
    assert!(matches!(first, ServeMessage::Store(_)), "{first:?}");
    assert_eq!(second, ServeMessage::Run(done));
}

#[tokio::test]
async fn a_failed_run_keeps_its_record_and_log() {
    let dir = temp_dir();
    write(
        &dir.path().join("study.json"),
        b"FAKE_EXIT=1\nFAKE_REMOVE=1\n",
    );
    let mut live = Live::start(faking(dir.path(), 1)).await;
    live.follow().await;
    let record = started(live.post("study.json", "out").await);
    let seen = live.until(&record.id, RunState::Failed).await;
    assert_eq!(
        states_of(&seen, &record.id),
        [RunState::Starting, RunState::Running, RunState::Failed]
    );
    let failed = live.run(&record.id).await;
    assert_eq!((failed.state, failed.exit), (RunState::Failed, Some(1)));
    assert!(
        failed.log_tail.iter().any(|l| l == "finished"),
        "{:?}",
        failed.log_tail
    );
    assert!(
        failed.log_tail.iter().any(|l| l == "written 2"),
        "{:?}",
        failed.log_tail
    );
    assert!(live.stores().await.is_empty(), "the store is gone");
    let removed = seen.iter().any(
        |m| matches!(m, ServeMessage::Store(e) if e.path == "out" && e.state == StoreState::Failed),
    );
    assert!(removed, "a failed event of the store: {seen:#?}");
}

/// Whether the process group led by `pid` has a process.
fn group_lives(pid: i32) -> bool {
    // SAFETY: kill with signal 0 only checks.
    unsafe { libc::kill(-pid, 0) == 0 }
}

/// The id of the process the stand-in of the run into `out` leads.
fn group_of(dir: &Path, out: &str) -> i32 {
    let text = std::fs::read_to_string(dir.join(format!("{out}.pid"))).expect("the pid file");
    text.trim().parse().expect("a pid")
}

#[tokio::test]
async fn a_run_is_stopped() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"FAKE_HANG=1\n");
    let mut live = Live::start(faking(dir.path(), 1)).await;
    live.follow().await;
    let record = started(live.post("study.json", "out").await);
    live.until(&record.id, RunState::Running).await;
    let pid = group_of(dir.path(), "out");
    assert!(group_lives(pid));
    let (status, _) = live
        .call(
            reqwest::Method::DELETE,
            &format!("/api/runs/{}", record.id),
            "",
        )
        .await;
    assert_eq!(status, 202);
    let seen = live.until(&record.id, RunState::Stopped).await;
    assert_eq!(
        states_of(&seen, &record.id).last(),
        Some(&RunState::Stopped)
    );
    assert_eq!(live.run(&record.id).await.state, RunState::Stopped);
    for _ in 0..50 {
        if !group_lives(pid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!group_lives(pid), "the process group is gone");
    let (status, _) = live
        .call(
            reqwest::Method::DELETE,
            &format!("/api/runs/{}", record.id),
            "",
        )
        .await;
    assert_eq!(status, 409, "a run that ended cannot be stopped");
    let (status, _) = live
        .call(reqwest::Method::DELETE, "/api/runs/none", "")
        .await;
    assert_eq!(status, 404);
}

/// A run stopped before it wrote every output time leaves its store listed as `failed`: what the
/// server knows of its own run, which the store's record does not say. So does a server started
/// later, from the record.
#[tokio::test]
async fn a_stopped_run_leaves_its_store_failed() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"FAKE_STALL=1\n");
    let mut live = Live::start(faking(dir.path(), 1)).await;
    live.follow().await;
    let record = started(live.post("study.json", "out").await);
    assert_eq!(live.written("out", 1).await.state, StoreState::Running);
    let path = format!("/api/runs/{}", record.id);
    assert_eq!(live.call(reqwest::Method::DELETE, &path, "").await.0, 202);
    let seen = live.until(&record.id, RunState::Stopped).await;
    let last = seen.iter().rev().find_map(|m| match m {
        ServeMessage::Store(e) if e.path == "out" => Some(e.clone()),
        _ => None,
    });
    let last = last.expect("a store event before the end of the run");
    assert_eq!(
        (last.written, last.state),
        (1, StoreState::Failed),
        "{seen:#?}"
    );
    let stores = live.stores().await;
    assert_eq!(
        (stores[0].written, stores[0].state),
        (1, StoreState::Failed)
    );
    let later = Live::start(faking(dir.path(), 1)).await;
    let stores = later.stores().await;
    assert_eq!(stores[0].state, StoreState::Failed, "after a restart");
    // A store made at the path later, by a run of another process (another generation), is its
    // own: `running` while short of its output times.
    std::fs::remove_dir_all(dir.path().join("out")).unwrap();
    let store = common::voxel_store(dir.path(), "out", 1, 2);
    common::voxel_started(&store, "2026-12-17T11:00:00Z");
    for live in [&live, &later] {
        let stores = live.stores().await;
        assert_eq!(
            (stores[0].written, stores[0].state),
            (1, StoreState::Running)
        );
    }
    let again = Live::start(faking(dir.path(), 1)).await;
    let stores = again.stores().await;
    assert_eq!(
        stores[0].state,
        StoreState::Running,
        "after another restart"
    );
}

#[tokio::test]
async fn a_run_request_outside_the_directory_is_refused() {
    let outer = temp_dir();
    let dir = outer.path().join("served");
    write(&dir.join("study.json"), b"");
    write(&outer.path().join("x.json"), b"");
    std::os::unix::fs::symlink(outer.path(), dir.join("link")).unwrap();
    // A store: no run writes into it or below it.
    common::voxel_store(&dir, "store", 1, 1);
    let mut live = Live::start(faking(&dir, 1)).await;
    let requests = [
        ("../x.json", "o"),
        ("/etc/passwd", "o"),
        ("study.json", "../o"),
        ("study.json", "a/../../o"),
        ("study.json", "/tmp/o"),
        ("link/x.json", "o"),
        ("study.json", "link/o"),
        ("study.json", ".voxstrata-serve/o"),
        ("study.json", "result.zarr"),
        ("study.json", "x/result.zarr/o"),
        ("study.json", "store/o"),
        ("study.json", "store/result.zarr/o"),
        ("missing.json", "o"),
        ("", "o"),
        ("study.json", ""),
    ];
    for (study, out) in requests {
        let (status, message) = live.post(study, out).await;
        assert_eq!(status, 400, "{study:?} {out:?}: {message:?}");
        assert!(matches!(message, ServeMessage::Error { .. }));
    }
    let ok = started(live.post("study.json", "ok").await);
    live.follow().await;
    live.until(&ok.id, RunState::Done).await;
    let mut seen: Vec<String> = std::fs::read_dir(outer.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        ["served", "x.json"],
        "nothing made outside the directory"
    );
    // an out that exists
    write(&dir.join("taken/file"), b"");
    assert_eq!(live.post("study.json", "taken").await.0, 400);
    // a body that is not a request, and one with a key misspelt
    let (status, _) = live.call(reqwest::Method::POST, "/api/runs", "{}").await;
    assert_eq!(status, 400);
    let body = r#"{"study": "study.json", "out": "typo", "engine": "voxel", "voxelUm": 10}"#;
    let (status, message) = live.call(reqwest::Method::POST, "/api/runs", body).await;
    assert_eq!(status, 400, "{message:?}");
    assert!(!dir.join("typo").exists());
}

#[tokio::test]
async fn max_runs_is_held() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"FAKE_HANG=1\n");
    let mut live = Live::start(faking(dir.path(), 1)).await;
    live.follow().await;
    let first = started(live.post("study.json", "one").await);
    let (status, message) = live.post("study.json", "two").await;
    assert_eq!(status, 409);
    assert!(matches!(message, ServeMessage::Error { .. }));
    assert!(!dir.path().join("two").exists());
    live.call(
        reqwest::Method::DELETE,
        &format!("/api/runs/{}", first.id),
        "",
    )
    .await;
    live.until(&first.id, RunState::Stopped).await;
    started(live.post("study.json", "three").await);
    let (status, _) = live.post("study.json", "four").await;
    assert_eq!(status, 409);
    // end the run left going
    let runs = match live.call(reqwest::Method::GET, "/api/runs", "").await {
        (200, ServeMessage::Runs { runs }) => runs,
        other => panic!("{other:?}"),
    };
    assert_eq!(runs.len(), 2);
    let last = runs.last().unwrap();
    live.call(
        reqwest::Method::DELETE,
        &format!("/api/runs/{}", last.id),
        "",
    )
    .await;
    live.until(&last.id, RunState::Stopped).await;
}

/// The runs of a router made anew on the directory, as after a restart.
async fn runs_of(dir: &Path) -> Vec<RunRecord> {
    let app = serve::router(Arc::new(faking(dir, 2)), Arc::new(ServeState::default()));
    let response = app
        .oneshot(Request::get("/api/runs").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let ServeMessage::Runs { runs } = common::message(&bytes) else {
        panic!("runs");
    };
    runs
}

/// A server that ends leaves its runs going; the next server on the directory adopts the ones
/// still going (the process of the record lives, with the same start time): they stay
/// `running`, are followed to their end and can be stopped.
#[test]
fn a_live_run_is_adopted_after_a_restart() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"");
    write(&dir.path().join("hang.json"), b"FAKE_STALL=1\n");
    let (done, going) = {
        // The first server on a runtime of its own, ended whole as a process that stops.
        let first = tokio::runtime::Runtime::new().unwrap();
        let ids = first.block_on(async {
            let mut live = Live::start(faking(dir.path(), 2)).await;
            live.follow().await;
            let done = started(live.post("study.json", "a").await);
            live.until(&done.id, RunState::Done).await;
            let going = started(live.post("hang.json", "b").await);
            live.until(&going.id, RunState::Running).await;
            live.written("b", 1).await;
            (done.id, going.id)
        });
        first.shutdown_timeout(Duration::from_secs(1));
        ids
    };
    let pid = group_of(dir.path(), "b");
    assert!(group_lives(pid), "the run outlives its server");
    let second = tokio::runtime::Runtime::new().unwrap();
    second.block_on(async {
        let mut live = Live::start(faking(dir.path(), 2)).await;
        live.follow().await;
        let runs = match live.call(reqwest::Method::GET, "/api/runs", "").await {
            (200, ServeMessage::Runs { runs }) => runs,
            other => panic!("{other:?}"),
        };
        assert_eq!(runs.len(), 2);
        assert_eq!(
            (runs[0].id.as_str(), runs[0].state),
            (done.as_str(), RunState::Done)
        );
        assert_eq!(runs[0].exit, Some(0));
        assert_eq!(
            (runs[1].id.as_str(), runs[1].state),
            (going.as_str(), RunState::Running)
        );
        let stores = live.stores().await;
        let b = stores.iter().find(|s| s.path == "b").expect("the store b");
        assert_eq!((b.written, b.state), (1, StoreState::Running));
        // A third server meanwhile adopts it as well, and does not take it for failed.
        assert_eq!(runs_of(dir.path()).await[1].state, RunState::Running);
        let path = format!("/api/runs/{going}");
        assert_eq!(live.call(reqwest::Method::DELETE, &path, "").await.0, 202);
        let seen = live.until(&going, RunState::Stopped).await;
        let ServeMessage::Run(stopped) = seen.last().unwrap() else {
            unreachable!()
        };
        assert_eq!(
            stopped.exit, None,
            "the exit of a process of another is not known"
        );
        for _ in 0..100 {
            if !group_lives(pid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!group_lives(pid), "the process group is gone");
        let stores = live.stores().await;
        let b = stores.iter().find(|s| s.path == "b").expect("the store b");
        assert_eq!((b.written, b.state), (1, StoreState::Failed));
    });
}

/// An adopted run that ends by itself ends as its store says: `done` where every output time is
/// written.
#[test]
fn an_adopted_run_ends_as_its_store_says() {
    let dir = temp_dir();
    // The stand-in writes its two output times 200 ms apart: the first server ends at once.
    write(&dir.path().join("study.json"), b"");
    let first = tokio::runtime::Runtime::new().unwrap();
    let id = first.block_on(async {
        let mut live = Live::start(faking(dir.path(), 1)).await;
        live.follow().await;
        let record = started(live.post("study.json", "a").await);
        live.until(&record.id, RunState::Running).await;
        record.id
    });
    first.shutdown_timeout(Duration::from_secs(1));
    let second = tokio::runtime::Runtime::new().unwrap();
    second.block_on(async {
        let mut live = Live::start(faking(dir.path(), 1)).await;
        live.follow().await;
        let seen = live.until(&id, RunState::Done).await;
        let ServeMessage::Run(done) = seen.last().unwrap() else {
            unreachable!()
        };
        assert_eq!(done.exit, None);
    });
}

/// Writes the record of a run left `running` by a server, whose process is `process` as the
/// record holds it.
fn left_running(dir: &Path, id: &str, process: serde_json::Value) {
    let record = serde_json::json!({
        "id": id,
        "study": "study.json",
        "out": "out",
        "store": null,
        "state": "running",
        "states": [{"state": "starting", "at": "2026-12-17T10:00:00Z"},
                   {"state": "running", "at": "2026-12-17T10:00:01Z"}],
        "exit": null,
        "log_tail": [],
        "process": process,
    });
    let file = dir.join(format!(".voxstrata-serve/runs/{id}/run.json"));
    write(&file, record.to_string().as_bytes());
}

/// The start time of the process `pid` as /proc says it (field 22 of its `stat`).
fn start_of(pid: u32) -> u64 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    rest.split(' ').nth(19).unwrap().parse().unwrap()
}

/// A record whose process is gone, or whose process id another process has taken since (its
/// start time differs), loads as `failed`; the other process is left alone.
#[tokio::test]
async fn a_record_of_a_process_gone_loads_as_failed() {
    let dir = temp_dir();
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let gone_pid = gone.id();
    gone.wait().unwrap();
    left_running(
        dir.path(),
        "1-gone",
        serde_json::json!({"pid": gone_pid, "start": 1}),
    );
    left_running(dir.path(), "2-old", serde_json::Value::Null);
    let mut other = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let start = start_of(other.id());
    let reused = serde_json::json!({"pid": other.id(), "start": start + 1});
    left_running(dir.path(), "3-reused", reused);
    let runs = runs_of(dir.path()).await;
    let states: Vec<_> = runs
        .iter()
        .map(|r| (r.id.as_str(), r.state, r.exit))
        .collect();
    assert_eq!(
        states,
        [
            ("1-gone", RunState::Failed, None),
            ("2-old", RunState::Failed, None),
            ("3-reused", RunState::Failed, None)
        ]
    );
    assert!(
        other.try_wait().unwrap().is_none(),
        "the other process is left alone"
    );
    other.kill().unwrap();
    other.wait().unwrap();
}

#[tokio::test]
async fn runs_are_off_with_max_runs_zero() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"");
    let live = Live::start(faking(dir.path(), 0)).await;
    assert_eq!(live.post("study.json", "out").await.0, 404);
    let response = live
        .client
        .get(format!("{}/api/runs", live.base))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let response = live
        .client
        .get(format!("{}/api/runs/x", live.base))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert!(!dir.path().join("out").exists());
}

#[tokio::test]
async fn an_out_is_claimed_by_one_run() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"FAKE_HANG=1\n");
    let mut live = Live::start(faking(dir.path(), 3)).await;
    live.follow().await;
    let first = started(live.post("study.json", "o/a").await);
    // the same out at once, an out in it and an out above it
    for out in ["o/a", "o/a/b", "o"] {
        assert_eq!(live.post("study.json", out).await.0, 400, "{out}");
    }
    let other = started(live.post("study.json", "o/b").await);
    for id in [&first.id, &other.id] {
        live.call(reqwest::Method::DELETE, &format!("/api/runs/{id}"), "")
            .await;
        live.until(id, RunState::Stopped).await;
    }
}

#[tokio::test]
async fn a_run_into_a_geometry_store_is_refused() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"");
    common::geometry_store(dir.path(), "cube/geometry.zarr");
    let live = Live::start(faking(dir.path(), 1)).await;
    for (out, store) in [
        ("cube/geometry.zarr/x", "geometry.zarr"),
        ("m.geometry.zarr", "m.geometry.zarr"),
    ] {
        let (status, message) = live.post("study.json", out).await;
        assert_eq!(status, 400, "{out}: {message:?}");
        let ServeMessage::Error { message } = message else {
            panic!("{out}: not an error");
        };
        assert!(message.contains(store), "{out}: {message}");
    }
    assert!(!dir.path().join("cube/geometry.zarr/x").exists());
    assert!(!dir.path().join("m.geometry.zarr").exists());
}

#[tokio::test]
async fn an_out_behind_a_link_is_refused() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"");
    write(&dir.path().join("real/file"), b"");
    std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("alias")).unwrap();
    let live = Live::start(faking(dir.path(), 1)).await;
    assert_eq!(live.post("study.json", "alias/out").await.0, 400);
    assert!(!dir.path().join("real/out").exists());
}
