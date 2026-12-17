//! The files of the stores (`GET /stores/<path>/result.zarr/<key>`): with `Range`, `ETag`,
//! `Last-Modified` and `Cache-Control`, and nothing outside the served directory
//! ([`resolve_inside`]).

use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::stores::store_entry;
use crate::{App, RESULT_STORE, STATE_DIR, is_final};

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
    let plain = |p: &&str| {
        !p.is_empty() && *p != "." && *p != ".." && !p.contains('\0') && !p.contains('\\')
    };
    if !parts.iter().all(plain) {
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

/// Splits the path of a file of a store, as the URL gives it after `/stores/`, into the store's
/// path and the key under its `result.zarr`, each component percent-decoded: `None` where a
/// component does not decode to a plain name ([`resolve_inside`]), there is no `result.zarr`
/// after a store path or no key after it, or the store lies in the server's own directory.
fn store_and_key(raw: &str) -> Option<(String, String)> {
    let parts: Vec<String> = (raw.split('/'))
        .map(percent_decode)
        .collect::<Option<Vec<_>>>()?;
    if parts
        .iter()
        .any(|p| p.is_empty() || p == "." || p == ".." || p.contains(['/', '\\', '\0']))
    {
        return None;
    }
    let at = parts.iter().position(|p| p == RESULT_STORE)?;
    if at == 0 || at + 1 == parts.len() || parts[0] == STATE_DIR {
        return None;
    }
    Some((parts[..at].join("/"), parts[at + 1..].join("/")))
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

/// `GET /stores/<path>/result.zarr/<key>`: the file, or 404 for anything that is not a regular
/// file of a store under the served directory.
pub(crate) async fn store_file(
    State(app): State<Arc<App>>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let not_found = || StatusCode::NOT_FOUND.into_response();
    let Some(raw) = uri.path().strip_prefix("/stores/") else {
        return not_found();
    };
    let Some((store, key)) = store_and_key(raw) else {
        return not_found();
    };
    let dir = app.config.dir.clone();
    let found = tokio::task::spawn_blocking(move || {
        let path = resolve_inside(&dir, &format!("{store}/{RESULT_STORE}/{key}"))?;
        let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
        // the store's output times written, read where the key could be final
        let fin = is_final_candidate(&key)
            && store_entry(&dir, &store)
                .is_some_and(|entry| is_final(&entry.format, &key, entry.written));
        Some((path, meta, fin))
    })
    .await;
    let Ok(Some((path, meta, fin))) = found else {
        return not_found();
    };
    match file_response(&path, &meta, fin, &headers, key_is_json(uri.path())).await {
        Ok(response) => response,
        Err(e) => {
            log::warn!("{}: {e}", path.display());
            not_found()
        }
    }
}

/// Whether `key` could be final in some format ([`is_final`] with every output time written),
/// so that the store's entry is read only for those.
fn is_final_candidate(key: &str) -> bool {
    crate::FORMATS.iter().any(|f| is_final(f, key, u32::MAX))
}

/// Whether the file of the URL path `path` is a Zarr metadata document.
fn key_is_json(path: &str) -> bool {
    path.ends_with("/zarr.json")
}

/// The answer for the file `path` of the metadata `meta`: `Cache-Control` immutable where it is
/// final (`fin`), else `no-cache`; 304 for a matching `If-None-Match` (or, without one, an
/// `If-Modified-Since` not before its modification); the range of a `Range` of one range (`If-Range`
/// permitting), 416 for one past its end; the whole file else.
async fn file_response(
    path: &Path,
    meta: &std::fs::Metadata,
    fin: bool,
    headers: &HeaderMap,
    json: bool,
) -> std::io::Result<Response> {
    let len = meta.len();
    let modified = meta.modified()?;
    let etag = etag(len, modified);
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
        return Ok((StatusCode::NOT_MODIFIED, common).into_response());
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
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, common).into_response());
        }
    };
    let mut file = tokio::fs::File::open(path).await?;
    if start > 0 {
        file.seek(SeekFrom::Start(start)).await?;
    }
    let body = Body::from_stream(ReaderStream::new(file.take(count)));
    common.insert(header::CONTENT_LENGTH, value(&count.to_string()));
    common.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(if json {
            "application/json"
        } else {
            "application/octet-stream"
        }),
    );
    Ok((status, common, body).into_response())
}

/// The `ETag` of a file of `len` bytes modified at `modified`: the sha256 of both, quoted.
fn etag(len: u64, modified: SystemTime) -> String {
    let nanos = modified
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let digest = Sha256::digest(format!("{len}:{nanos}").as_bytes());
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
    fn store_paths_split_at_result_zarr() {
        let split = |raw| store_and_key(raw);
        assert_eq!(
            split("b/c/result.zarr/fields/c/0/c/0/0/0/0"),
            Some(("b/c".into(), "fields/c/0/c/0/0/0/0".into()))
        );
        assert_eq!(
            split("a%20b/result.zarr/zarr.json"),
            Some(("a b".into(), "zarr.json".into()))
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
        ] {
            assert_eq!(split(raw), None, "{raw}");
        }
    }
}
