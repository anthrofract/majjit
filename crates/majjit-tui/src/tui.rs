use crate::{
    input::TextInput,
    log_list::LogListState,
    view::{SelectionColors, info_text},
};
use majjit_core::{Info, NodeId, Session};
use ratatui::{layout::Position, text::Text};
use std::time::Instant;
use terminal_colorsaurus::ColorPalette;

pub struct Tui {
    pub display_repository: String,
    pub revset: String,
    pub ignore_immutable: bool,
    pub selected: Option<NodeId>,
    pub saved: Option<NodeId>,
    pub running: bool,
    pub selection_colors: SelectionColors,
    pub log_list_state: LogListState,
    pub input: Option<TextInput>,
    pub menu: Option<Text<'static>>,
    /// The session's info, rendered when it changes
    info: Option<Text<'static>>,
    pub last_left_click: Option<(Position, Instant)>,
    pub quit: bool,
}

impl Tui {
    pub fn new(
        session: &mut Session,
        palette: Option<&ColorPalette>,
    ) -> Result<Self, ansi_to_tui::Error> {
        let mut tui = Self {
            display_repository: format_repository_for_display(session.repository()),
            selection_colors: SelectionColors::new(palette),
            revset: String::new(),
            ignore_immutable: false,
            selected: None,
            saved: None,
            running: false,
            log_list_state: LogListState::default(),
            input: None,
            menu: None,
            info: None,
            last_left_click: None,
            quit: false,
        };
        tui.sync(session, false)?;
        Ok(tui)
    }

    pub fn info_list(&self) -> Option<&Text<'static>> {
        self.menu.as_ref().or(self.info.as_ref())
    }

    pub fn sync(
        &mut self,
        session: &mut Session,
        scrolled: bool,
    ) -> Result<(), ansi_to_tui::Error> {
        session.revset().clone_into(&mut self.revset);
        self.ignore_immutable = session.ignore_immutable();
        self.selected = session.selected().cloned();
        self.saved = session.saved().cloned();

        let changes = session.take_changes();
        if changes.log_changed {
            self.log_list_state.reindex(session.visible_nodes())?;
        }
        if changes.info_changed {
            let info = session.info();
            self.running = matches!(
                info,
                Some(Info::Commands {
                    running: Some(_),
                    ..
                })
            );
            self.info = info.map(info_text).transpose()?;
        }
        if changes.selection_changed && !scrolled {
            self.log_list_state.reveal_selection(self.selected.as_ref());
        }
        if changes.cleared || self.info.is_some() || session.prompt().is_some() {
            self.menu = None;
        }
        if let Some(prompt) = session.prompt() {
            self.input.get_or_insert_with(|| TextInput::new(prompt));
        } else {
            self.input = None;
        }
        Ok(())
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
