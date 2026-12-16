use crate::{help, terminal::Terminal, tui::Tui};
use anyhow::Result;
use crossterm::event::{self, KeyCode, KeyModifiers, MouseEventKind};
use majjit_core::{
    NodeId, OperationMonitor, Session, command::Command, command_tree::Key, prompt::Answer,
};
use ratatui::layout::Position;
use std::time::{Duration, Instant};

const EVENT_POLL_DURATION: Duration = Duration::from_millis(200);
const DOUBLE_CLICK_INTERVAL: Duration = Duration::from_millis(500);

enum Event {
    Command(Command),
    Clear,
    LeftMouseClick { row: u16, column: u16 },
    Quit,
    RightMouseClick { row: u16, column: u16 },
    ScrollDown,
    ScrollDownPage,
    ScrollUp,
    ScrollUpPage,
    SelectNextNode,
    SelectPrevNode,
    ShowHelp,
    SubmitPrompt(Option<Answer>),
}

pub fn update(terminal: &mut Terminal, tui: &mut Tui, operations: &OperationMonitor) -> Result<()> {
    if tui.session.has_queued_jj_commands() {
        tui.session
            .process_jj_command_queue(|effect| terminal.run_jj(effect))?;
        tui.sync(false)?;
    }
    if !tui.session.has_queued_jj_commands() && operations.take_change()? {
        handle_event(terminal, tui, Event::Command(Command::Refresh))?;
    }
    if let Some(event) = poll_terminal_event(tui)? {
        handle_event(terminal, tui, event)?;
    }
    Ok(())
}

fn poll_terminal_event(tui: &mut Tui) -> Result<Option<Event>> {
    if !event::poll(EVENT_POLL_DURATION)? {
        return Ok(None);
    }
    let event = event::read()?;
    if let Some((prompt, input)) = tui.session.prompt().zip(tui.input.as_mut()) {
        match event {
            event::Event::Key(key) if key.kind == event::KeyEventKind::Press => match key.code {
                KeyCode::Esc => return Ok(Some(Event::Clear)),
                KeyCode::Enter => return Ok(Some(Event::SubmitPrompt(input.answer()))),
                _ => input.key(prompt, key),
            },
            event::Event::Paste(text) => input.paste(prompt, &text),
            _ => {}
        }
        return Ok(None);
    }

    Ok(match event {
        event::Event::Key(key) if key.kind == event::KeyEventKind::Press => handle_key(tui, key),
        event::Event::Mouse(mouse) => handle_mouse(mouse),
        _ => None,
    })
}

fn handle_key(tui: &mut Tui, key: event::KeyEvent) -> Option<Event> {
    match key.code {
        KeyCode::Char('q') => Some(Event::Quit),
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(Event::Quit),
        KeyCode::Down | KeyCode::Char('j') => Some(Event::SelectNextNode),
        KeyCode::Up | KeyCode::Char('k') => Some(Event::SelectPrevNode),
        KeyCode::PageDown => Some(Event::ScrollDownPage),
        KeyCode::PageUp => Some(Event::ScrollUpPage),
        KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            Some(Event::ScrollDownPage)
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            Some(Event::ScrollUpPage)
        }
        KeyCode::Left if key.modifiers.contains(KeyModifiers::SHIFT) => {
            Some(Event::Command(Command::SelectParentNode))
        }
        KeyCode::Left | KeyCode::Char('h') => Some(Event::Command(Command::MoveOut)),
        KeyCode::Right | KeyCode::Char('l') => Some(Event::Command(Command::MoveIn)),
        KeyCode::Char('H') => Some(Event::Command(Command::SelectParentNode)),
        KeyCode::Char(' ') => None,
        KeyCode::Backspace => Some(Event::Command(Command::Refresh)),
        KeyCode::Tab => Some(Event::Command(Command::ToggleLogListFold)),
        KeyCode::Esc if tui.info_list().is_none() => Some(Event::Command(Command::ResetLogView)),
        KeyCode::Esc => Some(Event::Clear),
        KeyCode::Char('@') => Some(Event::Command(Command::SelectCurrentWorkingCopy)),
        KeyCode::Char('I') => Some(Event::Command(Command::ToggleIgnoreImmutable)),
        KeyCode::Char('?') => Some(Event::ShowHelp),
        _ => handle_command_key(tui, key.code).map(Event::Command),
    }
}

fn handle_command_key(tui: &mut Tui, key_code: KeyCode) -> Option<Command> {
    let node = match key_code {
        KeyCode::Char(c) => tui.session.command_tree.press(Key::Char(c)),
        KeyCode::Enter => tui.session.command_tree.press(Key::Enter),
        _ => None,
    };
    let Some(node) = node else {
        tui.session.dismiss_info();
        help::display_unbound_error_lines(
            &mut tui.menu,
            &key_code,
            !tui.session.command_tree.is_pending(),
        );
        return None;
    };
    let action = node.action;
    if let Some(children) = &node.children {
        tui.menu = Some(help::submenu(children));
        tui.session.dismiss_info();
    }
    action
}

fn handle_mouse(mouse: event::MouseEvent) -> Option<Event> {
    match mouse.kind {
        MouseEventKind::ScrollDown => Some(Event::ScrollDown),
        MouseEventKind::ScrollUp => Some(Event::ScrollUp),
        MouseEventKind::Down(event::MouseButton::Left) => Some(Event::LeftMouseClick {
            row: mouse.row,
            column: mouse.column,
        }),
        MouseEventKind::Down(event::MouseButton::Right) => Some(Event::RightMouseClick {
            row: mouse.row,
            column: mouse.column,
        }),
        _ => None,
    }
}

fn handle_event(term: &mut Terminal, tui: &mut Tui, event: Event) -> Result<()> {
    let previous_click = tui.last_left_click.take();
    let session = &mut tui.session;
    let mut scrolled = false;
    let result = match event {
        Event::Command(command) => session.dispatch(command, |file| term.open_file(file)),
        Event::Clear => {
            session.clear();
            Ok(())
        }
        Event::Quit => {
            tui.quit = true;
            Ok(())
        }
        Event::SubmitPrompt(answer) => {
            tui.input = None;
            session.submit_prompt(answer)
        }
        Event::ShowHelp => {
            session.dismiss_info();
            tui.menu = Some(help::root(&session.command_tree));
            Ok(())
        }
        Event::SelectNextNode => {
            let node = tui.log_list_state.step(session.selected(), 1);
            select(session, node);
            Ok(())
        }
        Event::SelectPrevNode => {
            let node = tui.log_list_state.step(session.selected(), -1);
            select(session, node);
            Ok(())
        }
        Event::LeftMouseClick { row, column } => {
            let position = Position::new(column, row);
            let now = Instant::now();
            if let Some((last_position, last_time)) = previous_click
                && position == last_position
                && now.duration_since(last_time) <= DOUBLE_CLICK_INTERVAL
            {
                // The first click may have scrolled the selection away from this position
                session.dispatch(Command::ToggleLogListFold, |file| term.open_file(file))
            } else {
                if let Some(node) = tui.log_list_state.node_at_position(position) {
                    session.select(node.clone());
                    tui.last_left_click = Some((position, now));
                }
                Ok(())
            }
        }
        Event::RightMouseClick { row, column } => {
            if let Some(node) = tui
                .log_list_state
                .node_at_position(Position::new(column, row))
            {
                session.select(node.clone());
                session.dispatch(Command::ToggleLogListFold, |file| term.open_file(file))
            } else {
                Ok(())
            }
        }
        Event::ScrollDown => {
            let node = tui.log_list_state.scroll(1, session.selected());
            select(session, node);
            scrolled = true;
            Ok(())
        }
        Event::ScrollUp => {
            let node = tui.log_list_state.scroll(-1, session.selected());
            select(session, node);
            scrolled = true;
            Ok(())
        }
        Event::ScrollDownPage => {
            let node = tui.log_list_state.page_down(session.selected());
            select(session, node);
            scrolled = true;
            Ok(())
        }
        Event::ScrollUpPage => {
            let node = tui.log_list_state.page_up(session.selected());
            select(session, node);
            scrolled = true;
            Ok(())
        }
    };
    result?;
    tui.sync(scrolled)?;
    Ok(())
}

fn select(session: &mut Session, node: Option<&NodeId>) {
    if let Some(node) = node {
        session.select(node.clone());
    }
}
