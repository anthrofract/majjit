use crossterm::event::KeyCode;
use majjit_core::command_tree::{CommandTree, CommandTreeNodeChildren, Key};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span, Text},
};
use std::borrow::Cow;

const NAVIGATION_HELP: [(&str, &str); 9] = [
    ("Tab        ", "Toggle folding"),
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

pub fn root(tree: &CommandTree) -> Text<'static> {
    render_help_text(command_groups(tree.children()).chain([
        ("Navigation", static_lines(&NAVIGATION_HELP)),
        ("General", static_lines(&GENERAL_HELP)),
    ]))
}

pub fn submenu(children: &CommandTreeNodeChildren) -> Text<'static> {
    render_help_text(command_groups(children))
}

fn key_code(key: Key) -> KeyCode {
    match key {
        Key::Char(c) => KeyCode::Char(c),
        Key::Enter => KeyCode::Enter,
    }
}

fn lowercase(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase)
}

fn command_groups(
    children: &CommandTreeNodeChildren,
) -> impl Iterator<Item = HelpColumnGroup> + '_ {
    children.help_groups().map(|(group, entries)| {
        let mut labelled: Vec<(String, &'static str)> = entries
            .iter()
            .map(|entry| (key_code(entry.key).to_string(), entry.text))
            .collect();
        labelled.sort_by(|(a, _), (b, _)| lowercase(a).cmp(lowercase(b)));
        let lines = labelled
            .into_iter()
            .map(|(key, help)| entry_line(key, help))
            .collect();
        (group, lines)
    })
}

fn static_lines(entries: &[(&'static str, &'static str)]) -> Vec<Line<'static>> {
    entries
        .iter()
        .map(|&(key, help)| entry_line(key, help))
        .collect()
}

fn entry_line(key: impl Into<Cow<'static, str>>, help: &'static str) -> Line<'static> {
    Line::from(vec![
        Span::styled(key, Style::default().fg(Color::Green)),
        Span::raw(" "),
        Span::raw(help),
    ])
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

pub fn display_unbound_error_lines(
    info_list: &mut Option<Text<'static>>,
    key_code: &KeyCode,
    clear_existing: bool,
) {
    let error_line = Line::from(vec![
        Span::styled(" Unbound suffix: ", Style::default().fg(Color::Red)),
        Span::raw("'"),
        Span::styled(format!("{key_code}"), Style::default().fg(Color::Green)),
        Span::raw("'"),
    ]);
    if clear_existing || info_list.is_none() {
        *info_list = Some(error_line.into());
    } else if let Some(info_list) = info_list {
        let add_blank_line = info_list.lines.first().unwrap().spans[0] != error_line.spans[0];
        if let Some(last_line) = info_list.lines.last()
            && !last_line.spans.is_empty()
            && last_line.spans[0] == error_line.spans[0]
        {
            info_list.lines.pop();
            info_list.lines.pop();
        }

        if add_blank_line {
            info_list.lines.push(Line::from(vec![]));
        }
        info_list.lines.push(error_line);
    }
}
