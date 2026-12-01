//! The HTML form of a report: one self-contained page with inline CSS and
//! SVG, no scripts and no external references.

use std::fmt::Write as _;

use super::{Block, Doc, Table, Verdict, svg};

/// The page style. Colours are tokens, redefined for a dark colour scheme.
/// Text clears 4.5:1 and bars and axes 3:1 against the page in both
/// schemes (WCAG 1.4.3, 1.4.11); the better and worse colours only repeat
/// what the cell says in words. Charts keep a minimum width and scroll
/// sideways on narrow screens, so their labels stay at least ~10 px.
const STYLE: &str = "\
:root{color-scheme:light dark;--bg:#ffffff;--ink:#191919;--ink2:#595959;--rule:#e2e2e2;--axis:#8f8f8f;\
--s1:#257de0;--s2:#c85a1e;--warn-bg:#fff4d6;--warn-edge:#a86400;--good:#1a7f37;--bad:#c4302b;}
@media (prefers-color-scheme:dark){:root{--bg:#191919;--ink:#efefef;--ink2:#a8a8a8;\
--rule:#333333;--axis:#6f6f6f;--s1:#338ced;--s2:#e76624;--warn-bg:#3a2c05;--warn-edge:#fbb315;\
--good:#4ac26b;--bad:#ff7b72;}}
body{margin:0;background:var(--bg);color:var(--ink);\
font:15px/1.5 system-ui,-apple-system,\"Segoe UI\",sans-serif}
main{max-width:960px;margin:0 auto;padding:16px}
h1{font-size:1.5rem;margin:.5rem 0 1rem}h2{font-size:1.2rem;margin:2rem 0 .5rem}\
h3{font-size:1rem;margin:1.2rem 0 .4rem}
.facts{display:grid;grid-template-columns:max-content 1fr;gap:.2rem 1rem;margin:0}\
.facts dt{color:var(--ink2)}.facts dd{margin:0;overflow-wrap:anywhere}
.warnings{background:var(--warn-bg);border-left:4px solid var(--warn-edge);\
padding:.5rem 1rem;margin:0 0 1rem}.warnings p{margin:.25rem 0;font-weight:600}
.scroll{overflow-x:auto}
table{border-collapse:collapse;font-variant-numeric:tabular-nums}\
th,td{padding:.25rem .6rem;border-bottom:1px solid var(--rule);text-align:left}\
thead th{color:var(--ink2);font-weight:600}td.num,th.num{text-align:right}\
td{overflow-wrap:anywhere}td.better{color:var(--good);font-weight:600}\
td.worse{color:var(--bad);font-weight:600}
.note{color:var(--ink2);font-size:.9rem;max-width:70ch}
figure{margin:1rem 0 1.5rem}figcaption{font-weight:600;margin-bottom:.25rem}
.chart{overflow-x:auto}svg{display:block;width:100%;min-width:560px;max-width:640px;height:auto}
svg text{fill:var(--ink2);font-size:12px}svg .grid{stroke:var(--rule)}\
svg .axis{stroke:var(--axis)}svg .s0{fill:var(--s1)}svg .s1{fill:var(--s2)}
summary{color:var(--ink2);cursor:pointer;font-size:.9rem}
";

/// Renders `doc` as an HTML page.
pub(super) fn render(doc: &Doc) -> String {
    let mut out = String::new();
    let title = escape(&doc.title);
    let _ = write!(
        out,
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{title}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n<main>\n\
         <h1>{title}</h1>\n"
    );
    if !doc.warnings.is_empty() {
        out.push_str(
            "<div class=\"warnings\" role=\"note\">\n<p>⚠ Warning: the inputs differ</p>\n<ul>\n",
        );
        for w in &doc.warnings {
            let _ = writeln!(out, "<li>{}</li>", escape(w));
        }
        out.push_str("</ul>\n</div>\n");
    }
    let mut charts = 0;
    for block in &doc.blocks {
        match block {
            Block::Heading(text) => {
                let _ = writeln!(out, "<h2>{}</h2>", escape(text));
            }
            Block::Subheading(text) => {
                let _ = writeln!(out, "<h3>{}</h3>", escape(text));
            }
            Block::Facts(facts) => {
                out.push_str("<dl class=\"facts\">\n");
                for (label, value) in facts {
                    let _ = writeln!(out, "<dt>{}</dt><dd>{}</dd>", escape(label), escape(value));
                }
                out.push_str("</dl>\n");
            }
            Block::Table(table) => table_html(&mut out, table),
            Block::Histogram(h) => {
                charts += 1;
                let _ = writeln!(
                    out,
                    "<figure>\n<figcaption>{}</figcaption>",
                    escape(&h.title)
                );
                out.push_str("<div class=\"chart\">\n");
                out.push_str(&svg::histogram(h, charts));
                out.push_str("</div>\n");
                out.push_str("<details>\n<summary>Show as a table</summary>\n");
                table_html(&mut out, &h.table());
                out.push_str("</details>\n</figure>\n");
            }
            Block::Note(text) => {
                let _ = writeln!(out, "<p class=\"note\">{}</p>", escape(text));
            }
        }
    }
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

/// Writes a table; the first column holds row headers.
fn table_html(out: &mut String, table: &Table) {
    let class = |i: usize, verdict: Option<Verdict>| {
        let num = i >= table.text_columns;
        match (num, verdict) {
            (true, Some(Verdict::Better)) => " class=\"num better\"",
            (true, Some(Verdict::Worse)) => " class=\"num worse\"",
            (false, Some(Verdict::Better)) => " class=\"better\"",
            (false, Some(Verdict::Worse)) => " class=\"worse\"",
            (true, _) => " class=\"num\"",
            (false, _) => "",
        }
    };
    out.push_str("<div class=\"scroll\"><table>\n<thead><tr>");
    for (i, h) in table.headers.iter().enumerate() {
        let _ = write!(
            out,
            "<th scope=\"col\"{}>{}</th>",
            class(i, None),
            escape(h)
        );
    }
    out.push_str("</tr></thead>\n<tbody>\n");
    for row in &table.rows {
        out.push_str("<tr>");
        for (i, cell) in row.iter().enumerate() {
            let text = escape(&cell.text);
            if i == 0 {
                let _ = write!(out, "<th scope=\"row\">{text}</th>");
            } else {
                let _ = write!(out, "<td{}>{text}</td>", class(i, cell.verdict));
            }
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody>\n</table></div>\n");
}

/// Escapes text for HTML element content and quoted attribute values.
pub(super) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_markup() {
        assert_eq!(
            escape("<b>x</b> & 'q' \"r\""),
            "&lt;b&gt;x&lt;/b&gt; &amp; &#39;q&#39; &quot;r&quot;"
        );
    }
}
