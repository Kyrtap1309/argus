//! The HTTP client behind `argus data fetch`.

use std::fmt;
use std::time::Duration;

/// The `User-Agent` sent with every request.
const USER_AGENT: &str = concat!("argus/", env!("CARGO_PKG_VERSION"));

// Timeouts bound stalls, not total time: `de440s.bsp` is about 32 MB, and a
// limit on the whole request (ureq's `timeout_global`, or `timeout_recv_body`,
// which is a total for the body) would fail it deterministically on a slow
// but working link (300 s fails below about 110 KB/s). Instead, resolving
// and connecting (TCP and TLS) get a fixed budget, and each transport read
// or write (headers, body, TLS records) must make progress within
// `STALL_TIMEOUT`; ureq restarts that limit for every read and write. A
// transfer that keeps moving is never cut off; one that stops is.

/// The time allowed to resolve the host name, and separately to connect
/// (TCP and TLS handshake).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest wait for any single read or write to make progress.
const STALL_TIMEOUT: Duration = Duration::from_secs(60);

/// The largest response body read, in bytes (`de440s.bsp` is about 32 MB).
const MAX_BODY: u64 = 256 * 1024 * 1024;

/// A response: its status code and full body.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// The HTTP status code.
    pub status: u16,
    /// The response body.
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// A request that produced no response (DNS, TLS, connection or body read).
///
/// It names the URL only; request bodies (such as a login form) never
/// appear in it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("request to `{url}` failed: {message}")]
pub struct HttpError {
    /// The requested URL.
    pub url: String,
    /// What went wrong.
    pub message: String,
}

/// A minimal blocking HTTP client.
///
/// Every status code, including 4xx and 5xx, is returned as an
/// [`HttpResponse`]; only transport failures are errors. Implementations
/// never retry.
pub trait Http {
    /// `GET url`.
    ///
    /// # Errors
    ///
    /// [`HttpError`] if no response was received.
    fn get(&self, url: &str) -> Result<HttpResponse, HttpError>;

    /// `POST url` with an `application/x-www-form-urlencoded` body.
    ///
    /// # Errors
    ///
    /// [`HttpError`] if no response was received.
    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<HttpResponse, HttpError>;
}

/// The real client: a `ureq` agent with a cookie store (for the Space-Track
/// session), rustls with bundled roots, the Argus `User-Agent`, 30 s each to
/// resolve and to connect, and 60 s for any read or write to make progress
/// (no limit on the total time of a transfer that keeps moving).
#[derive(Debug)]
pub struct UreqHttp {
    agent: ureq::Agent,
}

impl UreqHttp {
    /// A new client with an empty cookie store.
    #[must_use]
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .http_status_as_error(false)
            .timeout_resolve(Some(CONNECT_TIMEOUT))
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_per_read(Some(STALL_TIMEOUT))
            .timeout_per_write(Some(STALL_TIMEOUT))
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

impl Default for UreqHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl Http for UreqHttp {
    fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
        read(url, self.agent.get(url).call())
    }

    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<HttpResponse, HttpError> {
        read(url, self.agent.post(url).send_form(form.iter().copied()))
    }
}

/// Reads the whole body of a `ureq` response.
fn read(
    url: &str,
    response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<HttpResponse, HttpError> {
    let error = |e: ureq::Error| HttpError {
        url: url.to_owned(),
        message: e.to_string(),
    };
    let mut response = response.map_err(error)?;
    let status = response.status().as_u16();
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(error)?;
    Ok(HttpResponse { status, body })
}
