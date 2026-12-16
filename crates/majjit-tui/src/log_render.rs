use ansi_to_tui::IntoText;
use majjit_core::{DiffStat, FileStatus, NodeContent, VisibleNode};
use ratatui::{
    style::{Color, Style, Stylize},
    text::{Line, Span, Text},
};

/// Renders one tree's visible nodes in display order, carrying each commit's
/// graph indent and each hunk's line number padding to the rows below them
#[derive(Default)]
pub struct LogRenderer {
    graph_indent: Vec<Span<'static>>,
    line_num_padding: String,
}

impl LogRenderer {
    pub fn render(&mut self, node: &VisibleNode) -> Result<Text<'static>, ansi_to_tui::Error> {
        let unfolded = node.folded == Some(false);
        Ok(match node.content {
            NodeContent::Commit {
                gutter,
                header,
                description_gutter,
                description,
                files,
                stat,
            } => {
                let gutter = ansi_line(gutter)?;
                let description_gutter = ansi_line(description_gutter)?;
                self.graph_indent = derive_graph_indent(&gutter, &description_gutter);

                let mut line1 = Line::from(gutter.spans);
                line1
                    .spans
                    .extend([Span::raw(" "), fold_symbol(unfolded), Span::raw(" ")]);
                line1.spans.extend(ansi_line(header)?.spans);
                let mut lines = vec![line1];
                // The gutter split can absorb a graph-like description, leaving
                // only its trailing styling here; a root commit has no line 2
                if !description.is_empty() {
                    let mut line2 = Line::from(description_gutter.spans);
                    line2.spans.push(Span::raw(" "));
                    line2.spans.extend(ansi_line(description)?.spans);
                    lines.push(line2);
                }
                if unfolded && files != 0 {
                    let mut spans = self.graph_indent.clone();
                    spans.push(Span::styled(
                        format!("  ~{files}"),
                        Style::default().fg(Color::White),
                    ));
                    append_stat(&mut spans, stat, true);
                    lines.push(Line::from(spans));
                }
                Text::from(lines)
            }
            NodeContent::File {
                status,
                display_path,
                stat,
            } => {
                let status = match status {
                    FileStatus::Modified => "modified",
                    FileStatus::Added => "new file",
                    FileStatus::Deleted => "deleted",
                    FileStatus::Renamed => "renamed",
                    FileStatus::Copied => "copied",
                };
                let mut spans = self.graph_indent.clone();
                spans.extend([
                    fold_symbol(unfolded),
                    Span::raw(" "),
                    Span::styled(
                        format!("{status:8} {display_path}"),
                        Style::default().fg(Color::LightBlue),
                    ),
                ]);
                append_stat(&mut spans, stat, false);
                Text::from(Line::from(spans))
            }
            NodeContent::Hunk {
                old_start,
                old_end,
                new_start,
                new_end,
            } => {
                // jj pads line numbers to four digits; trim the excess
                let digits = old_end.max(new_end).checked_ilog10().unwrap_or(0) as usize;
                self.line_num_padding = " ".repeat(3_usize.saturating_sub(digits));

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
                let mut spans = self.graph_indent.clone();
                spans.extend([
                    fold_symbol(unfolded),
                    Span::raw(" "),
                    Span::styled(
                        format!("@@ -{old_start},{old_len} +{new_start},{new_len} @@"),
                        Style::default().fg(Color::Magenta),
                    ),
                ]);
                Text::from(Line::from(spans))
            }
            NodeContent::Line(text) => {
                let mut content = ansi_line(text)?.spans;
                self.trim_line_num_padding(&mut content);
                let changed = content
                    .iter()
                    .find(|span| !span.content.is_empty())
                    .is_some_and(|span| span.content.starts_with(['+', '-']));
                let mut line = Line::from(self.graph_indent.clone());
                line.spans.push(Span::raw("  "));
                for mut span in content {
                    if span.content.contains('\t') {
                        span.content = span.content.replace('\t', "    ").into();
                    }
                    if changed {
                        span = span.bold();
                    }
                    line.spans.push(span);
                }
                Text::from(line)
            }
            NodeContent::Divider => {
                let mut spans = self.graph_indent.clone();
                spans.extend([
                    Span::raw("  "),
                    Span::styled("~", Style::default().fg(Color::Magenta)),
                ]);
                Text::from(Line::from(spans))
            }
            NodeContent::Info(text) => text.into_text()?,
        })
    }

    /// Removes the first run of surplus line number padding
    fn trim_line_num_padding(&self, spans: &mut [Span<'static>]) {
        if self.line_num_padding.is_empty() {
            return;
        }
        if let Some(span) = spans
            .iter_mut()
            .find(|span| span.content.contains(self.line_num_padding.as_str()))
        {
            span.content = span
                .content
                .replacen(self.line_num_padding.as_str(), "", 1)
                .into();
        }
    }
}

/// Parses one line of jj's ANSI-styled output
fn ansi_line(ansi: &str) -> Result<Line<'static>, ansi_to_tui::Error> {
    Ok(ansi
        .into_text()?
        .lines
        .into_iter()
        .next()
        .unwrap_or_default())
}

fn append_stat(spans: &mut Vec<Span<'static>>, stat: DiffStat, show_zeros: bool) {
    if show_zeros || stat.lines_added != 0 {
        spans.push(Span::styled(
            format!(" +{}", stat.lines_added),
            Style::default().fg(Color::Green),
        ));
    }
    if show_zeros || stat.lines_deleted != 0 {
        spans.push(Span::styled(
            format!(" -{}", stat.lines_deleted),
            Style::default().fg(Color::Red),
        ));
    }
}

/// Build a child-row indent prefix. Vertical connectors in line 2 are
/// surviving branches; a `─` sweep over a line 1 `│` also keeps that branch.
/// Each connector keeps the color of the branch it continues. The trailing
/// space jj puts before line 2's content is dropped.
fn derive_graph_indent(line1: &Line, line2: &Line) -> Vec<Span<'static>> {
    let line1: Vec<(char, Style)> = styled_chars(line1).collect();
    let line2: Vec<(char, Style)> = styled_chars(line2).collect();
    let line2_trimmed = &line2[..line2.len().saturating_sub(1)];
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (i, &(c2, style2)) in line2_trimmed.iter().enumerate() {
        let (c1, style1) = line1.get(i).copied().unwrap_or((' ', Style::default()));
        let (c, style) = match (c2, c1) {
            ('│' | '├' | '┤' | '┬' | '╭' | '╮' | '┼', _) => ('│', style2),
            ('─', '│') => ('│', style1),
            _ => (' ', Style::default()),
        };
        match spans.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push(c),
            _ => spans.push(Span::styled(c.to_string(), style)),
        }
    }
    spans
}

fn styled_chars<'a>(line: &'a Line) -> impl Iterator<Item = (char, Style)> + 'a {
    line.spans
        .iter()
        .flat_map(|span| span.content.chars().map(move |c| (c, span.style)))
}

fn fold_symbol(unfolded: bool) -> Span<'static> {
    let symbol = if unfolded { "▾" } else { "▸" };
    Span::styled(symbol, Style::default().fg(Color::DarkGray))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_indent_keeps_surviving_branch_colors() {
        let red = Style::default().fg(Color::Red);
        let blue = Style::default().fg(Color::Blue);
        let line1 = Line::from(vec![
            Span::styled("│", red),
            Span::raw(" "),
            Span::styled("○", blue),
        ]);
        let line2 = Line::from(vec![
            Span::styled("─", blue),
            Span::raw(" "),
            Span::styled("│", blue),
            Span::raw(" "),
        ]);
        assert_eq!(
            derive_graph_indent(&line1, &line2),
            vec![
                Span::styled("│", red),
                Span::raw(" "),
                Span::styled("│", blue),
            ]
        );
    }
}
