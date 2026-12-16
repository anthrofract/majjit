use crate::{
    help::{self, Menu},
    tui::Tui,
};
use anyhow::Result;
use crossterm::event::{self, KeyCode, KeyModifiers, MouseEventKind};
use majjit_core::{
    NodeId, OperationMonitor, Request, Session, command::Command, command_tree::Key, prompt::Answer,
};
use ratatui::layout::Position;
use std::time::{Duration, Instant};

const EVENT_POLL_DURATION: Duration = Duration::from_millis(200);
const DOUBLE_CLICK_INTERVAL: Duration = Duration::from_millis(500);

enum Event {
    Command(Command),
    CommandKey(KeyCode),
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

pub fn update(
    tui: &mut Tui,
    session: &mut Session,
    operations: &OperationMonitor,
) -> Result<Option<Request>> {
    // Defer auto-refresh while a prompt is active so background ops don't discard user input
    if tui.input.is_none() && operations.take_change()? {
        return Ok(Some(Request::Dispatch(Command::Refresh)));
    }
    match poll_terminal_event(tui)? {
        Some(event) => handle_event(tui, session, event),
        None => Ok(None),
    }
}

fn poll_terminal_event(tui: &mut Tui) -> Result<Option<Event>> {
    if !event::poll(EVENT_POLL_DURATION)? {
        return Ok(None);
    }
    let event = event::read()?;
    if let Some(input) = &mut tui.input {
        match event {
            event::Event::Key(key) if key.kind == event::KeyEventKind::Press => match key.code {
                KeyCode::Esc => return Ok(Some(Event::Clear)),
                KeyCode::Enter => return Ok(Some(Event::SubmitPrompt(input.answer()))),
                _ => input.key(key),
            },
            event::Event::Paste(text) => input.paste(&text),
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

fn handle_key(tui: &Tui, key: event::KeyEvent) -> Option<Event> {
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
        _ => Some(Event::CommandKey(key.code)),
    }
}

fn handle_command_key(tui: &mut Tui, session: &mut Session, key_code: KeyCode) -> Option<Command> {
    let node = match key_code {
        KeyCode::Char(c) => tui.command_tree.press(Key::Char(c)),
        KeyCode::Enter => tui.command_tree.press(Key::Enter),
        _ => None,
    };
    let Some(node) = node else {
        session.dismiss_info();
        Menu::set_unbound(&mut tui.menu, key_code, !tui.command_tree.is_pending());
        return None;
    };
    let action = node.action;
    if let Some(children) = &node.children {
        tui.menu = Some(Menu::help(help::submenu(children)));
        session.dismiss_info();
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

fn dispatch_or_queue(session: &mut Session, command: Command) -> Result<Option<Request>> {
    if session.is_local(&command) {
        session.dispatch_local(command)?;
        Ok(None)
    } else {
        Ok(Some(Request::Dispatch(command)))
    }
}

fn handle_event(tui: &mut Tui, session: &mut Session, event: Event) -> Result<Option<Request>> {
    let previous_click = tui.last_left_click.take();
    let mut scrolled = false;
    match event {
        Event::Command(command) => {
            if let Some(request) = dispatch_or_queue(session, command)? {
                return Ok(Some(request));
            }
        }
        Event::CommandKey(code) => {
            if let Some(command) = handle_command_key(tui, session, code)
                && let Some(request) = dispatch_or_queue(session, command)?
            {
                return Ok(Some(request));
            }
        }
        Event::Clear => session.clear(),
        Event::Quit => tui.quit = true,
        Event::SubmitPrompt(answer) => {
            tui.input = None;
            return Ok(Some(Request::SubmitPrompt(answer)));
        }
        Event::ShowHelp => {
            session.dismiss_info();
            tui.menu = Some(Menu::help(help::root(&tui.command_tree)));
        }
        Event::SelectNextNode => {
            let node = tui.log_list_state.step(session.selected(), 1);
            select(session, node);
        }
        Event::SelectPrevNode => {
            let node = tui.log_list_state.step(session.selected(), -1);
            select(session, node);
        }
        Event::LeftMouseClick { row, column } => {
            let position = Position::new(column, row);
            let now = Instant::now();
            if let Some((last_position, last_time)) = previous_click
                && position == last_position
                && now.duration_since(last_time) <= DOUBLE_CLICK_INTERVAL
            {
                // The first click may have scrolled the selection away from this position
                if let Some(request) = dispatch_or_queue(session, Command::ToggleLogListFold)? {
                    return Ok(Some(request));
                }
                tui.sync(session, false);
                return Ok(None);
            }
            if let Some(node) = tui.log_list_state.node_at_position(position)
                && session.select(node.clone())
            {
                tui.last_left_click = Some((position, now));
            }
        }
        Event::RightMouseClick { row, column } => {
            if let Some(node) = tui
                .log_list_state
                .node_at_position(Position::new(column, row))
                && session.select(node.clone())
            {
                if let Some(request) = dispatch_or_queue(session, Command::ToggleLogListFold)? {
                    return Ok(Some(request));
                }
                tui.sync(session, false);
                return Ok(None);
            }
        }
        Event::ScrollDown => {
            let node = tui.log_list_state.scroll(1, session.selected());
            select(session, node);
            scrolled = true;
        }
        Event::ScrollDownPage => {
            let node = tui.log_list_state.page_down(session.selected());
            select(session, node);
            scrolled = true;
        }
        Event::ScrollUp => {
            let node = tui.log_list_state.scroll(-1, session.selected());
            select(session, node);
            scrolled = true;
        }
        Event::ScrollUpPage => {
            let node = tui.log_list_state.page_up(session.selected());
            select(session, node);
            scrolled = true;
        }
    }
    tui.sync(session, scrolled);
    Ok(None)
}

fn select(session: &mut Session, node: Option<&NodeId>) {
    if let Some(node) = node {
        session.select(node.clone());
    }
}
