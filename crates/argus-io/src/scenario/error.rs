//! Scenario errors as `miette` diagnostics located in the offending file.

use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};

use miette::{Diagnostic, LabeledSpan, NamedSource, Severity, SourceCode};

/// What went wrong in a scenario, for callers that branch on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScenarioErrorKind {
    /// The scenario file itself cannot be read.
    Read,
    /// Invalid TOML, an unknown or missing field or a value of the wrong type.
    Syntax,
    /// A `schema_version` other than 1.
    SchemaVersion,
    /// An included network file cannot be read.
    MissingInclude,
    /// A network file has a `[network]` table of its own.
    NestedInclude,
    /// Two sensors share an id.
    DuplicateSensor,
    /// `exclude` names a sensor that no included network defines.
    UnknownExclude,
    /// `exclude` names the same sensor twice.
    DuplicateExclude,
    /// A latitude outside ±90°.
    Latitude,
    /// A longitude outside −180° to 360°.
    Longitude,
    /// `sun_elevation_max_deg` on a radar.
    SunElevationOnRadar,
    /// A duration that does not parse or is not positive.
    Duration,
    /// A start time that does not parse or is out of range.
    Start,
    /// An unknown orbit-class code.
    OrbitClass,
    /// A `[population]` filter that selects nothing: `limit = 0` or an
    /// empty list.
    EmptyPopulation,
    /// The `[engine]` window is not a whole number of a sample step.
    EngineWindow,
    /// An `[engine]` sample step longer than a day.
    EngineStep,
    /// An invalid `[catalog]` table.
    Catalog,
    /// No sensor is left after includes, excludes and inline sensors.
    NoSensors,
    /// A sensor number that is `nan` or infinite.
    NonFinite,
    /// Another sensor value out of range: the elevation mask, the range,
    /// the azimuth sector or elevation band, the Sun limit, or limits that
    /// leave nothing visible.
    SensorParameter,
}

impl ScenarioErrorKind {
    fn code(self) -> &'static str {
        match self {
            Self::Read => "argus::scenario::read",
            Self::Syntax => "argus::scenario::syntax",
            Self::SchemaVersion => "argus::scenario::schema_version",
            Self::MissingInclude => "argus::scenario::missing_include",
            Self::NestedInclude => "argus::scenario::nested_include",
            Self::DuplicateSensor => "argus::scenario::duplicate_sensor",
            Self::UnknownExclude => "argus::scenario::unknown_exclude",
            Self::DuplicateExclude => "argus::scenario::duplicate_exclude",
            Self::Latitude => "argus::scenario::latitude",
            Self::Longitude => "argus::scenario::longitude",
            Self::SunElevationOnRadar => "argus::scenario::sun_elevation_on_radar",
            Self::Duration => "argus::scenario::duration",
            Self::Start => "argus::scenario::start",
            Self::OrbitClass => "argus::scenario::orbit_class",
            Self::EmptyPopulation => "argus::scenario::empty_population",
            Self::EngineWindow => "argus::scenario::engine_window",
            Self::EngineStep => "argus::scenario::engine_step",
            Self::Catalog => "argus::scenario::catalog",
            Self::NoSensors => "argus::scenario::no_sensors",
            Self::NonFinite => "argus::scenario::non_finite",
            Self::SensorParameter => "argus::scenario::sensor_parameter",
        }
    }
}

/// A file's name and text, as diagnostics show it.
#[derive(Debug, Clone)]
pub(crate) struct SourceFile {
    pub(crate) path: PathBuf,
    pub(crate) text: String,
}

impl SourceFile {
    fn named(&self) -> NamedSource<String> {
        NamedSource::new(self.path.display().to_string(), self.text.clone()).with_language("TOML")
    }
}

/// An invalid scenario or network file.
///
/// Render it with a `miette` report handler: it carries the offending file
/// as its source code and labels the offending tokens. A duplicate sensor id
/// defined in another file appears as a related diagnostic in that file.
#[derive(Debug, thiserror::Error)]
#[error("{}", .inner.message)]
pub struct ScenarioError {
    inner: Box<Inner>,
    /// Why an included or scenario file could not be read.
    #[source]
    cause: Option<std::io::Error>,
}

#[derive(Debug)]
struct Inner {
    kind: ScenarioErrorKind,
    message: String,
    source_code: Option<NamedSource<String>>,
    labels: Vec<LabeledSpan>,
    help: Option<String>,
    related: Vec<Located>,
}

impl ScenarioError {
    /// What went wrong.
    #[must_use]
    pub fn kind(&self) -> ScenarioErrorKind {
        self.inner.kind
    }

    /// An error located at `span` in `file`, labelled `label`.
    pub(crate) fn at(
        kind: ScenarioErrorKind,
        message: impl Into<String>,
        file: &SourceFile,
        span: Option<Range<usize>>,
        label: impl Into<String>,
    ) -> Self {
        let labels = span
            .map(|span| LabeledSpan::new_primary_with_span(Some(label.into()), span))
            .into_iter()
            .collect();
        Self {
            inner: Box::new(Inner {
                kind,
                message: message.into(),
                source_code: Some(file.named()),
                labels,
                help: None,
                related: Vec::new(),
            }),
            cause: None,
        }
    }

    /// The scenario file at `path` cannot be read.
    pub(crate) fn read(path: &Path, cause: std::io::Error) -> Self {
        Self {
            inner: Box::new(Inner {
                kind: ScenarioErrorKind::Read,
                message: format!("cannot read scenario file {}", path.display()),
                source_code: None,
                labels: Vec::new(),
                help: None,
                related: Vec::new(),
            }),
            cause: Some(cause),
        }
    }

    /// Adds a help line.
    pub(crate) fn with_help(mut self, help: impl Into<String>) -> Self {
        self.inner.help = Some(help.into());
        self
    }

    /// Keeps `cause` as the error source.
    pub(crate) fn with_cause(mut self, cause: std::io::Error) -> Self {
        self.cause = Some(cause);
        self
    }

    /// Adds a secondary label in the same file.
    pub(crate) fn with_label(mut self, span: Range<usize>, label: impl Into<String>) -> Self {
        self.inner
            .labels
            .push(LabeledSpan::new_with_span(Some(label.into()), span));
        self
    }

    /// Adds a related location in another file.
    pub(crate) fn with_related(
        mut self,
        message: impl Into<String>,
        file: &SourceFile,
        span: Range<usize>,
        label: impl Into<String>,
    ) -> Self {
        self.inner.related.push(Located {
            message: message.into(),
            source_code: file.named(),
            label: LabeledSpan::new_primary_with_span(Some(label.into()), span),
        });
        self
    }
}

impl Diagnostic for ScenarioError {
    fn code<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
        Some(Box::new(self.inner.kind.code()))
    }

    fn help<'a>(&'a self) -> Option<Box<dyn fmt::Display + 'a>> {
        self.inner
            .help
            .as_ref()
            .map(|help| Box::new(help) as Box<dyn fmt::Display>)
    }

    fn source_code(&self) -> Option<&dyn SourceCode> {
        self.inner
            .source_code
            .as_ref()
            .map(|source| source as &dyn SourceCode)
    }

    fn labels(&self) -> Option<Box<dyn Iterator<Item = LabeledSpan> + '_>> {
        if self.inner.labels.is_empty() {
            None
        } else {
            Some(Box::new(self.inner.labels.iter().cloned()))
        }
    }

    fn related<'a>(&'a self) -> Option<Box<dyn Iterator<Item = &'a dyn Diagnostic> + 'a>> {
        if self.inner.related.is_empty() {
            None
        } else {
            Some(Box::new(
                self.inner.related.iter().map(|r| r as &dyn Diagnostic),
            ))
        }
    }
}

/// A second location of an error, in its own file.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
struct Located {
    message: String,
    source_code: NamedSource<String>,
    label: LabeledSpan,
}

impl Diagnostic for Located {
    /// A pointer to context, not an error of its own.
    fn severity(&self) -> Option<Severity> {
        Some(Severity::Advice)
    }

    fn source_code(&self) -> Option<&dyn SourceCode> {
        Some(&self.source_code)
    }

    fn labels(&self) -> Option<Box<dyn Iterator<Item = LabeledSpan> + '_>> {
        Some(Box::new(std::iter::once(self.label.clone())))
    }
}
