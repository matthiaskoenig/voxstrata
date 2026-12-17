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
    ];
    let (status, answer, _) = send(
        &router,
        Method::OPTIONS,
        "/stores/a/result.zarr/zarr.json",
        &headers,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let allowed = answer["access-control-allow-headers"].to_str().unwrap();
    for name in [
        "authorization",
        "range",
        "content-type",
        "if-none-match",
        "if-range",
        "if-modified-since",
    ] {
        assert!(allowed.contains(name), "{name} in {allowed}");
    }
    let methods = answer["access-control-allow-methods"].to_str().unwrap();
    for name in ["GET", "POST", "DELETE", "OPTIONS"] {
        assert!(methods.contains(name), "{name} in {methods}");
    }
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
        answer["access-control-expose-headers"]
            .to_str()
            .unwrap()
            .contains("www-authenticate")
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
    let exposed = answer["access-control-expose-headers"].to_str().unwrap();
    for name in [
        "content-range",
        "etag",
        "content-length",
        "last-modified",
        "accept-ranges",
    ] {
        assert!(exposed.contains(name), "{name} in {exposed}");
    }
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
