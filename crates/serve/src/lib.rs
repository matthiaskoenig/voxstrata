//! `voxstrata serve <dir>`: the result stores and the geometry stores under a directory over
//! HTTP, for viewers apart from the simulator (the contract `serve-1`, `contracts::serve`, and
//! `docs/contracts.md`). A store is known by its store directory: `<path>/result.zarr` of a
//! result store, or a directory `geometry.zarr` or `<name>.geometry.zarr` of a `geometry/1`
//! store, which `voxstrata import` writes ([`is_store_name`]).
//!
//! - `GET /api` is [`ServeMessage::Info`]: the server's version, the store formats it lists
//!   ([`FORMATS`]) and whether runs can be started through it.
//! - `GET /api/events` is a stream of `store` and `run` events, one per store and run at the
//!   connection and one per change after ([`watch`]).
//! - `POST /api/runs`, `GET /api/runs`, `GET /api/runs/<id>` and `DELETE /api/runs/<id>` start,
//!   list, show and stop runs of a study file under the directory, as `run` events too (the
//!   routes exist where `--max-runs` is above 0, see the module `runs`).
//! - `GET /api/stores` is [`ServeMessage::Stores`]: the stores under the directory
//!   ([`list_stores`]).
//! - `GET /g/<generation>/stores/<store>/<key>` is a file of the store of the store directory
//!   `<store>`, with `Range`, `ETag`, `Last-Modified` and `Cache-Control`: `immutable` where
//!   [`is_final`] holds (every file of a geometry store), else `no-cache`. The generation is the
//!   store's as listed (`href` of its entry), and changes when a run or an import makes the store
//!   again; a file under another generation is 410 Gone.
//! - `GET /stores/<store>/<key>` is the same file, always `no-cache`.
//!
//!   Nothing outside the directory is served ([`resolve_inside`]), nor anything but the files of
//!   the store directories.
//!
//! It binds to `127.0.0.1:8787` by default. Every request needs a token: the one of the file of
//! `--token`, or one the server makes at its start and prints in the viewer's URL; only a server
//! on a loopback address may go without (`--no-token`, [`ServeArgs::config`]). Whatever the
//! token, pages of other sites are kept out (`access`). The server's own records live in
//! `<dir>/.voxstrata-serve`, which is never listed as a store. The simulator's run path never
//! sees the async runtime: only this crate uses it.

mod access;
mod events;
mod files;
mod final_keys;
mod logger;
mod runs;
mod stores;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use anyhow::{Context, bail};
use axum::extract::State;
use axum::routing::get;
use axum::serve::ListenerExt;
use axum::{Json, Router};
use contracts::serve::{SERVE_FORMAT, ServeInfo, ServeMessage, StoreEntry, StoreState};
use contracts::{GEOMETRY_VERSION, RESULT_VERSION, RESULT_VOXEL_CONTRACT};
use tower_http::compression::CompressionLayer;

pub use events::{Watch, WatchHandle, watch};
pub use files::resolve_inside;
pub use final_keys::is_final;
pub use logger::install_logger;
pub use stores::list_stores;

/// The store formats the server lists and serves.
pub const FORMATS: [&str; 3] = [RESULT_VERSION, RESULT_VOXEL_CONTRACT, GEOMETRY_VERSION];

/// The name of a result store in its directory.
pub const RESULT_STORE: &str = "result.zarr";

/// The name of a geometry store a model's directory holds, beside the names
/// `<name>.geometry.zarr` ([`is_store_name`]).
pub const GEOMETRY_STORE: &str = "geometry.zarr";

/// Whether `name` is the name of a store directory: `result.zarr`, `geometry.zarr`, or a name
/// ending in `.geometry.zarr` with a non-empty stem (the name `voxstrata import` writes by
/// default). The server never looks for stores inside a directory of such a name.
pub fn is_store_name(name: &str) -> bool {
    name == RESULT_STORE
        || name == GEOMETRY_STORE
        || name
            .strip_suffix(GEOMETRY_STORE)
            .and_then(|stem| stem.strip_suffix('.'))
            .is_some_and(|stem| !stem.is_empty())
}

/// The server's own directory under the served one: its records, never a store.
pub const STATE_DIR: &str = ".voxstrata-serve";

/// The address the server binds to by default.
pub const DEFAULT_BIND: &str = "127.0.0.1:8787";

/// The viewer's app page on its site, whose URL with the server's address the server prints at
/// its start. The site's root forwards `?store=` and the fragment there too (the address a server
/// of 0.2.0-rc.3 and before prints).
pub const VIEWER: &str = "https://matthiaskoenig.github.io/voxstrata-viewer/showcase/app/";

/// What a server serves and how.
#[derive(Debug, Clone, PartialEq)]
pub struct ServeConfig {
    /// The served directory.
    pub dir: PathBuf,
    /// The address to listen on.
    pub bind: SocketAddr,
    /// The token every request must carry: read from the file of `--token`, or made at the
    /// start; `None` with `--no-token`.
    pub token: Option<String>,
    /// Whether the token is printed at the start, in the viewer's URL: a token the server made.
    pub announce_token: bool,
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
/// of their changes, and what its own runs say of the stores they write.
#[derive(Debug)]
pub struct ServeState {
    /// The last entry of each store, by its path ([`watch`]).
    stores: RwLock<BTreeMap<String, StoreEntry>>,
    /// The events of the changes, to every connection of `/api/events`.
    events: tokio::sync::broadcast::Sender<ServeMessage>,
    /// Cancelled when the server shuts down: it ends every event stream, which would otherwise
    /// keep a graceful shutdown waiting.
    shutdown: tokio_util::sync::CancellationToken,
    /// What a run of this server says of the store at each path ([`ServeState::stated`]).
    runs_say: RwLock<BTreeMap<String, RunSays>>,
    /// The runs started through the server ([`runs`]).
    runs: Mutex<runs::Runs>,
}

/// What a run of this server says of the store at its path.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RunSays {
    /// The run writes it: `running`.
    Writing,
    /// The run ended (stopped, or failed) short of the output times, leaving the store of this
    /// generation: that store is `failed`. A store of another generation at the path, made later
    /// by another process, is not the run's.
    EndedShort(String),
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
            runs_say: RwLock::default(),
            runs: Mutex::default(),
        }
    }

    /// Ends every event stream, now and from here on.
    pub fn shutdown(&self) {
        self.shutdown.cancel();
    }

    /// Marks the store of `path` as written by a run of this server (`running`), or no longer.
    pub fn set_writing(&self, path: &str, writing: bool) {
        let mut says = self.runs_say.write().expect("the lock of what runs say");
        if writing {
            says.insert(path.to_owned(), RunSays::Writing);
        } else {
            says.remove(path);
        }
    }

    /// Records how the run of this server that wrote the store of `path` ended: `complete` (done)
    /// or not (stopped or failed), leaving the store of `generation` (`None` where it left none).
    /// A run that ended short leaves that store `failed` while it is short of its output times,
    /// whatever the store's own record says; a store of another generation is not the run's.
    pub fn set_run_ended(&self, path: &str, complete: bool, generation: Option<&str>) {
        let mut says = self.runs_say.write().expect("the lock of what runs say");
        match generation {
            Some(generation) if !complete => {
                says.insert(path.to_owned(), RunSays::EndedShort(generation.to_owned()));
            }
            _ => {
                says.remove(path);
            }
        }
    }

    /// `entry` with the state a run of this server gives it: `running` while one writes it,
    /// `failed` where one ended without writing every output time of this generation.
    fn stated(&self, mut entry: StoreEntry) -> StoreEntry {
        let says = self.runs_say.read().expect("the lock of what runs say");
        match says.get(&entry.path) {
            Some(RunSays::Writing) => entry.state = StoreState::Running,
            Some(RunSays::EndedShort(generation))
                if *generation == entry.generation && entry.written < entry.times =>
            {
                entry.state = StoreState::Failed;
            }
            _ => {}
        }
        entry
    }
}

/// The arguments of `voxstrata serve`.
#[derive(Debug, Clone, clap::Parser)]
#[command(
    override_usage = "voxstrata serve <DIR> [--bind <ADDR>] [--token <FILE> | --no-token] [--max-runs <N>] [--cors <ORIGIN>...]"
)]
pub struct ServeArgs {
    /// The directory whose stores are served: every directory below it that holds result.zarr,
    /// and every geometry store below it, a directory geometry.zarr or one whose name ends in
    /// .geometry.zarr.
    pub dir: PathBuf,
    /// The address to listen on.
    #[arg(long, value_name = "ADDR", default_value = DEFAULT_BIND)]
    pub bind: SocketAddr,
    /// A file holding the token every request must carry, in the header Authorization: Bearer.
    /// Without it the server makes a token at its start and prints the viewer's URL with it.
    #[arg(long, value_name = "FILE")]
    pub token: Option<PathBuf>,
    /// Serve without a token, on a loopback address only: every program and user of the machine
    /// may then read the stores and start runs.
    #[arg(long, conflicts_with = "token")]
    pub no_token: bool,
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
    /// its file (one line, whitespace around it trimmed) or else made now (32 bytes of the
    /// operating system's random source, as 64 hex digits; none with `--no-token`), the origins
    /// of `--cors` as a browser spells them, and the runner, the binary running.
    ///
    /// Errors: `--no-token` with an address that is not a loopback one (naming the flag), a
    /// directory that is none, an origin that is none, a token file that cannot be read or is
    /// empty, no random source, and a runner that cannot be found.
    pub fn config(self) -> anyhow::Result<ServeConfig> {
        if self.no_token && !self.bind.ip().is_loopback() {
            bail!(
                "--no-token with --bind {}: an address other than a loopback one is reachable \
                 from other machines and needs a token, leave out --no-token for one the server \
                 makes, or give one with --token <FILE>",
                self.bind
            );
        }
        if !self.dir.is_dir() {
            bail!("{}: not a directory", self.dir.display());
        }
        let mut cors = Vec::new();
        for origin in &self.cors {
            let Some(normal) = access::normalize_origin(origin) else {
                bail!(
                    "--cors takes an origin such as https://example.github.io, not {origin}: a \
                     scheme (http or https), a host and an optional port up to 65535, with no \
                     path, query or wildcard"
                );
            };
            cors.push(normal);
        }
        let (token, announce_token) = match &self.token {
            Some(file) => {
                let text = std::fs::read_to_string(file)
                    .with_context(|| format!("--token {}", file.display()))?;
                let token = text.trim();
                if token.is_empty() {
                    bail!("--token {}: the file is empty", file.display());
                }
                (Some(token.to_owned()), false)
            }
            None if self.no_token => (None, false),
            None => (Some(new_token()?), true),
        };
        let runner = std::env::current_exe().context("the binary that runs")?;
        Ok(ServeConfig {
            dir: self.dir,
            bind: self.bind,
            token,
            announce_token,
            max_runs: self.max_runs,
            cors,
            runner,
            watch: Watch::default(),
        })
    }
}

/// A new token: 32 bytes of the operating system's random source as 64 hex digits.
///
/// Errors: the random source cannot be read.
fn new_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|e| anyhow::anyhow!("cannot make a token, no random source: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The viewer's URL that opens the server listening on `addr` (an unspecified address taken as
/// the loopback one of its family), with `token` in its fragment where given (`#token=`, which a
/// browser does not send).
pub fn viewer_url(addr: SocketAddr, token: Option<&str>) -> String {
    let ip = match addr.ip() {
        std::net::IpAddr::V4(ip) if ip.is_unspecified() => std::net::Ipv4Addr::LOCALHOST.into(),
        std::net::IpAddr::V6(ip) if ip.is_unspecified() => std::net::Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    };
    let mut url = format!(
        "{VIEWER}?store=http://{}/",
        SocketAddr::new(ip, addr.port())
    );
    if let Some(token) = token {
        url.push_str("#token=");
        url.push_str(token);
    }
    url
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
        runs::load_runs(&app.config, &app.state);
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
    access::protect(
        routes,
        app.config.token.as_deref(),
        &app.config.cors,
        app.config.bind.ip(),
    )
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
    let stores = stores.into_iter().map(|s| app.state.stated(s)).collect();
    Json(ServeMessage::Stores { stores })
}

/// Serves `config` until the process is told to stop (Ctrl-C or SIGTERM). Once it listens it
/// prints `listening on <addr>`, the address it is bound to (the port it was given where that was
/// 0), as the first line on stdout, then `viewer: <url>`, the viewer's URL that opens it
/// ([`viewer_url`]), with the token where the server made it.
///
/// Errors: the address cannot be bound, and those of [`serve_on`].
pub async fn serve(config: ServeConfig) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .with_context(|| format!("cannot listen on {}", config.bind))?;
    let addr = listener.local_addr()?;
    println!("listening on {addr}");
    let token = config.token.as_deref().filter(|_| config.announce_token);
    println!("viewer: {}", viewer_url(addr, token));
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
    // An answer is written as its head, then its body: with Nagle's algorithm on the socket the
    // body waits for the client's delayed acknowledgement of the head (40 ms on Linux) on every
    // request of a kept-alive connection.
    let listener = listener.tap_io(|tcp| {
        if let Err(e) = tcp.set_nodelay(true) {
            log::warn!("cannot set TCP_NODELAY on a connection: {e}");
        }
    });
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            stop.await;
            state.shutdown();
        })
        .await
        .context("the server failed")
}

/// Serves `config` as [`serve`] does, on a runtime of its own: for a caller that has none (the
/// command `voxstrata serve`), with its warnings on stderr ([`install_logger`]).
///
/// Errors: those of [`serve`], and the runtime cannot be made.
pub fn run(config: ServeConfig) -> anyhow::Result<()> {
    install_logger();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_names_are_those_of_result_and_geometry_stores() {
        for name in [
            "result.zarr",
            "geometry.zarr",
            "m.geometry.zarr",
            "a b.geometry.zarr",
        ] {
            assert!(is_store_name(name), "{name}");
        }
        for name in [
            ".geometry.zarr",
            "geometry.zarr.partial-1-0",
            ".m.geometry.zarr.partial-1-0",
            "mgeometry.zarr",
            "result.zarr2",
            "zarr",
            "",
        ] {
            assert!(!is_store_name(name), "{name}");
        }
    }
}
