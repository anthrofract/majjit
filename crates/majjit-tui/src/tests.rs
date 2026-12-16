use crate::{input::TextInput, tui::Tui, view::view};
use anyhow::{Result, bail};
use majjit_core::{Session, command::Command, fixture};
use ratatui::{Terminal, backend::TestBackend, style::Modifier};
use std::process::{ExitStatus, Output};

fn dispatch(session: &mut Session, command: Command) -> Result<()> {
    session.dispatch(command, |_| bail!("unexpected file open"))
}

fn assert_screen(mut session: Session, expected: &[&str]) -> Result<Terminal<TestBackend>> {
    let mut terminal = Terminal::new(TestBackend::new(48, expected.len() as u16))?;
    let mut tui = Tui::new(&mut session, None);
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
    let mut session = fixture()?;
    dispatch(&mut session, Command::Status)?;
    let mut tui = Tui::new(&mut session, None);
    let mut terminal = Terminal::new(TestBackend::new(48, 12))?;
    for status in ["⠋", "⠙"] {
        terminal.draw(|frame| view(&mut tui, frame))?;
        let screen = terminal.backend().buffer();
        let row: String = screen
            .content
            .chunks(48)
            .nth(10)
            .unwrap()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert_eq!(row.trim_end(), status);
    }

    session.process_jj_command_queue(|_| {
        Ok(Some(Output {
            status: ExitStatus::default(),
            stdout: Vec::new(),
            stderr: b"\x1b[?1049h\x1b[1mWorkspace\x1b[0m is clean\x1b[?1049l\n".to_vec(),
        }))
    })?;
    tui.sync(&mut session, false);
    assert!(!tui.running);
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
    let mut model = fixture()?;
    dispatch(&mut model, Command::SelectInRevset)?;
    let prompt = model.prompt().unwrap();
    let mut input = TextInput::new(prompt);
    input.paste("00000000");
    model.submit_prompt(input.answer())?;
    assert_eq!(model.get_selected_change_id(), Some("zzzzzzzz"));
    Ok(())
}

#[test]
fn expanded_diff_with_saved_change_and_selected_file() -> Result<()> {
    let mut model = fixture()?;
    dispatch(&mut model, Command::SaveSelection)?;
    dispatch(&mut model, Command::MoveIn)?;
    let terminal = assert_screen(
        model,
        &[
            "repository: demo  revset: @ | root()",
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
    let mut model = fixture()?;
    dispatch(&mut model, Command::ToggleLogListFold)?;
    dispatch(&mut model, Command::DescribeInline)?;
    assert_screen(
        model,
        &[
            "repository: demo  revset: @ | root()",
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
