//! Frontend-independent formatting. Each `StyledString` represents one display line.

use crate::{CommandOutput, Info, shell_out::strip_ansi};
use anstyle::{AnsiColor, Style};
use styled_str::{StyledString, StyledStringBuilder};

mod help;
mod log;

pub use help::{help_entry, help_groups};
pub use log::log;

// Literal user input (paths, command arguments) must not be interpreted as styling
fn push_plain(builder: &mut StyledStringBuilder, text: &str) {
    let mut parts = text.split('\x1b');
    builder.push_text(parts.next().unwrap());
    for part in parts {
        builder.push_text("\\x1b");
        builder.push_text(part);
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

/// Format feedback, including the header of a command still in progress
pub fn info(info: Info<'_>) -> Vec<StyledString> {
    let mut lines = Vec::new();
    match info {
        Info::Message(message) => lines.extend(message.lines().map(plain)),
        Info::Error(error) => append_output(&mut lines, error),
        Info::Commands { finished, running } => {
            for (index, entry) in finished.iter().enumerate() {
                if index > 0 {
                    lines.push(StyledString::default());
                }
                let output = match entry {
                    CommandOutput::Command { args, output } => {
                        lines.extend(command_header(args));
                        output
                    }
                    CommandOutput::StaleWorkspace(output) => output,
                };
                append_output(&mut lines, output);
            }
            if let Some(args) = running {
                lines.extend(command_header(args));
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_feedback_separates_finished_commands_but_not_the_running_one() {
        let finished = [
            CommandOutput::StaleWorkspace("The working copy is stale\n".into()),
            CommandOutput::Command {
                args: vec!["workspace".into(), "update-stale".into()],
                output: "\x1b[32mUpdated\x1b[0m working copy\n".into(),
            },
        ];
        let lines = info(Info::Commands {
            finished: &finished,
            running: Some(&["status".into()]),
        });
        assert_eq!(
            lines.iter().map(StyledString::text).collect::<Vec<_>>(),
            [
                "The working copy is stale",
                "",
                "❯ jj workspace update-stale",
                "",
                "Updated working copy",
                "❯ jj status",
                ""
            ]
        );
        assert_eq!(
            lines[2].as_str().span(0).unwrap().style,
            AnsiColor::Yellow.on_default()
        );
        assert_eq!(
            lines[4].as_str().span(0).unwrap().style,
            AnsiColor::Green.on_default()
        );
        assert_eq!(lines[4].as_str().span(1).unwrap().style, Style::new());
    }

    #[test]
    fn escape_sequences_in_arguments_are_literal_and_truncated_errors_stay_readable() {
        let lines = info(Info::Commands {
            finished: &[],
            running: Some(&["describe".into(), "\x1b[31mred".into()]),
        });
        assert_eq!(lines[0].text(), r"❯ jj describe \x1b[31mred");
        let error = info(Info::Error("\x1b[31mfailed\x1b["));
        assert!(error[0].text().starts_with("failed"));
        assert!(!error[0].text().contains('\x1b'));
    }
}
