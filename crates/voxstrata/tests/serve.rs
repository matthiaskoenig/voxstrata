//! `voxstrata serve` end to end: the binary serving a directory, a golden study started through
//! its API and followed through its events, and every file the server calls final checked
//! against the bytes it had when it was first seen. The server and its runs are processes of the
//! binary, as a user starts them; the test reads them over HTTP only, with the token the server
//! made and printed in the viewer's URL.
#![cfg(feature = "serve")]

mod common;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::c_cache;
use contracts::serve::{RunEngine, RunRequest, RunState, ServeMessage, StoreEntry};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The most a run through the server may take.
const LIMIT: Duration = Duration::from_secs(120);

/// The server process, ended with the test.
struct Server {
    child: Child,
    base: String,
    /// The token the server made, from the viewer's URL it printed.
    token: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        // A run is a process group of its own and outlives the server: stop the ones going, so
        // that a failed test leaves none behind.
        stop_runs(&self.base, &self.token);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// `voxstrata serve <dir> --bind 127.0.0.1:0`, once it has printed its address and the
    /// viewer's URL with its token.
    fn start(dir: &Path) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_voxstrata"))
            .arg("serve")
            .arg(dir)
            .args(["--bind", "127.0.0.1:0"])
            .env_remove("LD_LIBRARY_PATH")
            .env_remove("VOXSTRATA_MESHER")
            .env("SBMLSIM_C_CACHE", c_cache())
            .env("VOXSTRATA_THREADS", "1")
            .stdout(Stdio::piped())
            .spawn()
            .expect("voxstrata serve starts");
        // The first two lines, read on a thread so that a server which prints none fails the
        // test.
        let stdout = child.stdout.take().expect("its stdout");
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            for _ in 0..2 {
                let mut line = String::new();
                let _ = reader.read_line(&mut line);
                let _ = send.send(line);
            }
            // Keep the pipe open for what the server prints after.
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        let line = || {
            receive
                .recv_timeout(Duration::from_secs(30))
                .unwrap_or_default()
        };
        let (first, second) = (line(), line());
        let mut server = Server {
            child,
            base: String::new(),
            token: String::new(),
        };
        let addr = first
            .strip_prefix("listening on ")
            .unwrap_or_else(|| panic!("the first line is not `listening on <addr>`: {first:?}"));
        server.base = format!("http://{}", addr.trim());
        let viewer = format!(
            "viewer: https://matthiaskoenig.github.io/voxstrata-viewer/showcase/app/?store={}/#token=",
            server.base
        );
        let token = second
            .strip_prefix(&viewer)
            .unwrap_or_else(|| panic!("the second line is not `{viewer}<token>`: {second:?}"));
        server.token = token.trim().to_owned();
        assert_eq!(server.token.len(), 64, "{second:?}");
        server
    }

    /// A client which sends the token of the server.
    fn client(&self) -> reqwest::blocking::Client {
        client(&self.token, Some(Duration::from_secs(30)))
    }
}

/// A client which sends `token`, with the timeout `timeout`.
fn client(token: &str, timeout: Option<Duration>) -> reqwest::blocking::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    let bearer = format!("Bearer {token}").parse().expect("a header");
    headers.insert(reqwest::header::AUTHORIZATION, bearer);
    reqwest::blocking::Client::builder()
        .default_headers(headers)
        .timeout(timeout)
        .build()
        .expect("a client")
}

/// Stops every run of the server at `base` of the token `token` which has not ended, and waits
/// until each has.
fn stop_runs(base: &str, token: &str) {
    let client = client(token, Some(Duration::from_secs(10)));
    let Ok(response) = client.get(format!("{base}/api/runs")).send() else {
        return;
    };
    let Ok(ServeMessage::Runs { runs }) = response.json() else {
        return;
    };
    let going = |state: RunState| matches!(state, RunState::Starting | RunState::Running);
    for run in runs.iter().filter(|r| going(r.state)) {
        let _ = client.delete(format!("{base}/api/runs/{}", run.id)).send();
    }
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        let ended = client
            .get(format!("{base}/api/runs"))
            .send()
            .and_then(|r| r.json::<ServeMessage>())
            .is_ok_and(|m| {
                matches!(m, ServeMessage::Runs { runs } if runs.iter().all(|r| !going(r.state)))
            });
        if ended {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The messages of `/api/events` of `server`, read on a thread of their own.
fn follow(server: &Server) -> mpsc::Receiver<ServeMessage> {
    let (send, receive) = mpsc::channel();
    let url = format!("{}/api/events", server.base);
    let client = client(&server.token, None);
    std::thread::spawn(move || {
        let response = client.get(url).send().expect("the events connect");
        for line in BufReader::new(response).lines() {
            let Ok(line) = line else { return };
            if let Some(data) = line.strip_prefix("data:") {
                let message = serde_json::from_str(data.trim())
                    .unwrap_or_else(|e| panic!("an event that is no message: {data}: {e}"));
                if send.send(message).is_err() {
                    return;
                }
            }
        }
    });
    receive
}

/// The sha256 of every file of `root` which `is_final` calls final, by its key, for the
/// output times `written` of a store of `format`.
fn finals(root: &Path, format: &str, written: u32) -> BTreeMap<String, String> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let key = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let path = entry.path();
            if path.is_dir() {
                walk(&path, &format!("{key}/"), out);
            } else {
                out.push((key, path));
            }
        }
    }
    let mut files = Vec::new();
    walk(root, "", &mut files);
    files
        .into_iter()
        // `recorded` is true: the stores of this binary's writers keep `written` in their root.
        .filter(|(key, _)| serve::is_final(format, key, written, true))
        .filter_map(|(key, path)| {
            // A file the run has just replaced or removed is not one of the final ones.
            let bytes = std::fs::read(path).ok()?;
            Some((
                key,
                Sha256::digest(bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            ))
        })
        .collect()
}

/// Starts the golden study `study` (and what it reads, in `inputs`, relative to `testdata`)
/// through a server, with the engine and voxel edge `voxel` where given, and follows it to its
/// end.
fn serves_a_real_run(name: &str, study: &str, inputs: &[&str], voxel: Option<f64>) {
    let testdata = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("serve")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    for input in inputs {
        copy(&testdata.join(input), &dir.join(input));
    }
    let study_rel = format!("golden/{study}");
    let out_rel = format!("runs/{name}");

    let server = Server::start(&dir);
    // Without the token, nothing.
    let refused = reqwest::blocking::get(format!("{}/api/stores", server.base)).expect("an answer");
    assert_eq!(refused.status(), 401);
    let events = follow(&server);
    let client = server.client();
    let response = client
        .post(format!("{}/api/runs", server.base))
        .json(&ServeMessage::RunRequest(RunRequest {
            study: study_rel.clone(),
            out: out_rel.clone(),
            engine: voxel.map(|_| RunEngine::Voxel),
            voxel_um: voxel,
            threads: None,
        }))
        .send()
        .expect("the run is posted");
    assert_eq!(response.status(), 201, "{}", response.text().unwrap());

    let root = dir.join(&out_rel).join("result.zarr");
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut generation = String::new();
    // (generation, written, times) of each store event.
    let mut sequence: Vec<(String, u32, u32)> = Vec::new();
    let mut format = String::new();
    let started = Instant::now();
    let done = loop {
        let left = LIMIT.saturating_sub(started.elapsed());
        let message = events
            .recv_timeout(left.max(Duration::from_millis(1)))
            .unwrap_or_else(|e| panic!("no end of the run ({e}); written: {sequence:?}"));
        match message {
            ServeMessage::Store(entry) if entry.path == out_rel => {
                if entry.generation != generation {
                    // A new store (or the same one after its creation): what is final is judged
                    // again from its first event.
                    generation = entry.generation.clone();
                    seen.clear();
                }
                assert!(
                    entry.written <= entry.times,
                    "written {} beyond times {}; written: {sequence:?}",
                    entry.written,
                    entry.times
                );
                if let Some((g, w, _)) = sequence.last()
                    && *g == entry.generation
                {
                    assert!(
                        entry.written >= *w,
                        "written fell from {w} to {}; written: {sequence:?}",
                        entry.written
                    );
                }
                sequence.push((entry.generation.clone(), entry.written, entry.times));
                format = entry.format.clone();
                for (key, hash) in finals(&root, &format, entry.written) {
                    let first = seen.entry(key.clone()).or_insert_with(|| hash.clone());
                    assert_eq!(
                        *first, hash,
                        "the final file {key} changed after it was seen; written: {sequence:?}"
                    );
                }
            }
            ServeMessage::Run(run) => {
                if run.state == RunState::Failed || run.state == RunState::Stopped {
                    panic!("the run ended {:?}: {:#?}", run.state, run.log_tail);
                }
                if run.state == RunState::Done {
                    break run;
                }
            }
            _ => {}
        }
    };
    assert_eq!(done.store.as_deref(), Some(out_rel.as_str()), "{done:?}");
    let (_, written, times) = sequence.last().cloned().expect("a store event");
    assert!(times > 1, "written: {sequence:?}");
    assert_eq!(written, times, "the last store event: {sequence:?}");
    eprintln!("{name}: written {sequence:?} in {:?}", started.elapsed());

    // The files that were final when seen are the bytes at the end.
    assert!(!seen.is_empty(), "no final file was seen; {sequence:?}");
    let end = finals(&root, &format, times);
    for (key, hash) in &seen {
        assert_eq!(end.get(key), Some(hash), "{key} at the end; {sequence:?}");
    }

    // A range read of the root's metadata, through the server, is the file.
    let stores: ServeMessage = client
        .get(format!("{}/api/stores", server.base))
        .send()
        .expect("the stores")
        .json()
        .expect("their body");
    let ServeMessage::Stores { stores } = stores else {
        panic!("not stores");
    };
    let entry: &StoreEntry = stores
        .iter()
        .find(|s| s.path == out_rel)
        .expect("the store is listed");
    assert_eq!((entry.written, entry.times), (times, times));
    let file = std::fs::read(root.join("zarr.json")).expect("the root zarr.json");
    let url = format!("{}/{}/zarr.json", server.base, entry.href);
    let mut response = client
        .get(&url)
        .header("Range", format!("bytes=0-{}", file.len() - 1))
        .send()
        .expect("the range read");
    assert_eq!(response.status(), 206);
    let mut body = Vec::new();
    response.read_to_end(&mut body).unwrap();
    assert_eq!(body, file, "the root zarr.json through the server");
    let mut response = client
        .get(&url)
        .header("Range", "bytes=1-")
        .send()
        .expect("the range read from an offset");
    assert_eq!(response.status(), 206);
    let range = response.headers()["content-range"]
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(range, format!("bytes 1-{}/{}", file.len() - 1, file.len()));
    let mut tail = Vec::new();
    response.read_to_end(&mut tail).unwrap();
    assert_eq!(tail, file[1..], "the root zarr.json from byte 1");
    let meta: Value = serde_json::from_slice(&body).expect("JSON");
    assert!(meta.get("zarr_format").is_some());

    // A final chunk is immutable under the generation, and not under /stores/.
    let key = seen.keys().next().expect("a final key");
    let immutable = client.get(format!("{}/{}/{key}", server.base, entry.href));
    let header = immutable.send().expect("a chunk").headers()["cache-control"].clone();
    assert!(header.to_str().unwrap().contains("immutable"), "{header:?}");
    let live = client.get(format!(
        "{}/stores/{out_rel}/result.zarr/{key}",
        server.base
    ));
    let header = live.send().expect("a chunk").headers()["cache-control"].clone();
    assert_eq!(header, "no-cache");
}

/// Copies the file or directory `from` to `to`.
fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(from, to).unwrap();
    }
}

/// A study of the finite elements (result/4).
#[test]
fn serve_streams_a_real_run_of_the_finite_elements() {
    serves_a_real_run(
        "fem_2d_lobule",
        "fem-2d-lobule.study.json",
        &["golden", "models", "studies/lobules"],
        None,
    );
}

/// The voxel engine (result/5): the golden voxel-lobule study, a study of the finite elements
/// mapped onto voxels of 10 um, as the golden stores and the CLI tests run it.
#[test]
fn serve_streams_a_real_run_of_the_voxel_engine() {
    serves_a_real_run(
        "voxel_lobule",
        "voxel-lobule.study.json",
        &["golden", "models", "studies/lobules"],
        Some(10.0),
    );
}

/// The server's warnings reach stderr: a record of a run that is none is skipped, and said so.
#[test]
fn serve_logs_its_warnings_on_stderr() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("serve")
        .join("logs");
    let _ = std::fs::remove_dir_all(&dir);
    let record = dir.join(".voxstrata-serve/runs/bad/run.json");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, b"{ not a record").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_voxstrata"))
        .arg("serve")
        .arg(&dir)
        .args(["--bind", "127.0.0.1:0", "--no-token"])
        .env_remove("RUST_LOG")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("voxstrata serve starts");
    let mut stdout = BufReader::new(child.stdout.take().expect("its stdout"));
    let mut first = String::new();
    stdout.read_line(&mut first).expect("the first line");
    let addr = first
        .strip_prefix("listening on ")
        .expect("the address")
        .trim();
    // An answer of /api/runs: the records are loaded.
    let runs = reqwest::blocking::get(format!("http://{addr}/api/runs")).expect("the runs");
    assert_eq!(runs.status(), 200);
    child.kill().unwrap();
    child.wait().unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("its stderr")
        .read_to_string(&mut stderr)
        .unwrap();
    assert!(
        stderr.contains("not a run record, skipped") && stderr.contains("bad/run.json"),
        "{stderr:?}"
    );
}
