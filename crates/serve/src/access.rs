//! Who may ask: the bearer token of a server beyond localhost, and CORS for the viewer's site.
//!
//! With a token, every route needs `Authorization: Bearer <token>`; the token is never read from
//! the query. A CORS preflight passes without it, any other `OPTIONS` request needs it. The
//! refusal carries the CORS headers of an allowed origin, so that a viewer in a browser can read
//! it and ask for the token.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::header::{self, HeaderName, HeaderValue};
use axum::http::{Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use contracts::serve::ServeMessage;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tower_http::cors::{AllowOrigin, CorsLayer};

/// The challenge of a refusal.
const CHALLENGE: &str = "Bearer realm=\"voxstrata serve\"";

/// The request headers a viewer may send: the token, ranges and their conditions.
const ALLOWED_HEADERS: [HeaderName; 6] = [
    header::AUTHORIZATION,
    header::RANGE,
    header::CONTENT_TYPE,
    header::IF_NONE_MATCH,
    header::IF_RANGE,
    header::IF_MODIFIED_SINCE,
];

/// The response headers a viewer may read: what ranges and caching need, and the challenge.
const EXPOSED_HEADERS: [HeaderName; 6] = [
    header::CONTENT_RANGE,
    header::ETAG,
    header::CONTENT_LENGTH,
    header::LAST_MODIFIED,
    header::ACCEPT_RANGES,
    header::WWW_AUTHENTICATE,
];

/// Whether `origin` is an origin: `http` or `https`, a host and an optional port, nothing after.
pub(crate) fn valid_origin(origin: &str) -> bool {
    let Some(rest) = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
    else {
        return false;
    };
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) if !host.ends_with(':') && !port.contains(']') => (host, Some(port)),
        _ => (rest, None),
    };
    let host_ok = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':'));
    let port_ok = port.is_none_or(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    host_ok && port_ok && HeaderValue::from_str(origin).is_ok()
}

/// `router` behind the token `token` (when there is one) and CORS for `origins`.
pub(crate) fn protect(router: Router, token: Option<&str>, origins: &[String]) -> Router {
    let origins: Vec<HeaderValue> = origins
        .iter()
        .filter_map(|origin| {
            if valid_origin(origin) {
                HeaderValue::from_str(origin).ok()
            } else {
                log::warn!("--cors {origin}: not an origin, ignored");
                None
            }
        })
        .collect();
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
        .allow_headers(ALLOWED_HEADERS)
        .expose_headers(EXPOSED_HEADERS)
        // The viewer always sends the token, so every request is preflighted; let it be cached.
        .max_age(Duration::from_secs(7200))
        // Chromium builds that still send the Private Network Access preflight.
        .allow_private_network(true);
    let gate = Arc::new(Gate {
        token: token.map(|token| Sha256::digest(token.as_bytes()).to_vec()),
    });
    // The token check is inside CORS, so that a refusal carries the CORS headers. The CORS layer
    // answers every `OPTIONS` itself, so the outer layer decides which of them pass.
    router
        .layer(middleware::from_fn_with_state(gate.clone(), authorize))
        .layer(cors)
        .layer(middleware::from_fn_with_state(gate, options))
}

/// The digest of the token of a server that has one.
#[derive(Debug)]
struct Gate {
    token: Option<Vec<u8>>,
}

impl Gate {
    /// Whether `request` carries the token, or none is needed.
    fn admits(&self, request: &Request) -> bool {
        let Some(expected) = &self.token else {
            return true;
        };
        let given = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                let (scheme, token) = value.split_once(' ')?;
                scheme
                    .eq_ignore_ascii_case("bearer")
                    .then_some(token.trim())
            });
        // Digests of the same length, compared in constant time.
        given.is_some_and(|given| {
            bool::from(Sha256::digest(given.as_bytes()).as_slice().ct_eq(expected))
        })
    }
}

/// Whether `request` is a CORS preflight: an `OPTIONS` with an origin and a requested method.
fn is_preflight(request: &Request) -> bool {
    request.method() == Method::OPTIONS
        && request.headers().contains_key(header::ORIGIN)
        && request
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
}

/// The refusal of a request without the token.
fn refusal() -> Response {
    let message = ServeMessage::Error {
        message: "a token is needed: send the header Authorization: Bearer <token>".to_owned(),
    };
    let mut response = (StatusCode::UNAUTHORIZED, Json(message)).into_response();
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static(CHALLENGE),
    );
    response
}

/// The token check of every request the CORS layer passes on.
async fn authorize(State(gate): State<Arc<Gate>>, request: Request, next: Next) -> Response {
    if gate.admits(&request) {
        next.run(request).await
    } else {
        refusal()
    }
}

/// The outer layer: a preflight passes and is answered with 204, any other `OPTIONS` needs the
/// token, as the CORS layer would answer it without.
async fn options(State(gate): State<Arc<Gate>>, request: Request, next: Next) -> Response {
    if request.method() != Method::OPTIONS {
        return next.run(request).await;
    }
    if is_preflight(&request) {
        let mut response = next.run(request).await;
        if response.status() == StatusCode::OK {
            *response.status_mut() = StatusCode::NO_CONTENT;
        }
        response
    } else if gate.admits(&request) {
        next.run(request).await
    } else {
        refusal()
    }
}
