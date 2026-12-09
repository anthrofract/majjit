use crate::model::{LOG_LIST_SCROLL_PADDING, Model, State, TextInputSession};

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, Paragraph},
};
use terminal_colorsaurus::{Color as PaletteColor, ColorPalette};

const FUZZY_HIGHLIGHT_COLOR: Color = Color::LightYellow;

pub fn view(model: &mut Model, frame: &mut Frame) {
    let saved_indices = model.get_saved_selection_flat_log_idxs();
    let layout = render_layout(model, frame.area());
    frame.render_widget(render_header(model), layout[0]);
    let log_list = cached_log_list(
        &mut model.log_list_cache,
        &model.log_list,
        saved_indices,
        model.selection_colors,
    );
    frame.render_stateful_widget(log_list, layout[1], &mut model.log_list_state);
    model.log_list_layout = layout[1];
    if model.state == State::EnteringText {
        render_text_input(model, frame, layout[2]);
    } else if let Some(info_list) = render_info_list(model) {
        frame.render_widget(info_list, layout[2]);
    }
}

fn render_layout(model: &Model, area: Rect) -> std::rc::Rc<[Rect]> {
    let bottom_height = if model.state == State::EnteringText {
        let fuzzy_lines = model
            .text_input
            .as_ref()
            .and_then(|s| s.fuzzy.as_ref())
            .map(|f| f.filtered.len() as u16)
            .unwrap_or(0);
        let divider = if fuzzy_lines > 0 { 1 } else { 0 };
        let base_height = 3 + fuzzy_lines + divider;
        base_height.min(area.height / 2)
    } else if let Some(info_list) = &model.info_list {
        info_list.lines.len() as u16 + 2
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

fn render_header(model: &Model) -> Paragraph<'_> {
    let mut header_spans = vec![
        Span::styled("repository: ", Style::default().fg(Color::Blue)),
        Span::styled(&model.display_repository, Style::default().fg(Color::Green)),
        Span::raw("  "),
        Span::styled("revset: ", Style::default().fg(Color::Blue)),
        Span::styled(&model.revset, Style::default().fg(Color::Green)),
    ];
    if model.global_args.ignore_immutable {
        header_spans.push(Span::styled(
            "  --ignore-immutable",
            Style::default().fg(Color::LightRed),
        ));
    }
    Paragraph::new(Line::from(header_spans))
}

// The model invalidates this list when canonical content or saved selection changes.
fn cached_log_list<'a>(
    cache: &'a mut Option<List<'static>>,
    log_items: &[Text<'static>],
    saved_indices: (Option<usize>, Option<usize>),
    selection_colors: SelectionColors,
) -> &'a List<'static> {
    cache.get_or_insert_with(|| {
        let mut log_items = log_items.to_vec();
        for idx in [saved_indices.0, saved_indices.1].into_iter().flatten() {
            if let Some(item) = log_items.get_mut(idx) {
                apply_saved_selection_highlight(item, selection_colors.saved);
            }
        }
        List::new(log_items)
            .highlight_style(Style::new().bold().bg(selection_colors.selected))
            .scroll_padding(LOG_LIST_SCROLL_PADDING)
    })
}

fn apply_saved_selection_highlight(text: &mut ratatui::text::Text<'static>, color: Color) {
    text.style = text.style.bg(color);
    for line in &mut text.lines {
        for span in &mut line.spans {
            span.style = span.style.bg(color);
        }
    }
}

fn render_info_list(model: &Model) -> Option<List<'static>> {
    let info_list = model.info_list.as_ref()?;
    Some(
        List::new(info_list.clone()).block(
            Block::default()
                .borders(Borders::TOP)
                .border_style(Style::default().fg(Color::Blue)),
        ),
    )
}

fn render_text_input(model: &mut Model, frame: &mut Frame, area: Rect) {
    let selection_color = model.selection_colors.selected;
    let Some(text_input) = model.text_input.as_mut() else {
        model.fuzzy_viewport_height = 0;
        return;
    };

    let input_block = Block::default()
        .borders(Borders::TOP)
        .border_style(Style::default().fg(Color::Blue));
    let input_inner = input_block.inner(area);
    frame.render_widget(input_block, area);

    let (candidates_area, input_line_area) = if let Some(fuzzy) = &text_input.fuzzy
        && !fuzzy.filtered.is_empty()
        && input_inner.height > 3
    {
        let candidates_height = (fuzzy.filtered.len() as u16).min(input_inner.height - 3);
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

    model.fuzzy_viewport_height = candidates_area
        .map(|area| area.height as usize)
        .unwrap_or(0);

    if let Some(candidates_area) = candidates_area {
        render_fuzzy_candidates(selection_color, text_input, frame, candidates_area);
    }

    render_prompt_and_textarea(text_input, frame, input_line_area);
}

fn render_fuzzy_candidates(
    selection_color: Color,
    text_input: &TextInputSession,
    frame: &mut Frame,
    area: Rect,
) {
    let Some(fuzzy) = &text_input.fuzzy else {
        return;
    };

    let visible_count = area.height as usize;
    let total = fuzzy.filtered.len();
    let default_start = total.saturating_sub(visible_count);
    let start = if fuzzy.selected < default_start {
        fuzzy.selected
    } else {
        default_start
    };
    let end = (start + visible_count).min(total);

    for (row_idx, filter_idx) in (start..end).enumerate() {
        let candidate = &fuzzy.filtered[filter_idx];
        let text = &fuzzy.candidates[candidate.candidate_index].display;
        let is_selected = filter_idx == fuzzy.selected;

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

fn render_prompt_and_textarea(text_input: &mut TextInputSession, frame: &mut Frame, area: Rect) {
    let prompt = format!("{}: ", text_input.prompt);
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
        text_input.textarea.set_block(Block::default());
        frame.render_widget(
            &text_input.textarea,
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
