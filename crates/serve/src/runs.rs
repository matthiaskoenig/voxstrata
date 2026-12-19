//! Run control: `POST /api/runs` starts `<runner> run <study> --out <out>` for a study file under
//! the served directory, `GET /api/runs` and `GET /api/runs/<id>` follow it, and
//! `DELETE /api/runs/<id>` stops it. The routes exist only where `max_runs` is above 0.
//!
//! A run is a process of its own, in a process group of its own, whose output is appended to
//! `<dir>/.voxstrata-serve/runs/<id>/log.txt`. Its record, a [`RunRecord`], is rewritten to
//! `run.json` beside it at each change of state, and goes out as a `run` event as well. The id
//! is the start time, `YYYYMMDDTHHMMSS`, and a counter. A run is `starting` until its
//! `result.zarr/zarr.json` exists, then `running`, and ends `done` on exit code 0, `failed` on
//! any other end, and `stopped` where `DELETE` asked for the end. At the end the store is read
//! once more, so its last `store` event comes before the `run` event that ends the run.
//!
//! `DELETE` sends SIGTERM to the process group and SIGKILL after [`KILL_AFTER`] where it still
//! lives. The paths of a request are checked with [`resolve_inside`]: the study must be a file
//! under the directory, the output a path that does not exist yet, both without `..`, absolute
//! parts or a link out of the directory, and the output neither in a store directory
//! (`result.zarr`, `geometry.zarr`, `<name>.geometry.zarr`) nor below a directory holding a
//! `result.zarr`. While a run writes its store, the store is listed as
//! `running` ([`ServeState::set_writing`]).
//!
//! `run.json` holds the record and, while the run goes, its process: `"process": {"pid", "start"}`,
//! the process id and the start time the kernel gives it (field 22 of `/proc/<pid>/stat`, in
//! clock ticks since the boot), which tell the process apart from a later one that takes the
//! same id.
//!
//! When this server shuts down, its runs are not stopped: they are processes of their own and go
//! on, their records stay `starting` or `running` on disk. The records of the directory are
//! loaded when the watcher or the router is made ([`load_runs`]). One left `starting` or
//! `running` whose process still lives, with the start time of the record, is adopted: it stays
//! as it is, and the server follows it by polling every [`ADOPTED_POLL`] (its store, whether the
//! process lives) and stops it on `DELETE` as its own. When the process is gone, the run ends as
//! its store says: `done` where every output time is written, else `failed` (`stopped` where
//! `DELETE` asked for the end), with no exit code, which only the process's parent knows. One
//! whose process is gone, or whose record names none, is `failed` with no exit code.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use contracts::serve::{RunEngine, RunRecord, RunRequest, RunState, RunStateAt, ServeMessage};

use serde::{Deserialize, Serialize};

use crate::events::refresh;
use crate::stores::store_entry;
use crate::{App, RESULT_STORE, STATE_DIR, ServeConfig, ServeState, is_store_name, resolve_inside};

/// How long a stopped run has to end after SIGTERM before it is killed.
pub const KILL_AFTER: Duration = Duration::from_secs(10);

/// How often a run that is starting is checked for its store.
const POLL: Duration = Duration::from_millis(50);

/// How often the process of an adopted run is checked for its end.
pub const ADOPTED_POLL: Duration = Duration::from_secs(1);

/// The number of lines of a log a record holds.
const TAIL_LINES: usize = 20;

/// The most bytes read from the end of a log for its tail.
const TAIL_BYTES: u64 = 64 * 1024;

/// The runs of a server: every record, and what is known of the processes going.
#[derive(Debug, Default)]
pub(crate) struct Runs {
    /// The records by id, which sort by start time.
    records: BTreeMap<String, RunRecord>,
    /// The runs whose process is going, by id.
    active: HashMap<String, Active>,
    /// Makes the ids of runs started in one second apart.
    counter: u32,
    /// Whether the records of the directory were loaded.
    loaded: bool,
}

/// A process going.
#[derive(Debug)]
struct Active {
    /// Its process id, which is that of its group; 0 once the process is reaped.
    pid: i32,
    /// Its start time (`/proc/<pid>/stat`), where known.
    start: Option<u64>,
    /// Whether it was adopted from the record of an earlier server: not a child of this one, so
    /// its id is signalled only while it names the process with its start time.
    adopted: bool,
    /// Whether it was asked to stop.
    stopping: bool,
    /// Its output directory as resolved: no other run may use it or a path in or above it.
    out: std::path::PathBuf,
    /// The generation of the store it left, once it ended, for its record.
    generation: Option<String>,
}

/// The routes of run control.
pub(crate) fn routes() -> Router<Arc<App>> {
    Router::new()
        .route("/api/runs", get(list).post(start))
        .route("/api/runs/{id}", get(one).delete(stop))
}

/// The process of a run as its record holds it: its id and its start time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Process {
    pid: i32,
    start: u64,
}

/// `run.json`: the record of a run, and its process while it goes.
#[derive(Debug, Serialize, Deserialize)]
struct Saved {
    #[serde(flatten)]
    record: RunRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    process: Option<Process>,
    /// The generation of the store the run left as it ended, where it left one: a store of
    /// another generation at its path is not the run's ([`ServeState::set_run_ended`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generation: Option<String>,
}

/// The start time of the process `pid` (field 22 of `/proc/<pid>/stat`, clock ticks since the
/// boot); `None` where there is no such process, or it has ended and waits for its parent (a
/// zombie).
fn process_start(pid: i32) -> Option<u64> {
    if pid <= 0 {
        return None;
    }
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name, field 2, is in parentheses and may hold spaces: the fields after the last `)`.
    let mut fields = stat.get(stat.rfind(')')? + 2..)?.split(' ');
    let state = fields.next()?;
    if matches!(state, "Z" | "X" | "x") {
        return None;
    }
    // Field 3 was the state: field 22 is 19 further.
    fields.nth(18)?.parse().ok()
}

/// Whether `process` still lives: its id names a process of its start time.
fn lives(process: Process) -> bool {
    process_start(process.pid) == Some(process.start)
}

/// Reads the records of the directory of `config` into `state` once: a run left `starting` or
/// `running` whose process lives is adopted, followed by a task of its own (so this is called on
/// a Tokio runtime); one whose process is gone is `failed`. The store of a run that ended short
/// is `failed` ([`ServeState::set_run_ended`]).
pub(crate) fn load_runs(config: &Arc<ServeConfig>, state: &Arc<ServeState>) {
    let dir = &config.dir;
    let mut runs = state.runs.lock().expect("the lock of the runs");
    if runs.loaded {
        return;
    }
    runs.loaded = true;
    let Ok(entries) = std::fs::read_dir(dir.join(STATE_DIR).join("runs")) else {
        return;
    };
    let app = Arc::new(App {
        config: config.clone(),
        state: state.clone(),
    });
    for entry in entries.flatten() {
        let file = entry.path().join("run.json");
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        let Ok(Saved {
            mut record,
            process,
            mut generation,
        }) = serde_json::from_slice::<Saved>(&bytes)
        else {
            log::warn!("{}: not a run record, skipped", file.display());
            continue;
        };
        if matches!(record.state, RunState::Starting | RunState::Running) {
            let live = process.filter(|&p| lives(p));
            let out = resolve_inside(dir, &record.out);
            match (live, out) {
                (Some(process), Some(out)) => {
                    log::info!(
                        "run {}: its process {} is going, followed again",
                        record.id,
                        process.pid
                    );
                    runs.active.insert(
                        record.id.clone(),
                        Active {
                            pid: process.pid,
                            start: Some(process.start),
                            adopted: true,
                            stopping: false,
                            out,
                            generation: None,
                        },
                    );
                    state.set_writing(&record.out, true);
                    tokio::spawn(supervise(
                        app.clone(),
                        record.id.clone(),
                        Followed::Adopted(process),
                    ));
                }
                _ => {
                    record.state = RunState::Failed;
                    record.exit = None;
                    record.states.push(reached(RunState::Failed));
                    generation = store_entry(dir, &result_store(&record.out)).map(|e| e.generation);
                    write_record(dir, &record, None, generation.as_deref());
                }
            }
        }
        if let Some(store) = &record.store
            && !matches!(record.state, RunState::Starting | RunState::Running)
        {
            state.set_run_ended(store, record.state == RunState::Done, generation.as_deref());
        }
        runs.records.insert(record.id.clone(), record);
    }
}

impl ServeState {
    /// The `run` events a connection starts with.
    pub(crate) fn run_messages(&self) -> Vec<ServeMessage> {
        let runs = self.runs.lock().expect("the lock of the runs");
        runs.records
            .values()
            .cloned()
            .map(ServeMessage::Run)
            .collect()
    }
}

/// An error answer.
fn error(status: StatusCode, message: impl Into<String>) -> Response {
    let message = message.into();
    (status, Json(ServeMessage::Error { message })).into_response()
}

/// `GET /api/runs`.
async fn list(State(app): State<Arc<App>>) -> Json<ServeMessage> {
    let runs = app.state.runs.lock().expect("the lock of the runs");
    Json(ServeMessage::Runs {
        runs: runs.records.values().cloned().collect(),
    })
}

/// `GET /api/runs/<id>`.
async fn one(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>) -> Response {
    let runs = app.state.runs.lock().expect("the lock of the runs");
    match runs.records.get(&id) {
        Some(record) => Json(ServeMessage::Run(record.clone())).into_response(),
        None => error(StatusCode::NOT_FOUND, format!("no run {id}")),
    }
}

/// `POST /api/runs`: the body is a [`RunRequest`], bare or as the message `run_request`.
async fn start(State(app): State<Arc<App>>, body: Bytes) -> Response {
    let request = match parse_request(&body) {
        Ok(request) => request,
        Err(message) => return error(StatusCode::BAD_REQUEST, message),
    };
    if let Err(message) = check_options(&request) {
        return error(StatusCode::BAD_REQUEST, message);
    }
    let dir = &app.config.dir;
    // The checks and the claim of `out` are made under the lock, so that two requests cannot
    // both take the same directory.
    let mut runs = app.state.runs.lock().expect("the lock of the runs");
    let (study, out) = match check(dir, &request, runs.active.values().map(|a| a.out.as_path())) {
        Ok(paths) => paths,
        Err(message) => return error(StatusCode::BAD_REQUEST, message),
    };
    let args = option_args(&request);
    if runs.active.len() >= app.config.max_runs as usize {
        let _ = std::fs::remove_dir(&out);
        return error(
            StatusCode::CONFLICT,
            format!("{} runs are going, the most allowed", app.config.max_runs),
        );
    }
    let id = loop {
        let id = format!("{}-{:03}", now_stamp(), runs.counter);
        runs.counter += 1;
        if !runs.records.contains_key(&id) {
            break id;
        }
    };
    let mut record = RunRecord {
        id: id.clone(),
        study: request.study,
        out: request.out,
        store: None,
        state: RunState::Starting,
        states: vec![reached(RunState::Starting)],
        exit: None,
        log_tail: Vec::new(),
    };
    let mut process = None;
    match spawn(&app, &id, &study, &out, &args) {
        Ok(child) => {
            let pid = child.id().map_or(0, |pid| pid as i32);
            let start = process_start(pid);
            process = start.map(|start| Process { pid, start });
            runs.active.insert(
                id.clone(),
                Active {
                    pid,
                    start,
                    adopted: false,
                    stopping: false,
                    out: out.clone(),
                    generation: None,
                },
            );
            app.state.set_writing(&record.out, true);
            tokio::spawn(supervise(app.clone(), id.clone(), Followed::Child(child)));
        }
        Err(message) => {
            record.state = RunState::Failed;
            record.states.push(reached(RunState::Failed));
            record.log_tail = vec![message];
            let _ = std::fs::remove_dir(&out);
        }
    }
    write_record(dir, &record, process, None);
    runs.records.insert(id, record.clone());
    let _ = app.state.events.send(ServeMessage::Run(record.clone()));
    (StatusCode::CREATED, Json(ServeMessage::Run(record))).into_response()
}

/// The request in a body.
fn parse_request(body: &[u8]) -> Result<RunRequest, String> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("not JSON: {e}"))?;
    if value.get("type").is_some() {
        match serde_json::from_value::<ServeMessage>(value) {
            Ok(ServeMessage::RunRequest(request)) => Ok(request),
            Ok(_) => Err("not a run request".to_owned()),
            Err(e) => Err(format!("not a run request: {e}")),
        }
    } else {
        serde_json::from_value(value).map_err(|e| format!("not a run request: {e}"))
    }
}

/// The paths of the study and of the output as they are to be used, or why the request is bad.
fn check<'a>(
    dir: &Path,
    request: &RunRequest,
    active: impl Iterator<Item = &'a Path>,
) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let root = dir
        .canonicalize()
        .map_err(|e| format!("the directory: {e}"))?;
    let own = root.join(STATE_DIR);
    let study = resolve_inside(dir, &request.study)
        .filter(|p| p.is_file() && !p.starts_with(&own))
        .ok_or_else(|| format!("study {:?}: not a file under the directory", request.study))?;
    let bad = || format!("out {:?}: not a path under the directory", request.out);
    let out = resolve_inside(dir, &request.out)
        .filter(|p| !p.starts_with(&own))
        .ok_or_else(bad)?;
    // No run writes into a store or below one: not in a store directory (`result.zarr`, a
    // geometry store), nor in a directory that holds a `result.zarr` (whose store would be listed
    // with the new one inside it).
    if let Some(part) = request.out.split('/').find(|part| is_store_name(part)) {
        return Err(format!("out {:?}: inside a store ({part})", request.out));
    }
    let mut above = request.out.as_str();
    while let Some((parent, _)) = above.rsplit_once('/') {
        if resolve_inside(dir, &format!("{parent}/{RESULT_STORE}")).is_some_and(|p| p.exists()) {
            return Err(format!(
                "out {:?}: inside the directory of the store {parent:?}",
                request.out
            ));
        }
        above = parent;
    }
    // No link in the part that exists: the store is keyed by the path as given, the watcher's by
    // the real one.
    let mut walked = root.clone();
    for part in request.out.split('/') {
        walked.push(part);
        match walked.symlink_metadata() {
            Ok(meta) if meta.file_type().is_symlink() => return Err(bad()),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    if active
        .into_iter()
        .any(|a| a.starts_with(&out) || out.starts_with(a))
    {
        return Err(format!("out {:?}: in use by a run going", request.out));
    }
    // Claim the directory: a second request for it finds it made.
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot make {}: {e}", parent.display()))?;
    }
    match std::fs::create_dir(&out) {
        Ok(()) => Ok((study, out)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(format!("out {:?}: exists already", request.out))
        }
        Err(e) => Err(format!("out {:?}: {e}", request.out)),
    }
}

/// The options of a request as the arguments of `voxstrata run`, made from its typed fields only.
fn option_args(request: &RunRequest) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(engine) = request.engine {
        args.push("--engine".to_owned());
        args.push(
            match engine {
                RunEngine::Fem => "fem",
                RunEngine::Voxel => "voxel",
            }
            .to_owned(),
        );
    }
    if let Some(um) = request.voxel_um {
        args.push("--voxel-um".to_owned());
        args.push(um.to_string());
    }
    if let Some(threads) = request.threads {
        args.push("--threads".to_owned());
        args.push(threads.to_string());
    }
    args
}

/// Why the options of a request are refused, if they are.
fn check_options(request: &RunRequest) -> Result<(), String> {
    if let Some(um) = request.voxel_um {
        if !(um.is_finite() && um > 0.0) {
            return Err(format!("voxel_um {um}: must be a number above 0"));
        }
        if request.engine != Some(RunEngine::Voxel) {
            return Err("voxel_um needs \"engine\": \"voxel\"".to_owned());
        }
    }
    if request.threads == Some(0) {
        return Err("threads 0: must be at least 1".to_owned());
    }
    Ok(())
}

/// Starts the process of a run, its output appended to its log.
fn spawn(
    app: &App,
    id: &str,
    study: &Path,
    out: &Path,
    options: &[String],
) -> Result<tokio::process::Child, String> {
    let folder = app.config.dir.join(STATE_DIR).join("runs").join(id);
    std::fs::create_dir_all(&folder)
        .map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("log.txt"))
        .map_err(|e| format!("cannot open the log: {e}"))?;
    let errors = log
        .try_clone()
        .map_err(|e| format!("cannot open the log: {e}"))?;
    tokio::process::Command::new(&app.config.runner)
        .arg("run")
        .arg(study)
        .arg("--out")
        .arg(out)
        .args(options)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(errors))
        .process_group(0)
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", app.config.runner.display()))
}

/// `DELETE /api/runs/<id>`: asks a run going to end. The answer is 202 with the record as it is;
/// the state becomes `stopped` when the process has ended.
async fn stop(State(app): State<Arc<App>>, UrlPath(id): UrlPath<String>) -> Response {
    let mut runs = app.state.runs.lock().expect("the lock of the runs");
    let Some(record) = runs.records.get(&id).cloned() else {
        return error(StatusCode::NOT_FOUND, format!("no run {id}"));
    };
    let Some(active) = runs.active.get_mut(&id) else {
        return error(StatusCode::CONFLICT, format!("run {id} is not going"));
    };
    if !active.stopping {
        active.stopping = true;
        signal(active, libc::SIGTERM);
        tokio::spawn(kill_later(app.clone(), id));
    }
    (StatusCode::ACCEPTED, Json(ServeMessage::Run(record))).into_response()
}

/// Sends `signal` to the process group of `active`, while its process is not reaped and, for an
/// adopted one, while its id still names the process of its start time.
fn signal(active: &Active, signal: i32) {
    if active.pid <= 0 || (active.adopted && process_start(active.pid) != active.start) {
        return;
    }
    // SAFETY: kill(2) takes plain integers and touches no memory of ours.
    unsafe {
        libc::kill(-active.pid, signal);
    }
}

/// Kills the group of a run that was asked to stop and is still going after [`KILL_AFTER`].
async fn kill_later(app: Arc<App>, id: String) {
    tokio::time::sleep(KILL_AFTER).await;
    let runs = app.state.runs.lock().expect("the lock of the runs");
    if let Some(active) = runs.active.get(&id) {
        signal(active, libc::SIGKILL);
    }
}

/// The process of a run followed: a child of this server, or one adopted from the record of an
/// earlier server.
enum Followed {
    Child(tokio::process::Child),
    Adopted(Process),
}

impl Followed {
    /// Resolves when the process has ended: with its exit code for a child (`None` where a
    /// signal ended it), with `None` for an adopted process, whose end only its parent learns.
    async fn ended(&mut self) -> Option<Option<i32>> {
        match self {
            Followed::Child(child) => Some(child.wait().await.ok().and_then(|s| s.code())),
            Followed::Adopted(process) => {
                while lives(*process) {
                    tokio::time::sleep(ADOPTED_POLL).await;
                }
                None
            }
        }
    }
}

/// Follows a process until it ends: `running` when its store appears, then its end.
async fn supervise(app: Arc<App>, id: String, mut process: Followed) {
    let Some((out, mut running)) = app
        .state
        .runs
        .lock()
        .expect("the lock of the runs")
        .records
        .get(&id)
        .map(|r| (r.out.clone(), r.state == RunState::Running))
    else {
        return;
    };
    let zarr = app
        .config
        .dir
        .join(&out)
        .join(RESULT_STORE)
        .join("zarr.json");
    let ended = process.ended();
    tokio::pin!(ended);
    let exit = loop {
        tokio::select! {
            exit = &mut ended => break exit,
            () = tokio::time::sleep(POLL), if !running => {
                if zarr.exists() {
                    running = true;
                    change(&app, &id, RunState::Running, None, Some(&out));
                }
            }
        }
    };
    if !running && zarr.exists() {
        change(&app, &id, RunState::Running, None, Some(&out));
    }
    // The process is reaped: its id must not be signalled again after this. Where it was asked to
    // stop, members of its group that ignored SIGTERM are killed now.
    let stopping = {
        let mut runs = app.state.runs.lock().expect("the lock of the runs");
        runs.active.get_mut(&id).is_some_and(|a| {
            if a.stopping {
                signal(a, libc::SIGKILL);
            }
            a.pid = 0;
            a.stopping
        })
    };
    // The store is read as it ends before the run is said to end.
    app.state.set_writing(&out, false);
    let left = store_entry(&app.config.dir, &result_store(&out));
    let state = if stopping {
        RunState::Stopped
    } else {
        match exit {
            Some(Some(0)) => RunState::Done,
            Some(_) => RunState::Failed,
            // An adopted process: as its store says.
            None => match &left {
                Some(entry) if entry.written == entry.times => RunState::Done,
                _ => RunState::Failed,
            },
        }
    };
    let generation = left.map(|e| e.generation);
    if let Some(active) = (app.state.runs.lock().expect("the lock of the runs"))
        .active
        .get_mut(&id)
    {
        active.generation.clone_from(&generation);
    }
    app.state
        .set_run_ended(&out, state == RunState::Done, generation.as_deref());
    refresh(&app.config.dir, &app.state, &result_store(&out));
    change(&app, &id, state, Some(exit.flatten()), None);
    app.state
        .runs
        .lock()
        .expect("the lock of the runs")
        .active
        .remove(&id);
}

/// Moves the run `id` to `state`: its record is changed, written and sent as an event. `exit` is
/// given where the process ended, `store` where its store is known (and read, so that it is
/// listed as `running`).
fn change(app: &App, id: &str, state: RunState, exit: Option<Option<i32>>, store: Option<&str>) {
    if let Some(store) = store {
        refresh(&app.config.dir, &app.state, &result_store(store));
    }
    let tail = log_tail(
        &app.config
            .dir
            .join(STATE_DIR)
            .join("runs")
            .join(id)
            .join("log.txt"),
    );
    let (record, process, generation) = {
        let mut runs = app.state.runs.lock().expect("the lock of the runs");
        let Some(record) = runs.records.get_mut(id) else {
            return;
        };
        record.state = state;
        record.states.push(reached(state));
        if let Some(exit) = exit {
            record.exit = exit;
        }
        if let Some(store) = store {
            record.store = Some(store.to_owned());
        }
        record.log_tail = tail;
        let record = record.clone();
        let _ = app.state.events.send(ServeMessage::Run(record.clone()));
        // The process, while the run goes, for a server that adopts it.
        let process = (runs.active.get(id))
            .filter(|_| matches!(state, RunState::Starting | RunState::Running))
            .and_then(|a| {
                Some(Process {
                    pid: a.pid,
                    start: a.start?,
                })
            });
        let generation = (runs.active.get(id)).and_then(|a| a.generation.clone());
        (record, process, generation)
    };
    write_record(&app.config.dir, &record, process, generation.as_deref());
}

/// Writes `run.json` of `record`, its process `process` (while it goes) and the generation
/// `generation` of the store it left (once it ended), by a new file renamed over the old one. A
/// failure is logged.
fn write_record(
    dir: &Path,
    record: &RunRecord,
    process: Option<Process>,
    generation: Option<&str>,
) {
    let folder = dir.join(STATE_DIR).join("runs").join(&record.id);
    let result = std::fs::create_dir_all(&folder).and_then(|()| {
        let tmp = folder.join("run.json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(&Saved {
                record: record.clone(),
                process,
                generation: generation.map(str::to_owned),
            })
            .expect("a record as JSON"),
        )?;
        std::fs::rename(&tmp, folder.join("run.json"))
    });
    if let Err(e) = result {
        log::warn!(
            "{}: cannot write the record of run {}: {e}",
            folder.display(),
            record.id
        );
    }
}

/// The last [`TAIL_LINES`] lines of the log at `path`, empty where it cannot be read.
fn log_tail(path: &Path) -> Vec<String> {
    let read = || -> std::io::Result<String> {
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let text = read().unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(TAIL_LINES)..]
        .iter()
        .map(|l| (*l).to_owned())
        .collect()
}

/// The seconds since the epoch, split as (year, month, day, hour, minute, second) in UTC.
fn civil(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86400) as i64;
    let rest = (secs % 86400) as u32;
    // days since 0000-03-01 (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day, rest / 3600, rest % 3600 / 60, rest % 60)
}

/// Now as seconds since the epoch.
fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Now as RFC 3339 in UTC, `2026-12-17T10:15:00Z`.
fn now_rfc3339() -> String {
    let (y, mo, d, h, mi, s) = civil(now_secs());
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// `state`, reached now.
fn reached(state: RunState) -> RunStateAt {
    RunStateAt {
        state,
        at: now_rfc3339(),
    }
}

/// The store directory of the store a run into `out` writes: `<out>/result.zarr`.
fn result_store(out: &str) -> String {
    format!("{out}/{RESULT_STORE}")
}

/// Now as the start of an id, `20261217T101500`.
fn now_stamp() -> String {
    let (y, mo, d, h, mi, s) = civil(now_secs());
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(
        engine: Option<RunEngine>,
        voxel_um: Option<f64>,
        threads: Option<u32>,
    ) -> RunRequest {
        RunRequest {
            study: "s.json".into(),
            out: "o".into(),
            engine,
            voxel_um,
            threads,
        }
    }

    #[test]
    fn the_options_of_a_request_are_the_arguments_of_a_run() {
        assert!(option_args(&request(None, None, None)).is_empty());
        let all = request(Some(RunEngine::Voxel), Some(10.0), Some(4));
        assert_eq!(
            option_args(&all),
            ["--engine", "voxel", "--voxel-um", "10", "--threads", "4"]
        );
        assert_eq!(
            option_args(&request(Some(RunEngine::Fem), None, None)),
            ["--engine", "fem"]
        );
        assert_eq!(
            option_args(&request(Some(RunEngine::Voxel), Some(12.5), None))[3],
            "12.5"
        );
    }

    #[test]
    fn bad_options_are_refused() {
        let voxel = Some(RunEngine::Voxel);
        assert!(check_options(&request(voxel, Some(10.0), Some(1))).is_ok());
        assert!(check_options(&request(None, None, None)).is_ok());
        for bad in [
            request(voxel, Some(0.0), None),
            request(voxel, Some(-5.0), None),
            request(voxel, Some(f64::NAN), None),
            request(voxel, Some(f64::INFINITY), None),
            request(None, Some(10.0), None),
            request(Some(RunEngine::Fem), Some(10.0), None),
            request(None, None, Some(0)),
        ] {
            assert!(check_options(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_calendar_date_of_a_time() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(1_781_691_300), (2026, 6, 17, 10, 15, 0));
        assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0, 0));
    }
}
