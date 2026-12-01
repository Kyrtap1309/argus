//! Human-readable reports of a run and of a comparison of two runs.
//!
//! [`render`] and [`render_compare`] build a [`Report`]: the same content as
//! Markdown and as one self-contained HTML page (inline CSS and SVG, no
//! scripts, no external references, light and dark colour schemes).
//! [`write_report`] stores it in a run directory with `metrics.json`;
//! [`write_compare_report`] stores a comparison with `comparison.json`.
//!
//! The output is a function of its inputs only (ADR 0007): no generation
//! time, fixed number formats and `BTreeMap` order throughout.
//!
//! # Formats
//!
//! - Counts are grouped in threes with a narrow no-break space (U+202F),
//!   in both formats, so a table cell never breaks inside a number:
//!   `12 345`. Chart axes shorten large counts to `20 k` or `1.5 M`.
//! - Shares are percentages to 0.1 % (`66.7 %`); differences of shares are
//!   percentage points (`+33.3 pp`) and get no relative difference.
//! - Durations are rounded to the second and written from the largest
//!   non-zero unit down to the smallest non-zero one, units in between
//!   zero-padded: `45 s`, `2 min`, `2 min 05 s`, `1 h 00 min 05 s`, `1 d`.
//!   Histogram bins use the same form (`0 s`, `1 min`, `≥ 1 d`).
//! - Negative differences use the minus sign U+2212 (`−2 min`); zero has no
//!   sign.
//! - Times are UTC, ISO 8601 to the second: `2026-12-01T00:00:00Z`.
//! - A missing value (a class or sensor absent from one run, a relative
//!   change from 0 or of a share, a gap histogram with no gaps) is `—`.
//! - All objects (`all`) come before the orbit classes, which are in code
//!   order and named once in a short glossary.
//!
//! A comparison says whether each difference is better, worse or no change
//! in words, so it reads without colour; the HTML page also colours them.
//! A difference that rounds to zero at the shown precision is no change.
//!
//! Every string from the inputs (scenario name, sensor ids, file names) is
//! escaped for the format it lands in. [`Report::warnings`] holds plain
//! text; in `report.html` it appears HTML-escaped and in `report.md`
//! Markdown-escaped (so `celestrak_active.json` reads `celestrak\_active.json`
//! in the Markdown source and renders unchanged).

mod html;
mod markdown;
mod svg;

use std::collections::BTreeSet;
use std::path::Path;

use crate::time::utc;
use argus_core::orbit_class::OrbitClass;
use argus_core::scenario::{PopulationFilter, SensorKind};
use argus_metrics::{
    Better, ClassMetrics, CompareRow, Comparison, GapLengths, Kind, Metric, Metrics, Scope,
};

use crate::run::{
    COMPARISON_JSON, METRICS_JSON, REPORT_HTML, REPORT_MD, RunFileError, RunInfo, write_file,
};

/// A rendered report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The report as Markdown.
    pub markdown: String,
    /// The report as one self-contained HTML page.
    pub html: String,
    /// The warnings shown at the top of the report, as plain text. Empty for
    /// a single run; for a comparison, one per way the inputs differ.
    pub warnings: Vec<String>,
}

/// The placeholder for a missing value.
const NONE: &str = "—";

/// The digit-group separator: a narrow no-break space.
const GROUP: char = '\u{202F}';

/// The minus sign of negative differences.
const MINUS: char = '\u{2212}';

/// The all-objects scope as shown in tables.
const ALL: &str = "all";

/// The metrics of the comparison headline, all objects.
const HEADLINE: [Metric; 3] = [Metric::MeanWait, Metric::GapOver1h, Metric::SeenShare];

/// Renders the report of one run.
#[must_use]
pub fn render(info: &RunInfo, metrics: &Metrics) -> Report {
    let scenario = &info.scenario;
    let mut blocks = vec![Block::Facts(vec![
        ("Scenario".into(), scenario.name.clone()),
        ("Scenario sha256".into(), scenario.sha256.clone()),
        ("Period".into(), period(info)),
        ("Catalog".into(), info.catalog_file.clone()),
        ("Catalog sha256".into(), info.catalog_sha256.clone()),
        (
            "Objects".into(),
            format!(
                "{} ({} rejected)",
                count(metrics.objects),
                count(metrics.rejected)
            ),
        ),
        ("Argus version".into(), info.argus_version.clone()),
    ])];

    coverage_tables(metrics, &mut blocks);

    blocks.push(Block::Heading("Sensors".into()));
    blocks.push(Block::Table(Table {
        headers: ["Sensor", "Kind", "Passes", "Busy time", "Busy share"]
            .map(String::from)
            .to_vec(),
        rows: metrics
            .sensors
            .iter()
            .map(|(id, s)| {
                cells([
                    id.clone(),
                    sensor_kind(info, id)
                        .map_or(NONE, SensorKind::name)
                        .to_owned(),
                    count(s.passes),
                    duration(s.busy_s),
                    percent(s.busy_share),
                ])
            })
            .collect(),
        text_columns: 2,
    }));

    blocks.push(Block::Heading("Gap count by length".into()));
    blocks.push(Block::Note(GAP_CHART_NOTE.into()));
    let charts: Vec<Block> = scopes(metrics)
        .into_iter()
        .filter_map(|(name, c)| {
            let r = c.gap_lengths.as_ref()?;
            Some(Block::Histogram(Histogram {
                title: format!("Gap count by length, {name} ({} gaps)", count(r.count)),
                edges: r.histogram.iter().map(|&(e, _)| e).collect(),
                series: vec![Series {
                    name: name.to_owned(),
                    counts: r.histogram.iter().map(|&(_, n)| n).collect(),
                }],
            }))
        })
        .collect();
    if charts.is_empty() {
        blocks.push(Block::Note(
            "No object was seen twice, so there are no gaps between passes.".into(),
        ));
    }
    blocks.extend(charts);

    finish(
        &format!("Argus run report: {}", scenario.name),
        Vec::new(),
        blocks,
    )
}

/// The coverage tables of one run: the headline metrics, then the
/// secondary gap figures.
fn coverage_tables(metrics: &Metrics, blocks: &mut Vec<Block>) {
    let scopes = scopes(metrics);
    blocks.push(Block::Heading("Coverage".into()));
    blocks.push(Block::Table(Table {
        headers: [
            "Class",
            "Objects",
            "Seen",
            "< 2 passes",
            "Visible time",
            "Mean wait",
            "Max gap (median)",
            "Time in gaps > 1 h",
        ]
        .map(String::from)
        .to_vec(),
        rows: scopes.iter().map(|&(n, c)| coverage_row(n, c)).collect(),
        text_columns: 1,
    }));
    blocks.extend(glossary(metrics.by_class.keys()));
    blocks.push(Block::Note(
        "Seen: objects with at least one pass. < 2 passes: objects with fewer than two \
         passes after merging overlapping passes. Visible time: mean share of the period \
         some sensor sees an object. A gap is a stretch of the period in which no sensor \
         sees an object, the stretches before its first and after its last pass included \
         (an object never seen has one gap, the whole period). Mean wait: from a random \
         time and object, the mean time until the next pass. Max gap: each object's \
         longest gap, the median over objects. Time in gaps > 1 h: the share of all \
         object-time spent in gaps longer than an hour."
            .into(),
    ));
    blocks.push(Block::Table(Table {
        headers: [
            "Class",
            "Max gap (p95)",
            "Time in gaps > 6 h",
            "Gaps between passes",
            "Longest gap between passes",
        ]
        .map(String::from)
        .to_vec(),
        rows: scopes.iter().map(|&(n, c)| tail_row(n, c)).collect(),
        text_columns: 1,
    }));
    blocks.push(Block::Note(
        "Max gap (p95): the 95th percentile over objects of each object's longest gap. \
         Gaps between passes: the gaps from one pass to the next, the run edges excluded, \
         as counted in the charts below."
            .into(),
    ));
}

/// The caption of the gap-count charts.
const GAP_CHART_NOTE: &str = "How many gaps between consecutive passes fall in each length \
     bin, pooled over the objects. A count, not a wait: one long gap counts once, \
     however long it is.";

/// Renders the comparison of run `a` with run `b`, `comparison` being
/// [`argus_metrics::compare`] of their metrics: a headline for all objects,
/// each run's inputs, the metrics side by side with their differences, and
/// paired gap-count histograms. Warnings flag inputs that differ in ways
/// that make the comparison less like for like.
#[must_use]
pub fn render_compare(
    a: (&RunInfo, &Metrics),
    b: (&RunInfo, &Metrics),
    comparison: &Comparison,
) -> Report {
    let (info_a, ma) = a;
    let (info_b, mb) = b;
    let warnings = warnings(info_a, info_b);
    let mut blocks = headline_blocks(comparison);
    blocks.push(Block::Heading("Inputs".into()));
    blocks.push(inputs_table(a, b));
    compare_tables(comparison, &mut blocks);
    let names = [
        format!("A {}", info_a.scenario.name),
        format!("B {}", info_b.scenario.name),
    ];
    paired_histograms(ma, mb, &names, &mut blocks);

    finish(
        &format!(
            "Argus comparison: {} (A) vs {} (B)",
            info_a.scenario.name, info_b.scenario.name
        ),
        warnings,
        blocks,
    )
}

/// The headline of a comparison as plain-text lines, one per metric, for a
/// terminal: `Mean wait (all objects): A 1 h 05 min, B 58 min 10 s,
/// Δ −6 min 50 s, better`.
#[must_use]
pub fn headline(comparison: &Comparison) -> Vec<String> {
    headline_rows(comparison)
        .map(|row| {
            let [label, a, b, delta, change] = headline_cells(row).map(|c| c.text);
            format!("{label} (all objects): A {a}, B {b}, Δ {delta}, {change}")
        })
        .collect()
}

/// The headline rows that the comparison has.
fn headline_rows(comparison: &Comparison) -> impl Iterator<Item = &CompareRow> {
    HEADLINE
        .into_iter()
        .filter_map(|m| comparison.row(&Scope::All, m))
}

/// One headline row: label, A, B, difference and verdict.
fn headline_cells(row: &CompareRow) -> [Cell; 5] {
    let [label, a, b, delta, _, change] = compare_cells(label(row.metric), row);
    [label, a, b, delta, change]
}

/// The headline section of a comparison.
fn headline_blocks(comparison: &Comparison) -> Vec<Block> {
    vec![
        Block::Heading("Headline".into()),
        Block::Table(Table {
            headers: ["All objects", "A", "B", "Δ (B − A)", "Change"]
                .map(String::from)
                .to_vec(),
            rows: headline_rows(comparison)
                .map(|r| Vec::from(headline_cells(r)))
                .collect(),
            text_columns: 1,
        }),
        Block::Note(
            "Lower is better for the mean wait and the time in gaps over 1 h, higher for \
             the seen share. A difference that rounds to zero is no change."
                .into(),
        ),
    ]
}

/// The inputs of two runs side by side.
fn inputs_table(a: (&RunInfo, &Metrics), b: (&RunInfo, &Metrics)) -> Block {
    let ((info_a, ma), (info_b, mb)) = (a, b);
    let fact = |label: &str, f: &dyn Fn(&RunInfo, &Metrics) -> String| {
        cells([label.to_owned(), f(info_a, ma), f(info_b, mb)])
    };
    Block::Table(Table {
        headers: ["Input", "A", "B"].map(String::from).to_vec(),
        rows: vec![
            fact("Scenario", &|i, _| i.scenario.name.clone()),
            fact("Scenario sha256", &|i, _| i.scenario.sha256.clone()),
            fact("Start", &|i, _| utc(i.scenario.start)),
            fact("Duration", &|i, _| duration(i.scenario.duration.0)),
            fact("Catalog", &|i, _| i.catalog_file.clone()),
            fact("Catalog sha256", &|i, _| i.catalog_sha256.clone()),
            fact("Objects", &|_, m| {
                format!("{} ({} rejected)", count(m.objects), count(m.rejected))
            }),
            fact("Sensors", &|_, m| count(m.sensors.len())),
            fact("Argus version", &|i, _| i.argus_version.clone()),
        ],
        text_columns: 3,
    })
}

/// The coverage and sensor tables of a comparison:
/// A | B | Δ | Δ % | change.
fn compare_tables(comparison: &Comparison, blocks: &mut Vec<Block>) {
    let mut sensor_rows = Vec::new();
    let mut class_tables: Vec<(&Scope, Vec<Vec<Cell>>)> = Vec::new();
    for row in &comparison.rows {
        match &row.scope {
            Scope::Sensor(id) => sensor_rows.push(Vec::from(compare_cells(id, row))),
            scope @ (Scope::All | Scope::Class(_)) => {
                let cells = Vec::from(compare_cells(label(row.metric), row));
                match class_tables.last_mut() {
                    Some((s, rows)) if *s == scope => rows.push(cells),
                    _ => class_tables.push((scope, vec![cells])),
                }
            }
        }
    }
    let compare_headers = |first: &str| {
        [first, "A", "B", "Δ (B − A)", "Δ %", "Change"]
            .map(String::from)
            .to_vec()
    };
    blocks.push(Block::Heading("Coverage".into()));
    let mut codes = Vec::new();
    for (scope, rows) in class_tables {
        let name = match scope {
            Scope::Class(code) => {
                codes.push(code);
                code.as_str()
            }
            Scope::All | Scope::Sensor(_) => ALL,
        };
        blocks.push(Block::Subheading(name.to_owned()));
        blocks.push(Block::Table(Table {
            headers: compare_headers("Metric"),
            rows,
            text_columns: 1,
        }));
    }
    blocks.extend(glossary(codes));
    blocks.push(Block::Note(
        "Δ is B − A; for shares it is in percentage points (pp) and has no Δ %. Δ % is \
         relative to A. A class or sensor missing from a run shows —. Gaps include the \
         stretches before an object's first and after its last pass. Lower is better for \
         < 2 passes, the mean wait, the max gap and the time in long gaps; higher for \
         seen and visible time."
            .into(),
    ));
    blocks.push(Block::Heading("Sensor passes".into()));
    blocks.push(Block::Table(Table {
        headers: compare_headers("Sensor"),
        rows: sensor_rows,
        text_columns: 1,
    }));
}

/// Paired gap-count histograms for `all` and every class with gaps between
/// passes in either run. `names` labels the two series.
fn paired_histograms(ma: &Metrics, mb: &Metrics, names: &[String; 2], blocks: &mut Vec<Block>) {
    blocks.push(Block::Heading("Gap count by length".into()));
    blocks.push(Block::Note(GAP_CHART_NOTE.into()));
    let classes: BTreeSet<&str> = ma
        .by_class
        .keys()
        .chain(mb.by_class.keys())
        .map(String::as_str)
        .collect();
    let mut any = false;
    for name in std::iter::once(ALL).chain(classes) {
        let ra = scope(ma, name).and_then(|c| c.gap_lengths.as_ref());
        let rb = scope(mb, name).and_then(|c| c.gap_lengths.as_ref());
        let Some(edges) = ra.or(rb).map(|r| r.histogram.iter().map(|&(e, _)| e)) else {
            continue;
        };
        let edges: Vec<f64> = edges.collect();
        let counts = |r: Option<&GapLengths>| match r {
            Some(r) => r.histogram.iter().map(|&(_, n)| n).collect(),
            None => vec![0; edges.len()],
        };
        let gaps = |r: Option<&GapLengths>| count(r.map_or(0, |r| r.count));
        let [na, nb] = names;
        blocks.push(Block::Histogram(Histogram {
            title: format!(
                "Gap count by length, {name} ({na}: {} gaps, {nb}: {} gaps)",
                gaps(ra),
                gaps(rb)
            ),
            series: vec![
                Series {
                    name: na.clone(),
                    counts: counts(ra),
                },
                Series {
                    name: nb.clone(),
                    counts: counts(rb),
                },
            ],
            edges,
        }));
        any = true;
    }
    if !any {
        blocks.push(Block::Note(
            "Neither run saw an object twice, so there are no gaps between passes.".into(),
        ));
    }
}

/// Writes `metrics.json`, `report.md` and `report.html` into `dir`, creating
/// it if needed. Each file is replaced atomically. `metrics.json` is
/// `metrics` as pretty-printed JSON with a trailing newline.
///
/// # Errors
///
/// [`RunFileError`] if `dir` cannot be created or a file cannot be written.
pub fn write_report(dir: &Path, metrics: &Metrics, report: &Report) -> Result<(), RunFileError> {
    write_with_json(dir, METRICS_JSON, metrics, report)
}

/// Writes `comparison.json`, `report.md` and `report.html` into `dir`,
/// creating it if needed: the output of comparing two runs. Each file is
/// replaced atomically; other files in `dir` are left alone.
/// `comparison.json` is `comparison` as pretty-printed JSON with a trailing
/// newline.
///
/// # Errors
///
/// [`RunFileError`] if `dir` cannot be created or a file cannot be written.
pub fn write_compare_report(
    dir: &Path,
    comparison: &Comparison,
    report: &Report,
) -> Result<(), RunFileError> {
    write_with_json(dir, COMPARISON_JSON, comparison, report)
}

/// Writes `value` as pretty JSON to `dir/json_name`, then the report's
/// Markdown and HTML.
fn write_with_json(
    dir: &Path,
    json_name: &str,
    value: &impl serde::Serialize,
    report: &Report,
) -> Result<(), RunFileError> {
    std::fs::create_dir_all(dir).map_err(|source| RunFileError::CreateDir {
        path: dir.to_path_buf(),
        source,
    })?;
    let path = dir.join(json_name);
    write_file(&path, crate::run::json::pretty(&path, value)?)?;
    write_file(&dir.join(REPORT_MD), &report.markdown)?;
    write_file(&dir.join(REPORT_HTML), &report.html)
}

/// A report's content, before it is rendered to a format. Every string is
/// raw text; the renderers escape it.
struct Doc {
    /// The page title and top heading.
    title: String,
    /// The warnings, shown first.
    warnings: Vec<String>,
    /// The content.
    blocks: Vec<Block>,
}

/// One piece of a report.
enum Block {
    /// A section heading.
    Heading(String),
    /// A heading within a section.
    Subheading(String),
    /// Labelled values.
    Facts(Vec<(String, String)>),
    /// A table.
    Table(Table),
    /// A histogram of gap counts by length.
    Histogram(Histogram),
    /// A short explanatory paragraph.
    Note(String),
}

/// A table whose first column labels the rows.
struct Table {
    /// The column headers.
    headers: Vec<String>,
    /// The rows, each as long as `headers`.
    rows: Vec<Vec<Cell>>,
    /// The number of leading text columns (left-aligned); the first labels
    /// the row and the rest hold numbers (right-aligned).
    text_columns: usize,
}

/// One table cell.
struct Cell {
    /// The text, which says everything; `verdict` only adds colour.
    text: String,
    /// Set on the verdict of a comparison row.
    verdict: Option<Verdict>,
}

impl From<String> for Cell {
    fn from(text: String) -> Self {
        Self {
            text,
            verdict: None,
        }
    }
}

/// Plain cells from strings.
fn cells<const N: usize>(texts: [String; N]) -> Vec<Cell> {
    texts.into_iter().map(Cell::from).collect()
}

/// Whether a difference is an improvement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Better,
    Worse,
    NoChange,
}

impl Verdict {
    /// The verdict in words.
    fn word(self) -> &'static str {
        match self {
            Verdict::Better => "better",
            Verdict::Worse => "worse",
            Verdict::NoChange => "no change",
        }
    }
}

/// A histogram over the fixed gap-length bins, with one or two series.
struct Histogram {
    /// What the chart shows.
    title: String,
    /// The lower bin edges, in seconds; the last bin is open-ended.
    edges: Vec<f64>,
    /// The series, each with one count per bin.
    series: Vec<Series>,
}

/// One series of a histogram.
struct Series {
    /// The series name (a class code, or a run such as `A baseline`).
    name: String,
    /// One count per bin.
    counts: Vec<usize>,
}

impl Histogram {
    /// The bin labels: the lower edges as durations, the last one
    /// open-ended (`0 s`, `1 min`, …, `8 h`, `≥ 1 d`).
    fn labels(&self) -> Vec<String> {
        let last = self.edges.len().saturating_sub(1);
        self.edges
            .iter()
            .enumerate()
            .map(|(i, &e)| {
                let label = duration(e);
                if i == last {
                    format!("≥ {label}")
                } else {
                    label
                }
            })
            .collect()
    }

    /// The bins as a table: one row per bin, one column per series.
    fn table(&self) -> Table {
        let labels = self.labels();
        let mut headers = vec!["Gap at least".to_owned()];
        headers.extend(self.series.iter().map(|s| s.name.clone()));
        let rows = labels
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let mut row = vec![Cell::from(label)];
                row.extend(
                    self.series
                        .iter()
                        .map(|s| Cell::from(count(s.counts.get(i).copied().unwrap_or(0)))),
                );
                row
            })
            .collect();
        Table {
            headers,
            rows,
            text_columns: 1,
        }
    }
}

/// Builds the report from its content.
fn finish(title: &str, warnings: Vec<String>, blocks: Vec<Block>) -> Report {
    let doc = Doc {
        title: title.to_owned(),
        warnings,
        blocks,
    };
    Report {
        markdown: markdown::render(&doc),
        html: html::render(&doc),
        warnings: doc.warnings,
    }
}

/// The ways two runs' inputs differ that matter to a comparison.
fn warnings(a: &RunInfo, b: &RunInfo) -> Vec<String> {
    let mut out = Vec::new();
    if a.catalog_sha256 != b.catalog_sha256 {
        out.push(format!(
            "The catalogs differ: A used {} (sha256 {}), B used {} (sha256 {}).",
            a.catalog_file, a.catalog_sha256, b.catalog_file, b.catalog_sha256
        ));
    }
    let (sa, sb) = (&a.scenario, &b.scenario);
    if sa.start != sb.start {
        out.push(format!(
            "The start times differ: A starts {}, B starts {}.",
            utc(sa.start),
            utc(sb.start)
        ));
    }
    if sa.duration != sb.duration {
        out.push(format!(
            "The durations differ: A runs {}, B runs {}.",
            duration(sa.duration.0),
            duration(sb.duration.0)
        ));
    }
    let (ea, eb) = (&sa.engine, &sb.engine);
    let mut engine = Vec::new();
    for (name, x, y) in [
        ("window", ea.window.0, eb.window.0),
        ("LEO step", ea.step_leo.0, eb.step_leo.0),
        ("MEO step", ea.step_meo.0, eb.step_meo.0),
        ("GEO step", ea.step_geo.0, eb.step_geo.0),
    ] {
        if x.to_bits() != y.to_bits() {
            engine.push(format!("{name} {} vs {}", duration(x), duration(y)));
        }
    }
    if ea.peak_search != eb.peak_search {
        let on = |b: bool| if b { "on" } else { "off" };
        engine.push(format!(
            "peak search {} vs {}",
            on(ea.peak_search),
            on(eb.peak_search)
        ));
    }
    if !engine.is_empty() {
        out.push(format!(
            "The engine settings differ ({}), so passes may differ for that reason alone.",
            engine.join(", ")
        ));
    }
    if sa.truth != sb.truth {
        out.push(format!(
            "The truth models differ: A propagates with {}, B with {}.",
            sa.truth.name(),
            sb.truth.name()
        ));
    }
    if sa.population != sb.population {
        out.push(format!(
            "The population filters differ: A simulates {}, B simulates {}.",
            population(&sa.population),
            population(&sb.population)
        ));
    }
    if a.data_files != b.data_files {
        let list = |files: &[(String, String)]| {
            if files.is_empty() {
                "none".to_owned()
            } else {
                files
                    .iter()
                    .map(|(name, sha)| format!("{name} (sha256 {sha})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        };
        out.push(format!(
            "The data files differ: A used {}; B used {}.",
            list(&a.data_files),
            list(&b.data_files)
        ));
    }
    if a.argus_version != b.argus_version {
        out.push(format!(
            "The Argus versions differ: A was made by {}, B by {}.",
            a.argus_version, b.argus_version
        ));
    }
    out
}

/// A population filter in words.
fn population(filter: &PopulationFilter) -> String {
    let mut parts = Vec::new();
    if let Some(classes) = &filter.classes {
        let codes: Vec<&str> = classes.iter().map(|c| c.code()).collect();
        parts.push(format!("classes {}", codes.join(", ")));
    }
    if let Some(norad) = &filter.norad {
        let ids: Vec<String> = norad.iter().map(|n| n.0.to_string()).collect();
        parts.push(format!("NORAD ids {}", ids.join(", ")));
    }
    if let Some(limit) = filter.limit {
        parts.push(format!("at most {} objects", count(limit)));
    }
    if parts.is_empty() {
        "every object".to_owned()
    } else {
        parts.join("; ")
    }
}

/// The row label of a compared metric.
fn label(metric: Metric) -> &'static str {
    match metric {
        Metric::SeenShare => "Seen",
        Metric::FewerThanTwoShare => "< 2 passes",
        Metric::VisibleTimeShare => "Visible time",
        Metric::MeanWait => "Mean wait",
        Metric::MaxGapMedian => "Max gap (median)",
        Metric::MaxGapP95 => "Max gap (p95)",
        Metric::GapOver1h => "Time in gaps > 1 h",
        Metric::GapOver6h => "Time in gaps > 6 h",
        Metric::Passes => "Passes",
    }
}

/// Whether the difference of `row` is better, worse or no change, judged
/// at the precision it is shown with; `None` without a difference or for a
/// metric that is neither better nor worse when it grows.
fn verdict(row: &CompareRow) -> Option<Verdict> {
    let better = row.metric.better()?;
    let delta = row.delta?;
    let shown = match row.metric.kind() {
        Kind::Share => tidy(100.0 * delta),
        Kind::Duration | Kind::Count => delta.round(),
    };
    Some(if shown == 0.0 || !shown.is_finite() {
        Verdict::NoChange
    } else if (shown < 0.0) == (better == Better::Lower) {
        Verdict::Better
    } else {
        Verdict::Worse
    })
}

/// One table row of a comparison: label, A, B, Δ, Δ % and the verdict. A
/// value a run does not have, and a difference that needs both, shows `—`.
fn compare_cells(label: &str, row: &CompareRow) -> [Cell; 6] {
    let kind = row.metric.kind();
    let value = |x: f64| match kind {
        Kind::Share => percent(x),
        Kind::Duration => duration(x),
        Kind::Count => number(x),
    };
    let delta = |x: f64| match kind {
        Kind::Share => signed(100.0 * x, " pp"),
        Kind::Duration => signed_duration(x),
        Kind::Count => signed_number(x),
    };
    let or_none = |x: Option<String>| Cell::from(x.unwrap_or_else(|| NONE.to_owned()));
    let verdict = verdict(row);
    [
        Cell::from(label.to_owned()),
        or_none(row.a.map(value)),
        or_none(row.b.map(value)),
        or_none(row.delta.map(delta)),
        or_none(row.delta_pct.map(|p| signed(p, " %"))),
        Cell {
            text: verdict.map_or(NONE, Verdict::word).to_owned(),
            verdict,
        },
    ]
}

/// One row of the main coverage table.
fn coverage_row(name: &str, c: &ClassMetrics) -> Vec<Cell> {
    cells([
        name.to_owned(),
        count(c.objects),
        percent(c.seen_share),
        percent(c.fewer_than_two_share),
        percent(c.visible_time_share),
        duration(c.mean_wait_s),
        duration(c.max_gap_median_s),
        percent(c.gap_over_1h_share),
    ])
}

/// One row of the secondary gap table.
fn tail_row(name: &str, c: &ClassMetrics) -> Vec<Cell> {
    let lengths = c.gap_lengths.as_ref();
    cells([
        name.to_owned(),
        duration(c.max_gap_p95_s),
        percent(c.gap_over_6h_share),
        count(lengths.map_or(0, |l| l.count)),
        lengths.map_or_else(|| NONE.to_owned(), |l| duration(l.max_s)),
    ])
}

/// The glossary line for the class codes shown, in their order; `None`
/// if there are none.
fn glossary<'a>(codes: impl IntoIterator<Item = &'a String>) -> Option<Block> {
    let names: Vec<String> = codes
        .into_iter()
        .filter_map(|code| {
            let class: OrbitClass = code.parse().ok()?;
            Some(format!("{code} {}", class.name()))
        })
        .collect();
    (!names.is_empty()).then(|| {
        Block::Note(format!(
            "Orbit classes (ESA): {}; {ALL} is every object.",
            names.join(", ")
        ))
    })
}

/// `all`, then the classes of a run by code.
fn scopes(m: &Metrics) -> Vec<(&str, &ClassMetrics)> {
    std::iter::once((ALL, &m.all))
        .chain(m.by_class.iter().map(|(k, c)| (k.as_str(), c)))
        .collect()
}

/// The metrics of a class code or `all`.
fn scope<'m>(m: &'m Metrics, name: &str) -> Option<&'m ClassMetrics> {
    if name == ALL {
        Some(&m.all)
    } else {
        m.by_class.get(name)
    }
}

/// The kind of the sensor `id` from the scenario.
fn sensor_kind(info: &RunInfo, id: &str) -> Option<SensorKind> {
    info.scenario
        .sensors
        .iter()
        .find(|s| s.id.0 == id)
        .map(|s| s.kind)
}

/// The run period: start and end in UTC and the duration.
fn period(info: &RunInfo) -> String {
    let s = &info.scenario;
    format!(
        "{} to {} ({})",
        utc(s.start),
        utc(s.start + s.duration.0),
        duration(s.duration.0)
    )
}

/// A count with its digits grouped in threes.
fn count(n: usize) -> String {
    let digits = n.to_string();
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3 * GROUP.len_utf8());
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(GROUP);
        }
        out.push(c);
    }
    out
}

/// A share as a percentage to 0.1 %.
fn percent(share: f64) -> String {
    if share.is_finite() {
        format!("{:.1} %", tidy(100.0 * share))
    } else {
        NONE.to_owned()
    }
}

/// `text` with the sign of `x`: `+` or `−`, none for zero.
fn with_sign(x: f64, text: String) -> String {
    if x > 0.0 {
        format!("+{text}")
    } else if x < 0.0 {
        format!("{MINUS}{text}")
    } else {
        text
    }
}

/// A number with a sign and a unit, to 0.1; zero has no sign.
fn signed(x: f64, unit: &str) -> String {
    if !x.is_finite() {
        return NONE.to_owned();
    }
    let x = tidy(x);
    with_sign(x, format!("{:.1}{unit}", x.abs()))
}

/// `x` rounded to 0.1, with a negative zero made positive.
fn tidy(x: f64) -> f64 {
    let r = (x * 10.0).round() / 10.0;
    if r == 0.0 { 0.0 } else { r }
}

/// A non-negative count held as a float: grouped when it is a whole
/// number, else to 0.1.
fn number(x: f64) -> String {
    if !x.is_finite() || x < 0.0 {
        NONE.to_owned()
    } else if x.fract() == 0.0 && x < 1e15 {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a whole number in [0, 1e15)"
        )]
        count(x as usize)
    } else {
        format!("{:.1}", tidy(x))
    }
}

/// A signed count; zero has no sign.
fn signed_number(x: f64) -> String {
    if x.is_finite() {
        with_sign(x, number(x.abs()))
    } else {
        NONE.to_owned()
    }
}

/// A signed duration; one that rounds to `0 s` has no sign.
fn signed_duration(s: f64) -> String {
    let text = duration(s.abs());
    if text == "0 s" || text == NONE {
        text
    } else {
        with_sign(s, text)
    }
}

/// A duration in seconds, rounded to the second, in the module's format.
fn duration(s: f64) -> String {
    // Durations of runs and gaps are far below 2^53 s; anything else is not
    // a real duration.
    if !s.is_finite() || !(0.0..9.0e15).contains(&s) {
        return NONE.to_owned();
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked finite, non-negative and below 2^53 above"
    )]
    let total = s.round() as u64;
    let parts = [
        (total / 86_400, "d"),
        (total / 3_600 % 24, "h"),
        (total / 60 % 60, "min"),
        (total % 60, "s"),
    ];
    let Some(first) = parts.iter().position(|&(n, _)| n > 0) else {
        return "0 s".to_owned();
    };
    let last = parts.iter().rposition(|&(n, _)| n > 0).unwrap_or(first);
    parts[first..=last]
        .iter()
        .enumerate()
        .map(|(i, &(n, unit))| {
            if i == 0 {
                format!("{n} {unit}")
            } else {
                format!("{n:02} {unit}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration(0.0), "0 s");
        assert_eq!(duration(0.4), "0 s");
        assert_eq!(duration(45.0), "45 s");
        assert_eq!(duration(120.0), "2 min");
        assert_eq!(duration(125.0), "2 min 05 s");
        assert_eq!(duration(3_605.0), "1 h 00 min 05 s");
        assert_eq!(duration(3_725.0), "1 h 02 min 05 s");
        assert_eq!(duration(7_200.0), "2 h");
        assert_eq!(duration(86_400.0), "1 d");
        assert_eq!(duration(86_700.0), "1 d 00 h 05 min");
        assert_eq!(duration(f64::NAN), NONE);
        assert_eq!(duration(-1.0), NONE);
        assert_eq!(signed_duration(-125.0), "\u{2212}2 min 05 s");
        assert_eq!(signed_duration(0.2), "0 s");
        assert_eq!(signed_duration(-0.2), "0 s");
        assert_eq!(signed_duration(60.0), "+1 min");
    }

    #[test]
    fn shares_and_signs() {
        assert_eq!(percent(2.0 / 3.0), "66.7 %");
        assert_eq!(percent(0.0), "0.0 %");
        assert_eq!(percent(f64::NAN), NONE);
        assert_eq!(signed(-0.01, " pp"), "0.0 pp");
        assert_eq!(signed(12.345, " %"), "+12.3 %");
        assert_eq!(signed(-50.0, " %"), "\u{2212}50.0 %");
        assert_eq!(signed_number(3.0), "+3");
        assert_eq!(signed_number(-2.0), "\u{2212}2");
        assert_eq!(signed_number(-1_234.0), "\u{2212}1\u{202F}234");
        assert_eq!(signed_number(0.0), "0");
    }

    #[test]
    fn counts_are_grouped() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_000), "1\u{202F}000");
        assert_eq!(count(1_234_567), "1\u{202F}234\u{202F}567");
        assert_eq!(number(12_345.0), "12\u{202F}345");
    }

    #[test]
    fn bin_labels() {
        let edges = [
            0.0, 60.0, 300.0, 900.0, 1_800.0, 3_600.0, 7_200.0, 14_400.0, 28_800.0, 86_400.0,
        ];
        let h = Histogram {
            title: String::new(),
            edges: edges.to_vec(),
            series: Vec::new(),
        };
        assert_eq!(
            h.labels(),
            [
                "0 s", "1 min", "5 min", "15 min", "30 min", "1 h", "2 h", "4 h", "8 h", "≥ 1 d"
            ]
        );
    }
}
