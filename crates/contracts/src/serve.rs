//! The messages of `voxstrata serve`, the contract `serve-1`: every JSON body of its HTTP API and
//! every event of its streams is one [`ServeMessage`].
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The format of the messages of `voxstrata serve`.
pub const SERVE_FORMAT: &str = "serve-1";

/// How far the writing of a store is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoreState {
    /// Short of its output times, and its run has not said it ended: still being written, as far
    /// as the server can tell.
    Running,
    /// Every output time is written.
    Done,
    /// Short of its output times, and its run ended (failed or stopped), or the store was
    /// removed.
    Failed,
}

/// Where a run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// The process is being started.
    Starting,
    /// The process is running.
    Running,
    /// The process exited with success.
    Done,
    /// The process exited with an error.
    Failed,
    /// The run was stopped on request.
    Stopped,
}

/// What a server is and what it offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ServeInfo {
    /// The format of the messages, always `serve-1`.
    #[schemars(extend("const" = "serve-1"))]
    pub format: String,
    /// The version of voxstrata serving.
    pub voxstrata: String,
    /// The formats of the stores it lists and serves: `result/4`, `result/5` and `geometry/1`.
    pub formats: Vec<String>,
    /// Whether runs can be started through it.
    pub runs: bool,
    /// The most runs going at once.
    pub max_runs: u32,
}

/// A store found below the served directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StoreEntry {
    /// Where the store is, relative to the served directory and `/`-separated: the directory
    /// holding `result.zarr` of a result store; the store directory itself, `geometry.zarr` or
    /// `<name>.geometry.zarr`, of a `geometry/1` store.
    pub path: String,
    /// The format of the store, as `result/5` or `geometry/1`.
    pub format: String,
    /// The number of output times written so far; 0 of a `geometry/1` store.
    pub written: u32,
    /// The number of output times of the run; 0 of a `geometry/1` store.
    pub times: u32,
    /// How far the writing is.
    pub state: StoreState,
    /// The generation of the store: 12 hex digits that change when the store is made again at
    /// its path (the first 12 of the SHA-256 of its format, the start time of its run and the
    /// inode of its `result.zarr`, each on a line; of a `geometry/1` store, its format, its root
    /// `zarr.json` and the inode of the store directory).
    pub generation: String,
    /// Where its files are, relative to the server's root: `g/<generation>/stores/<store>`, the
    /// store directory `<path>/result.zarr` of a result store, `<path>` of a `geometry/1` store,
    /// each component percent-encoded where it needs to be. Under it the server answers a file
    /// of an earlier generation with 410 Gone, so it may mark the files that never change again
    /// `immutable`.
    pub href: String,
}

/// The request to start a run. A key it does not name is refused (a misspelt option is not
/// dropped).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "RunRequest")]
pub struct RunRequest {
    /// The study file, relative to the served directory.
    pub study: String,
    /// The output directory, relative to the served directory.
    pub out: String,
    /// The engine (`--engine`); the study's own where absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<RunEngine>,
    /// The voxel edge in um (`--voxel-um`), more than 0, with the engine `voxel` only: it maps a
    /// study of the finite elements onto voxels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub voxel_um: Option<f64>,
    /// The threads of the run (`--threads`), at least 1; the server's environment where absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub threads: Option<u32>,
}

/// The engine of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunEngine {
    /// The finite elements.
    Fem,
    /// The voxel engine.
    Voxel,
}

/// A run started through the server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunRecord {
    /// The id of the run.
    pub id: String,
    /// The study file, relative to the served directory.
    pub study: String,
    /// The output directory, relative to the served directory.
    pub out: String,
    /// The path of the store it writes, once known.
    pub store: Option<String>,
    /// Where the run is.
    pub state: RunState,
    /// The states it went through, in order, each with the time it was reached.
    pub states: Vec<RunStateAt>,
    /// The exit code of the process, once it ended.
    pub exit: Option<i32>,
    /// The last lines the process logged.
    pub log_tail: Vec<String>,
}

/// A state a run reached, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunStateAt {
    /// The state.
    pub state: RunState,
    /// When the run reached it, UTC as RFC 3339 (`2026-12-17T10:15:00Z`).
    pub at: String,
}

/// One JSON body of the API or one event of a stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServeMessage {
    /// What the server is.
    Info(ServeInfo),
    /// The stores found.
    Stores {
        /// The stores.
        stores: Vec<StoreEntry>,
    },
    /// The event of one store.
    Store(StoreEntry),
    /// The event or answer of one run.
    Run(RunRecord),
    /// The runs of the server.
    Runs {
        /// The runs.
        runs: Vec<RunRecord>,
    },
    /// The request to start a run.
    RunRequest(RunRequest),
    /// A request which failed.
    Error {
        /// What went wrong.
        message: String,
    },
}
