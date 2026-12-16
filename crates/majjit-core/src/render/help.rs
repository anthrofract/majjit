use super::push_plain;
use crate::command_tree::{CommandTreeNodeChildren, Key};
use anstyle::{AnsiColor, Style};
use styled_str::StyledString;

#[cfg(target_os = "macos")]
const ENTER_LABEL: &str = "Return";
#[cfg(not(target_os = "macos"))]
const ENTER_LABEL: &str = "Enter";

/// Command help entries grouped by heading, each group sorted case-insensitively by key label.
pub fn help_groups(
    children: &CommandTreeNodeChildren,
) -> impl Iterator<Item = (&'static str, Vec<StyledString>)> + '_ {
    children.help_groups().map(|(group, entries)| {
        let mut entries = entries.to_vec();
        entries.sort_by(|a, b| {
            let (mut a_buf, mut b_buf) = ([0; 4], [0; 4]);
            lowercase(key_label(a.key, &mut a_buf)).cmp(lowercase(key_label(b.key, &mut b_buf)))
        });
        let mut buf = [0; 4];
        let lines = entries
            .iter()
            .map(|entry| help_entry(key_label(entry.key, &mut buf), entry.text))
            .collect();
        (group, lines)
    })
}

/// A help entry: the key label highlighted, followed by its description.
pub fn help_entry(key: &str, help: &str) -> StyledString {
    let mut builder = StyledString::builder();
    builder += AnsiColor::Green.on_default();
    push_plain(&mut builder, key);
    builder += Style::new();
    builder.push_text(" ");
    push_plain(&mut builder, help);
    builder.build()
}

fn key_label(key: Key, buf: &mut [u8; 4]) -> &str {
    match key {
        Key::Enter => ENTER_LABEL,
        Key::Char(' ') => "Space",
        Key::Char(c) => c.encode_utf8(buf),
    }
}

fn lowercase(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase)
}
