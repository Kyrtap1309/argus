//! The Markdown form of a report. Histograms become tables.

use std::fmt::Write as _;

use super::{Block, Cell, Doc, Table};

/// Renders `doc` as Markdown.
pub(super) fn render(doc: &Doc) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# {}", escape(&doc.title));
    if !doc.warnings.is_empty() {
        out.push_str("\n> ⚠ **Warning: the inputs differ**\n>\n");
        for w in &doc.warnings {
            let _ = writeln!(out, "> - {}", escape(w));
        }
    }
    for block in &doc.blocks {
        out.push('\n');
        match block {
            Block::Heading(text) => {
                let _ = writeln!(out, "## {}", escape(text));
            }
            Block::Subheading(text) => {
                let _ = writeln!(out, "### {}", escape(text));
            }
            Block::Facts(facts) => {
                for (label, value) in facts {
                    let _ = writeln!(out, "- **{}:** {}", escape(label), escape(value));
                }
            }
            Block::Table(table) => table_md(&mut out, table),
            Block::Histogram(h) => {
                let _ = writeln!(out, "**{}**\n", escape(&h.title));
                table_md(&mut out, &h.table());
            }
            Block::Note(text) => {
                let _ = writeln!(out, "{}", escape(text));
            }
        }
    }
    out
}

/// Writes a pipe table.
fn table_md(out: &mut String, table: &Table) {
    let row = |out: &mut String, cells: &mut dyn Iterator<Item = &str>| {
        out.push('|');
        for cell in cells {
            let _ = write!(out, " {} |", escape(cell));
        }
        out.push('\n');
    };
    row(out, &mut table.headers.iter().map(String::as_str));
    out.push('|');
    for i in 0..table.headers.len() {
        out.push_str(if i >= table.text_columns {
            " ---: |"
        } else {
            " :--- |"
        });
    }
    out.push('\n');
    for cells in &table.rows {
        row(out, &mut cells.iter().map(|c: &Cell| c.text.as_str()));
    }
}

/// Escapes text for Markdown, in running text and in table cells: line
/// breaks become spaces and the characters that start markup (including
/// `|` and raw HTML) are backslash-escaped.
pub(super) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\r' => out.push(' '),
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '&' | '#' | '~' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_markup_and_line_breaks() {
        assert_eq!(escape("<b>x</b> | y"), r"\<b\>x\</b\> \| y");
        assert_eq!(escape("a\nb\r\nc"), "a b  c");
        assert_eq!(escape("plain 1.5 %"), "plain 1.5 %");
    }
}
