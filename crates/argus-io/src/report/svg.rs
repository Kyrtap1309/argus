//! Hand-written SVG bar charts of gap-count histograms.
//!
//! Colours come from the page's CSS classes (`s0`, `s1`, `grid`, `axis`),
//! so a chart follows the light or dark scheme. Inline SVG in HTML5 needs
//! no namespace declaration, so there is none.

use std::fmt::Write as _;

use super::html::escape;
use super::{Histogram, count};

/// The chart's size in user units.
const WIDTH: f64 = 640.0;
const HEIGHT: f64 = 240.0;
/// The plot area's margins; the left one grows with the widest y label.
const MIN_LEFT: f64 = 36.0;
const RIGHT: f64 = 12.0;
const TOP: f64 = 30.0;
const BOTTOM: f64 = 42.0;
/// The radius of a bar's rounded top.
const RADIUS: f64 = 3.0;
/// A generous width of one 12 px label character, for sizing margins and
/// the legend.
const CHAR_W: f64 = 7.0;
/// The longest run name shown in a legend; longer ones are cut with `…`.
const LEGEND_CHARS: usize = 28;

/// The SVG of a histogram. `n` numbers the chart within the page, for
/// unique element ids.
pub(super) fn histogram(h: &Histogram, n: usize) -> String {
    let labels = h.labels();
    let bins = labels.len().max(1);
    let max = h
        .series
        .iter()
        .flat_map(|s| s.counts.iter().copied())
        .max()
        .unwrap_or(0);
    let (top, ticks, left) = y_axis(max);
    let plot_w = WIDTH - left - RIGHT;
    let plot_h = HEIGHT - TOP - BOTTOM;
    let base = TOP + plot_h;
    let y = |n: usize| base - plot_h * float(n) / float(top);

    let mut out = String::new();
    let id = format!("chart-{n}");
    let _ = writeln!(
        out,
        "<svg viewBox=\"0 0 {WIDTH} {HEIGHT}\" role=\"img\" \
         aria-labelledby=\"{id}-title {id}-desc\">"
    );
    let _ = writeln!(out, "<title id=\"{id}-title\">{}</title>", escape(&h.title));
    let desc = description(h, &labels);
    let _ = writeln!(out, "<desc id=\"{id}-desc\">{}</desc>", escape(&desc));

    // Gridlines and y labels.
    for (tick, label) in &ticks {
        let ty = y(*tick);
        let _ = writeln!(
            out,
            "<line class=\"grid\" x1=\"{left:.1}\" x2=\"{:.1}\" y1=\"{ty:.1}\" y2=\"{ty:.1}\"/>\
             <text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"end\">{label}</text>",
            WIDTH - RIGHT,
            left - 6.0,
            ty + 4.0
        );
    }
    let _ = writeln!(
        out,
        "<text x=\"{left:.1}\" y=\"{:.1}\" text-anchor=\"start\">Gaps</text>",
        TOP - 14.0
    );

    // Bars.
    let bin_w = plot_w / float(bins);
    let series = h.series.len().max(1);
    let group_w = bin_w * if series == 1 { 0.6 } else { 0.8 };
    let gap = 2.0;
    let bar_w = (group_w - gap * float(series - 1)) / float(series);
    for (i, label) in labels.iter().enumerate() {
        let x0 = left + bin_w * float(i) + (bin_w - group_w) / 2.0;
        for (k, s) in h.series.iter().enumerate() {
            let n = s.counts.get(i).copied().unwrap_or(0);
            if n == 0 {
                continue;
            }
            let x = x0 + float(k) * (bar_w + gap);
            let who = if series > 1 {
                format!(" ({})", s.name)
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "<path class=\"s{}\" d=\"{}\"><title>{}: {} {}{}</title></path>",
                k.min(1),
                bar(x, y(n), bar_w, base),
                escape(label),
                count(n),
                if n == 1 { "gap" } else { "gaps" },
                escape(&who)
            );
        }
        let _ = writeln!(
            out,
            "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\">{}</text>",
            left + bin_w * (float(i) + 0.5),
            base + 16.0,
            escape(label)
        );
    }
    let _ = writeln!(
        out,
        "<line class=\"axis\" x1=\"{left:.1}\" x2=\"{:.1}\" y1=\"{base:.1}\" y2=\"{base:.1}\"/>",
        WIDTH - RIGHT
    );
    let _ = writeln!(
        out,
        "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\">Gap length (lower bin edge)</text>",
        left + plot_w / 2.0,
        HEIGHT - 6.0
    );

    if series > 1 {
        legend(&mut out, h);
    }
    out.push_str("</svg>\n");
    out
}

/// The y axis for counts up to `max`: its top, the ticks with their labels
/// and the left margin that fits the widest label.
fn y_axis(max: usize) -> (usize, Vec<(usize, String)>, f64) {
    let (step, top) = scale(max);
    let ticks: Vec<(usize, String)> = (0..=top)
        .step_by(step)
        .map(|t| (t, tick_label(t, top)))
        .collect();
    let widest = ticks
        .iter()
        .map(|(_, l)| l.chars().count())
        .max()
        .unwrap_or(1);
    let left = (12.0 + CHAR_W * float(widest)).max(MIN_LEFT);
    (top, ticks, left)
}

/// The text alternative of a chart: every count of every series.
fn description(h: &Histogram, labels: &[String]) -> String {
    let mut desc = String::from("Gap counts by lower bin edge");
    for s in &h.series {
        let _ = write!(desc, "; {}:", s.name);
        for (label, &n) in labels.iter().zip(&s.counts) {
            let _ = write!(desc, " {label} {},", count(n));
        }
        desc.pop();
    }
    desc
}

/// The legend of a chart with several series, top right, each entry as
/// wide as its name.
fn legend(out: &mut String, h: &Histogram) {
    let names: Vec<String> = h.series.iter().map(|s| shorten(&s.name)).collect();
    let entry = |name: &String| 14.0 + CHAR_W * float(name.chars().count()) + 16.0;
    let mut x = WIDTH - RIGHT - names.iter().map(entry).sum::<f64>() + 16.0;
    for (k, name) in names.iter().enumerate() {
        let _ = writeln!(
            out,
            "<rect class=\"s{}\" x=\"{x:.1}\" y=\"{:.1}\" width=\"10\" height=\"10\" rx=\"2\"/>\
             <text x=\"{:.1}\" y=\"{:.1}\">{}</text>",
            k.min(1),
            TOP - 24.0,
            x + 14.0,
            TOP - 15.0,
            escape(name)
        );
        x += entry(name);
    }
}

/// `name` cut to [`LEGEND_CHARS`] characters, with `…` if it was longer.
fn shorten(name: &str) -> String {
    if name.chars().count() <= LEGEND_CHARS {
        name.to_owned()
    } else {
        let mut cut: String = name.chars().take(LEGEND_CHARS - 1).collect();
        cut.push('…');
        cut
    }
}

/// A y-axis label: the count grouped in threes below 10 000, else in
/// thousands (`20 k`) or, from a million, in millions (`1.5 M`), the unit
/// chosen by the axis `top` so one axis uses one style.
fn tick_label(n: usize, top: usize) -> String {
    let (unit, scale) = match top {
        0..10_000 => return count(n),
        10_000..1_000_000 => ("k", 1e3),
        _ => ("M", 1e6),
    };
    if n == 0 {
        return "0".to_owned();
    }
    let v = (float(n) / scale * 10.0).round() / 10.0;
    if v.fract() == 0.0 {
        format!("{v:.0} {unit}")
    } else {
        format!("{v:.1} {unit}")
    }
}

/// A bar from `base` up to `top`, its upper corners rounded.
fn bar(x: f64, top: f64, w: f64, base: f64) -> String {
    let r = RADIUS.min(w / 2.0).min(base - top);
    format!(
        "M{x:.1},{base:.1}V{:.1}Q{x:.1},{top:.1} {:.1},{top:.1}H{:.1}Q{:.1},{top:.1} {:.1},{:.1}V{base:.1}Z",
        top + r,
        x + r,
        x + w - r,
        x + w,
        x + w,
        top + r
    )
}

/// The y-axis tick step and top for counts up to `max`: a step of 1, 2 or
/// 5 times a power of ten giving at most five intervals.
fn scale(max: usize) -> (usize, usize) {
    let max = max.max(1);
    let mut magnitude = 1usize;
    loop {
        for m in [1, 2, 5] {
            let step = m * magnitude;
            if max.div_ceil(step) <= 5 {
                return (step, max.div_ceil(step) * step);
            }
        }
        magnitude = magnitude.saturating_mul(10);
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "bin counts and indices are far below 2^53"
)]
fn float(n: usize) -> f64 {
    n as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_scales() {
        assert_eq!(scale(0), (1, 1));
        assert_eq!(scale(3), (1, 3));
        assert_eq!(scale(7), (2, 8));
        assert_eq!(scale(10), (2, 10));
        assert_eq!(scale(23), (5, 25));
        assert_eq!(scale(1234), (500, 1500));
    }

    #[test]
    fn tick_labels_stay_short() {
        assert_eq!(tick_label(0, 8), "0");
        assert_eq!(tick_label(5_000, 5_000), "5\u{202F}000");
        assert_eq!(tick_label(0, 25_000), "0");
        assert_eq!(tick_label(20_000, 25_000), "20 k");
        assert_eq!(tick_label(500_000, 1_500_000), "0.5 M");
        assert_eq!(tick_label(1_500_000, 1_500_000), "1.5 M");
        let (top, ticks, left) = y_axis(1_234_567);
        assert_eq!(top, 1_500_000);
        let widest = ticks.iter().map(|(_, l)| l.chars().count()).max();
        assert_eq!(widest, Some(5));
        // Five 7-unit characters, 12 units of padding.
        assert!((left - 47.0).abs() < 1e-9);
    }

    #[test]
    fn long_names_are_shortened() {
        assert_eq!(shorten("A baseline"), "A baseline");
        let long = "B ".to_owned() + &"x".repeat(40);
        assert_eq!(shorten(&long).chars().count(), LEGEND_CHARS);
        assert!(shorten(&long).ends_with('…'));
    }
}
