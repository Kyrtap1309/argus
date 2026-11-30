//! Downloading pinned files and snapshots within the providers' limits.
//!
//! Every fetch stops at the first non-200 response and never retries. Every
//! URL that got a response is recorded in the [`FetchLog`], whether the fetch
//! succeeded or not, and a non-200 blocks every URL of that provider for the
//! provider's interval. Snapshots are written only after a full success.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use argus_core::{Duration, Epoch};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::verify::sha256_bytes;
use super::{
    DataError, Http, HttpError, HttpResponse, Manifest, PinnedFile, Snapshot, SnapshotKind,
    SpaceTrackCredentials, save_snapshot, sha256_file,
};

/// The NAIF high-precision Earth-orientation kernel.
pub const EARTH_ORIENTATION_URL: &str =
    "https://naif.jpl.nasa.gov/pub/naif/generic_kernels/pck/earth_latest_high_prec.bpc";

/// The CelesTrak GP queries whose union forms the CelesTrak catalog.
pub const CELESTRAK_URLS: [&str; 7] = [
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=active&FORMAT=JSON",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=analyst&FORMAT=JSON",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=last-30-days&FORMAT=JSON",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=cosmos-2251-debris&FORMAT=JSON",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=iridium-33-debris&FORMAT=JSON",
    "https://celestrak.org/NORAD/elements/gp.php?GROUP=fengyun-1c-debris&FORMAT=JSON",
    "https://celestrak.org/NORAD/elements/gp.php?SPECIAL=DECAYING&FORMAT=JSON",
];

/// The Space-Track login form endpoint.
pub const SPACETRACK_LOGIN_URL: &str = "https://www.space-track.org/ajaxauth/login";

/// The Space-Track GP query: every object not decayed, with an epoch in the
/// last 30 days, in OMM JSON.
pub const SPACETRACK_QUERY_URL: &str = "https://www.space-track.org/basicspacedata/query/class/gp/decay_date/null-val/epoch/%3Enow-30/orderby/norad_cat_id/format/json";

/// The body CelesTrak sends with HTTP 200 for a group with no elements.
const CELESTRAK_NO_DATA: &[u8] = b"No GP data found";

/// The first bytes of a NAIF binary PCK kernel (the DAF file record's
/// `LOCIDW` for a PCK), such as `earth_latest_high_prec.bpc`.
const BINARY_PCK_MAGIC: &[u8] = b"DAF/PCK ";

/// The fetch log file in the data directory.
const FETCH_LOG: &str = "fetch-log.toml";

/// Earth orientation: at most once per 24 h.
const EARTH_ORIENTATION_INTERVAL: Duration = Duration::from_hours(24.0);
/// CelesTrak: at most once per 2 h per URL.
const CELESTRAK_INTERVAL: Duration = Duration::from_hours(2.0);
/// Space-Track GP: at most once per hour.
const SPACETRACK_INTERVAL: Duration = Duration::from_hours(1.0);

/// A fetch that did not complete. Nothing is written when one occurs.
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    /// The provider's minimum interval since the last request to it (whether
    /// that request succeeded, was refused or returned an unusable body) has
    /// not passed.
    #[error(
        "`{url}` was last requested at {last_attempt}; the provider allows the next request at \
         {next_allowed}"
    )]
    TooSoon {
        /// The URL that was not requested.
        url: String,
        /// When it, or its provider, was last requested, UTC
        /// `YYYY-MM-DDTHH:MM:SSZ`.
        last_attempt: String,
        /// When it may be requested again, UTC `YYYY-MM-DDTHH:MM:SSZ`.
        next_allowed: String,
    },
    /// The server answered with a status other than 200.
    #[error(
        "`{url}` answered HTTP {status}; stopped without retrying. Check the URL or \
         credentials{}",
        retry_hint(next_allowed.as_deref())
    )]
    Status {
        /// The requested URL.
        url: String,
        /// The HTTP status code.
        status: u16,
        /// When this provider may be asked again, UTC `YYYY-MM-DDTHH:MM:SSZ`;
        /// `None` for sources without a download limit (pinned files).
        next_allowed: Option<String>,
    },
    /// Space-Track answered the login with 200 but reported a failed login.
    #[error(
        "Space-Track rejected the login; check `SPACETRACK_IDENTITY` and `SPACETRACK_PASSWORD`{}",
        retry_hint(Some(next_allowed))
    )]
    LoginRejected {
        /// When Space-Track may be asked again, UTC `YYYY-MM-DDTHH:MM:SSZ`.
        next_allowed: String,
    },
    /// A downloaded pinned file differs in size or SHA-256 from the manifest.
    #[error(
        "downloaded `{name}` does not match the size and SHA-256 in the data manifest and was \
         not kept; retry later, and report it if it persists (the upstream file changed)"
    )]
    HashMismatch {
        /// The pinned file name.
        name: String,
    },
    /// A 200 response whose body is not what that URL serves (JSON GP
    /// elements, or a binary PCK kernel).
    #[error(
        "`{url}` returned an unexpected body ({reason}); nothing was saved{}",
        retry_hint(Some(next_allowed))
    )]
    InvalidBody {
        /// The requested URL.
        url: String,
        /// Why the body was rejected.
        reason: String,
        /// When this provider may be asked again, UTC `YYYY-MM-DDTHH:MM:SSZ`.
        next_allowed: String,
    },
    /// No response was received.
    ///
    /// The [`HttpError`] is part of the message and deliberately not the
    /// `source`, so a report does not print it twice.
    #[error("{0}; check the network connection and retry")]
    Transport(HttpError),
    /// Reading or writing the data directory failed.
    #[error(transparent)]
    Data(#[from] DataError),
    /// The fetch failed and recording the attempt failed too, so the
    /// provider's limit may be broken on the next run.
    #[error("{fetch}; the fetch log could not be saved either, so wait before retrying")]
    LogNotSaved {
        /// Why the fetch failed.
        fetch: Box<FetchError>,
        /// Why the log was not saved.
        #[source]
        log: DataError,
    },
}

impl From<HttpError> for FetchError {
    fn from(error: HttpError) -> Self {
        Self::Transport(error)
    }
}

/// When each URL last got a response (success or refusal), stored as
/// `fetch-log.toml` in the data directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchLog {
    last_attempt: BTreeMap<String, Epoch>,
}

/// The on-disk form of [`FetchLog`].
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FetchLogFile {
    #[serde(default)]
    last_attempt: BTreeMap<String, String>,
}

impl FetchLog {
    /// Loads `fetch-log.toml` from `dir`; an absent file is an empty log.
    ///
    /// # Errors
    ///
    /// [`DataError::Io`] if it cannot be read, [`DataError::FetchLog`] if it
    /// is malformed.
    pub fn load(dir: &Path) -> Result<Self, DataError> {
        let path = dir.join(FETCH_LOG);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(DataError::io(&path)(e)),
        };
        let invalid = |reason: String| DataError::FetchLog {
            path: path.clone(),
            reason,
        };
        let file: FetchLogFile = toml::from_str(&text).map_err(|e| invalid(e.to_string()))?;
        let mut last_attempt = BTreeMap::new();
        for (url, time) in file.last_attempt {
            let epoch = Epoch::from_str(&time)
                .map_err(|e| invalid(format!("`{url}`: invalid time `{time}`: {e}")))?;
            last_attempt.insert(url, epoch);
        }
        Ok(Self { last_attempt })
    }

    /// Writes the log to `dir/fetch-log.toml`.
    ///
    /// # Errors
    ///
    /// [`DataError::Io`] if the directory or file cannot be written.
    pub fn save(&self, dir: &Path) -> Result<(), DataError> {
        let file = FetchLogFile {
            last_attempt: self
                .last_attempt
                .iter()
                .map(|(url, at)| (url.clone(), utc_text(*at)))
                .collect(),
        };
        let text = toml::to_string(&file).map_err(|e| DataError::FetchLog {
            path: dir.join(FETCH_LOG),
            reason: e.to_string(),
        })?;
        fs::create_dir_all(dir).map_err(DataError::io(dir))?;
        let path = dir.join(FETCH_LOG);
        fs::write(&path, text).map_err(DataError::io(&path))
    }

    /// Records a request to `url` at `at` (or a refusal that blocks it).
    pub fn record(&mut self, url: &str, at: Epoch) {
        self.last_attempt.insert(url.to_owned(), at);
    }

    /// When `url` may be fetched again, or `None` if it may be fetched at
    /// `now` (never requested, or `min_interval` has passed since).
    #[must_use]
    pub fn next_allowed(&self, url: &str, min_interval: Duration, now: Epoch) -> Option<Epoch> {
        let next = *self.last_attempt.get(url)? + min_interval;
        (next > now).then_some(next)
    }

    /// [`FetchError::TooSoon`] if `url` may not be fetched at `now`.
    fn check(&self, url: &str, min_interval: Duration, now: Epoch) -> Result<(), FetchError> {
        match (
            self.next_allowed(url, min_interval, now),
            self.last_attempt.get(url),
        ) {
            (Some(next), Some(last)) => Err(FetchError::TooSoon {
                url: url.to_owned(),
                last_attempt: utc_text(*last),
                next_allowed: utc_text(next),
            }),
            _ => Ok(()),
        }
    }
}

/// Downloads every pinned file of `manifest` that is absent or invalid in
/// `dir`, checks its size and SHA-256, and stores it as `dir/<name>`.
///
/// A download is written to a temporary file and renamed only after it
/// matched, so a bad download never replaces or creates `dir/<name>`.
///
/// Returns the names of the files fetched.
///
/// # Errors
///
/// [`FetchError::Status`] or [`FetchError::Transport`] for a failed request,
/// [`FetchError::HashMismatch`] for a download that does not match the
/// manifest, [`FetchError::Data`] if the directory cannot be written.
pub fn fetch_pinned(
    http: &dyn Http,
    dir: &Path,
    manifest: &Manifest,
) -> Result<Vec<String>, FetchError> {
    let mut fetched = Vec::new();
    for file in &manifest.files {
        let path = dir.join(&file.name);
        if is_valid(&path, file)? {
            continue;
        }
        let body = get_ok(http, &file.url)?;
        if body.len() as u64 != file.size || !sha256_bytes(&body).eq_ignore_ascii_case(&file.sha256)
        {
            return Err(FetchError::HashMismatch {
                name: file.name.clone(),
            });
        }
        fs::create_dir_all(dir).map_err(DataError::io(dir))?;
        let partial = dir.join(format!(".{}.partial", file.name));
        if let Err(e) = fs::write(&partial, &body).and_then(|()| fs::rename(&partial, &path)) {
            let _ = fs::remove_file(&partial);
            return Err(DataError::io(&path)(e).into());
        }
        fetched.push(file.name.clone());
    }
    Ok(fetched)
}

/// Downloads the Earth-orientation kernel as a new snapshot, at most once
/// per 24 h.
///
/// A body that is not a binary PCK kernel (for example the HTML page of a
/// captive portal or a proxy) is rejected, so it never becomes the newest
/// snapshot that [`locate`](super::locate) picks.
///
/// # Errors
///
/// [`FetchError::TooSoon`] (no request is made), [`FetchError::Status`],
/// [`FetchError::InvalidBody`] if the body does not start with `DAF/PCK `
/// (the request still counts against the 24 h limit),
/// [`FetchError::Transport`] or [`FetchError::Data`].
pub fn fetch_earth_orientation(
    http: &dyn Http,
    dir: &Path,
    now: Epoch,
) -> Result<Snapshot, FetchError> {
    let urls = [EARTH_ORIENTATION_URL];
    limited(http, dir, now, &urls, EARTH_ORIENTATION_INTERVAL, |s| {
        let body = s.get_ok(EARTH_ORIENTATION_URL)?;
        if !body.starts_with(BINARY_PCK_MAGIC) {
            let start = &body[..body.len().min(BINARY_PCK_MAGIC.len())];
            return Err(s.invalid_body(
                EARTH_ORIENTATION_URL,
                format!(
                    "expected a NAIF binary PCK kernel starting with `DAF/PCK `, got {} bytes \
                     starting with `{}`",
                    body.len(),
                    start.escape_ascii()
                ),
            ));
        }
        Ok(save_snapshot(
            dir,
            SnapshotKind::EarthOrientation,
            &body,
            now,
        )?)
    })
}

/// Downloads every CelesTrak group, at most once per 2 h per URL, and
/// saves their union as one JSON array: one entry per `NORAD_CAT_ID` (the
/// one with the latest `EPOCH`), sorted by `NORAD_CAT_ID`. A group answered
/// with the plain text `No GP data found` counts as empty.
///
/// # Errors
///
/// [`FetchError::TooSoon`] if any group URL is too soon (no request is
/// made), [`FetchError::Status`] at the first non-200 (no further request;
/// every group is then blocked for 2 h), [`FetchError::InvalidBody`] for a
/// body that is not an array of GP objects with NORAD ids or when every
/// group is empty, [`FetchError::Transport`], [`FetchError::Data`] or
/// [`FetchError::LogNotSaved`].
pub fn fetch_celestrak(http: &dyn Http, dir: &Path, now: Epoch) -> Result<Snapshot, FetchError> {
    limited(http, dir, now, &CELESTRAK_URLS, CELESTRAK_INTERVAL, |s| {
        let mut merged: BTreeMap<u64, Value> = BTreeMap::new();
        for url in CELESTRAK_URLS {
            let body = s.get_ok(url)?;
            if body.trim_ascii() == CELESTRAK_NO_DATA {
                continue;
            }
            for (norad, element) in s.gp_elements(url, &body)? {
                let newer = merged
                    .get(&norad)
                    .is_none_or(|kept| epoch_text(&element) > epoch_text(kept));
                if newer {
                    merged.insert(norad, element);
                }
            }
        }
        if merged.is_empty() {
            return Err(s.invalid_body(CELESTRAK_URLS[0], "every group is empty".to_owned()));
        }
        let merged: Vec<Value> = merged.into_values().collect();
        let bytes = serde_json::to_vec(&merged)
            .map_err(|e| s.invalid_body(CELESTRAK_URLS[0], e.to_string()))?;
        Ok(save_snapshot(
            dir,
            SnapshotKind::CatalogCelestrak,
            &bytes,
            now,
        )?)
    })
}

/// Logs in to Space-Track and downloads the GP catalog as a new snapshot,
/// at most once per hour.
///
/// # Errors
///
/// [`FetchError::TooSoon`] (no request is made); [`FetchError::Status`] or
/// [`FetchError::LoginRejected`] if the login fails (no query is sent);
/// [`FetchError::Status`] or [`FetchError::InvalidBody`] for the query (an
/// empty array, or an element without a NORAD id, is invalid);
/// [`FetchError::Transport`], [`FetchError::Data`] or
/// [`FetchError::LogNotSaved`]. After a non-200, Space-Track is blocked for
/// 1 h.
pub fn fetch_spacetrack(
    http: &dyn Http,
    dir: &Path,
    creds: &SpaceTrackCredentials,
    now: Epoch,
) -> Result<Snapshot, FetchError> {
    let urls = [SPACETRACK_LOGIN_URL, SPACETRACK_QUERY_URL];
    limited(http, dir, now, &urls, SPACETRACK_INTERVAL, |s| {
        let login = s.post_form(SPACETRACK_LOGIN_URL, &creds.form())?;
        if login.status != 200 {
            return Err(s.refused(SPACETRACK_LOGIN_URL, login.status));
        }
        if login_failed(&login.body) {
            return Err(FetchError::LoginRejected {
                next_allowed: s.next_allowed.clone(),
            });
        }
        let body = s.get_ok(SPACETRACK_QUERY_URL)?;
        if s.gp_elements(SPACETRACK_QUERY_URL, &body)?.is_empty() {
            return Err(s.invalid_body(SPACETRACK_QUERY_URL, "the catalog is empty".to_owned()));
        }
        Ok(save_snapshot(
            dir,
            SnapshotKind::CatalogSpaceTrack,
            &body,
            now,
        )?)
    })
}

/// Runs `fetch` against one rate-limited provider whose URLs are `urls`.
///
/// Fails with [`FetchError::TooSoon`] before any request if one of `urls`
/// is within `interval` of its last attempt. Afterwards, whatever the
/// outcome, records every URL that got a response, and every one of `urls`
/// if the provider refused with a non-200, and saves the log.
fn limited<T>(
    http: &dyn Http,
    dir: &Path,
    now: Epoch,
    urls: &[&str],
    interval: Duration,
    fetch: impl FnOnce(&mut Session<'_>) -> Result<T, FetchError>,
) -> Result<T, FetchError> {
    let mut log = FetchLog::load(dir)?;
    for url in urls {
        log.check(url, interval, now)?;
    }
    let mut session = Session {
        http,
        next_allowed: utc_text(now + interval),
        answered: Vec::new(),
    };
    let result = fetch(&mut session);
    for url in &session.answered {
        log.record(url, now);
    }
    if matches!(result, Err(FetchError::Status { .. })) {
        for url in urls {
            log.record(url, now);
        }
    }
    match (result, log.save(dir)) {
        (Ok(value), Ok(())) => Ok(value),
        (Ok(_), Err(log)) => Err(log.into()),
        (Err(fetch), Ok(())) => Err(fetch),
        (Err(fetch), Err(log)) => Err(FetchError::LogNotSaved {
            fetch: Box::new(fetch),
            log,
        }),
    }
}

/// The requests of one [`limited`] fetch.
struct Session<'a> {
    http: &'a dyn Http,
    /// When the provider may be asked again after a refusal.
    next_allowed: String,
    /// The URLs that got a response.
    answered: Vec<String>,
}

impl Session<'_> {
    /// `GET url`, requiring status 200.
    fn get_ok(&mut self, url: &str) -> Result<Vec<u8>, FetchError> {
        let response = self.http.get(url)?;
        self.answered.push(url.to_owned());
        if response.status == 200 {
            Ok(response.body)
        } else {
            Err(self.refused(url, response.status))
        }
    }

    /// `POST url` with a form; any status is returned.
    fn post_form(&mut self, url: &str, form: &[(&str, &str)]) -> Result<HttpResponse, FetchError> {
        let response = self.http.post_form(url, form)?;
        self.answered.push(url.to_owned());
        Ok(response)
    }

    /// The error for a 200 response whose body is unusable.
    fn invalid_body(&self, url: &str, reason: String) -> FetchError {
        FetchError::InvalidBody {
            url: url.to_owned(),
            reason,
            next_allowed: self.next_allowed.clone(),
        }
    }

    /// The body parsed as a JSON array.
    /// The GP elements of a JSON array body, each with its NORAD id.
    fn gp_elements(&self, url: &str, body: &[u8]) -> Result<Vec<(u64, Value)>, FetchError> {
        let elements: Vec<Value> = serde_json::from_slice(body).map_err(|e| {
            self.invalid_body(url, format!("expected a JSON array of GP elements: {e}"))
        })?;
        elements
            .into_iter()
            .map(|element| match norad_id(&element) {
                Some(norad) => Ok((norad, element)),
                None => {
                    Err(self.invalid_body(url, "an element has no valid `NORAD_CAT_ID`".to_owned()))
                }
            })
            .collect()
    }

    /// The error for a non-200 from this provider.
    fn refused(&self, url: &str, status: u16) -> FetchError {
        FetchError::Status {
            url: url.to_owned(),
            status,
            next_allowed: Some(self.next_allowed.clone()),
        }
    }
}

/// Whether `path` exists with the size and SHA-256 of `file`.
fn is_valid(path: &Path, file: &PinnedFile) -> Result<bool, DataError> {
    let Ok(meta) = fs::metadata(path) else {
        return Ok(false);
    };
    Ok(meta.is_file()
        && meta.len() == file.size
        && sha256_file(path)?.eq_ignore_ascii_case(&file.sha256))
}

/// `GET url`, requiring status 200; for sources without a download limit.
fn get_ok(http: &dyn Http, url: &str) -> Result<Vec<u8>, FetchError> {
    let response = http.get(url)?;
    if response.status == 200 {
        Ok(response.body)
    } else {
        Err(FetchError::Status {
            url: url.to_owned(),
            status: response.status,
            next_allowed: None,
        })
    }
}

/// The `NORAD_CAT_ID` of a GP element, given as a number or a string.
fn norad_id(element: &Value) -> Option<u64> {
    match element.get("NORAD_CAT_ID")? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// The `EPOCH` of a GP element (ISO 8601, so it compares lexically), or "".
fn epoch_text(element: &Value) -> &str {
    element.get("EPOCH").and_then(Value::as_str).unwrap_or("")
}

/// Whether a Space-Track login body reports failure (`{"Login":"Failed"}`).
fn login_failed(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("Login").and_then(Value::as_str).map(str::to_owned))
        .is_some_and(|s| s.eq_ignore_ascii_case("failed"))
}

/// The end of the [`FetchError::Status`], [`FetchError::LoginRejected`] and
/// [`FetchError::InvalidBody`] messages.
fn retry_hint(next_allowed: Option<&str>) -> String {
    match next_allowed {
        Some(at) => {
            format!(". The provider is blocked until {at}; run `argus data fetch` again after that")
        }
        None => ", then run `argus data fetch` again".to_owned(),
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` in UTC.
fn utc_text(epoch: Epoch) -> String {
    let (y, mo, d, h, mi, s, _) = epoch.to_gregorian_utc();
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}
