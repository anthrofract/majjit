use super::{ansi, push_plain};
use crate::{DiffStat, FileStatus, NodeContent, NodeId, VisibleNode};
use anstyle::{AnsiColor, Style};
use std::fmt::{self, Write as _};
use styled_str::{SpanStr, StyledStr, StyledString, StyledStringBuilder};

/// Renders one tree's visible nodes in display order, one styled string per
/// row, carrying each commit's graph indent and each hunk's line number
/// padding to the rows below them
pub fn log<'a>(
    nodes: impl IntoIterator<Item = VisibleNode<'a>>,
) -> impl Iterator<Item = (NodeId, Vec<StyledString>)> {
    let mut renderer = LogRenderer::default();
    nodes.into_iter().map(move |node| {
        let lines = renderer.render(node.folded, node.content);
        (node.id, lines)
    })
}

#[derive(Default)]
struct LogRenderer {
    graph_indent: StyledString,
    line_num_width: usize,
    /// Reused when formatting numbers
    scratch: String,
}

impl LogRenderer {
    fn render(&mut self, folded: Option<bool>, content: NodeContent) -> Vec<StyledString> {
        match content {
            NodeContent::Commit {
                gutter,
                header,
                description_gutter,
                description,
                files,
                stat,
            } => {
                let gutter = ansi(gutter);
                let description_gutter = ansi(description_gutter);
                self.graph_indent = graph_indent(gutter.as_str(), description_gutter.as_str());

                let mut line1 = StyledStringBuilder::from(gutter);
                line1.push_style(Style::new());
                line1.push_text(" ");
                push_fold(&mut line1, folded);
                line1.push_str(ansi(header).as_str());
                let mut lines = Vec::with_capacity(3);
                lines.push(line1.build());
                // The gutter split can absorb a graph-like description, leaving
                // only its trailing styling here; a root commit has no line 2
                if !description.is_empty() {
                    let mut line2 = StyledStringBuilder::from(description_gutter);
                    line2.push_style(Style::new());
                    line2.push_text(" ");
                    line2.push_str(ansi(description).as_str());
                    lines.push(line2.build());
                }
                if folded == Some(false) && files != 0 {
                    let mut line = self.indent();
                    line.push_style(AnsiColor::White.on_default());
                    push_fmt(&mut line, &mut self.scratch, format_args!("  ~{files}"));
                    push_stat(&mut line, &mut self.scratch, stat, true);
                    lines.push(line.build());
                }
                lines
            }
            NodeContent::File {
                status,
                display_path,
                stat,
            } => {
                let status = match status {
                    FileStatus::Modified => "modified ",
                    FileStatus::Added => "new file ",
                    FileStatus::Deleted => "deleted  ",
                    FileStatus::Renamed => "renamed  ",
                    FileStatus::Copied => "copied   ",
                };
                let mut line = self.indent();
                push_fold(&mut line, folded);
                line.push_style(AnsiColor::BrightBlue.on_default());
                line.push_text(status);
                push_plain(&mut line, display_path);
                push_stat(&mut line, &mut self.scratch, stat, false);
                vec![line.build()]
            }
            NodeContent::Hunk {
                old_start,
                old_end,
                new_start,
                new_end,
            } => {
                self.line_num_width =
                    old_end.max(new_end).checked_ilog10().unwrap_or(0) as usize + 1;

                let old_len = if old_end == 0 {
                    0
                } else {
                    old_end - old_start + 1
                };
                let new_len = if new_end == 0 {
                    0
                } else {
                    new_end - new_start + 1
                };
                let mut line = self.indent();
                push_fold(&mut line, folded);
                line.push_style(AnsiColor::Magenta.on_default());
                push_fmt(
                    &mut line,
                    &mut self.scratch,
                    format_args!("@@ -{old_start},{old_len} +{new_start},{new_len} @@"),
                );
                vec![line.build()]
            }
            NodeContent::Line { text, source } => {
                let mut line = self.indent();
                line.push_text("  ");
                if let Some(text) = text {
                    push_jj_line(&mut line, text, self.line_num_width);
                } else if source.old_line.is_some() || source.new_line.is_some() {
                    let width = self.line_num_width;
                    for (number, color, suffix) in [
                        (source.old_line, AnsiColor::Red, " "),
                        (source.new_line, AnsiColor::Green, ": "),
                    ] {
                        if let Some(n) = number {
                            line.push_style(color.on_default());
                            push_fmt(&mut line, &mut self.scratch, format_args!("{n:width$}"));
                        } else {
                            push_fmt(&mut line, &mut self.scratch, format_args!("{:width$}", ""));
                        }
                        line.push_style(Style::new());
                        line.push_text(suffix);
                    }
                }
                vec![line.build()]
            }
            NodeContent::Divider => {
                let mut line = self.indent();
                line.push_text("  ");
                line.push_style(AnsiColor::Magenta.on_default());
                line.push_text("~");
                vec![line.build()]
            }
            NodeContent::Info(text) => vec![ansi(text)],
        }
    }

    /// Starts a child row with the graph indent, leaving the style reset
    fn indent(&self) -> StyledStringBuilder {
        let mut line = StyledStringBuilder::from(self.graph_indent.clone());
        line.push_style(Style::new());
        line
    }
}

fn push_fmt(line: &mut StyledStringBuilder, scratch: &mut String, args: fmt::Arguments) {
    scratch.clear();
    // Writing to a `String` cannot fail
    let _ = scratch.write_fmt(args);
    line.push_text(scratch);
}

fn push_stat(
    line: &mut StyledStringBuilder,
    scratch: &mut String,
    stat: DiffStat,
    show_zeros: bool,
) {
    if show_zeros || stat.lines_added != 0 {
        line.push_style(AnsiColor::Green.on_default());
        push_fmt(line, scratch, format_args!(" +{}", stat.lines_added));
    }
    if show_zeros || stat.lines_deleted != 0 {
        line.push_style(AnsiColor::Red.on_default());
        push_fmt(line, scratch, format_args!(" -{}", stat.lines_deleted));
    }
}

fn push_jj_line(line: &mut StyledStringBuilder, text: &str, width: usize) {
    // Only the first run of surplus line number padding is removed, within a single span
    let mut padding = &"   "[..4_usize.saturating_sub(width)];
    for span in ansi(text).as_str().spans() {
        line.push_style(span.style);
        match span.text.find(padding).filter(|_| !padding.is_empty()) {
            Some(pos) => {
                push_detabbed(line, &span.text[..pos]);
                push_detabbed(line, &span.text[pos + padding.len()..]);
                padding = "";
            }
            None => push_detabbed(line, span.text),
        }
    }
}

fn push_detabbed(line: &mut StyledStringBuilder, text: &str) {
    for (i, part) in text.split('\t').enumerate() {
        if i != 0 {
            line.push_text("    ");
        }
        line.push_text(part);
    }
}

/// Pushes the fold symbol and the plain space after it
fn push_fold(line: &mut StyledStringBuilder, folded: Option<bool>) {
    line.push_style(AnsiColor::BrightBlack.on_default());
    line.push_text(match folded {
        Some(true) => "▸",
        Some(false) => "▾",
        None => " ",
    });
    line.push_style(Style::new());
    line.push_text(" ");
}

/// Build a child-row indent prefix. Vertical connectors in line 2 are
/// surviving branches; a `─` sweep over a line 1 `│` also keeps that branch.
/// Each connector keeps the color of the branch it continues. The trailing
/// space jj puts before line 2's content is dropped.
fn graph_indent(line1: StyledStr, mut line2: StyledStr) -> StyledString {
    let mut line1 = line1.spans().flat_map(styled_chars);
    line2.pop();
    let mut indent = StyledString::builder();
    for (c2, style2) in line2.spans().flat_map(styled_chars) {
        let (c1, style1) = line1.next().unwrap_or((' ', Style::new()));
        let (c, style) = match (c2, c1) {
            ('│' | '├' | '┤' | '┬' | '╭' | '╮' | '┼', _) => ('│', style2),
            ('─', '│') => ('│', style1),
            _ => (' ', Style::new()),
        };
        indent.push_style(style);
        indent.push_text(c.encode_utf8(&mut [0; 4]));
    }
    indent.build()
}

fn styled_chars(span: SpanStr<'_>) -> impl Iterator<Item = (char, Style)> + '_ {
    span.text.chars().map(move |c| (c, span.style))
}

#[cfg(test)]
mod tests {
    use super::*;
    use styled_str::styled;

    #[test]
    fn graph_indent_keeps_surviving_branch_colors() {
        let line1 = styled!("[[red]]│[[/]] [[blue]]○");
        let line2 = styled!("[[blue]]─[[/]] [[blue]]│[[/]] ");
        assert_eq!(
            graph_indent(line1, line2),
            styled!("[[red]]│[[/]] [[blue]]│")
        );
    }

    #[test]
    fn graph_only_description_keeps_its_row_and_root_stays_single_line() -> anyhow::Result<()> {
        let session = crate::model::fixture()?;
        let id = session.visible_nodes().next().unwrap().id;
        let render = |description_gutter: &str, description: &str| {
            let node = VisibleNode {
                id: id.clone(),
                folded: Some(true),
                content: NodeContent::Commit {
                    gutter: "\x1b[32m@\x1b[0m",
                    header: "qpzmwktr",
                    description_gutter,
                    description,
                    files: 0,
                    stat: DiffStat::default(),
                },
            };
            let (_, lines) = log([node]).next().unwrap();
            lines
                .iter()
                .map(|line| line.text())
                .collect::<Vec<_>>()
                .join("\n")
        };
        // jj's line 2 `│  \x1b[1m───\x1b[0m` splits with the description in the gutter
        assert_eq!(render("│  \x1b[1m───", "\x1b[0m"), "@ ▸ qpzmwktr\n│  ─── ");
        assert_eq!(render("", ""), "@ ▸ qpzmwktr");
        Ok(())
    }
}
