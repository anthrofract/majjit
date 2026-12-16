use ratatui_core::{
    style::Style,
    text::{Line, Span, Text},
};
use styled_str::StyledString;

pub fn line(value: StyledString) -> Line<'static> {
    if value.as_str().spans().len() == 1 {
        let style = Style::from(value.as_str().span(0).unwrap().style);
        return Line::from(Span::styled(value.into_text(), style));
    }
    value
        .as_str()
        .spans()
        .map(|span| Span::styled(span.text.to_owned(), Style::from(span.style)))
        .collect()
}

pub fn text(lines: Vec<StyledString>) -> Text<'static> {
    lines.into_iter().map(line).collect()
}
