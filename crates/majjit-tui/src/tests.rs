use crate::{
    help::Menu,
    input::TextInput,
    tui::Tui,
    view::{build_highlighted_line, view},
};
use anyhow::{Context, Result, bail};
use crossterm::event::KeyCode;
use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use majjit_core::{
    CommandResult, Request, Session, Worker, WorkerEvent, command::Command, fixture,
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    style::{Color, Modifier},
    text::Text,
};
use std::time::Duration;

fn next_event(worker: &mut Worker) -> Result<WorkerEvent> {
    worker
        .wait_timeout(Duration::from_secs(5))?
        .context("worker timed out")
}

fn ready(worker: &mut Worker) -> Result<&mut Session> {
    match next_event(worker)? {
        WorkerEvent::Ready => worker.session_mut().context("missing idle session"),
        _ => bail!("expected the worker to be ready"),
    }
}

fn assert_screen(commands: &[Command], expected: &[&str]) -> Result<Terminal<TestBackend>> {
    let mut worker = fixture()?;
    for &command in commands {
        ready(&mut worker)?;
        worker.submit(Request::Dispatch(command))?;
    }
    let mut terminal = Terminal::new(TestBackend::new(48, expected.len() as u16))?;
    let mut tui = Tui::new(ready(&mut worker)?, None);
    terminal.draw(|frame| view(&mut tui, frame))?;
    let buffer = terminal.backend().buffer();
    let rows: Vec<_> = buffer
        .content
        .chunks(buffer.area.width as usize)
        .map(|row| {
            let mut text: String = row.iter().map(|cell| cell.symbol()).collect();
            text.truncate(text.trim_end().len());
            text
        })
        .collect();
    assert_eq!(rows, expected);
    Ok(terminal)
}

#[test]
fn queued_command_shows_running_then_its_output() -> Result<()> {
    let mut worker = fixture()?;
    let mut tui = Tui::new(ready(&mut worker)?, None);
    worker.submit(Request::Dispatch(Command::Status))?;

    let WorkerEvent::Progress {
        finished,
        running,
        output,
    } = next_event(&mut worker)?
    else {
        bail!("expected progress before running jj");
    };
    assert!(output.is_empty());
    tui.show_progress(&finished, &running, &output);
    let mut terminal = Terminal::new(TestBackend::new(48, 12))?;
    for status in ["❯ jj status ⠋", "❯ jj status ⠙"] {
        terminal.draw(|frame| view(&mut tui, frame))?;
        let screen = terminal.backend().buffer();
        let row: String = screen
            .content
            .chunks(48)
            .nth(9)
            .unwrap()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert_eq!(row.trim_end(), status);
    }

    tui.show_progress(&finished, &running, "Working...\nStill going\n");
    terminal.draw(|frame| view(&mut tui, frame))?;
    let screen = terminal.backend().buffer();
    let row_text = |n| -> String {
        screen
            .content
            .chunks(48)
            .nth(n)
            .unwrap()
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
            .trim_end()
            .to_owned()
    };
    assert_eq!(row_text(7), "❯ jj status ⠹");
    assert_eq!(row_text(8), "");
    assert_eq!(row_text(9), "Working...");
    assert_eq!(row_text(10), "Still going");

    let WorkerEvent::RunJj(_, reply) = next_event(&mut worker)? else {
        bail!("expected jj to run");
    };
    reply.send(Ok(CommandResult {
        success: true,
        stdout: String::new(),
        stderr: "\x1b[?1049h\x1b[1mWorkspace\x1b[0m is clean\x1b[?1049l\n".into(),
    }))?;
    tui.sync(ready(&mut worker)?, false);
    assert!(tui.running_row.is_none());
    let info = tui.info_list().unwrap();
    assert_eq!(info.to_string(), "❯ jj status\n\nWorkspace is clean");
    assert!(
        info.lines[2].spans[0]
            .style
            .add_modifier
            .contains(Modifier::BOLD)
    );
    Ok(())
}

#[test]
fn filtered_target_selects_the_matching_change_not_the_filtered_row() -> Result<()> {
    let mut worker = fixture()?;
    ready(&mut worker)?;
    worker.submit(Request::Dispatch(Command::SelectInRevset))?;
    let mut input = TextInput::new(ready(&mut worker)?.prompt().unwrap());
    input.paste("00000000");
    worker.submit(Request::SubmitPrompt(input.answer()))?;
    assert_eq!(
        ready(&mut worker)?.get_selected_change_id(),
        Some("zzzzzzzz")
    );
    Ok(())
}

#[test]
fn fuzzy_highlight_handles_multibyte_utf8_characters() {
    let text = "→ café 🦀 parser";
    let (_, indices) = SkimMatcherV2::default()
        .fuzzy_indices(text, "cafpar")
        .unwrap();
    let line = build_highlighted_line(Color::DarkGray, text, &indices, true);
    assert_eq!(line.to_string(), format!("> {text}"));
    let highlighted: String = line
        .spans
        .iter()
        .skip(1)
        .filter(|span| span.style.add_modifier.contains(Modifier::BOLD))
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(highlighted, "cafpar");
}

#[test]
fn menu_replaces_unbound_suffix_without_duplicating_lines() {
    let mut menu = Some(Menu::help(Text::from("Submenu")));
    Menu::set_unbound(&mut menu, KeyCode::Char('x'), false);
    assert_eq!(menu.as_ref().unwrap().text().lines.len(), 3);
    Menu::set_unbound(&mut menu, KeyCode::Char('y'), false);
    assert_eq!(menu.as_ref().unwrap().text().lines.len(), 3);
    assert!(menu.as_ref().unwrap().text().to_string().contains("'y'"));
    Menu::set_unbound(&mut menu, KeyCode::Char('z'), true);
    assert_eq!(menu.as_ref().unwrap().text().lines.len(), 1);
}

#[test]
fn expanded_diff_with_saved_change_and_selected_file() -> Result<()> {
    let terminal = assert_screen(
        &[Command::SaveSelection, Command::MoveIn],
        &[
            "  repository: demo  revset: @ | root()",
            "",
            "@ ▾ qpzmwktr topic abc12345",
            "│   Rename parser",
            "│   ~2 +5 -1",
            "│ ▾ renamed  src/{old => new}.rs +2 -1",
            "│ ▾ @@ -10,2 +10,2 @@",
            "│   10   10: fn oldnew() {",
            "│   11   11: }",
            "│ ▾ @@ -0,0 +30,1 @@",
            "│        30: // added",
            "│   ~",
            "│ ▸ new file test data +3",
            "~",
            "┴ ▸ root()",
        ],
    )?;
    let screen = terminal.backend().buffer();
    let saved = screen[(0, 2)].bg;
    let selected = &screen[(0, 5)];
    let normal = screen[(0, 6)].bg;
    assert_eq!(screen[(0, 4)].bg, saved);
    assert_ne!(saved, normal);
    assert_ne!(selected.bg, normal);
    assert_ne!(selected.bg, saved);
    assert!(selected.modifier.contains(Modifier::BOLD));
    assert_ne!(screen[(16, 7)].fg, screen[(19, 7)].fg);
    Ok(())
}

#[test]
fn folded_change_with_prefilled_description_prompt() -> Result<()> {
    assert_screen(
        &[Command::ToggleLogListFold, Command::DescribeInline],
        &[
            "  repository: demo  revset: @ | root()",
            "",
            "@ ▸ qpzmwktr topic abc12345",
            "│   Rename parser",
            "~",
            "┴ ▸ root()",
            "────────────────────────────────────────────────",
            "Describe: Rename parser",
            "",
        ],
    )?;
    Ok(())
}
