//! Who may ask: the bearer token, CORS for the site of a viewer (Studio's), and the checks that
//! keep pages of other sites out whatever the token.
//!
//! With a token, every route needs `Authorization: Bearer <token>`; the token is never read from
//! the query. A CORS preflight passes without it, any other `OPTIONS` request needs it. The
//! refusal carries the CORS headers of an allowed origin, so that a viewer in a browser can read
//! it and ask for the token.
//!
//! Whatever the token, a server on a loopback address answers only requests whose `Host` is the
//! machine's own (`127.0.0.1`, `localhost`, `[::1]` or the address it is bound to, with any
//! port): a page of another site whose name was rebound to 127.0.0.1 (DNS rebinding) is refused
//! with 403. A request that changes something (any method but `GET`, `HEAD` and `OPTIONS`) from a
//! page of an origin that neither `--cors` allows nor is the server's own is refused with 403, and
//! a `POST` needs `Content-Type: application/json` (415 otherwise), which a page of another site
//! cannot send without a preflight the server does not grant it.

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

/// `origin` as a browser sends it in `Origin`, where it is an origin: `http` or `https`, a host
/// (a name of letters, digits and `-` between dots, or an IPv6 address in brackets) and a port
/// from 0 to 65535, nothing after. The scheme and the host are made lowercase, an IPv6 address
/// is written as the browser writes it, and the scheme's default port (80, 443) is left out.
/// `None` where it is no such origin.
pub(crate) fn normalize_origin(origin: &str) -> Option<String> {
    let (scheme, rest) = origin.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        let (address, after) = inner.split_once(']')?;
        let address: std::net::Ipv6Addr = address.parse().ok()?;
        let port = match after {
            "" => None,
            after => Some(after.strip_prefix(':')?),
        };
        (format!("[{address}]"), port)
    } else {
        let (host, port) = match rest.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (rest, None),
        };
        let label = |l: &str| {
            !l.is_empty()
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        };
        if !host.split('.').all(label) {
            return None;
        }
        (host.to_ascii_lowercase(), port)
    };
    let port = match port {
        None => None,
        Some(port) => {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let port: u16 = port.parse().ok()?;
            (port != default).then_some(port)
        }
    };
    Some(match port {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

/// `router` behind the token `token` (when there is one), CORS for `origins` and the checks of
/// every request (the host where the server's address `bind` is a loopback one, the origin of a
/// change and the type of a `POST`).
pub(crate) fn protect(
    router: Router,
    token: Option<&str>,
    origins: &[String],
    bind: std::net::IpAddr,
) -> Router {
    let origins: Vec<String> = origins
        .iter()
        .filter_map(|origin| {
            let normal = normalize_origin(origin);
            if normal.is_none() {
                log::warn!("--cors {origin}: not an origin, ignored");
            }
            normal
        })
        .collect();
    let values = origins.iter().filter_map(|o| HeaderValue::from_str(o).ok());
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(values))
        .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
        .allow_headers(ALLOWED_HEADERS)
        .expose_headers(EXPOSED_HEADERS)
        // A viewer always sends the token, so every request is preflighted; let it be cached.
        .max_age(Duration::from_secs(7200))
        // Chromium builds that still send the Private Network Access preflight.
        .allow_private_network(true);
    let gate = Arc::new(Gate {
        token: token.map(|token| Sha256::digest(token.as_bytes()).to_vec()),
    });
    let guard = Arc::new(Guard {
        loopback: bind.is_loopback().then_some(bind),
        origins,
    });
    // The token check is inside CORS, so that a refusal carries the CORS headers. The CORS layer
    // answers every `OPTIONS` itself, so the layer around it decides which of them pass. The
    // guard is outermost: a request of a foreign host or a change of a foreign origin gets no
    // further, a preflight neither.
    router
        .layer(middleware::from_fn_with_state(gate.clone(), authorize))
        .layer(cors)
        .layer(middleware::from_fn_with_state(gate, options))
        .layer(middleware::from_fn_with_state(guard, guard_request))
}

/// What the guard knows: the loopback address the server is bound to (`None` for any other), and
/// the origins of `--cors`, as a browser spells them.
#[derive(Debug)]
struct Guard {
    loopback: Option<std::net::IpAddr>,
    origins: Vec<String>,
}

/// The host a request was sent to: its `Host`, or the authority of its URI (HTTP/2); `None`
/// where it names none.
fn host_of(request: &Request) -> Option<String> {
    match request.headers().get(header::HOST) {
        Some(host) => Some(host.to_str().unwrap_or("").to_owned()),
        None => request.uri().authority().map(|a| a.as_str().to_owned()),
    }
}

/// Whether `host` (a `Host` header) names the machine itself: `127.0.0.1`, `localhost` (in any
/// case), `[::1]` or the address `bound` (`[...]` for IPv6), each with or without a port.
fn is_local_host(host: &str, bound: std::net::IpAddr) -> bool {
    let (name, port) = match host.rfind(':') {
        // A port after the name, or after the brackets of an IPv6 address.
        Some(at) if !host[..at].contains(':') || host[..at].ends_with(']') => {
            (&host[..at], Some(&host[at + 1..]))
        }
        _ => (host, None),
    };
    let port_ok = port.is_none_or(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let literal = match bound {
        std::net::IpAddr::V4(ip) => ip.to_string(),
        std::net::IpAddr::V6(ip) => format!("[{ip}]"),
    };
    port_ok
        && (name == "127.0.0.1"
            || name == "[::1]"
            || name == literal
            || name.eq_ignore_ascii_case("localhost"))
}

/// A refusal with the status `status` and the message `message`.
fn refuse(status: StatusCode, message: String) -> Response {
    (status, Json(ServeMessage::Error { message })).into_response()
}

/// The outermost check of every request: the host on a loopback address, then the origin of a
/// change.
async fn guard_request(State(guard): State<Arc<Guard>>, request: Request, next: Next) -> Response {
    let host = host_of(&request);
    if let Some(bound) = guard.loopback
        && let Some(host) = &host
        && !is_local_host(host, bound)
    {
        return refuse(
            StatusCode::FORBIDDEN,
            format!(
                "the host {host:?} is not this machine: a server on a loopback address answers \
                 127.0.0.1, localhost, [::1] and the address it is bound to only"
            ),
        );
    }
    let safe = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if !safe && let Some(origin) = request.headers().get(header::ORIGIN) {
        let origin = origin.to_str().unwrap_or("");
        let normal = normalize_origin(origin);
        let own = host.and_then(|host| normalize_origin(&format!("http://{host}")));
        let allowed = normal
            .as_ref()
            .is_some_and(|o| guard.origins.contains(o) || own.as_ref() == Some(o));
        if !allowed {
            return refuse(
                StatusCode::FORBIDDEN,
                format!(
                    "a change from a page of {origin:?} is refused: the server allows the origins \
                     of --cors"
                ),
            );
        }
    }
    next.run(request).await
}

/// Whether `request` has the type of a body of JSON, `application/json` (in any case, with or
/// without parameters).
fn is_json(request: &Request) -> bool {
    (request.headers().get(header::CONTENT_TYPE))
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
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

/// The token check of every request the CORS layer passes on, then the type of a `POST`.
async fn authorize(State(gate): State<Arc<Gate>>, request: Request, next: Next) -> Response {
    if !gate.admits(&request) {
        return refusal();
    }
    if request.method() == Method::POST && !is_json(&request) {
        return refuse(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "a POST takes a body of Content-Type: application/json".to_owned(),
        );
    }
    next.run(request).await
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
