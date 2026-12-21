use crate::{help::Menu, input::TextInput, log_list::LogListState, text, view::SelectionColors};
use majjit_core::{CommandOutput, NodeId, Session, command_tree::CommandTree, render};
use ratatui::{
    layout::Position,
    text::{Line, Text},
};
use std::{sync::Arc, time::Instant};
use terminal_colorsaurus::ColorPalette;

const SPINNER: &[&str] = &[" ⠋", " ⠙", " ⠹", " ⠸", " ⠼", " ⠴", " ⠦", " ⠧", " ⠇", " ⠏"];

pub struct Tui {
    display_repository: String,
    pub header: Line<'static>,
    pub selected: Option<NodeId>,
    pub saved: Option<NodeId>,
    pub running_row: Option<usize>,
    pub selection_colors: SelectionColors,
    pub log_list_state: LogListState,
    pub command_tree: CommandTree,
    pub input: Option<TextInput>,
    pub menu: Option<Menu>,
    /// The session's info, rendered when it changes
    info: Option<Text<'static>>,
    pub last_left_click: Option<(Position, Instant)>,
    pub quit: bool,
}

impl Tui {
    pub fn new(session: &mut Session, palette: Option<&ColorPalette>) -> Self {
        let mut tui = Self {
            display_repository: format_repository_for_display(session.repository()),
            header: Line::default(),
            selection_colors: SelectionColors::new(palette),
            selected: None,
            saved: None,
            running_row: None,
            log_list_state: LogListState::default(),
            command_tree: CommandTree::new(),
            input: None,
            menu: None,
            info: None,
            last_left_click: None,
            quit: false,
        };
        tui.sync(session, false);
        tui
    }

    pub fn info_list(&self) -> Option<&Text<'static>> {
        self.menu.as_ref().map(Menu::text).or(self.info.as_ref())
    }

    pub fn sync(&mut self, session: &mut Session, scrolled: bool) {
        self.selected = session.selected().cloned();
        self.saved = session.saved().cloned();

        let changes = session.take_changes();
        if changes.header_changed {
            self.header = text::line(render::header(
                &self.display_repository,
                session.revset(),
                session.ignore_immutable(),
            ));
        }
        if changes.log_changed {
            self.log_list_state.reindex(session.visible_nodes());
        }
        if changes.info_changed {
            self.running_row = None;
            self.info = session.info().map(|info| text::text(render::info(info)));
        }
        if changes.selection_changed && !scrolled {
            self.log_list_state.reveal_selection(self.selected.as_ref());
        }
        if changes.cleared {
            self.command_tree.clear();
            self.menu = None;
        } else if self.info.is_some()
            || (session.prompt().is_some() && !self.command_tree.is_pending())
        {
            self.menu = None;
        }
        if let Some(prompt) = session.prompt() {
            if self.input.as_ref().map(TextInput::prompt_id) != Some(prompt.id) {
                self.input = Some(TextInput::new(prompt));
            }
        } else {
            self.input = None;
        }
    }

    pub fn show_progress(
        &mut self,
        finished: &[Arc<CommandOutput>],
        running: &[String],
        output: &str,
    ) {
        let (lines, running_row) = render::progress(finished, running, output);
        let mut info = text::text(lines);
        info.lines[running_row].push_span(SPINNER[0]);
        self.running_row = Some(running_row);
        self.info = Some(info);
        self.menu = None;
    }

    pub fn update_spinner(&mut self, frame: usize) {
        if let (Some(row), Some(info)) = (self.running_row, &mut self.info) {
            let spinner = info.lines[row].spans.last_mut().unwrap();
            spinner.content = SPINNER[frame % SPINNER.len()].into();
        }
    }
}

fn format_repository_for_display(repository: &str) -> String {
    let Ok(home_dir) = std::env::var("HOME") else {
        return repository.to_string();
    };

    if repository == home_dir {
        return "~".to_string();
    }

    let home_prefix = format!("{home_dir}/");
    match repository.strip_prefix(&home_prefix) {
        Some(relative_path) => format!("~/{relative_path}"),
        None => repository.to_string(),
    }
}
