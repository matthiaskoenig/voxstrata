//! The files of the stores (`GET /stores/<store>/<key>`, and under the store's generation
//! `GET /g/<generation>/stores/<store>/<key>`, `<store>` the store directory: `<path>/result.zarr`
//! or a geometry store's): with `Range`, `ETag`, `Last-Modified` and `Cache-Control`, and nothing
//! outside the served directory ([`resolve_inside`]).

use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use contracts::serve::ServeMessage;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::stores::{Root, entry_path};
use crate::{App, RESULT_STORE, STATE_DIR, is_final, is_store_name};

/// The `Cache-Control` of a final file.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// The `Cache-Control` of every other file: revalidated on each use.
const REVALIDATE: &str = "no-cache";

/// The path `rel` (`/`-separated, already percent-decoded) under `dir`, where it stays there:
/// `None` for an empty path, an absolute one, a component that is empty, `.` or `..` or holds a
/// NUL or a backslash, and a path that leads out of `dir` through a symbolic link. Of the path,
/// the longest part that exists is resolved with its links and must lie in `dir` (resolved too);
/// the rest, which does not exist yet, is appended as given. So the path of a file to read and
/// that of a directory to make alike are checked.
pub fn resolve_inside(dir: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if !parts.iter().all(|p| is_plain(p)) {
        return None;
    }
    let root = dir.canonicalize().ok()?;
    // the longest prefix that exists, its links resolved, and the rest
    let mut path = root.clone();
    let mut resolved = root.clone();
    let mut rest = parts.as_slice();
    for (i, part) in parts.iter().enumerate() {
        path.push(part);
        match path.symlink_metadata() {
            Ok(_) => {
                resolved = path.canonicalize().ok()?;
                rest = &parts[i + 1..];
            }
            Err(_) => break,
        }
    }
    if !resolved.starts_with(&root) {
        return None;
    }
    let mut path = resolved;
    for part in rest {
        path.push(part);
    }
    Some(path)
}

/// Whether `part` is a plain component of a path: not empty, not `.` or `..`, without a NUL or a
/// backslash.
fn is_plain(part: &str) -> bool {
    !part.is_empty() && part != "." && part != ".." && !part.contains(['\0', '\\'])
}

/// Splits the path of a file of a store, as the URL gives it after `/stores/`, into the store
/// directory, up to the first component of a store's name ([`is_store_name`]), and the key under
/// it, each component percent-decoded: `None` where a component does not decode to a plain name
/// ([`resolve_inside`]), there is no component of a store's name or no key after it, a
/// `result.zarr` comes first, or the store lies in the server's own directory.
fn store_and_key(raw: &str) -> Option<(String, String)> {
    let parts: Vec<String> = (raw.split('/'))
        .map(percent_decode)
        .collect::<Option<Vec<_>>>()?;
    if !parts.iter().all(|p| is_plain(p) && !p.contains('/')) {
        return None;
    }
    let at = parts.iter().position(|p| is_store_name(p))?;
    if (at == 0 && parts[0] == RESULT_STORE) || at + 1 == parts.len() || parts[0] == STATE_DIR {
        return None;
    }
    Some((parts[..=at].join("/"), parts[at + 1..].join("/")))
}

/// The text of the percent-encoded `part`; `None` for an encoding that is not one or bytes that
/// are not UTF-8.
fn percent_decode(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `GET /stores/<store>/<key>`: the file, or 404 for anything that is not a regular file of a
/// store the listing lists under the served directory. Every file is served `no-cache`: these
/// URLs stay when a run makes the store again.
pub(crate) async fn store_file(
    State(app): State<Arc<App>>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    match uri.path().strip_prefix("/stores/") {
        Some(raw) => file(&app, raw, None, &headers).await,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `GET /g/<generation>/stores/<store>/<key>`: the file as `/stores/...` serves it,
/// but a final one ([`is_final`]) `immutable`, since the URL names the store's generation
/// ([`crate::stores::Root::generation`]); 410 Gone with an [`ServeMessage::Error`] naming the
/// store and its generation where `<generation>` is not the store's current one, and 404 where
/// there is no store at the path.
pub(crate) async fn generation_file(
    State(app): State<Arc<App>>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let split = (uri.path().strip_prefix("/g/"))
        .and_then(|rest| rest.split_once('/'))
        .and_then(|(generation, rest)| Some((generation, rest.strip_prefix("stores/")?)));
    match split {
        Some((generation, raw)) if is_generation(generation) => {
            file(&app, raw, Some(generation.to_owned()), &headers).await
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Whether `text` could be a generation: 12 lowercase hex digits.
fn is_generation(text: &str) -> bool {
    text.len() == 12 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// What the store's metadata, read for the request, says of a file.
enum Found {
    /// The file opened, its path, and whether it is final.
    File(std::fs::File, PathBuf, bool),
    /// The store at the path is of another generation, the current one given.
    Gone(String),
}

/// The file of the path `raw` (as the URL gives it after `stores/`), under the store's
/// generation `generation` where it is given (`/g/...`), else under `/stores/`; `None` (404) for
/// a store the listing does not list ([`Root::listed`]): never listed, never served. Under a
/// generation the store's metadata is read once before the file is opened (its generation and,
/// where the key could be final, its output times written), and for a final file its generation
/// once more after: a store made again between the two reads is answered as gone, so a file of
/// the new store is never served `immutable` under the old generation.
async fn file(app: &App, raw: &str, generation: Option<String>, headers: &HeaderMap) -> Response {
    let not_found = || StatusCode::NOT_FOUND.into_response();
    let Some((store, key)) = store_and_key(raw) else {
        return not_found();
    };
    let dir = app.config.dir.clone();
    let shown = entry_path(&store).to_owned();
    let json = key_is_json(&key);
    let found = tokio::task::spawn_blocking(move || -> std::io::Result<Option<Found>> {
        let Some(path) = resolve_inside(&dir, &format!("{store}/{key}")) else {
            return Ok(None);
        };
        let Some(root) = Root::listed(&dir, &store) else {
            return Ok(None);
        };
        let Some(generation) = generation else {
            return Ok(Some(Found::File(std::fs::File::open(&path)?, path, false)));
        };
        if root.generation != generation {
            return Ok(Some(Found::Gone(root.generation)));
        }
        let fin = is_final_candidate(root.format, &key)
            && (root.written(&dir, &store)).is_some_and(|(written, recorded)| {
                let written = u32::try_from(written).unwrap_or(u32::MAX);
                is_final(root.format, &key, written, recorded)
            });
        let file = std::fs::File::open(&path)?;
        if fin {
            let now = Root::read(&dir, &store).map(|root| root.generation);
            if now.as_deref() != Some(generation.as_str()) {
                return Ok(now.map(Found::Gone));
            }
        }
        Ok(Some(Found::File(file, path, fin)))
    })
    .await;
    let found = match found {
        Ok(Ok(found)) => found,
        Ok(Err(e)) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("{shown}: {e}");
            }
            None
        }
        Err(_) => None,
    };
    let (file, path, fin) = match found {
        Some(Found::File(file, path, fin)) => (file, path, fin),
        Some(Found::Gone(current)) => return gone(&shown, &current),
        None => return not_found(),
    };
    match file_response(tokio::fs::File::from_std(file), fin, headers, json).await {
        Ok(Some(response)) => response,
        Ok(None) => not_found(),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("{}: {e}", path.display());
            }
            not_found()
        }
    }
}

/// 410 Gone for a file of the store `store` under a generation other than its current one,
/// `current`.
fn gone(store: &str, current: &str) -> Response {
    let message = ServeMessage::Error {
        message: format!(
            "the store '{store}' was made again: its generation is {current}, list the stores \
             for its files"
        ),
    };
    let headers = [(header::CACHE_CONTROL, HeaderValue::from_static(REVALIDATE))];
    (StatusCode::GONE, headers, Json(message)).into_response()
}

/// Whether `key` could be final in a store of `format` ([`is_final`] with every output time
/// written in the root), so that the store's output times written are read only for those.
fn is_final_candidate(format: &str, key: &str) -> bool {
    is_final(format, key, u32::MAX, true)
}

/// Whether the file `key` of a store is a Zarr metadata document.
fn key_is_json(key: &str) -> bool {
    key == "zarr.json" || key.ends_with("/zarr.json")
}

/// The answer for the file `file`, `None` where it is no regular file: `Cache-Control` immutable
/// where it is final (`fin`), else `no-cache`; 304 for a matching `If-None-Match` (or, without
/// one, an `If-Modified-Since` not before its modification); the range of a `Range` of one range
/// (`If-Range` permitting), 416 for one past its end; the whole file else. The tag and the bytes
/// are of the one file: a Zarr metadata document (`json`) is read whole and tagged by its
/// bytes, as its writers replace it with one of the same length within the same tick of the
/// clock; any other file is tagged by its identity, size and modification time
/// ([`file_etag`]) and streamed.
async fn file_response(
    mut file: tokio::fs::File,
    fin: bool,
    headers: &HeaderMap,
    json: bool,
) -> std::io::Result<Option<Response>> {
    let meta = file.metadata().await?;
    if !meta.is_file() {
        return Ok(None);
    }
    let modified = meta.modified()?;
    let (etag, bytes) = if json {
        let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
        file.read_to_end(&mut bytes).await?;
        (bytes_etag(&bytes), Some(bytes))
    } else {
        (file_etag(&meta, modified), None)
    };
    let len = bytes.as_ref().map_or(meta.len(), |b| b.len() as u64);
    let last_modified = httpdate::fmt_http_date(modified);
    let mut common = HeaderMap::new();
    common.insert(header::ETAG, value(&etag));
    common.insert(header::LAST_MODIFIED, value(&last_modified));
    common.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if fin { IMMUTABLE } else { REVALIDATE }),
    );
    common.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));

    if not_modified(headers, &etag, modified) {
        return Ok(Some((StatusCode::NOT_MODIFIED, common).into_response()));
    }
    let range = match headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        Some(range) if if_range_holds(headers, &etag, modified) => parse_range(range, len),
        _ => Ranged::Whole,
    };
    let (status, start, count) = match range {
        Ranged::Whole => (StatusCode::OK, 0, len),
        Ranged::Part(start, end) => {
            let content_range = format!("bytes {start}-{end}/{len}");
            common.insert(header::CONTENT_RANGE, value(&content_range));
            (StatusCode::PARTIAL_CONTENT, start, end - start + 1)
        }
        Ranged::Unsatisfiable => {
            common.insert(header::CONTENT_RANGE, value(&format!("bytes */{len}")));
            let response = (StatusCode::RANGE_NOT_SATISFIABLE, common).into_response();
            return Ok(Some(response));
        }
    };
    let body = match bytes {
        Some(mut bytes) => {
            // the range lies within the bytes: parse_range cuts it to them
            bytes.truncate((start + count) as usize);
            Body::from(bytes.split_off(start as usize))
        }
        None => {
            if start > 0 {
                file.seek(SeekFrom::Start(start)).await?;
            }
            Body::from_stream(ReaderStream::new(file.take(count)))
        }
    };
    common.insert(header::CONTENT_LENGTH, value(&count.to_string()));
    common.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(if json {
            "application/json"
        } else {
            "application/octet-stream"
        }),
    );
    Ok(Some((status, common, body).into_response()))
}

/// The `ETag` of a file of the metadata `meta`, modified at `modified`: the sha256 of its device,
/// its inode (a file replaced by a rename is another), its size and its modification time, quoted.
fn file_etag(meta: &std::fs::Metadata, modified: SystemTime) -> String {
    use std::os::unix::fs::MetadataExt;
    let nanos = modified
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let identity = format!("{}:{}:{}:{nanos}", meta.dev(), meta.ino(), meta.len());
    bytes_etag(identity.as_bytes())
}

/// The `ETag` of the bytes `bytes`: their sha256, quoted.
fn bytes_etag(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("\"{hex}\"")
}

/// A header value of `text`, which is ASCII here.
fn value(text: &str) -> HeaderValue {
    HeaderValue::from_str(text).expect("an ASCII header value")
}

/// Whether the request's validators say its copy of the file of `etag`, modified at `modified`,
/// is current: `If-None-Match` naming the tag (weakly compared) or `*`; without it,
/// `If-Modified-Since` not before the modification (to the second).
fn not_modified(headers: &HeaderMap, etag: &str, modified: SystemTime) -> bool {
    if let Some(tags) = headers.get(header::IF_NONE_MATCH) {
        let Ok(tags) = tags.to_str() else {
            return false;
        };
        return tags
            .split(',')
            .map(str::trim)
            .any(|tag| tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == etag);
    }
    let since = headers
        .get(header::IF_MODIFIED_SINCE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| httpdate::parse_http_date(v).ok());
    since.is_some_and(|since| seconds(modified) <= seconds(since))
}

/// Whether a `Range` is to be honoured: without `If-Range`, or where it names the current `ETag`
/// (strongly) or the modification date.
fn if_range_holds(headers: &HeaderMap, etag: &str, modified: SystemTime) -> bool {
    let Some(condition) = headers.get(header::IF_RANGE).and_then(|v| v.to_str().ok()) else {
        return headers.get(header::IF_RANGE).is_none();
    };
    let condition = condition.trim();
    if condition.starts_with('"') || condition.starts_with("W/") {
        return condition == etag;
    }
    httpdate::parse_http_date(condition).is_ok_and(|date| seconds(date) == seconds(modified))
}

/// The whole seconds since the Unix epoch of `time`, as HTTP dates hold it.
fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// What a `Range` asks of a file.
#[derive(Debug, PartialEq)]
enum Ranged {
    /// The whole file: no range of bytes, several ranges, or one that does not parse.
    Whole,
    /// The bytes from the first to the second index, both included.
    Part(u64, u64),
    /// A range that starts past the end.
    Unsatisfiable,
}

/// The range of the header `Range: range` of a file of `len` bytes: `bytes=a-b`, `bytes=a-` or
/// `bytes=-n` (the last `n`), the end cut to the file's.
fn parse_range(range: &str, len: u64) -> Ranged {
    let Some(spec) = range.trim().strip_prefix("bytes=") else {
        return Ranged::Whole;
    };
    if spec.contains(',') {
        return Ranged::Whole;
    }
    let Some((first, last)) = spec.trim().split_once('-') else {
        return Ranged::Whole;
    };
    let number = |s: &str| -> Option<u64> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    match (first.trim(), last.trim()) {
        ("", suffix) => match number(suffix) {
            Some(0) => Ranged::Unsatisfiable,
            Some(n) if len > 0 => Ranged::Part(len.saturating_sub(n), len - 1),
            Some(_) => Ranged::Unsatisfiable,
            None => Ranged::Whole,
        },
        (start, "") => match number(start) {
            Some(start) if start < len => Ranged::Part(start, len - 1),
            Some(_) => Ranged::Unsatisfiable,
            None => Ranged::Whole,
        },
        (start, end) => match (number(start), number(end)) {
            (Some(start), Some(end)) if start > end => Ranged::Whole,
            (Some(start), Some(_)) if start >= len => Ranged::Unsatisfiable,
            (Some(start), Some(end)) => Ranged::Part(start, end.min(len - 1)),
            _ => Ranged::Whole,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_parse() {
        assert_eq!(parse_range("bytes=2-5", 10), Ranged::Part(2, 5));
        assert_eq!(parse_range("bytes=2-50", 10), Ranged::Part(2, 9));
        assert_eq!(parse_range("bytes=-4", 10), Ranged::Part(6, 9));
        assert_eq!(parse_range("bytes=-40", 10), Ranged::Part(0, 9));
        assert_eq!(parse_range("bytes=7-", 10), Ranged::Part(7, 9));
        assert_eq!(parse_range("bytes=10-", 10), Ranged::Unsatisfiable);
        assert_eq!(parse_range("bytes=10-12", 10), Ranged::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 10), Ranged::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-0", 0), Ranged::Unsatisfiable);
        assert_eq!(parse_range("bytes=5-2", 10), Ranged::Whole);
        assert_eq!(parse_range("bytes=0-1,4-5", 10), Ranged::Whole);
        assert_eq!(parse_range("items=0-1", 10), Ranged::Whole);
        assert_eq!(parse_range("bytes=x-1", 10), Ranged::Whole);
    }

    #[test]
    fn store_paths_split_at_the_store_directory() {
        let split = |raw| store_and_key(raw);
        assert_eq!(
            split("b/c/result.zarr/fields/c/0/c/0/0/0/0"),
            Some(("b/c/result.zarr".into(), "fields/c/0/c/0/0/0/0".into()))
        );
        assert_eq!(
            split("a%20b/result.zarr/zarr.json"),
            Some(("a b/result.zarr".into(), "zarr.json".into()))
        );
        assert_eq!(
            split("cube/geometry.zarr/zarr.json"),
            Some(("cube/geometry.zarr".into(), "zarr.json".into()))
        );
        assert_eq!(
            split("m.geometry.zarr/c/0"),
            Some(("m.geometry.zarr".into(), "c/0".into()))
        );
        for raw in [
            "result.zarr/zarr.json",
            "a/result.zarr",
            "a/result.zarr/",
            "a//result.zarr/zarr.json",
            "../result.zarr/zarr.json",
            "%2e%2e/result.zarr/zarr.json",
            "a%2fb/result.zarr/zarr.json",
            "a/result.zarr/%zz",
            ".voxstrata-serve/runs/x/result.zarr/zarr.json",
            "cube/geometry.zarr",
            ".geometry.zarr/zarr.json",
            ".voxstrata-serve/x.geometry.zarr/zarr.json",
            "../m.geometry.zarr/zarr.json",
        ] {
            assert_eq!(split(raw), None, "{raw}");
        }
    }

    /// The status and `Cache-Control` of `GET uri` of a server of `dir`, without a token.
    async fn get(dir: &Path, uri: &str) -> (StatusCode, String) {
        use tower::ServiceExt;
        let config = crate::ServeConfig {
            dir: dir.to_path_buf(),
            bind: "127.0.0.1:8787".parse().expect("an address"),
            token: None,
            announce_token: false,
            max_runs: 0,
            cors: Vec::new(),
            runner: PathBuf::from("voxstrata"),
            watch: crate::Watch::default(),
        };
        let router = crate::router(Arc::new(config), Arc::new(crate::ServeState::default()));
        let request = axum::http::Request::builder().uri(uri).body(Body::empty());
        let response = (router.oneshot(request.expect("a request")).await).expect("an answer");
        let cache = (response.headers().get(header::CACHE_CONTROL))
            .map(|v| v.to_str().expect("text").to_owned())
            .unwrap_or_default();
        (response.status(), cache)
    }

    #[tokio::test]
    async fn chunks_under_a_generation_read_the_root_once() {
        let dir = tempfile::tempdir().expect("a directory");
        let store = dir.path().join("cube/geometry.zarr");
        let root = serde_json::json!({
            "zarr_format": 3,
            "node_type": "group",
            "attributes": {"voxstrata": {"format": "geometry/1"}},
        });
        std::fs::create_dir_all(store.join("c")).expect("the store");
        std::fs::write(store.join("zarr.json"), root.to_string()).expect("the root");
        for i in 0..20 {
            std::fs::write(store.join(format!("c/{i}")), b"chunk").expect("a chunk");
        }
        let entry = crate::list_stores(dir.path()).remove(0);
        for i in 0..20 {
            let uri = format!("/{}/c/{i}", entry.href);
            assert_eq!(
                get(dir.path(), &uri).await,
                (StatusCode::OK, IMMUTABLE.into())
            );
        }
        assert_eq!(crate::stores::tests::root_reads(&store), 1);
        // The root written again: its old generation is gone, the new one read once.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(store.join("zarr.json"), root.to_string()).expect("the root again");
        let (status, _) = get(dir.path(), &format!("/{}/c/0", entry.href)).await;
        assert_eq!(status, StatusCode::GONE);
        let new = crate::list_stores(dir.path()).remove(0);
        assert_ne!(new.generation, entry.generation);
        let uri = format!("/{}/c/0", new.href);
        assert_eq!(
            get(dir.path(), &uri).await,
            (StatusCode::OK, IMMUTABLE.into())
        );
        assert_eq!(crate::stores::tests::root_reads(&store), 2);
    }
}
