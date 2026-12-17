//! `voxstrata serve <dir>`: the result stores under a directory over HTTP, for viewers apart from
//! the simulator (the contract `serve-1`, `contracts::serve`, and `docs/contracts.md`).
//!
//! - `GET /api` is [`ServeMessage::Info`]: the server's version, the store formats it lists
//!   ([`FORMATS`]) and whether runs can be started through it.
//! - `GET /api/events` is a stream of `store` and `run` events, one per store and run at the
//!   connection and one per change after ([`watch`]).
//! - `POST /api/runs`, `GET /api/runs`, `GET /api/runs/<id>` and `DELETE /api/runs/<id>` start,
//!   list, show and stop runs of a study file under the directory, as `run` events too (the
//!   routes exist where `--max-runs` is above 0, see [`runs`]).
//! - `GET /api/stores` is [`ServeMessage::Stores`]: the stores under the directory
//!   ([`list_stores`]).
//! - `GET /g/<generation>/stores/<path>/result.zarr/<key>` is a file of a store, with `Range`,
//!   `ETag`, `Last-Modified` and `Cache-Control`: `immutable` where [`is_final`] holds, else
//!   `no-cache`. The generation is the store's as listed (`href` of its entry), and changes when
//!   a run makes the store again; a file under another generation is 410 Gone.
//! - `GET /stores/<path>/result.zarr/<key>` is the same file, always `no-cache`.
//!
//!   Nothing outside the directory is served ([`resolve_inside`]), nor anything but the files of
//!   the stores' `result.zarr`.
//!
//! It binds to `127.0.0.1:8787` by default; any address but a loopback one needs `--token`
//! ([`ServeArgs::config`]). The server's own records live in `<dir>/.voxstrata-serve`, which is
//! never listed as a store. The simulator's run path never sees the async runtime: only this
//! crate uses it.

mod access;
mod events;
mod files;
mod final_keys;
mod runs;
mod stores;

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use anyhow::{Context, bail};
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use contracts::serve::{SERVE_FORMAT, ServeInfo, ServeMessage, StoreEntry, StoreState};
use contracts::{RESULT_VERSION, RESULT_VOXEL_CONTRACT};
use tower_http::compression::CompressionLayer;

pub use events::{Watch, WatchHandle, watch};
pub use files::resolve_inside;
pub use final_keys::is_final;
pub use stores::list_stores;

/// The store formats the server lists and serves.
pub const FORMATS: [&str; 2] = [RESULT_VERSION, RESULT_VOXEL_CONTRACT];

/// The name of a store in its directory.
pub const RESULT_STORE: &str = "result.zarr";

/// The server's own directory under the served one: its records, never a store.
pub const STATE_DIR: &str = ".voxstrata-serve";

/// The address the server binds to by default.
pub const DEFAULT_BIND: &str = "127.0.0.1:8787";

/// What a server serves and how.
#[derive(Debug, Clone, PartialEq)]
pub struct ServeConfig {
    /// The served directory.
    pub dir: PathBuf,
    /// The address to listen on.
    pub bind: SocketAddr,
    /// The token every request must carry, read from the file of `--token`.
    pub token: Option<String>,
    /// The most runs going at once; 0 turns run control off.
    pub max_runs: u32,
    /// The origins answered with CORS.
    pub cors: Vec<String>,
    /// The binary runs are started with: the server's own by default.
    pub runner: PathBuf,
    /// How changes of the directory are found: a test hook, not a flag.
    pub watch: Watch,
}

/// What the server knows beyond the files: the stores as the watcher last read them, the events
/// of their changes, and the stores a run of its own writes.
#[derive(Debug)]
pub struct ServeState {
    /// The last entry of each store, by its path ([`watch`]).
    stores: RwLock<BTreeMap<String, StoreEntry>>,
    /// The events of the changes, to every connection of `/api/events`.
    events: tokio::sync::broadcast::Sender<ServeMessage>,
    /// Cancelled when the server shuts down: it ends every event stream, which would otherwise
    /// keep a graceful shutdown waiting.
    shutdown: tokio_util::sync::CancellationToken,
    /// The paths of the stores a run of this server writes, `running` while they are here.
    writing: RwLock<BTreeSet<String>>,
    /// The runs started through the server ([`runs`]).
    runs: Mutex<runs::Runs>,
}

impl Default for ServeState {
    fn default() -> Self {
        ServeState::with_capacity(1024)
    }
}

impl ServeState {
    /// A state whose events are buffered for `capacity` messages per connection: a connection
    /// that falls further behind is ended, and catches up by connecting again. A test hook;
    /// [`ServeState::default`] holds 1024.
    pub fn with_capacity(capacity: usize) -> ServeState {
        ServeState {
            stores: RwLock::default(),
            events: tokio::sync::broadcast::channel(capacity).0,
            shutdown: tokio_util::sync::CancellationToken::new(),
            writing: RwLock::default(),
            runs: Mutex::default(),
        }
    }

    /// Ends every event stream, now and from here on.
    pub fn shutdown(&self) {
        self.shutdown.cancel();
    }

    /// Marks the store of `path` as written by a run of this server (`writing`), or no longer.
    pub fn set_writing(&self, path: &str, writing: bool) {
        let mut paths = self
            .writing
            .write()
            .expect("the lock of the stores written");
        if writing {
            paths.insert(path.to_owned());
        } else {
            paths.remove(path);
        }
    }

    /// Whether a run of this server writes the store of `path`.
    pub fn is_writing(&self, path: &str) -> bool {
        (self.writing.read().expect("the lock of the stores written")).contains(path)
    }

    /// `entry` with the state `running` where a run of this server writes it.
    fn with_state(&self, mut entry: StoreEntry) -> StoreEntry {
        if self.is_writing(&entry.path) {
            entry.state = StoreState::Running;
        }
        entry
    }
}

/// The arguments of `voxstrata serve`.
#[derive(Debug, Clone, clap::Parser)]
#[command(
    override_usage = "voxstrata serve <DIR> [--bind <ADDR>] [--token <FILE>] [--max-runs <N>] [--cors <ORIGIN>...]"
)]
pub struct ServeArgs {
    /// The directory whose result stores are served: every directory below it that holds
    /// result.zarr.
    pub dir: PathBuf,
    /// The address to listen on. Any but a loopback address needs --token.
    #[arg(long, value_name = "ADDR", default_value = DEFAULT_BIND)]
    pub bind: SocketAddr,
    /// A file holding the token every request must carry, in the header Authorization: Bearer.
    #[arg(long, value_name = "FILE")]
    pub token: Option<PathBuf>,
    /// The most runs started through the server going at once; 0 turns run control off.
    #[arg(long, value_name = "N", default_value_t = 1)]
    pub max_runs: u32,
    /// The origins of web pages allowed to read the server (CORS): each a scheme, a host and a
    /// port where it is not the scheme's.
    #[arg(long, value_name = "ORIGIN", num_args = 1..)]
    pub cors: Vec<String>,
}

impl ServeArgs {
    /// The configuration of the arguments: the directory, which must be one, the token read from
    /// its file (one line, whitespace around it trimmed) and the runner, the binary running.
    ///
    /// Errors: an address that is not a loopback one without `--token` (naming the flag),
    /// a directory that is none, a token file that cannot be read or is empty, and a runner that
    /// cannot be found.
    pub fn config(self) -> anyhow::Result<ServeConfig> {
        if !self.bind.ip().is_loopback() && self.token.is_none() {
            bail!(
                "--bind {}: an address other than a loopback one is reachable from other \
                 machines, give a token with --token <FILE>",
                self.bind
            );
        }
        if !self.dir.is_dir() {
            bail!("{}: not a directory", self.dir.display());
        }
        if let Some(origin) = self.cors.iter().find(|o| !access::valid_origin(o)) {
            bail!(
                "--cors takes an origin such as https://example.github.io, not {origin}: a \
                 scheme, a host and an optional port, with no path, query or wildcard"
            );
        }
        let token = match &self.token {
            Some(file) => {
                let text = std::fs::read_to_string(file)
                    .with_context(|| format!("--token {}", file.display()))?;
                let token = text.trim();
                if token.is_empty() {
                    bail!("--token {}: the file is empty", file.display());
                }
                Some(token.to_owned())
            }
            None => None,
        };
        let runner = std::env::current_exe().context("the binary that runs")?;
        Ok(ServeConfig {
            dir: self.dir,
            bind: self.bind,
            token,
            max_runs: self.max_runs,
            cors: self.cors,
            runner,
            watch: Watch::default(),
        })
    }
}

/// What every handler shares.
#[derive(Debug)]
struct App {
    config: Arc<ServeConfig>,
    state: Arc<ServeState>,
}

/// The routes of the server of `config`, with the state `state`. The JSON of `/api` is
/// compressed; the files are not, so that their ranges are of their bytes.
pub fn router(config: Arc<ServeConfig>, state: Arc<ServeState>) -> Router {
    let app = Arc::new(App { config, state });
    let mut api = Router::new()
        .route("/api", get(info))
        .route("/api/stores", get(stores));
    if app.config.max_runs > 0 {
        app.state.load_runs(&app.config.dir);
        api = api.merge(runs::routes());
    }
    let api = api.layer(CompressionLayer::new());
    let routes = Router::new()
        .merge(api)
        .route("/api/events", get(events::events))
        .route("/stores/{*path}", get(files::store_file))
        .route(
            "/g/{generation}/stores/{*path}",
            get(files::generation_file),
        )
        .with_state(app.clone());
    access::protect(routes, app.config.token.as_deref(), &app.config.cors)
}

/// `GET /api`.
async fn info(State(app): State<Arc<App>>) -> Json<ServeMessage> {
    Json(ServeMessage::Info(ServeInfo {
        format: SERVE_FORMAT.to_owned(),
        voxstrata: env!("CARGO_PKG_VERSION").to_owned(),
        formats: FORMATS.map(str::to_owned).to_vec(),
        runs: app.config.max_runs > 0,
        max_runs: app.config.max_runs,
    }))
}

/// `GET /api/stores`.
async fn stores(State(app): State<Arc<App>>) -> Json<ServeMessage> {
    let dir = app.config.dir.clone();
    let stores = tokio::task::spawn_blocking(move || list_stores(&dir))
        .await
        .unwrap_or_default();
    let stores = stores
        .into_iter()
        .map(|s| app.state.with_state(s))
        .collect();
    Json(ServeMessage::Stores { stores })
}

/// Serves `config` until the process is told to stop (Ctrl-C or SIGTERM). Once it listens it
/// prints `listening on <addr>`, the address it is bound to (the port it was given where that was
/// 0), as the first line on stdout.
///
/// Errors: the address cannot be bound, and those of [`serve_on`].
pub async fn serve(config: ServeConfig) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .with_context(|| format!("cannot listen on {}", config.bind))?;
    println!("listening on {}", listener.local_addr()?);
    serve_on(listener, config, stopped()).await
}

/// Serves `config` on `listener` until `stop` resolves, then ends the event streams and the
/// server once its other requests are answered.
///
/// Errors: the watcher cannot start, and the server fails.
pub async fn serve_on(
    listener: tokio::net::TcpListener,
    config: ServeConfig,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let state = Arc::new(ServeState::default());
    let config = Arc::new(config);
    let _watcher = watch(config.clone(), state.clone())?;
    let app = router(config, state.clone());
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            stop.await;
            state.shutdown();
        })
        .await
        .context("the server failed")
}

/// Serves `config` as [`serve`] does, on a runtime of its own: for a caller that has none.
///
/// Errors: those of [`serve`], and the runtime cannot be made.
pub fn run(config: ServeConfig) -> anyhow::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("cannot start the runtime of the server")?
        .block_on(serve(config))
}

/// Resolves once the process is told to stop: Ctrl-C (SIGINT) or SIGTERM.
async fn stopped() {
    let interrupt = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                term.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}
