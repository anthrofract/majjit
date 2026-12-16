use crate::{
    input::{Selection, TextInput},
    tui::Tui,
};

use ansi_to_tui::IntoText;
use majjit_core::{CommandOutput, Info};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, Paragraph, Widget},
};
use terminal_colorsaurus::{Color as PaletteColor, ColorPalette};

const FUZZY_HIGHLIGHT_COLOR: Color = Color::LightYellow;
const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn view(tui: &mut Tui, frame: &mut Frame) {
    let layout = render_layout(tui, frame.area());
    frame.render_widget(render_header(tui), layout[0]);
    tui.log_list_state
        .set_area(layout[1], tui.selected.as_ref());
    render_log_list(tui, frame.buffer_mut(), layout[1]);
    if let Some(input) = &mut tui.input {
        render_text_input(tui.selection_colors.selected, input, frame, layout[2]);
    } else if let Some(info_list) = tui.info_list() {
        let block = Block::default()
            .borders(Borders::TOP)
            .border_style(Style::default().fg(Color::Blue));
        let inner = block.inner(layout[2]);
        frame.render_widget(block, layout[2]);
        if tui.running {
            // Keep the running command visible below any earlier output
            let status = Line::raw(SPINNER[frame.count() % SPINNER.len()]);
            let skip = (info_list.lines.len() + 1).saturating_sub(inner.height.into());
            let lines = info_list.lines.iter().chain([&status]).skip(skip);
            for (line, row) in lines.zip(inner.rows()) {
                frame.render_widget(line, row);
            }
        } else {
            frame.render_widget(info_list, inner);
        }
    }
}

pub fn info_text(info: Info<'_>) -> Result<Text<'static>, ansi_to_tui::Error> {
    Ok(match info {
        Info::Message(message) => Text::raw(message.to_owned()),
        Info::Error(error) => error.into_text()?,
        Info::Commands { finished, running } => {
            let mut lines = Vec::new();
            for (index, entry) in finished.iter().enumerate() {
                if index > 0 {
                    lines.push(Line::raw(""));
                }
                let output = match entry {
                    CommandOutput::Command { args, output } => {
                        lines.extend(command_header(args));
                        output
                    }
                    CommandOutput::StaleWorkspace(output) => output,
                };
                lines.extend(output.into_text()?.lines);
            }
            if let Some(args) = running {
                lines.extend(command_header(args));
            }
            Text::from(lines)
        }
    })
}

fn command_header(args: &[String]) -> [Line<'static>; 2] {
    [
        Line::from(vec![
            Span::styled("❯", Style::default().fg(Color::Yellow)),
            Span::raw(" jj "),
            Span::raw(args.join(" ")),
        ]),
        Line::raw(""),
    ]
}

fn render_layout(tui: &Tui, area: Rect) -> std::rc::Rc<[Rect]> {
    let bottom_height = if let Some(input) = &tui.input {
        let fuzzy_lines = input
            .selection()
            .map(|selection| selection.filtered().len() as u16)
            .unwrap_or(0);
        let divider = if fuzzy_lines > 0 { 1 } else { 0 };
        let base_height = 3 + fuzzy_lines + divider;
        base_height.min(area.height / 2)
    } else if let Some(info_list) = tui.info_list() {
        info_list.lines.len() as u16 + 2 + u16::from(tui.running)
    } else {
        0
    };

    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(0),
            Constraint::Length(bottom_height),
        ])
        .split(area)
}

fn render_header(tui: &Tui) -> Paragraph<'_> {
    let mut header_spans = vec![
        Span::styled("repository: ", Style::default().fg(Color::Blue)),
        Span::styled(&tui.display_repository, Style::default().fg(Color::Green)),
        Span::raw("  "),
        Span::styled("revset: ", Style::default().fg(Color::Blue)),
        Span::styled(&tui.revset, Style::default().fg(Color::Green)),
    ];
    if tui.ignore_immutable {
        header_spans.push(Span::styled(
            "  --ignore-immutable",
            Style::default().fg(Color::LightRed),
        ));
    }
    Paragraph::new(Line::from(header_spans))
}

/// Renders only the rows visible in `area`, starting partway into the first node if needed
fn render_log_list(tui: &Tui, buf: &mut Buffer, area: Rect) {
    let (first_node, skipped_lines) = tui.log_list_state.first_visible();
    let selected = tui.selected.as_ref();
    let selected_style = Style::new().bold().bg(tui.selection_colors.selected);
    let saved_style = Style::new().bg(tui.selection_colors.saved);

    let lines = tui
        .log_list_state
        .nodes()
        .iter()
        .skip(first_node)
        .flat_map(|(id, text)| {
            let highlight = if selected == Some(id) {
                Some(selected_style)
            } else if id.is_saved(tui.saved.as_ref()) {
                Some(saved_style)
            } else {
                None
            };
            text.lines
                .iter()
                .map(move |line| (text.style, highlight, line))
        })
        .skip(skipped_lines);
    for (row, (text_style, highlight, line)) in area.rows().zip(lines) {
        buf.set_style(row, text_style);
        line.render(row, buf);
        if let Some(highlight) = highlight {
            buf.set_style(row, highlight);
        }
    }
}

fn render_text_input(selection_color: Color, input: &mut TextInput, frame: &mut Frame, area: Rect) {
    let input_block = Block::default()
        .borders(Borders::TOP)
        .border_style(Style::default().fg(Color::Blue));
    let input_inner = input_block.inner(area);
    frame.render_widget(input_block, area);

    let (candidates_area, input_line_area) = if let Some(selection) = input.selection()
        && !selection.filtered().is_empty()
        && input_inner.height > 3
    {
        let candidates_height = (selection.filtered().len() as u16).min(input_inner.height - 3);
        let split = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Min(0),
                Constraint::Length(candidates_height),
                Constraint::Length(1),
                Constraint::Length(2),
            ])
            .split(input_inner);
        let divider = Block::default()
            .borders(Borders::BOTTOM)
            .border_style(Style::default().fg(Color::Blue));
        frame.render_widget(divider, split[2]);
        (Some(split[1]), split[3])
    } else {
        (None, input_inner)
    };

    input.set_viewport_height(
        candidates_area
            .map(|area| area.height as usize)
            .unwrap_or(0),
    );

    if let Some(candidates_area) = candidates_area
        && let Some(selection) = input.selection()
    {
        render_fuzzy_candidates(selection_color, selection, frame, candidates_area);
    }

    render_prompt_and_textarea(input, frame, input_line_area);
}

fn render_fuzzy_candidates(
    selection_color: Color,
    selection: &Selection,
    frame: &mut Frame,
    area: Rect,
) {
    let filtered = selection.filtered();
    let selected = selection.selected();
    let visible_count = area.height as usize;
    let total = filtered.len();
    let default_start = total.saturating_sub(visible_count);
    let start = if selected < default_start {
        selected
    } else {
        default_start
    };
    let end = (start + visible_count).min(total);

    for (row_idx, filter_idx) in (start..end).enumerate() {
        let candidate = &filtered[filter_idx];
        let text = &selection.candidates[candidate.candidate_index].display;
        let is_selected = filter_idx == selected;

        let line = build_highlighted_line(
            selection_color,
            text,
            &candidate.match_positions,
            is_selected,
        );

        let row_area = Rect {
            x: area.x,
            y: area.y + row_idx as u16,
            width: area.width,
            height: 1,
        };
        let paragraph = if is_selected {
            Paragraph::new(line).style(Style::default().bg(selection_color))
        } else {
            Paragraph::new(line)
        };
        frame.render_widget(paragraph, row_area);
    }
}

fn build_highlighted_line<'a>(
    selection_color: Color,
    text: &str,
    match_positions: &[usize],
    is_selected: bool,
) -> Line<'a> {
    let base_style = if is_selected {
        Style::default().bg(selection_color)
    } else {
        Style::default()
    };
    let match_style = base_style
        .fg(FUZZY_HIGHLIGHT_COLOR)
        .add_modifier(Modifier::BOLD);

    let mut spans = Vec::new();
    let mut last_end = 0;

    for &pos in match_positions {
        if pos > text.len() {
            continue;
        }
        let ch_len = text[pos..]
            .chars()
            .next()
            .map(|c| c.len_utf8())
            .unwrap_or(0);
        if ch_len == 0 {
            continue;
        }
        if pos > last_end {
            spans.push(Span::styled(text[last_end..pos].to_string(), base_style));
        }
        spans.push(Span::styled(
            text[pos..pos + ch_len].to_string(),
            match_style,
        ));
        last_end = pos + ch_len;
    }
    if last_end < text.len() {
        spans.push(Span::styled(text[last_end..].to_string(), base_style));
    }

    if is_selected {
        let indicator = Span::styled(
            "> ",
            Style::default()
                .fg(FUZZY_HIGHLIGHT_COLOR)
                .add_modifier(Modifier::BOLD),
        );
        spans.insert(0, indicator);
    } else {
        spans.insert(0, Span::raw("  "));
    }

    Line::from(spans)
}

fn render_prompt_and_textarea(input: &TextInput, frame: &mut Frame, area: Rect) {
    let prompt = format!("{}: ", input.title);
    let prompt_width = (prompt.len() as u16).min(area.width);
    if prompt_width > 0 {
        frame.render_widget(
            Paragraph::new(prompt).style(
                Style::default()
                    .fg(Color::Blue)
                    .add_modifier(Modifier::BOLD),
            ),
            Rect {
                x: area.x,
                y: area.y,
                width: prompt_width,
                height: area.height,
            },
        );
    }

    if area.width > prompt_width {
        frame.render_widget(
            input.textarea(),
            Rect {
                x: area.x + prompt_width,
                y: area.y,
                width: area.width - prompt_width,
                height: area.height,
            },
        );
    }
}

/// Row backgrounds tinted toward the terminal's foreground so they fit any theme
#[derive(Clone, Copy)]
pub struct SelectionColors {
    selected: Color,
    saved: Color,
}

impl SelectionColors {
    pub fn new(palette: Option<&ColorPalette>) -> Self {
        // Gruvbox dark hard background and foreground, used when the query fails
        let fallback_background = PaletteColor::rgb(0x1616, 0x1616, 0x1616);
        let fallback_foreground = PaletteColor::rgb(0xebeb, 0xdbdb, 0xb2b2);
        let (background, foreground) = palette
            .map_or((&fallback_background, &fallback_foreground), |palette| {
                (&palette.background, &palette.foreground)
            });
        Self {
            selected: blend(background, foreground, 0.07),
            saved: blend(background, foreground, 0.035),
        }
    }
}

fn blend(background: &PaletteColor, foreground: &PaletteColor, amount: f32) -> Color {
    let mix = |background: u16, foreground: u16| {
        let background = f32::from(background);
        let mixed = background + (f32::from(foreground) - background) * amount;
        (mixed / 257.0).round() as u8
    };
    Color::Rgb(
        mix(background.r, foreground.r),
        mix(background.g, foreground.g),
        mix(background.b, foreground.b),
    )
}
