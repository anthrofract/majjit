//! Frontend-independent formatting. Each `StyledString` represents one display line.

use crate::{CommandOutput, Info, shell_out::strip_ansi};
use anstyle::{AnsiColor, Style};
use std::sync::Arc;
use styled_str::{StyledString, StyledStringBuilder};

mod help;
mod log;

pub use help::{help_entry, help_groups};
pub use log::log;

pub fn header(repository: &str, revset: &str, ignore_immutable: bool) -> StyledString {
    let mut line = StyledString::builder();
    line += AnsiColor::BrightRed.on_default();
    line.push_text("  ");
    for (label, value) in [("repository: ", repository), ("  revset: ", revset)] {
        line += AnsiColor::Blue.on_default();
        line.push_text(label);
        line += AnsiColor::Green.on_default();
        push_plain(&mut line, value);
    }
    if ignore_immutable {
        line += AnsiColor::BrightRed.on_default();
        line.push_text("  --ignore-immutable");
    }
    line.build()
}

// Literal user input (paths, command arguments) must not be interpreted as styling
fn push_plain(builder: &mut StyledStringBuilder, text: &str) {
    for part in text.split_inclusive(['\x1b', '\n']) {
        if let Some(prefix) = part.strip_suffix('\x1b') {
            builder.push_text(prefix);
            builder.push_text("\\x1b");
        } else if let Some(prefix) = part.strip_suffix('\n') {
            builder.push_text(prefix);
            builder.push_text("\\n");
        } else {
            builder.push_text(part);
        }
    }
}

fn plain(text: &str) -> StyledString {
    let mut builder = StyledString::builder();
    push_plain(&mut builder, text);
    builder.build()
}

fn ansi(text: &str) -> StyledString {
    if !text.contains('\x1b') {
        let mut builder = StyledString::builder();
        builder.push_text(text);
        return builder.build();
    }
    // A malformed escape in command output should not prevent displaying the text
    StyledString::from_ansi(text).unwrap_or_else(|_| plain(&strip_ansi(text)))
}

fn append_output(lines: &mut Vec<StyledString>, output: &str) {
    let text = ansi(output);
    if text.text().contains('\n') {
        lines.extend(text.as_str().lines().map(|line| line.to_owned()));
    } else {
        lines.push(text);
    }
}

fn command_header(args: &[String]) -> [StyledString; 2] {
    let mut line = StyledString::builder();
    line += AnsiColor::Yellow.on_default();
    line.push_text("❯");
    line += Style::new();
    line.push_text(" jj");
    for arg in args {
        line.push_text(" ");
        push_plain(&mut line, arg);
    }
    [line.build(), StyledString::default()]
}

pub fn info(info: &Info) -> Vec<StyledString> {
    match info {
        Info::Message(message) => message.lines().map(plain).collect(),
        Info::Error(error) => {
            let mut lines = Vec::new();
            append_output(&mut lines, error);
            lines
        }
        Info::Commands(finished) => commands(finished),
    }
}

/// Command feedback and the zero-based row of the running command
pub fn progress(
    finished: &[Arc<CommandOutput>],
    running: &[String],
    output: &str,
) -> (Vec<StyledString>, usize) {
    let mut lines = commands(finished);
    let running_row = lines.len();
    lines.extend(command_header(running));
    if !output.is_empty() {
        append_output(&mut lines, output);
    }
    (lines, running_row)
}

fn commands(finished: &[Arc<CommandOutput>]) -> Vec<StyledString> {
    let mut lines = Vec::new();
    for (index, entry) in finished.iter().enumerate() {
        if index > 0 {
            lines.push(StyledString::default());
        }
        lines.extend(command_header(&entry.args));
        append_output(&mut lines, &entry.output);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_feedback_separates_finished_commands_but_not_the_running_one() {
        let finished = [
            CommandOutput {
                args: vec!["describe".into()],
                output: "Updated description\n".into(),
            },
            CommandOutput {
                args: vec!["workspace".into(), "update-stale".into()],
                output: "\x1b[32mUpdated\x1b[0m working copy\n".into(),
            },
        ]
        .map(Arc::new);
        let (lines, running_row) = progress(&finished, &["status".into()], "");
        assert_eq!(running_row, 7);
        assert_eq!(
            lines.iter().map(StyledString::text).collect::<Vec<_>>(),
            [
                "❯ jj describe",
                "",
                "Updated description",
                "",
                "❯ jj workspace update-stale",
                "",
                "Updated working copy",
                "❯ jj status",
                ""
            ]
        );
        assert_eq!(
            lines[4].as_str().span(0).unwrap().style,
            AnsiColor::Yellow.on_default()
        );
        assert_eq!(
            lines[6].as_str().span(0).unwrap().style,
            AnsiColor::Green.on_default()
        );
        assert_eq!(lines[6].as_str().span(1).unwrap().style, Style::new());
    }

    #[test]
    fn progress_includes_streamed_output_lines() {
        let (lines, running_row) =
            progress(&[], &["git".into(), "fetch".into()], "Line 1\nLine 2\n");
        assert_eq!(running_row, 0);
        assert_eq!(
            lines.iter().map(StyledString::text).collect::<Vec<_>>(),
            ["❯ jj git fetch", "", "Line 1", "Line 2"]
        );
    }

    #[test]
    fn escape_sequences_in_arguments_are_literal_and_truncated_errors_stay_readable() {
        let (lines, _) = progress(&[], &["describe".into(), "\x1b[31mred".into()], "");
        assert_eq!(lines[0].text(), r"❯ jj describe \x1b[31mred");
        let error = info(&Info::Error("\x1b[31mfailed\x1b[".into()));
        assert!(error[0].text().starts_with("failed"));
        assert!(!error[0].text().contains('\x1b'));
    }
}
