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
//! - A missing value (a revisit with no gaps, a relative change from 0) is
//!   `—`.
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
use argus_metrics::{ClassMetrics, CompareRow, Comparison, Metrics, compare};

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
            "Revisit median",
            "Revisit p95",
            "Revisit max",
        ]
        .map(String::from)
        .to_vec(),
        rows,
        text_columns: 1,
    }));
    blocks.push(Block::Note(
        "Seen: objects with at least one pass. < 2 passes: objects with fewer than two \
         passes after merging overlapping passes. Visible time: mean share of the period \
         some sensor sees an object. Revisit: gaps between consecutive passes of an object."
            .into(),
    ));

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

    blocks.push(Block::Heading("Revisit gaps".into()));
    let scopes = scopes(metrics);
    let charts: Vec<Block> = scopes
        .iter()
        .filter_map(|(name, c)| {
            let r = c.revisit.as_ref()?;
            Some(Block::Histogram(Histogram {
                title: format!("Revisit gaps, {name} ({} gaps)", r.count),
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
            "No object was seen twice, so there are no revisit gaps.".into(),
        ));
    }
    blocks.extend(charts);

    finish(
        &format!("Argus run report: {}", scenario.name),
        Vec::new(),
        blocks,
    )
}

/// Renders the comparison of run `a` with run `b`: each run's inputs, the
/// metrics side by side with their differences, and paired revisit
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
            let present = |m: &Metrics| m.sensors.contains_key(id);
            sensor_rows.push(compare_row(
                id,
                Kind::Count,
                row,
                (present(ma), present(mb)),
            ));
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
            "revisit_median_s" => ("Revisit median", Kind::Duration),
            "revisit_p95_s" => ("Revisit p95", Kind::Duration),
            _ => (name, Kind::Plain),
        };
        let present = |m: &Metrics| {
            if name.starts_with("revisit_") {
                has_revisit(m, scope)
            } else {
                self::scope(m, scope).is_some()
            }
        };
        let present = (present(ma), present(mb));
        if let Some((_, rows)) = current.as_mut() {
            rows.push(compare_row(label, kind, row, present));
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
         Revisit values are — where a run has no revisit gaps."
            .into(),
    ));
    blocks.push(Block::Heading("Sensor passes".into()));
    blocks.push(Block::Table(Table {
        headers: compare_headers("Sensor"),
        rows: sensor_rows,
        text_columns: 1,
    }));
}

/// Paired revisit histograms for every class (and `all`) with gaps in
/// either run.
fn paired_histograms(ma: &Metrics, mb: &Metrics, blocks: &mut Vec<Block>) {
    blocks.push(Block::Heading("Revisit gaps".into()));
    let names: BTreeSet<String> = scopes(ma)
        .into_iter()
        .chain(scopes(mb))
        .filter(|(_, c)| c.revisit.is_some())
        .map(|(n, _)| n)
        .collect();
    // `all` first, as in the comparison tables.
    let ordered = names
        .iter()
        .filter(|n| *n == "all")
        .chain(names.iter().filter(|n| *n != "all"));
    let mut any = false;
    for name in ordered {
        let ra = scope(ma, name).and_then(|c| c.revisit.as_ref());
        let rb = scope(mb, name).and_then(|c| c.revisit.as_ref());
        let Some(edges) = ra.or(rb).map(|r| r.histogram.iter().map(|&(e, _)| e)) else {
            continue;
        };
        let edges: Vec<f64> = edges.collect();
        let counts = |r: Option<&argus_metrics::Distribution>| match r {
            Some(r) => r.histogram.iter().map(|&(_, n)| n).collect(),
            None => vec![0; edges.len()],
        };
        let gaps = |r: Option<&argus_metrics::Distribution>| r.map_or(0, |r| r.count);
        blocks.push(Block::Histogram(Histogram {
            title: format!(
                "Revisit gaps, {name} (A {} gaps, B {} gaps)",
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
            "Neither run saw an object twice, so there are no revisit gaps.".into(),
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
    /// A histogram of revisit gaps.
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

/// A histogram over the fixed revisit bins, with one or two series.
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
    out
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

/// One table row of a comparison. `present` says whether each run has the
/// value at all (`compare` counts a missing class, sensor or revisit as 0);
/// a missing side shows `—`, and so do Δ and Δ % unless both are present.
fn compare_row(label: &str, kind: Kind, row: &CompareRow, present: (bool, bool)) -> Vec<String> {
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
    if present != (true, true) {
        let side = |has: bool, x: f64| if has { value(x) } else { NONE.to_owned() };
        return vec![
            label.to_owned(),
            side(present.0, row.a),
            side(present.1, row.b),
            NONE.to_owned(),
            NONE.to_owned(),
        ];
    }
    vec![
        label.to_owned(),
        value(row.a),
        value(row.b),
        delta(row.delta),
        row.delta_pct
            .map_or_else(|| NONE.to_owned(), |p| signed(p, " %")),
    ]
}

/// One coverage table row.
fn coverage_row(name: &str, c: &ClassMetrics) -> Vec<String> {
    let revisit = |f: fn(&argus_metrics::Distribution) -> f64| {
        c.revisit
            .as_ref()
            .map_or_else(|| NONE.to_owned(), |r| duration(f(r)))
    };
    vec![
        name.to_owned(),
        c.objects.to_string(),
        percent(c.seen_share),
        percent(c.fewer_than_two_share),
        percent(c.visible_time_share),
        revisit(|r| r.median_s),
        revisit(|r| r.p95_s),
        revisit(|r| r.max_s),
    ]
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

/// Whether a class (or `all`) of a run has revisit gaps.
fn has_revisit(m: &Metrics, name: &str) -> bool {
    scope(m, name).is_some_and(|c| c.revisit.is_some())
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
