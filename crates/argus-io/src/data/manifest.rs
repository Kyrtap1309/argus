//! The pinned data manifest.

use serde::Deserialize;

use super::DataError;

/// The manifest shipped with Argus.
const BUNDLED: &str = include_str!("../../data-manifest.toml");

/// The set of pinned data files: exact URL, size and SHA-256 for each.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The pinned files, in manifest order.
    pub files: Vec<PinnedFile>,
}

/// One pinned data file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedFile {
    /// The file name inside the data directory.
    pub name: String,
    /// Where the file is downloaded from.
    pub url: String,
    /// The expected SHA-256, lowercase hex.
    pub sha256: String,
    /// The expected size in bytes.
    pub size: u64,
}

impl Manifest {
    /// The manifest bundled into the binary (`data-manifest.toml`).
    ///
    /// # Panics
    ///
    /// Never in a tested build: the bundled text is a compile-time constant
    /// parsed by the `bundled_manifest_lists_pinned_files` test.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "the bundled manifest is a compile-time constant covered by tests"
    )]
    pub fn bundled() -> Self {
        Self::parse(BUNDLED).expect("bundled data-manifest.toml is valid")
    }

    /// Parses a manifest from TOML text.
    ///
    /// # Errors
    ///
    /// [`DataError::Manifest`] if the text is not valid TOML or lacks a field.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        Ok(toml::from_str(text)?)
    }

    /// The pinned file with this name, if listed.
    #[must_use]
    pub fn file(&self, name: &str) -> Option<&PinnedFile> {
        self.files.iter().find(|f| f.name == name)
    }
}
