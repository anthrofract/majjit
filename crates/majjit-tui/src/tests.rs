use crate::{
    input::TextInput,
    log_render::LogRenderer,
    tui::Tui,
    view::{info_text, view},
};
use anyhow::{Result, bail};
use majjit_core::{CommandOutput, DiffStat, Info, NodeContent, Session, command::Command, fixture};
use ratatui::{
    Terminal,
    backend::TestBackend,
    style::{Color, Modifier},
};
use std::process::{ExitStatus, Output};

fn dispatch(session: &mut Session, command: Command) -> Result<()> {
    session.dispatch(command, |_| bail!("unexpected file open"))
}

fn assert_screen(mut session: Session, expected: &[&str]) -> Result<Terminal<TestBackend>> {
    let mut terminal = Terminal::new(TestBackend::new(48, expected.len() as u16))?;
    let mut tui = Tui::new(&mut session, None)?;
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
fn command_feedback_separates_finished_commands_from_each_other_but_not_the_running_one()
-> Result<()> {
    let finished = [
        CommandOutput::StaleWorkspace("The working copy is stale\n".into()),
        CommandOutput::Command {
            args: vec!["workspace".into(), "update-stale".into()],
            output: "\x1b[32mUpdated\x1b[0m working copy\n".into(),
        },
    ];
    let running = ["status".to_string()];
    let text = info_text(Info::Commands {
        finished: &finished,
        running: Some(running.as_slice()),
    })?;
    assert_eq!(
        text.to_string(),
        "The working copy is stale\n\n❯ jj workspace update-stale\n\nUpdated working copy\n❯ jj status\n"
    );
    assert_eq!(text.lines[2].spans[0].style.fg, Some(Color::Yellow));
    assert_eq!(text.lines[4].spans[0].style.fg, Some(Color::Green));
    assert_eq!(text.lines[4].spans[1].style.fg, None);
    Ok(())
}

#[test]
fn queued_command_shows_running_then_its_output() -> Result<()> {
    let mut session = fixture()?;
    dispatch(&mut session, Command::Status)?;
    let mut tui = Tui::new(&mut session, None)?;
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
        Ok(Output {
            status: ExitStatus::default(),
            stdout: Vec::new(),
            stderr: b"\x1b[?1049h\x1b[1mWorkspace\x1b[0m is clean\x1b[?1049l\n".to_vec(),
        })
    })?;
    tui.sync(&mut session, false)?;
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
fn graph_only_description_keeps_its_row_and_root_stays_single_line() -> Result<()> {
    let session = fixture()?;
    let mut node = session.visible_nodes().next().unwrap();
    node.folded = Some(true);
    let mut render = |description_gutter, description| {
        node.content = NodeContent::Commit {
            gutter: "\x1b[32m@\x1b[0m",
            header: "qpzmwktr",
            description_gutter,
            description,
            files: 0,
            stat: DiffStat::default(),
        };
        LogRenderer::default()
            .render(&node)
            .map(|text| text.to_string())
    };
    // jj's line 2 `│  \x1b[1m───\x1b[0m` splits with the description in the gutter
    assert_eq!(render("│  \x1b[1m───", "\x1b[0m")?, "@ ▸ qpzmwktr\n│  ─── ");
    assert_eq!(render("", "")?, "@ ▸ qpzmwktr");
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
