//! Downloading pinned files and snapshots within the providers' limits.
//!
//! Every fetch stops at the first non-200 response and never retries. A
//! URL is recorded in the [`FetchLog`] only after the whole fetch succeeded.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use argus_core::{Duration, Epoch};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::verify::sha256_bytes;
use super::{
    DataError, Http, HttpError, Manifest, PinnedFile, Snapshot, SnapshotKind,
    SpaceTrackCredentials, save_snapshot, sha256_file,
};

/// The NAIF high-precision Earth-orientation kernel.
pub const EARTH_ORIENTATION_URL: &str =
    "https://naif.jpl.nasa.gov/pub/naif/generic_kernels/pck/earth_latest_high_prec.bpc";

/// The `CelesTrak` GP queries whose union forms the `CelesTrak` catalog.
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

/// The fetch log file in the data directory.
const FETCH_LOG: &str = "fetch-log.toml";

/// Earth orientation: at most once per 24 h.
const EARTH_ORIENTATION_INTERVAL: Duration = Duration::from_hours(24.0);
/// `CelesTrak`: at most once per 2 h per URL.
const CELESTRAK_INTERVAL: Duration = Duration::from_hours(2.0);
/// Space-Track GP: at most once per hour.
const SPACETRACK_INTERVAL: Duration = Duration::from_hours(1.0);

/// A fetch that did not complete. Nothing is written when one occurs.
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    /// The provider's minimum interval since the last success has not passed.
    #[error(
        "`{url}` was fetched recently; the provider allows the next download at {next_allowed}"
    )]
    TooSoon {
        /// The URL that was not requested.
        url: String,
        /// When it may be fetched again, UTC `YYYY-MM-DDTHH:MM:SSZ`.
        next_allowed: String,
    },
    /// The server answered with a status other than 200.
    #[error(
        "`{url}` answered HTTP {status}; stopped without retrying. Check the URL or \
         credentials, and wait for the provider's limit before running `argus data fetch` again"
    )]
    Status {
        /// The requested URL.
        url: String,
        /// The HTTP status code.
        status: u16,
    },
    /// Space-Track answered the login with 200 but reported a failed login.
    #[error(
        "Space-Track rejected the login; check `SPACETRACK_IDENTITY` and `SPACETRACK_PASSWORD`"
    )]
    LoginRejected,
    /// A downloaded pinned file differs in size or SHA-256 from the manifest.
    #[error(
        "downloaded `{name}` does not match the size and SHA-256 in the data manifest and was \
         not kept; retry later, and report it if it persists (the upstream file changed)"
    )]
    HashMismatch {
        /// The pinned file name.
        name: String,
    },
    /// A 200 response whose body is not the JSON expected from that URL.
    #[error("`{url}` returned an unexpected body ({reason}); nothing was saved, retry later")]
    InvalidBody {
        /// The requested URL.
        url: String,
        /// Why the body was rejected.
        reason: String,
    },
    /// No response was received.
    #[error("{0}; check the network connection and retry")]
    Transport(#[from] HttpError),
    /// Reading or writing the data directory failed.
    #[error(transparent)]
    Data(#[from] DataError),
}

/// When each URL was last fetched successfully, stored as `fetch-log.toml`
/// in the data directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FetchLog {
    last_success: BTreeMap<String, Epoch>,
}

/// The on-disk form of [`FetchLog`].
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FetchLogFile {
    #[serde(default)]
    last_success: BTreeMap<String, String>,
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
        let mut last_success = BTreeMap::new();
        for (url, time) in file.last_success {
            let epoch = Epoch::from_str(&time)
                .map_err(|e| invalid(format!("`{url}`: invalid time `{time}`: {e}")))?;
            last_success.insert(url, epoch);
        }
        Ok(Self { last_success })
    }

    /// Writes the log to `dir/fetch-log.toml`.
    ///
    /// # Errors
    ///
    /// [`DataError::Io`] if the directory or file cannot be written.
    pub fn save(&self, dir: &Path) -> Result<(), DataError> {
        let file = FetchLogFile {
            last_success: self
                .last_success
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

    /// Records a successful fetch of `url` at `at`.
    pub fn record(&mut self, url: &str, at: Epoch) {
        self.last_success.insert(url.to_owned(), at);
    }

    /// When `url` may be fetched again, or `None` if it may be fetched at
    /// `now` (never fetched, or `min_interval` has passed).
    #[must_use]
    pub fn next_allowed(&self, url: &str, min_interval: Duration, now: Epoch) -> Option<Epoch> {
        let next = *self.last_success.get(url)? + min_interval;
        (next > now).then_some(next)
    }

    /// [`FetchError::TooSoon`] if `url` may not be fetched at `now`.
    fn check(&self, url: &str, min_interval: Duration, now: Epoch) -> Result<(), FetchError> {
        match self.next_allowed(url, min_interval, now) {
            Some(next) => Err(FetchError::TooSoon {
                url: url.to_owned(),
                next_allowed: utc_text(next),
            }),
            None => Ok(()),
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
/// # Errors
///
/// [`FetchError::TooSoon`] (no request is made), [`FetchError::Status`],
/// [`FetchError::Transport`] or [`FetchError::Data`].
pub fn fetch_earth_orientation(
    http: &dyn Http,
    dir: &Path,
    now: Epoch,
) -> Result<Snapshot, FetchError> {
    let mut log = FetchLog::load(dir)?;
    log.check(EARTH_ORIENTATION_URL, EARTH_ORIENTATION_INTERVAL, now)?;
    let body = get_ok(http, EARTH_ORIENTATION_URL)?;
    let snapshot = save_snapshot(dir, SnapshotKind::EarthOrientation, &body, now)?;
    log.record(EARTH_ORIENTATION_URL, now);
    log.save(dir)?;
    Ok(snapshot)
}

/// Downloads every `CelesTrak` group, at most once per 2 h per URL, and
/// saves their union as one JSON array: one entry per `NORAD_CAT_ID` (the
/// one with the latest `EPOCH`), sorted by `NORAD_CAT_ID`.
///
/// # Errors
///
/// [`FetchError::TooSoon`] if any group URL is too soon (no request is
/// made), [`FetchError::Status`] at the first non-200 (no further request),
/// [`FetchError::InvalidBody`] for a body that is not an array of GP
/// objects, [`FetchError::Transport`] or [`FetchError::Data`].
pub fn fetch_celestrak(http: &dyn Http, dir: &Path, now: Epoch) -> Result<Snapshot, FetchError> {
    let mut log = FetchLog::load(dir)?;
    for url in CELESTRAK_URLS {
        log.check(url, CELESTRAK_INTERVAL, now)?;
    }
    let mut merged: BTreeMap<u64, Value> = BTreeMap::new();
    for url in CELESTRAK_URLS {
        let body = get_ok(http, url)?;
        for element in json_array(url, &body)? {
            let norad = norad_id(&element).ok_or_else(|| FetchError::InvalidBody {
                url: url.to_owned(),
                reason: "an element has no valid `NORAD_CAT_ID`".to_owned(),
            })?;
            let newer = merged
                .get(&norad)
                .is_none_or(|kept| epoch_text(&element) > epoch_text(kept));
            if newer {
                merged.insert(norad, element);
            }
        }
    }
    let merged: Vec<Value> = merged.into_values().collect();
    let bytes = serde_json::to_vec(&merged).map_err(|e| FetchError::InvalidBody {
        url: CELESTRAK_URLS[0].to_owned(),
        reason: e.to_string(),
    })?;
    let snapshot = save_snapshot(dir, SnapshotKind::CatalogCelestrak, &bytes, now)?;
    for url in CELESTRAK_URLS {
        log.record(url, now);
    }
    log.save(dir)?;
    Ok(snapshot)
}

/// Logs in to Space-Track and downloads the GP catalog as a new snapshot,
/// at most once per hour.
///
/// # Errors
///
/// [`FetchError::TooSoon`] (no request is made); [`FetchError::Status`] or
/// [`FetchError::LoginRejected`] if the login fails (no query is sent);
/// [`FetchError::Status`] or [`FetchError::InvalidBody`] for the query;
/// [`FetchError::Transport`] or [`FetchError::Data`].
pub fn fetch_spacetrack(
    http: &dyn Http,
    dir: &Path,
    creds: &SpaceTrackCredentials,
    now: Epoch,
) -> Result<Snapshot, FetchError> {
    let mut log = FetchLog::load(dir)?;
    log.check(SPACETRACK_QUERY_URL, SPACETRACK_INTERVAL, now)?;

    let login = http.post_form(SPACETRACK_LOGIN_URL, &creds.form())?;
    if login.status != 200 {
        return Err(FetchError::Status {
            url: SPACETRACK_LOGIN_URL.to_owned(),
            status: login.status,
        });
    }
    if login_failed(&login.body) {
        return Err(FetchError::LoginRejected);
    }

    let body = get_ok(http, SPACETRACK_QUERY_URL)?;
    json_array(SPACETRACK_QUERY_URL, &body)?;
    let snapshot = save_snapshot(dir, SnapshotKind::CatalogSpaceTrack, &body, now)?;
    log.record(SPACETRACK_QUERY_URL, now);
    log.save(dir)?;
    Ok(snapshot)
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

/// `GET url`, requiring status 200.
fn get_ok(http: &dyn Http, url: &str) -> Result<Vec<u8>, FetchError> {
    let response = http.get(url)?;
    if response.status == 200 {
        Ok(response.body)
    } else {
        Err(FetchError::Status {
            url: url.to_owned(),
            status: response.status,
        })
    }
}

/// The body parsed as a JSON array.
fn json_array(url: &str, body: &[u8]) -> Result<Vec<Value>, FetchError> {
    serde_json::from_slice(body).map_err(|e| FetchError::InvalidBody {
        url: url.to_owned(),
        reason: format!("expected a JSON array of GP elements: {e}"),
    })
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

/// `YYYY-MM-DDTHH:MM:SSZ` in UTC.
fn utc_text(epoch: Epoch) -> String {
    let (y, mo, d, h, mi, s, _) = epoch.to_gregorian_utc();
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}
