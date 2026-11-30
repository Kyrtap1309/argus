//! Fetching pinned files and snapshots through a scripted HTTP client.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::path::Path;

use argus_core::{Duration, Epoch};
use argus_io::data::{
    CELESTRAK_URLS, EARTH_ORIENTATION_URL, FetchError, FetchLog, Http, HttpError, HttpResponse,
    Manifest, PinnedFile, SPACETRACK_LOGIN_URL, SPACETRACK_QUERY_URL, SnapshotKind,
    SpaceTrackCredentials, fetch_celestrak, fetch_earth_orientation, fetch_pinned,
    fetch_spacetrack, latest_snapshot,
};
use serde_json::Value;

const PASSWORD: &str = "hunter2-very-secret";
/// One GP element, as a JSON array body.
const ISS: &str = r#"[{"NORAD_CAT_ID":25544,"EPOCH":"2026-11-29T08:00:00.000000"}]"#;

/// One request the fake received.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Request {
    Get(String),
    Post(String, Vec<(String, String)>),
}

/// A scripted HTTP client: answers from a queue and records every request.
#[derive(Default)]
struct FakeHttp {
    responses: RefCell<VecDeque<Result<HttpResponse, HttpError>>>,
    requests: RefCell<Vec<Request>>,
}

impl FakeHttp {
    fn new(responses: Vec<Result<HttpResponse, HttpError>>) -> Self {
        Self {
            responses: RefCell::new(responses.into()),
            requests: RefCell::default(),
        }
    }

    fn requests(&self) -> Vec<Request> {
        self.requests.borrow().clone()
    }

    fn next(&self) -> Result<HttpResponse, HttpError> {
        self.responses
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("the script has no response left"))
    }
}

impl Http for FakeHttp {
    fn get(&self, url: &str) -> Result<HttpResponse, HttpError> {
        self.requests
            .borrow_mut()
            .push(Request::Get(url.to_owned()));
        self.next()
    }

    fn post_form(&self, url: &str, form: &[(&str, &str)]) -> Result<HttpResponse, HttpError> {
        let form = form
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        self.requests
            .borrow_mut()
            .push(Request::Post(url.to_owned(), form));
        self.next()
    }
}

#[expect(clippy::unnecessary_wraps, reason = "a scripted response is a Result")]
fn ok(body: impl Into<Vec<u8>>) -> Result<HttpResponse, HttpError> {
    Ok(HttpResponse {
        status: 200,
        body: body.into(),
    })
}

#[expect(clippy::unnecessary_wraps, reason = "a scripted response is a Result")]
fn status(code: u16) -> Result<HttpResponse, HttpError> {
    Ok(HttpResponse {
        status: code,
        body: b"refused".to_vec(),
    })
}

fn utc(y: i32, mo: u8, d: u8, h: u8, mi: u8) -> Epoch {
    Epoch::from_gregorian_utc_hms(y, mo, d, h, mi, 0)
}

fn now() -> Epoch {
    Epoch::from_gregorian_utc_hms(2026, 11, 29, 12, 0, 0)
}

fn creds() -> SpaceTrackCredentials {
    SpaceTrackCredentials::new("user@example.org", PASSWORD)
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

fn manifest_for(name: &str, good: &[u8]) -> Manifest {
    Manifest {
        files: vec![PinnedFile {
            name: name.to_owned(),
            url: format!("https://example.org/{name}"),
            sha256: sha256_hex(good),
            size: good.len() as u64,
        }],
    }
}

fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn assert_no_secret(text: &str) {
    assert!(!text.contains(PASSWORD), "password leaked: {text}");
}

#[test]
fn fetch_stops_at_first_non_200() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![ok("[]"), status(403), ok("[]")]);

    let err = fetch_celestrak(&http, dir.path(), now()).unwrap_err();

    match &err {
        FetchError::Status {
            url,
            status: 403,
            next_allowed,
        } => {
            assert_eq!(url, CELESTRAK_URLS[1]);
            assert_eq!(*next_allowed, Some(utc(2026, 11, 29, 14, 0)));
        }
        other => panic!("expected Status 403, got {other:?}"),
    }
    assert!(err.to_string().contains("2026-11-29T14:00:00Z"), "{err}");
    assert_eq!(http.requests().len(), 2);
    assert_eq!(
        latest_snapshot(dir.path(), SnapshotKind::CatalogCelestrak).unwrap(),
        None
    );

    let again = fetch_celestrak(&http, dir.path(), now()).unwrap_err();
    assert!(
        matches!(again, FetchError::TooSoon { next_allowed, .. } if next_allowed == utc(2026, 11, 29, 14, 0)),
        "{again:?}"
    );
    assert_eq!(http.requests().len(), 2);
}

#[test]
fn refusal_blocks_every_url_of_the_provider() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![ok("[]"), status(403)]);

    fetch_celestrak(&http, dir.path(), now()).unwrap_err();

    let log = FetchLog::load(dir.path()).unwrap();
    let in_an_hour = now() + Duration::from_hours(1.0);
    for url in CELESTRAK_URLS {
        assert_eq!(
            log.next_allowed(url, Duration::from_hours(2.0), in_an_hour),
            Some(now() + Duration::from_hours(2.0)),
            "{url}"
        );
    }
    let later = now() + Duration::from_hours(2.0);
    let mut responses = vec![ok(ISS)];
    responses.extend((1..CELESTRAK_URLS.len()).map(|_| ok("[]")));
    let http = FakeHttp::new(responses);
    fetch_celestrak(&http, dir.path(), later).unwrap();
    assert_eq!(http.requests().len(), CELESTRAK_URLS.len());
}

#[test]
fn spacetrack_refusal_blocks_for_an_hour() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![ok(r#""""#), status(401)]);

    let err = fetch_spacetrack(&http, dir.path(), &creds(), now()).unwrap_err();

    assert!(
        matches!(err, FetchError::Status { status: 401, next_allowed: Some(at), .. } if at == utc(2026, 11, 29, 13, 0)),
        "{err:?}"
    );
    let again = fetch_spacetrack(&http, dir.path(), &creds(), now()).unwrap_err();
    assert!(matches!(again, FetchError::TooSoon { .. }), "{again:?}");
    assert_eq!(http.requests().len(), 2);
}

#[test]
fn celestrak_no_gp_data_body_is_an_empty_group() {
    let dir = tempfile::tempdir().unwrap();
    let mut responses = vec![
        ok(r#"[{"NORAD_CAT_ID":25544,"EPOCH":"2026-11-29T08:00:00.000000"}]"#),
        ok("No GP data found\n"),
    ];
    responses.extend((2..CELESTRAK_URLS.len()).map(|_| ok("[]")));
    let http = FakeHttp::new(responses);

    let snapshot = fetch_celestrak(&http, dir.path(), now()).unwrap();

    let merged: Vec<Value> = serde_json::from_slice(&fs::read(&snapshot.path).unwrap()).unwrap();
    assert_eq!(merged.len(), 1);
}

#[test]
fn too_soon_makes_no_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut log = FetchLog::default();
    log.record(
        EARTH_ORIENTATION_URL,
        now() - Duration::from_seconds(30.0 * 60.0),
    );
    log.save(dir.path()).unwrap();
    let http = FakeHttp::new(vec![]);

    let err = fetch_earth_orientation(&http, dir.path(), now()).unwrap_err();

    match &err {
        FetchError::TooSoon {
            url,
            last_attempt,
            next_allowed,
        } => {
            assert_eq!(*last_attempt, utc(2026, 11, 29, 11, 30));
            assert_eq!(url, EARTH_ORIENTATION_URL);
            assert_eq!(*next_allowed, utc(2026, 11, 30, 11, 30));
        }
        other => panic!("expected TooSoon, got {other:?}"),
    }
    assert!(err.to_string().contains("2026-11-30T11:30:00Z"), "{err}");
    assert_eq!(http.requests(), []);
}

#[test]
fn celestrak_too_soon_for_any_group_makes_no_request() {
    let dir = tempfile::tempdir().unwrap();
    let mut log = FetchLog::default();
    log.record(
        CELESTRAK_URLS[3],
        now() - Duration::from_seconds(30.0 * 60.0),
    );
    log.save(dir.path()).unwrap();
    let http = FakeHttp::new(vec![]);

    let err = fetch_celestrak(&http, dir.path(), now()).unwrap_err();

    assert!(matches!(err, FetchError::TooSoon { .. }), "{err:?}");
    assert_eq!(http.requests(), []);
}

#[test]
fn next_allowed_is_none_after_the_interval() {
    let mut log = FetchLog::default();
    let interval = Duration::from_hours(2.0);
    assert_eq!(log.next_allowed("u", interval, now()), None);
    log.record("u", now() - Duration::from_hours(2.0));
    assert_eq!(log.next_allowed("u", interval, now()), None);
    log.record("u", now() - Duration::from_hours(1.0));
    assert_eq!(
        log.next_allowed("u", interval, now()),
        Some(now() + Duration::from_hours(1.0))
    );
}

#[test]
fn fetch_log_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(FetchLog::load(dir.path()).unwrap(), FetchLog::default());
    let mut log = FetchLog::default();
    log.record("https://example.org/a", now());
    log.save(dir.path()).unwrap();
    assert_eq!(FetchLog::load(dir.path()).unwrap(), log);
}

#[test]
fn earth_orientation_is_saved_and_logged() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![ok(b"DAF/PCK kernel".to_vec())]);

    let snapshot = fetch_earth_orientation(&http, dir.path(), now()).unwrap();

    assert_eq!(snapshot.kind, SnapshotKind::EarthOrientation);
    assert_eq!(fs::read(&snapshot.path).unwrap(), b"DAF/PCK kernel");
    assert_eq!(
        http.requests(),
        [Request::Get(EARTH_ORIENTATION_URL.to_owned())]
    );
    let log = FetchLog::load(dir.path()).unwrap();
    assert!(
        log.next_allowed(EARTH_ORIENTATION_URL, Duration::from_hours(1.0), now())
            .is_some()
    );
}

#[test]
fn earth_orientation_body_that_is_not_a_pck_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![ok("<html><body>Sign in to the Wi-Fi</body></html>")]);

    let err = fetch_earth_orientation(&http, dir.path(), now()).unwrap_err();

    match &err {
        FetchError::InvalidBody {
            url, next_allowed, ..
        } => {
            assert_eq!(url, EARTH_ORIENTATION_URL);
            assert_eq!(*next_allowed, utc(2026, 11, 30, 12, 0));
        }
        other => panic!("expected InvalidBody, got {other:?}"),
    }
    assert!(err.to_string().contains("2026-11-30T12:00:00Z"), "{err}");
    assert_eq!(
        latest_snapshot(dir.path(), SnapshotKind::EarthOrientation).unwrap(),
        None
    );
    assert_eq!(file_names(dir.path()), ["fetch-log.toml"]);
}

#[test]
fn too_soon_names_the_last_attempt_without_claiming_a_success() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![status(403)]);
    fetch_celestrak(&http, dir.path(), now()).unwrap_err();

    let err = fetch_celestrak(&http, dir.path(), now()).unwrap_err();

    match &err {
        FetchError::TooSoon {
            last_attempt,
            next_allowed,
            ..
        } => {
            assert_eq!(*last_attempt, utc(2026, 11, 29, 12, 0));
            assert_eq!(*next_allowed, utc(2026, 11, 29, 14, 0));
        }
        other => panic!("expected TooSoon, got {other:?}"),
    }
    let text = err.to_string();
    assert!(!text.contains("fetched"), "{text}");
    assert!(text.contains("2026-11-29T12:00:00Z"), "{text}");
    assert!(text.contains("2026-11-29T14:00:00Z"), "{text}");
}

#[test]
fn celestrak_groups_are_merged_and_deduplicated() {
    let dir = tempfile::tempdir().unwrap();
    let mut responses = vec![
        ok(
            r#"[{"NORAD_CAT_ID":25544,"EPOCH":"2026-11-28T10:00:00.000000","OBJECT_NAME":"ISS old"},
               {"NORAD_CAT_ID":43013,"EPOCH":"2026-11-28T09:00:00.000000"}]"#,
        ),
        ok(
            r#"[{"NORAD_CAT_ID":"25544","EPOCH":"2026-11-29T08:00:00.000000","OBJECT_NAME":"ISS new"}]"#,
        ),
    ];
    responses.extend((2..CELESTRAK_URLS.len()).map(|_| ok("[]")));
    let http = FakeHttp::new(responses);

    let snapshot = fetch_celestrak(&http, dir.path(), now()).unwrap();

    let requested: Vec<Request> = CELESTRAK_URLS
        .iter()
        .map(|u| Request::Get((*u).to_owned()))
        .collect();
    assert_eq!(http.requests(), requested);
    let merged: Vec<Value> = serde_json::from_slice(&fs::read(&snapshot.path).unwrap()).unwrap();
    assert_eq!(merged.len(), 2);
    let iss: Vec<&Value> = merged
        .iter()
        .filter(|v| {
            v["OBJECT_NAME"]
                .as_str()
                .is_some_and(|n| n.starts_with("ISS"))
        })
        .collect();
    assert_eq!(iss.len(), 1);
    assert_eq!(iss[0]["EPOCH"], "2026-11-29T08:00:00.000000");
    assert_eq!(iss[0]["OBJECT_NAME"], "ISS new");
    let log = FetchLog::load(dir.path()).unwrap();
    for url in CELESTRAK_URLS {
        assert!(
            log.next_allowed(url, Duration::from_hours(2.0), now())
                .is_some()
        );
    }
}

#[test]
fn celestrak_body_that_is_not_a_json_array_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![ok("<html>maintenance</html>")]);

    let err = fetch_celestrak(&http, dir.path(), now()).unwrap_err();

    assert!(
        matches!(err, FetchError::InvalidBody { next_allowed, .. } if next_allowed == utc(2026, 11, 29, 14, 0)),
        "{err:?}"
    );
    assert!(err.to_string().contains("2026-11-29T14:00:00Z"), "{err}");
    assert_eq!(http.requests().len(), 1);
    assert_eq!(
        latest_snapshot(dir.path(), SnapshotKind::CatalogCelestrak).unwrap(),
        None
    );
}

#[test]
fn spacetrack_logs_in_then_queries() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![ok(r#""""#), ok(r#"[{"NORAD_CAT_ID":"25544"}]"#)]);

    let snapshot = fetch_spacetrack(&http, dir.path(), &creds(), now()).unwrap();

    assert_eq!(
        http.requests(),
        [
            Request::Post(
                SPACETRACK_LOGIN_URL.to_owned(),
                vec![
                    ("identity".to_owned(), "user@example.org".to_owned()),
                    ("password".to_owned(), PASSWORD.to_owned()),
                ]
            ),
            Request::Get(SPACETRACK_QUERY_URL.to_owned()),
        ]
    );
    assert_eq!(snapshot.kind, SnapshotKind::CatalogSpaceTrack);
    assert_no_secret(&fs::read_to_string(&snapshot.path).unwrap());
    assert_no_secret(&fs::read_to_string(dir.path().join("fetch-log.toml")).unwrap());
}

#[test]
fn celestrak_with_every_group_empty_saves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new((0..CELESTRAK_URLS.len()).map(|_| ok("[]")).collect());

    let err = fetch_celestrak(&http, dir.path(), now()).unwrap_err();

    assert!(matches!(err, FetchError::InvalidBody { .. }), "{err:?}");
    assert!(
        latest_snapshot(dir.path(), SnapshotKind::CatalogCelestrak)
            .unwrap()
            .is_none()
    );
}

#[test]
fn spacetrack_empty_or_error_array_saves_nothing() {
    for body in ["[]", r#"[{"error":"query failed"}]"#] {
        let dir = tempfile::tempdir().unwrap();
        let http = FakeHttp::new(vec![ok(r#""""#), ok(body)]);

        let err = fetch_spacetrack(&http, dir.path(), &creds(), now()).unwrap_err();

        assert!(
            matches!(err, FetchError::InvalidBody { .. }),
            "{body}: {err:?}"
        );
        assert!(
            latest_snapshot(dir.path(), SnapshotKind::CatalogSpaceTrack)
                .unwrap()
                .is_none(),
            "{body}"
        );
    }
}

#[cfg(unix)]
#[test]
fn failed_fetch_whose_log_cannot_be_saved_says_both() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![status(403)]);
    // A read-only data directory: the snapshot and the log cannot be written.
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

    let err = fetch_earth_orientation(&http, dir.path(), now()).unwrap_err();

    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    match &err {
        FetchError::LogNotSaved { fetch, .. } => {
            assert!(
                matches!(**fetch, FetchError::Status { status: 403, .. }),
                "{err:?}"
            );
        }
        other => panic!("expected LogNotSaved, got {other:?}"),
    }
}

#[test]
fn spacetrack_login_refused_sends_no_query() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![status(401)]);

    let err = fetch_spacetrack(&http, dir.path(), &creds(), now()).unwrap_err();

    assert!(
        matches!(err, FetchError::Status { status: 401, ref url, .. } if url == SPACETRACK_LOGIN_URL),
        "{err:?}"
    );
    assert_eq!(http.requests().len(), 1);
}

#[test]
fn spacetrack_failed_login_body_sends_no_query() {
    let dir = tempfile::tempdir().unwrap();
    let http = FakeHttp::new(vec![ok(r#"{"Login":"Failed"}"#)]);

    let err = fetch_spacetrack(&http, dir.path(), &creds(), now()).unwrap_err();

    assert!(
        matches!(err, FetchError::LoginRejected { next_allowed } if next_allowed == utc(2026, 11, 29, 13, 0)),
        "{err:?}"
    );
    assert!(err.to_string().contains("2026-11-29T13:00:00Z"), "{err}");
    assert_eq!(http.requests().len(), 1);
    // The attempt is logged (so a retry waits an hour), without the password.
    assert_no_secret(&fs::read_to_string(dir.path().join("fetch-log.toml")).unwrap());
    let again = fetch_spacetrack(&http, dir.path(), &creds(), now()).unwrap_err();
    assert!(matches!(again, FetchError::TooSoon { .. }), "{again:?}");
}

#[test]
fn credentials_never_printed() {
    let creds = creds();
    let debug = format!("{creds:?}");
    assert_eq!(
        debug,
        r#"SpaceTrackCredentials { identity: "user@example.org", password: "***" }"#
    );

    let mut errors = Vec::new();
    for script in [
        vec![status(401)],
        vec![ok(r#"{"Login":"Failed"}"#)],
        vec![ok(r#""""#), status(401)],
        vec![ok(r#""""#), ok(r#"{"error":"nope"}"#)],
        vec![Err(HttpError {
            url: SPACETRACK_LOGIN_URL.to_owned(),
            message: "connection reset".to_owned(),
        })],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let http = FakeHttp::new(script);
        errors.push(fetch_spacetrack(&http, dir.path(), &creds, now()).unwrap_err());
    }
    let dir = tempfile::tempdir().unwrap();
    let mut log = FetchLog::default();
    log.record(SPACETRACK_QUERY_URL, now());
    log.save(dir.path()).unwrap();
    errors.push(fetch_spacetrack(&FakeHttp::new(vec![]), dir.path(), &creds, now()).unwrap_err());

    assert_eq!(errors.len(), 6);
    for err in &errors {
        assert_no_secret(&err.to_string());
        assert_no_secret(&format!("{err:?}"));
    }
}

#[test]
fn pinned_hash_mismatch_is_rejected_and_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = manifest_for("pck11.pca", b"good kernel");
    let http = FakeHttp::new(vec![ok(b"evil kernel".to_vec())]);

    let err = fetch_pinned(&http, dir.path(), &manifest).unwrap_err();

    assert!(
        matches!(err, FetchError::HashMismatch { ref name } if name == "pck11.pca"),
        "{err:?}"
    );
    assert_eq!(file_names(dir.path()), [] as [&str; 0]);
}

#[test]
fn pinned_size_mismatch_is_rejected_and_not_kept() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = manifest_for("pck11.pca", b"good kernel");
    let http = FakeHttp::new(vec![ok(b"good kernel plus".to_vec())]);

    let err = fetch_pinned(&http, dir.path(), &manifest).unwrap_err();

    assert!(matches!(err, FetchError::HashMismatch { .. }), "{err:?}");
    assert_eq!(file_names(dir.path()), [] as [&str; 0]);
}

#[test]
fn pinned_bad_download_keeps_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("pck11.pca"), b"old corrupt").unwrap();
    let manifest = manifest_for("pck11.pca", b"good kernel");
    let http = FakeHttp::new(vec![ok(b"evil kernel".to_vec())]);

    fetch_pinned(&http, dir.path(), &manifest).unwrap_err();

    assert_eq!(file_names(dir.path()), ["pck11.pca"]);
    assert_eq!(
        fs::read(dir.path().join("pck11.pca")).unwrap(),
        b"old corrupt"
    );
}

#[test]
fn pinned_valid_download_is_written_at_root() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = manifest_for("pck11.pca", b"good kernel");
    let http = FakeHttp::new(vec![ok(b"good kernel".to_vec())]);

    let fetched = fetch_pinned(&http, dir.path(), &manifest).unwrap();

    assert_eq!(fetched, ["pck11.pca"]);
    assert_eq!(
        http.requests(),
        [Request::Get("https://example.org/pck11.pca".to_owned())]
    );
    assert_eq!(file_names(dir.path()), ["pck11.pca"]);
    assert_eq!(
        fs::read(dir.path().join("pck11.pca")).unwrap(),
        b"good kernel"
    );
}

#[test]
fn pinned_present_and_valid_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("pck11.pca"), b"good kernel").unwrap();
    let manifest = manifest_for("pck11.pca", b"good kernel");
    let http = FakeHttp::new(vec![]);

    let fetched = fetch_pinned(&http, dir.path(), &manifest).unwrap();

    assert_eq!(fetched, [] as [&str; 0]);
    assert_eq!(http.requests(), []);
}

#[test]
fn pinned_non_200_is_a_status_error() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = manifest_for("pck11.pca", b"good kernel");
    let http = FakeHttp::new(vec![status(404)]);

    let err = fetch_pinned(&http, dir.path(), &manifest).unwrap_err();

    assert!(
        matches!(err, FetchError::Status { status: 404, .. }),
        "{err:?}"
    );
    assert_eq!(file_names(dir.path()), [] as [&str; 0]);
}
