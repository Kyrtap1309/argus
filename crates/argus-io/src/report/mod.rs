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
//! - Shares are percentages to 0.1 % (`66.7 %`); differences of shares are
//!   percentage points (`+33.3 pp`).
//! - Durations are rounded to the second and written from the largest
//!   non-zero unit down to seconds, lower units zero-padded: `45 s`,
//!   `2 min 05 s`, `1 h 02 min 05 s`, `1 d 00 h 00 min 00 s`.
//! - Times are UTC, ISO 8601 to the second: `2026-12-01T00:00:00Z`.
//! - A missing value (a class or sensor absent from one run, a relative
//!   change from 0, a gap histogram with no gaps) is `—`.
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
use std::fmt::Write as _;
use std::path::Path;

use argus_core::Epoch;
use argus_core::scenario::{PopulationFilter, TruthModel};
use argus_metrics::{ClassMetrics, CompareRow, Comparison, GapLengths, Metrics, compare};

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
            format!("{} ({} rejected)", metrics.objects, metrics.rejected),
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
                vec![
                    id.clone(),
                    sensor_kind(info, id),
                    s.passes.to_string(),
                    duration(s.busy_s),
                    percent(s.busy_share),
                ]
            })
            .collect(),
        text_columns: 2,
    }));

    blocks.push(Block::Heading("Gap count by length".into()));
    blocks.push(Block::Note(GAP_CHART_NOTE.into()));
    let scopes = scopes(metrics);
    let charts: Vec<Block> = scopes
        .iter()
        .filter_map(|(name, c)| {
            let r = c.gap_lengths.as_ref()?;
            Some(Block::Histogram(Histogram {
                title: format!("Gap count by length, {name} ({} gaps)", r.count),
                edges: r.histogram.iter().map(|&(e, _)| e).collect(),
                series: vec![Series {
                    name: name.clone(),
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
    blocks.push(Block::Heading("Coverage".into()));
    let mut rows: Vec<Vec<String>> = metrics
        .by_class
        .iter()
        .map(|(class, c)| coverage_row(class, c))
        .collect();
    rows.push(coverage_row("all", &metrics.all));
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
        rows,
        text_columns: 1,
    }));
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
    let mut tail_rows: Vec<Vec<String>> = metrics
        .by_class
        .iter()
        .map(|(class, c)| tail_row(class, c))
        .collect();
    tail_rows.push(tail_row("all", &metrics.all));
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
        rows: tail_rows,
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

/// Renders the comparison of run `a` with run `b`: each run's inputs, the
/// metrics side by side with their differences, and paired gap-count
/// histograms. Warnings flag inputs that differ in ways that make the
/// comparison less like for like.
#[must_use]
pub fn render_compare(a: (&RunInfo, &Metrics), b: (&RunInfo, &Metrics)) -> Report {
    let (info_a, ma) = a;
    let (info_b, mb) = b;
    let warnings = warnings(info_a, info_b);
    let mut blocks = vec![Block::Heading("Inputs".into()), inputs_table(a, b)];
    compare_tables(ma, mb, &mut blocks);
    paired_histograms(ma, mb, &mut blocks);

    finish(
        &format!(
            "Argus comparison: {} (A) vs {} (B)",
            info_a.scenario.name, info_b.scenario.name
        ),
        warnings,
        blocks,
    )
}

/// The inputs of two runs side by side.
fn inputs_table(a: (&RunInfo, &Metrics), b: (&RunInfo, &Metrics)) -> Block {
    let ((info_a, ma), (info_b, mb)) = (a, b);
    let fact = |label: &str, f: &dyn Fn(&RunInfo, &Metrics) -> String| {
        vec![label.to_owned(), f(info_a, ma), f(info_b, mb)]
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
                format!("{} ({} rejected)", m.objects, m.rejected)
            }),
            fact("Sensors", &|_, m| m.sensors.len().to_string()),
            fact("Argus version", &|i, _| i.argus_version.clone()),
        ],
        text_columns: 3,
    })
}

/// The coverage and sensor tables of a comparison, A | B | Δ | Δ %.
fn compare_tables(ma: &Metrics, mb: &Metrics, blocks: &mut Vec<Block>) {
    let comparison = compare(ma, mb);
    let mut sensor_rows = Vec::new();
    let mut current: Option<(String, Vec<Vec<String>>)> = None;
    let mut class_tables = Vec::new();
    for row in &comparison.rows {
        if let Some(id) = row
            .metric
            .strip_prefix("sensor.")
            .and_then(|r| r.strip_suffix(".passes"))
        {
            sensor_rows.push(compare_row(id, Kind::Count, row));
            continue;
        }
        let Some((scope, name)) = row.metric.split_once('.') else {
            continue;
        };
        if current.as_ref().is_none_or(|(s, _)| s != scope) {
            class_tables.extend(current.take());
            current = Some((scope.to_owned(), Vec::new()));
        }
        let (label, kind) = match name {
            "seen_share" => ("Seen", Kind::Share),
            "fewer_than_two_share" => ("< 2 passes", Kind::Share),
            "visible_time_share" => ("Visible time", Kind::Share),
            "mean_wait_s" => ("Mean wait", Kind::Duration),
            "max_gap_median_s" => ("Max gap (median)", Kind::Duration),
            "max_gap_p95_s" => ("Max gap (p95)", Kind::Duration),
            "gap_over_1h_share" => ("Time in gaps > 1 h", Kind::Share),
            "gap_over_6h_share" => ("Time in gaps > 6 h", Kind::Share),
            _ => (name, Kind::Plain),
        };
        if let Some((_, rows)) = current.as_mut() {
            rows.push(compare_row(label, kind, row));
        }
    }
    class_tables.extend(current);
    let compare_headers = |first: &str| {
        vec![
            first.to_owned(),
            "A".to_owned(),
            "B".to_owned(),
            "Δ".to_owned(),
            "Δ %".to_owned(),
        ]
    };
    blocks.push(Block::Heading("Coverage".into()));
    for (scope, rows) in class_tables {
        blocks.push(Block::Subheading(scope));
        blocks.push(Block::Table(Table {
            headers: compare_headers("Metric"),
            rows,
            text_columns: 1,
        }));
    }
    blocks.push(Block::Note(
        "Δ is B − A; for shares it is in percentage points (pp). Δ % is relative to A. \
         A class or sensor missing from a run shows —. Gaps include the stretches before \
         an object's first and after its last pass; lower is better for the mean wait, \
         the max gap and the time in long gaps."
            .into(),
    ));
    blocks.push(Block::Heading("Sensor passes".into()));
    blocks.push(Block::Table(Table {
        headers: compare_headers("Sensor"),
        rows: sensor_rows,
        text_columns: 1,
    }));
}

/// Paired gap-count histograms for every class (and `all`) with gaps
/// between passes in either run.
fn paired_histograms(ma: &Metrics, mb: &Metrics, blocks: &mut Vec<Block>) {
    blocks.push(Block::Heading("Gap count by length".into()));
    blocks.push(Block::Note(GAP_CHART_NOTE.into()));
    let names: BTreeSet<String> = scopes(ma)
        .into_iter()
        .chain(scopes(mb))
        .filter(|(_, c)| c.gap_lengths.is_some())
        .map(|(n, _)| n)
        .collect();
    // `all` first, as in the comparison tables.
    let ordered = names
        .iter()
        .filter(|n| *n == "all")
        .chain(names.iter().filter(|n| *n != "all"));
    let mut any = false;
    for name in ordered {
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
        let gaps = |r: Option<&GapLengths>| r.map_or(0, |r| r.count);
        blocks.push(Block::Histogram(Histogram {
            title: format!(
                "Gap count by length, {name} (A {} gaps, B {} gaps)",
                gaps(ra),
                gaps(rb)
            ),
            series: vec![
                Series {
                    name: "A".into(),
                    counts: counts(ra),
                },
                Series {
                    name: "B".into(),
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
    let mut json = serde_json::to_string_pretty(value).map_err(|source| RunFileError::Json {
        path: path.clone(),
        source,
    })?;
    json.push('\n');
    write_file(&path, json)?;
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
    rows: Vec<Vec<String>>,
    /// The number of leading text columns (left-aligned); the first labels
    /// the row and the rest hold numbers (right-aligned).
    text_columns: usize,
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
    /// The series name (a class code, or `A` / `B`).
    name: String,
    /// One count per bin.
    counts: Vec<usize>,
}

impl Histogram {
    /// The bin labels: the lower edges, compact, the last one open-ended
    /// (`0`, `1m`, `5m`, …, `8h`, `≥1d`).
    fn labels(&self) -> Vec<String> {
        let last = self.edges.len().saturating_sub(1);
        self.edges
            .iter()
            .enumerate()
            .map(|(i, &e)| {
                let label = edge_label(e);
                if i == last {
                    format!("≥{label}")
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
                let mut row = vec![label];
                row.extend(
                    self.series
                        .iter()
                        .map(|s| s.counts.get(i).copied().unwrap_or(0).to_string()),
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
            truth(sa.truth),
            truth(sb.truth)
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

/// The name of a truth model, as written in a scenario.
fn truth(model: TruthModel) -> &'static str {
    match model {
        TruthModel::Numerical => "numerical",
        TruthModel::Sgp4 => "sgp4",
    }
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
        parts.push(format!("at most {limit} objects"));
    }
    if parts.is_empty() {
        "every object".to_owned()
    } else {
        parts.join("; ")
    }
}

/// What a compared value measures, for formatting.
#[derive(Clone, Copy)]
enum Kind {
    /// A share in `[0, 1]`.
    Share,
    /// A duration in seconds.
    Duration,
    /// A count.
    Count,
    /// Anything else.
    Plain,
}

/// One table row of a comparison. A value a run does not have, and a
/// difference that needs both, shows `—`.
fn compare_row(label: &str, kind: Kind, row: &CompareRow) -> Vec<String> {
    let value = |x: f64| match kind {
        Kind::Share => percent(x),
        Kind::Duration => duration(x),
        Kind::Count | Kind::Plain => number(x),
    };
    let delta = |x: f64| match kind {
        Kind::Share => signed(100.0 * x, " pp"),
        Kind::Duration => signed_duration(x),
        Kind::Count | Kind::Plain => signed_number(x),
    };
    let or_none = |x: Option<String>| x.unwrap_or_else(|| NONE.to_owned());
    vec![
        label.to_owned(),
        or_none(row.a.map(value)),
        or_none(row.b.map(value)),
        or_none(row.delta.map(delta)),
        or_none(row.delta_pct.map(|p| signed(p, " %"))),
    ]
}

/// One row of the main coverage table.
fn coverage_row(name: &str, c: &ClassMetrics) -> Vec<String> {
    vec![
        name.to_owned(),
        c.objects.to_string(),
        percent(c.seen_share),
        percent(c.fewer_than_two_share),
        percent(c.visible_time_share),
        duration(c.mean_wait_s),
        duration(c.max_gap_median_s),
        percent(gap_over(c, 3_600.0)),
    ]
}

/// One row of the secondary gap table.
fn tail_row(name: &str, c: &ClassMetrics) -> Vec<String> {
    let lengths = c.gap_lengths.as_ref();
    vec![
        name.to_owned(),
        duration(c.max_gap_p95_s),
        percent(gap_over(c, 21_600.0)),
        lengths.map_or(0, |l| l.count).to_string(),
        lengths.map_or_else(|| NONE.to_owned(), |l| duration(l.max_s)),
    ]
}

/// The share of time in gaps longer than `threshold_s`, or NaN (shown as
/// `—`) if the metrics do not report that threshold.
fn gap_over(c: &ClassMetrics, threshold_s: f64) -> f64 {
    c.gap_over_share
        .iter()
        .find(|&&(t, _)| t.to_bits() == threshold_s.to_bits())
        .map_or(f64::NAN, |&(_, share)| share)
}

/// The classes of a run by code, then `all`.
fn scopes(m: &Metrics) -> Vec<(String, &ClassMetrics)> {
    m.by_class
        .iter()
        .map(|(k, c)| (k.clone(), c))
        .chain(std::iter::once(("all".to_owned(), &m.all)))
        .collect()
}

/// The metrics of a class code or `all`.
fn scope<'m>(m: &'m Metrics, name: &str) -> Option<&'m ClassMetrics> {
    if name == "all" {
        Some(&m.all)
    } else {
        m.by_class.get(name)
    }
}

/// The kind of the sensor `id` from the scenario, or `—`.
fn sensor_kind(info: &RunInfo, id: &str) -> String {
    info.scenario
        .sensors
        .iter()
        .find(|s| s.id.0 == id)
        .map_or_else(|| NONE.to_owned(), |s| s.kind.name().to_owned())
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

/// `t` in UTC, ISO 8601 to the second (truncated).
fn utc(t: Epoch) -> String {
    let (year, month, day, hour, minute, second, _) = t.to_gregorian_utc();
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// A share as a percentage to 0.1 %.
fn percent(share: f64) -> String {
    if share.is_finite() {
        format!("{:.1} %", tidy(100.0 * share))
    } else {
        NONE.to_owned()
    }
}

/// A number with a sign and a unit, to 0.1; zero has no sign.
fn signed(x: f64, unit: &str) -> String {
    if !x.is_finite() {
        return NONE.to_owned();
    }
    let x = tidy(x);
    if x == 0.0 {
        format!("0.0{unit}")
    } else {
        format!("{x:+.1}{unit}")
    }
}

/// `x` rounded to 0.1, with a negative zero made positive.
fn tidy(x: f64) -> f64 {
    let r = (x * 10.0).round() / 10.0;
    if r == 0.0 { 0.0 } else { r }
}

/// A plain value: an integer when it is one, else to 0.1.
fn number(x: f64) -> String {
    if !x.is_finite() {
        NONE.to_owned()
    } else if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{x:.0}")
    } else {
        format!("{:.1}", tidy(x))
    }
}

/// A signed plain value; zero has no sign.
fn signed_number(x: f64) -> String {
    if !x.is_finite() {
        NONE.to_owned()
    } else if x > 0.0 {
        format!("+{}", number(x))
    } else if x < 0.0 {
        format!("-{}", number(-x))
    } else {
        "0".to_owned()
    }
}

/// A signed duration; zero has no sign.
fn signed_duration(s: f64) -> String {
    let text = duration(s.abs());
    if !s.is_finite() || text == "0 s" || text == NONE {
        text
    } else if s > 0.0 {
        format!("+{text}")
    } else {
        format!("-{text}")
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
    let (d, rest) = (total / 86_400, total % 86_400);
    let (h, rest) = (rest / 3_600, rest % 3_600);
    let (m, sec) = (rest / 60, rest % 60);
    let mut out = String::new();
    if d > 0 {
        let _ = write!(out, "{d} d {h:02} h {m:02} min {sec:02} s");
    } else if h > 0 {
        let _ = write!(out, "{h} h {m:02} min {sec:02} s");
    } else if m > 0 {
        let _ = write!(out, "{m} min {sec:02} s");
    } else {
        let _ = write!(out, "{sec} s");
    }
    out
}

/// A bin edge in compact form: `0`, `1m`, `5m`, `1h`, `1d`.
fn edge_label(s: f64) -> String {
    let duration = duration(s);
    if duration == NONE {
        return duration;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "duration() accepted it: finite, non-negative, below 2^53"
    )]
    let s = s.round() as u64;
    match s {
        0 => "0".to_owned(),
        s if s % 86_400 == 0 => format!("{}d", s / 86_400),
        s if s % 3_600 == 0 => format!("{}h", s / 3_600),
        s if s % 60 == 0 => format!("{}m", s / 60),
        s => format!("{s}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration(0.0), "0 s");
        assert_eq!(duration(0.4), "0 s");
        assert_eq!(duration(45.0), "45 s");
        assert_eq!(duration(125.0), "2 min 05 s");
        assert_eq!(duration(3_725.0), "1 h 02 min 05 s");
        assert_eq!(duration(86_400.0), "1 d 00 h 00 min 00 s");
        assert_eq!(duration(f64::NAN), NONE);
        assert_eq!(duration(-1.0), NONE);
        assert_eq!(signed_duration(-125.0), "-2 min 05 s");
        assert_eq!(signed_duration(0.2), "0 s");
        assert_eq!(signed_duration(60.0), "+1 min 00 s");
    }

    #[test]
    fn shares_and_signs() {
        assert_eq!(percent(2.0 / 3.0), "66.7 %");
        assert_eq!(percent(0.0), "0.0 %");
        assert_eq!(percent(f64::NAN), NONE);
        assert_eq!(signed(-0.01, " pp"), "0.0 pp");
        assert_eq!(signed(12.345, " %"), "+12.3 %");
        assert_eq!(signed(-50.0, " %"), "-50.0 %");
        assert_eq!(signed_number(3.0), "+3");
        assert_eq!(signed_number(-2.0), "-2");
        assert_eq!(signed_number(0.0), "0");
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
            ["0", "1m", "5m", "15m", "30m", "1h", "2h", "4h", "8h", "≥1d"]
        );
    }
}
