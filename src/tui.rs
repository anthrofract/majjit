use crate::{
    input::TextInput,
    log_list::LogListState,
    view::{SelectionColors, info_text},
};
use majjit_core::Session;
use ratatui::{layout::Position, text::Text};
use std::time::Instant;
use terminal_colorsaurus::ColorPalette;

pub struct Tui {
    pub session: Session,
    pub display_repository: String,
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
        session: Session,
        palette: Option<&ColorPalette>,
    ) -> Result<Self, ansi_to_tui::Error> {
        let mut tui = Self {
            display_repository: format_repository_for_display(session.repository()),
            selection_colors: SelectionColors::new(palette),
            session,
            log_list_state: LogListState::default(),
            input: None,
            menu: None,
            info: None,
            last_left_click: None,
            quit: false,
        };
        tui.sync(false)?;
        Ok(tui)
    }

    pub fn info_list(&self) -> Option<&Text<'static>> {
        // The session may dismiss its info without a sync
        let info = self.session.info().and(self.info.as_ref());
        self.menu.as_ref().or(info)
    }

    pub fn sync(&mut self, scrolled: bool) -> Result<(), ansi_to_tui::Error> {
        let changes = self.session.take_changes();
        if changes.log_changed {
            self.log_list_state.reindex(self.session.visible_nodes())?;
        }
        if changes.info_changed {
            self.info = self.session.info().map(info_text).transpose()?;
        }
        if changes.selection_changed && !scrolled {
            self.log_list_state
                .reveal_selection(self.session.selected());
        }
        if changes.cleared || self.session.info().is_some() || self.session.prompt().is_some() {
            self.menu = None;
        }
        if let Some(prompt) = self.session.prompt() {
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
