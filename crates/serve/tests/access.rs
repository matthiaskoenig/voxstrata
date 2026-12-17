//! The token and CORS of the server.

mod common;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use clap::Parser;
use common::{config, fem_store, temp_dir, write};
use serve::{ServeArgs, ServeState};
use tower::ServiceExt;

const TOKEN: &str = "s3cret";
const ORIGIN: &str = "https://viewer.example";

/// A router of a directory with one store, behind `TOKEN`, allowing `ORIGIN`.
fn protected(dir: &std::path::Path) -> Router {
    fem_store(dir, "a", 1, 3);
    let mut config = config(dir);
    config.token = Some(TOKEN.to_owned());
    config.cors = vec![ORIGIN.to_owned()];
    serve::router(Arc::new(config), Arc::new(ServeState::default()))
}

/// The answer to `method uri` with `headers`: its status, headers and body text.
async fn send(
    router: &Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, String) {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::empty()).expect("a request"))
        .await
        .expect("an answer");
    let (status, headers) = (response.status(), response.headers().clone());
    let body = if uri == "/api/events" {
        String::new()
    } else {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("the body");
        String::from_utf8_lossy(&bytes).into_owned()
    };
    (status, headers, body)
}

const ROUTES: [&str; 3] = ["/api", "/api/events", "/stores/a/result.zarr/zarr.json"];

/// The names listed in the header `name`, split on commas and trimmed.
fn names(headers: &HeaderMap, name: &str) -> Vec<String> {
    headers[name]
        .to_str()
        .unwrap()
        .split(',')
        .map(|n| n.trim().to_owned())
        .collect()
}

#[tokio::test]
async fn every_route_needs_the_token() {
    let dir = temp_dir();
    let router = protected(dir.path());
    for uri in [
        "/g/1/stores/a/result.zarr/zarr.json",
        "/api/stores",
        "/api/runs",
        "/nothing/here",
    ] {
        let (status, _, _) = send(&router, Method::GET, uri, &[]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (status, _, _) = send(&router, Method::HEAD, "/api", &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = send(
        &router,
        Method::GET,
        "/nothing/here",
        &[("authorization", "Bearer s3cret")],
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[test]
fn cors_takes_origins_only() {
    let dir = temp_dir();
    let served = dir.path().to_str().unwrap();
    for bad in [
        "*",
        "https://u.github.io/voxstrata-viewer/",
        "https://u.github.io/",
        "https://u.github.io/path",
        "u.github.io",
        "ftp://u.example",
        "https://u.example?x=1",
        "https://u.example#x",
        "https://user@u.example",
        "https://u.example:port",
        "https://u.example:",
        "https://u.example:65536",
        "https://u.example:99999999999",
        "https://",
        "http://[::1",
        "http://::1]:80",
        "http://[::1]]:80",
        "http://[[::1]",
        "http://[]",
        "http://[u.example]",
        "http://a..b",
        "http://-a.example",
    ] {
        let args = ServeArgs::try_parse_from(["serve", served, "--cors", bad]).unwrap();
        let error = args.config().expect_err(bad);
        assert!(
            error.to_string().contains("--cors takes an origin"),
            "{bad}: {error}"
        );
    }
    for (given, origin) in [
        ("https://u.github.io", "https://u.github.io"),
        ("http://localhost:5173", "http://localhost:5173"),
        ("http://127.0.0.1:8080", "http://127.0.0.1:8080"),
        ("http://[::1]:5173", "http://[::1]:5173"),
        ("http://[::1]", "http://[::1]"),
        // As a browser sends it: the scheme and the host in lowercase, no default port.
        ("HTTPS://U.GitHub.IO", "https://u.github.io"),
        ("https://u.github.io:443", "https://u.github.io"),
        ("http://localhost:80", "http://localhost"),
        ("https://u.example:80", "https://u.example:80"),
        ("http://u.example:443", "http://u.example:443"),
        ("http://[::1]:80", "http://[::1]"),
        ("https://u.example:08443", "https://u.example:8443"),
    ] {
        let args = ServeArgs::try_parse_from(["serve", served, "--cors", given]).unwrap();
        let config = args.config().expect(given);
        assert_eq!(config.cors, [origin], "{given}");
    }
}

/// An origin given in another spelling than a browser's still matches the browser's.
#[tokio::test]
async fn an_origin_matches_as_a_browser_spells_it() {
    let dir = temp_dir();
    let mut config = config(dir.path());
    config.cors = vec!["HTTPS://Viewer.Example:443".to_owned()];
    let router = serve::router(Arc::new(config), Arc::new(ServeState::default()));
    let (_, answer, _) = send(&router, Method::GET, "/api", &[("origin", ORIGIN)]).await;
    assert_eq!(answer["access-control-allow-origin"], ORIGIN);
}

/// A router of `dir` without a token, allowing `ORIGIN`, on `bind`.
fn open_on(dir: &std::path::Path, bind: &str) -> Router {
    let mut config = config(dir);
    config.cors = vec![ORIGIN.to_owned()];
    config.bind = bind.parse().unwrap();
    serve::router(Arc::new(config), Arc::new(ServeState::default()))
}

/// The answer to `method uri` with `headers` and the body `body`.
async fn send_body(
    router: &Router,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (StatusCode, String) {
    let mut request = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = router
        .clone()
        .oneshot(request.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// A request a page of another site may send without a preflight, against a server on the
/// machine (a DNS name that a rebinding attack points at 127.0.0.1): refused, and no run starts.
#[tokio::test]
async fn the_probe_of_another_site_is_refused() {
    let dir = temp_dir();
    write(&dir.path().join("study.json"), b"");
    let router = open_on(dir.path(), "127.0.0.1:8787");
    let body = r#"{"type": "run_request", "study": "study.json", "out": "o"}"#;
    let (status, text) = send_body(
        &router,
        Method::POST,
        "/api/runs",
        &[
            ("content-type", "text/plain"),
            ("origin", "https://evil.example"),
            ("host", "evil.example:8787"),
        ],
        body,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{text}");
    assert!(text.contains("\"error\""), "{text}");
    assert!(!dir.path().join("o").exists(), "no run started");
}

/// On a loopback address only the names of the machine itself are taken as the host: a page
/// whose DNS name was rebound to 127.0.0.1 reads nothing.
#[tokio::test]
async fn a_foreign_host_is_refused_on_a_loopback_address() {
    let dir = temp_dir();
    fem_store(dir.path(), "a", 1, 3);
    let router = open_on(dir.path(), "127.0.0.1:8787");
    for host in [
        "evil.example",
        "evil.example:8787",
        "127.0.0.1.evil.example",
        "localhost.evil.example:8787",
        "127.0.0.2:8787",
        "[::2]:8787",
        "localhost:http",
    ] {
        for uri in ["/api", "/api/stores", "/stores/a/result.zarr/zarr.json"] {
            let (status, _, body) = send(&router, Method::GET, uri, &[("host", host)]).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{host} {uri}");
            assert!(body.contains("\"error\""), "{body}");
        }
    }
    for host in [
        "127.0.0.1",
        "127.0.0.1:8787",
        "localhost",
        "localhost:8787",
        "LocalHost:8787",
        "[::1]",
        "[::1]:8787",
    ] {
        let (status, _, _) = send(&router, Method::GET, "/api", &[("host", host)]).await;
        assert_eq!(status, StatusCode::OK, "{host}");
    }
    // A server on another loopback address answers its own address too, as the viewer's URL it
    // prints names it.
    let other = open_on(dir.path(), "127.0.0.2:8787");
    for host in ["127.0.0.2", "127.0.0.2:8787", "localhost:8787"] {
        let (status, _, _) = send(&other, Method::GET, "/api", &[("host", host)]).await;
        assert_eq!(status, StatusCode::OK, "{host} on 127.0.0.2");
    }
    for host in ["127.0.0.3:8787", "evil.example"] {
        let (status, _, _) = send(&other, Method::GET, "/api", &[("host", host)]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{host} on 127.0.0.2");
    }
    let six = open_on(dir.path(), "[::1]:8787");
    let (status, _, _) = send(&six, Method::GET, "/api", &[("host", "[::1]:8787")]).await;
    assert_eq!(status, StatusCode::OK);
    // Beyond the machine the token protects the server, whatever name it is reached by.
    let public = open_on(dir.path(), "0.0.0.0:8787");
    let (status, _, _) = send(&public, Method::GET, "/api", &[("host", "evil.example")]).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_post_must_be_json() {
    let dir = temp_dir();
    let router = open_on(dir.path(), "127.0.0.1:8787");
    for kind in [
        None,
        Some("text/plain"),
        Some("application/x-www-form-urlencoded"),
    ] {
        let headers: Vec<(&str, &str)> = kind.map(|k| ("content-type", k)).into_iter().collect();
        let (status, text) = send_body(&router, Method::POST, "/api/runs", &headers, "{}").await;
        assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{kind:?}");
        assert!(text.contains("\"error\""), "{text}");
    }
    for kind in ["application/json", "Application/JSON; charset=utf-8"] {
        let headers = [("content-type", kind)];
        let (status, _) = send_body(&router, Method::POST, "/api/runs", &headers, "{}").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{kind}: on to the handler");
    }
}

/// A change (a run started or stopped) from a page of an origin neither `--cors` allows nor the
/// server's own is refused; a read is left to CORS, which gives such a page no answer.
#[tokio::test]
async fn a_change_from_a_foreign_origin_is_refused() {
    let dir = temp_dir();
    let router = open_on(dir.path(), "127.0.0.1:8787");
    let json = ("content-type", "application/json");
    for origin in [
        "https://evil.example",
        "null",
        "https://viewer.example.evil",
    ] {
        let headers = [json, ("origin", origin)];
        let (status, _) = send_body(&router, Method::POST, "/api/runs", &headers, "{}").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "POST from {origin}");
        let (status, _) = send_body(&router, Method::DELETE, "/api/runs/x", &headers, "").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "DELETE from {origin}");
        let (status, _, _) = send(&router, Method::GET, "/api", &[("origin", origin)]).await;
        assert_eq!(status, StatusCode::OK, "GET from {origin}");
    }
    for (origin, host) in [
        (ORIGIN, "127.0.0.1:8787"),
        ("http://127.0.0.1:8787", "127.0.0.1:8787"),
        ("http://localhost:8787", "localhost:8787"),
    ] {
        let headers = [json, ("origin", origin), ("host", host)];
        let (status, _) = send_body(&router, Method::POST, "/api/runs", &headers, "{}").await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{origin}: on to the handler"
        );
        let (status, _) = send_body(&router, Method::DELETE, "/api/runs/x", &headers, "").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{origin}: on to the handler");
    }
}

#[tokio::test]
async fn a_config_with_a_wildcard_does_not_panic() {
    let dir = temp_dir();
    let mut config = config(dir.path());
    config.cors = vec!["*".to_owned(), ORIGIN.to_owned()];
    let router = serve::router(Arc::new(config), Arc::new(ServeState::default()));
    let (_, answer, _) = send(&router, Method::GET, "/api", &[("origin", ORIGIN)]).await;
    assert_eq!(answer["access-control-allow-origin"], ORIGIN);
    let (_, answer, _) = send(
        &router,
        Method::GET,
        "/api",
        &[("origin", "https://x.example")],
    )
    .await;
    assert!(answer.get("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn requests_without_the_token_are_refused() {
    let dir = temp_dir();
    let router = protected(dir.path());
    for uri in ROUTES {
        for auth in [
            None,
            Some("Bearer wrong"),
            Some("Basic s3cret"),
            Some("s3cret"),
        ] {
            let headers: Vec<(&str, &str)> =
                auth.map(|a| ("authorization", a)).into_iter().collect();
            let (status, answer, body) = send(&router, Method::GET, uri, &headers).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri} {auth:?}");
            assert_eq!(
                answer["www-authenticate"], "Bearer realm=\"voxstrata serve\"",
                "{uri}"
            );
            if uri != "/api/events" {
                assert!(body.contains("\"error\""), "{uri}: {body}");
            }
        }
    }
}

#[tokio::test]
async fn the_token_opens_every_route() {
    let dir = temp_dir();
    let router = protected(dir.path());
    for uri in ROUTES {
        for auth in ["Bearer s3cret", "bearer s3cret"] {
            let (status, _, _) = send(&router, Method::GET, uri, &[("authorization", auth)]).await;
            assert_eq!(status, StatusCode::OK, "{uri} {auth}");
        }
    }
    let (status, _, _) = send(
        &router,
        Method::GET,
        "/api/runs",
        &[("authorization", "Bearer s3cret")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(&router, Method::GET, "/api/runs", &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_server_without_a_token_asks_for_none() {
    let dir = temp_dir();
    let (status, _, _) = send(&common::router(dir.path()), Method::GET, "/api", &[]).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_preflight_passes_without_the_token() {
    let dir = temp_dir();
    let router = protected(dir.path());
    let headers = [
        ("origin", ORIGIN),
        ("access-control-request-method", "GET"),
        ("access-control-request-headers", "authorization,range"),
        ("access-control-request-private-network", "true"),
    ];
    let (status, answer, _) = send(
        &router,
        Method::OPTIONS,
        "/stores/a/result.zarr/zarr.json",
        &headers,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        names(&answer, "access-control-allow-headers"),
        [
            "authorization",
            "range",
            "content-type",
            "if-none-match",
            "if-range",
            "if-modified-since"
        ]
    );
    assert_eq!(
        names(&answer, "access-control-allow-methods"),
        ["GET", "POST", "DELETE", "OPTIONS"]
    );
    assert_eq!(answer["access-control-max-age"], "7200");
    assert_eq!(answer["access-control-allow-private-network"], "true");
    assert_eq!(answer["access-control-allow-origin"], ORIGIN);

    // Any other OPTIONS request needs the token like any request.
    let (status, _, _) = send(&router, Method::OPTIONS, "/api", &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = send(&router, Method::OPTIONS, "/api", &[("origin", ORIGIN)]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = send(
        &router,
        Method::OPTIONS,
        "/api",
        &[("authorization", "Bearer s3cret")],
    )
    .await;
    assert!(status.is_success(), "{status}");
}

#[tokio::test]
async fn other_origins_get_no_cors_headers() {
    let dir = temp_dir();
    let router = protected(dir.path());
    let other = "https://other.example";
    let (status, answer, _) = send(
        &router,
        Method::GET,
        "/api",
        &[("origin", other), ("authorization", "Bearer s3cret")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(answer.get("access-control-allow-origin").is_none());
    let (_, answer, _) = send(
        &router,
        Method::OPTIONS,
        "/api",
        &[("origin", other), ("access-control-request-method", "GET")],
    )
    .await;
    assert!(answer.get("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn a_refusal_and_the_files_are_readable_across_origins() {
    let dir = temp_dir();
    let router = protected(dir.path());
    let (status, answer, _) = send(&router, Method::GET, "/api", &[("origin", ORIGIN)]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(answer["access-control-allow-origin"], ORIGIN);
    assert!(
        names(&answer, "access-control-expose-headers").contains(&"www-authenticate".to_owned())
    );

    let (status, answer, _) = send(
        &router,
        Method::GET,
        "/stores/a/result.zarr/zarr.json",
        &[
            ("origin", ORIGIN),
            ("authorization", "Bearer s3cret"),
            ("range", "bytes=0-9"),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        names(&answer, "access-control-expose-headers"),
        [
            "content-range",
            "etag",
            "content-length",
            "last-modified",
            "accept-ranges",
            "www-authenticate"
        ]
    );
}

#[tokio::test]
async fn the_token_is_never_taken_from_the_query() {
    let dir = temp_dir();
    let router = protected(dir.path());
    for uri in ["/api?token=s3cret", "/api?access_token=s3cret"] {
        let (status, _, _) = send(&router, Method::GET, uri, &[]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
    }
}

#[test]
fn an_empty_token_file_is_refused() {
    let dir = temp_dir();
    let token = dir.path().join("token");
    for text in ["", " \n\t\n"] {
        write(&token, text.as_bytes());
        let args = ServeArgs::try_parse_from([
            "serve",
            dir.path().to_str().unwrap(),
            "--token",
            token.to_str().unwrap(),
        ])
        .expect("the arguments parse");
        let error = args.config().expect_err("an empty token");
        assert!(error.to_string().contains("empty"), "{error}");
    }
}
