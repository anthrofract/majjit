use crate::text;
use crossterm::event::KeyCode;
use majjit_core::command_tree::{CommandTree, CommandTreeNodeChildren};
use majjit_core::render;
use ratatui::{
    style::{Color, Style},
    text::{Line, Span, Text},
};

const NAVIGATION_HELP: [(&str, &str); 10] = [
    ("Tab        ", "Toggle folding"),
    ("Enter      ", "View diff"),
    ("Ctrl-d/PgDn", "Move down page"),
    ("Ctrl-u/PgUp", "Move up page"),
    ("↓/j        ", "Move down"),
    ("↑/k        ", "Move up"),
    ("→/l        ", "Move in & unfold"),
    ("←/h        ", "Move out & fold"),
    ("Shift-←/H  ", "Move out"),
    ("@          ", "Select @ change"),
];

const GENERAL_HELP: [(&str, &str); 5] = [
    ("Bksp", "Refresh log tree"),
    ("Esc", "Clear app state"),
    ("I", "Toggle --ignore-immutable"),
    ("?", "Show help"),
    ("q", "Quit"),
];

type HelpColumnGroup = (&'static str, Vec<Line<'static>>);

/// Bottom-panel menu state (help popup, optional unbound-key notice, or both)
pub struct Menu {
    base: Option<Text<'static>>,
    rendered: Text<'static>,
}

impl Menu {
    pub fn help(text: Text<'static>) -> Self {
        Self {
            rendered: text.clone(),
            base: Some(text),
        }
    }

    pub fn set_unbound(slot: &mut Option<Self>, key_code: KeyCode, clear_existing: bool) {
        let base = if clear_existing {
            None
        } else {
            slot.as_ref().and_then(|menu| menu.base.clone())
        };
        let error_line = unbound_line(key_code);
        let rendered = match &base {
            Some(base) if !base.lines.is_empty() => {
                let mut lines = base.lines.clone();
                lines.push(Line::default());
                lines.push(error_line);
                lines.into()
            }
            _ => error_line.into(),
        };
        *slot = Some(Self { base, rendered });
    }

    pub fn text(&self) -> &Text<'static> {
        &self.rendered
    }
}

fn unbound_line(key_code: KeyCode) -> Line<'static> {
    Line::from(vec![
        Span::styled(" Unbound suffix: ", Style::default().fg(Color::Red)),
        Span::raw("'"),
        Span::styled(format!("{key_code}"), Style::default().fg(Color::Green)),
        Span::raw("'"),
    ])
}

pub fn root(tree: &CommandTree) -> Text<'static> {
    render_help_text(command_groups(tree.children()).chain([
        ("Navigation", static_lines(&NAVIGATION_HELP)),
        ("General", static_lines(&GENERAL_HELP)),
    ]))
}

pub fn submenu(children: &CommandTreeNodeChildren) -> Text<'static> {
    render_help_text(command_groups(children))
}

fn command_groups(
    children: &CommandTreeNodeChildren,
) -> impl Iterator<Item = HelpColumnGroup> + '_ {
    render::help_groups(children)
        .map(|(group, entries)| (group, entries.into_iter().map(text::line).collect()))
}

fn static_lines(entries: &[(&str, &str)]) -> Vec<Line<'static>> {
    entries
        .iter()
        .map(|&(key, help)| text::line(render::help_entry(key, help)))
        .collect()
}

fn render_help_text(groups: impl IntoIterator<Item = HelpColumnGroup>) -> Text<'static> {
    const COL_WIDTH: usize = 42;
    const COL_WIDTH_OVERFLOWED: usize = 21;
    const MAX_ENTRIES_PER_COL: usize = 17;

    // Get lines for each column, splitting if over MAX_ENTRIES_PER_COL
    let mut columns = Vec::new();
    let mut num_rows = 0;
    for (group_help_text, entries) in groups {
        let col_width = if entries.len() > MAX_ENTRIES_PER_COL {
            COL_WIDTH_OVERFLOWED
        } else {
            COL_WIDTH
        };
        let mut entries = entries.into_iter().peekable();
        // First chunk gets the header, subsequent chunks get blank header
        let mut header = group_help_text;
        while entries.peek().is_some() {
            let mut col_lines = Vec::with_capacity(MAX_ENTRIES_PER_COL + 1);
            col_lines.push(Line::from(Span::styled(
                header,
                Style::default().fg(Color::Blue),
            )));
            col_lines.extend(entries.by_ref().take(MAX_ENTRIES_PER_COL));
            for line in &mut col_lines {
                let padding = " ".repeat(col_width.saturating_sub(line.width()));
                line.spans.push(Span::raw(padding));
            }
            num_rows = num_rows.max(col_lines.len());
            columns.push((col_width, col_lines.into_iter()));
            header = "";
        }
    }

    // Render the columns
    let lines: Vec<Line> = (0..num_rows)
        .map(|_| {
            let mut spans: Vec<Span> = vec![Span::raw(" ")];

            for (col_width, col) in &mut columns {
                match col.next() {
                    Some(line) => spans.extend(line.spans),
                    None => spans.push(Span::raw(" ".repeat(*col_width))),
                }
            }

            Line::from(spans)
        })
        .collect();

    lines.into()
}
