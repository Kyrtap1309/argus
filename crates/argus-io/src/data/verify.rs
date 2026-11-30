//! Integrity checks of the data directory.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use super::snapshot::{SNAPSHOT_DIR, read_sidecar, sidecar_path, snapshot_files};
use super::{DataError, Manifest};

/// The read buffer size for hashing.
const BUF_LEN: usize = 8 * 1024;

/// The state of one file in the data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileStatus {
    /// Present and its SHA-256 matches.
    Ok {
        /// The path relative to the data directory.
        name: String,
    },
    /// Absent (for a snapshot: its sidecar is absent).
    Missing {
        /// The path relative to the data directory.
        name: String,
    },
    /// Present but its SHA-256 differs, or it cannot be read.
    Corrupt {
        /// The path relative to the data directory.
        name: String,
        /// The SHA-256 from the manifest or sidecar.
        expected: String,
        /// The SHA-256 of the file, or why it could not be hashed.
        actual: String,
    },
}

/// Checks every pinned file of `manifest` and every snapshot in `dir`
/// against its recorded SHA-256. Pinned files come first, in manifest order,
/// then snapshots sorted by name.
#[must_use]
pub fn verify(dir: &Path, manifest: &Manifest) -> Vec<FileStatus> {
    let mut statuses: Vec<FileStatus> = manifest
        .files
        .iter()
        .map(|f| check(&dir.join(&f.name), f.name.clone(), Ok(f.sha256.clone())))
        .collect();

    match snapshot_files(dir) {
        Ok(files) => {
            for path in files {
                let name = relative_name(&path);
                let sidecar = sidecar_path(&path);
                if !sidecar.is_file() {
                    statuses.push(FileStatus::Missing {
                        name: relative_name(&sidecar),
                    });
                    continue;
                }
                statuses.push(check(&path, name, read_sidecar(&sidecar)));
            }
        }
        Err(e) => statuses.push(FileStatus::Corrupt {
            name: SNAPSHOT_DIR.to_owned(),
            expected: "a readable directory".to_owned(),
            actual: with_causes(&e),
        }),
    }
    statuses
}

fn check(path: &Path, name: String, expected: Result<String, DataError>) -> FileStatus {
    if !path.is_file() {
        return FileStatus::Missing { name };
    }
    let expected = match expected {
        Ok(hash) => hash,
        Err(e) => {
            return FileStatus::Corrupt {
                name,
                expected: "a readable sidecar".to_owned(),
                actual: with_causes(&e),
            };
        }
    };
    match sha256_file(path) {
        Ok(actual) if actual.eq_ignore_ascii_case(&expected) => FileStatus::Ok { name },
        Ok(actual) => FileStatus::Corrupt {
            name,
            expected,
            actual,
        },
        Err(e) => FileStatus::Corrupt {
            name,
            expected,
            actual: with_causes(&e),
        },
    }
}

/// `error: cause: cause …`, the error and its whole source chain on one line.
fn with_causes(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let _ = write!(text, ": {cause}");
        source = cause.source();
    }
    text
}

/// `snapshots/<file name>` for a file in the snapshot directory.
fn relative_name(path: &Path) -> String {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    format!("{SNAPSHOT_DIR}/{file}")
}

/// The SHA-256 of a file's contents, lowercase hex, read in 8 KiB chunks.
///
/// # Errors
///
/// [`DataError::Io`] if the file cannot be opened or read.
pub fn sha256_file(path: &Path) -> Result<String, DataError> {
    let mut file = File::open(path).map_err(DataError::io(path))?;
    let mut hasher = Sha256::new();
    let mut buf = [0_u8; BUF_LEN];
    loop {
        let n = match file.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(DataError::io(path)(e)),
        };
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

/// The SHA-256 of `bytes`, lowercase hex.
pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(digest: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}
