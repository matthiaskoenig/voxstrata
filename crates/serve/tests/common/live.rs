//! A server of the tests on a socket of its own, read through its event stream.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use contracts::serve::{ServeMessage, StoreEntry};
use serde_json::Value;
use serve::{ServeConfig, ServeState, WatchHandle};

/// A second, the time an event is to come in.
pub const SECOND: Duration = Duration::from_millis(1000);

/// The time a connection has for its first events.
pub const CONNECT: Duration = Duration::from_secs(5);

/// A server on a socket of its own, its watcher, and the stream of its events.
pub struct Live {
    pub watcher: WatchHandle,
    response: reqwest::Response,
    buffer: String,
}

impl Live {
    /// Starts the server of `config` and connects to its events.
    pub async fn connect(config: ServeConfig) -> Live {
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
    pub async fn next(&mut self, within: Duration) -> Option<ServeMessage> {
        let deadline = tokio::time::Instant::now() + within;
        loop {
            while let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                if let Some(data) = block.trim().strip_prefix("data: ") {
                    return Some(super::message(data.as_bytes()));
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
    pub async fn store(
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

/// Rewrites the root `zarr.json` of the result/5 store `store` as the writer does: a new file,
/// renamed over the old one, with `written` set.
pub fn rewrite_written(store: &Path, written: u32) {
    let path = store.join("zarr.json");
    let mut root: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    root["attributes"]["voxstrata"]["written"] = written.into();
    let tmp = store.join("zarr.json.tmp");
    std::fs::write(&tmp, root.to_string()).unwrap();
    std::fs::rename(&tmp, &path).unwrap();
}
