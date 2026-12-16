use anyhow::Result;
use crossterm::{
    cursor::Show,
    event::{DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use majjit_core::{FileToOpen, JjEffect};
use ratatui::{Frame, backend::CrosstermBackend};
use std::{
    env,
    io::{Stdout, stdout},
    panic,
    path::Path,
    process::{Command, Output, Stdio},
};
use terminal_colorsaurus::{ColorPalette, QueryOptions};

pub struct Terminal {
    backend: ratatui::Terminal<CrosstermBackend<Stdout>>,
}

impl Terminal {
    pub fn new() -> Result<Self> {
        install_panic_hook();
        let mut terminal = Self {
            backend: ratatui::Terminal::new(CrosstermBackend::new(stdout()))?,
        };
        terminal.enter()?;
        Ok(terminal)
    }

    pub fn draw(&mut self, render: impl FnOnce(&mut Frame)) -> Result<()> {
        self.backend.draw(render)?;
        Ok(())
    }

    pub fn query_color_palette(&self) -> Option<ColorPalette> {
        terminal_colorsaurus::color_palette(QueryOptions::default()).ok()
    }

    pub fn open_file(&mut self, file: FileToOpen<'_>) -> Result<()> {
        match file {
            FileToOpen::WorkingCopy(path) => self.open_in_editor(path),
            FileToOpen::Revision {
                path,
                change_id,
                commit_id,
                contents,
            } => {
                let temp_dir = tempfile::Builder::new()
                    .prefix(&format!("majjit-{change_id}-{commit_id}-"))
                    .tempdir()?;
                let target_path = temp_dir.path().join(path);
                if let Some(parent) = target_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&target_path, contents)?;
                self.open_in_editor(&target_path)
            }
        }
    }

    pub fn run_jj(&mut self, effect: &JjEffect) -> Result<Output> {
        let spec = match effect {
            JjEffect::View(spec) | JjEffect::Interactive(spec) => spec,
        };
        let mut command = spec.command(&[
            "ui.pager=:builtin",
            "ui.diff-editor=:builtin",
            "ui.streampager.interface=full-screen-clear-output",
        ]);
        command.stdin(Stdio::inherit()).stdout(Stdio::inherit());
        Ok(self.with_suspended(|| command.output())??)
    }

    fn open_in_editor(&mut self, path: &Path) -> Result<()> {
        let editor = env::var("EDITOR").unwrap_or_else(|_| "vim".to_string());
        let status = self.with_suspended(|| Command::new(&editor).arg(path).status())??;
        if !status.success() {
            anyhow::bail!(
                "'{editor}' exited with status {status} for '{}'",
                path.display()
            );
        }
        Ok(())
    }

    fn with_suspended<T>(&mut self, operation: impl FnOnce() -> T) -> Result<T> {
        if let Err(err) = leave_terminal() {
            self.resume()?;
            return Err(err.into());
        }
        let result = operation();
        self.resume()?;
        Ok(result)
    }

    fn enter(&mut self) -> Result<()> {
        let result = enable_raw_mode().and_then(|()| {
            execute!(
                stdout(),
                EnterAlternateScreen,
                EnableMouseCapture,
                EnableBracketedPaste
            )
        });
        if result.is_err() {
            let _ = leave_terminal();
        }
        Ok(result?)
    }

    fn resume(&mut self) -> Result<()> {
        self.enter()?;
        if let Err(err) = self.backend.clear() {
            let _ = leave_terminal();
            return Err(err.into());
        }
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = leave_terminal();
    }
}

fn leave_terminal() -> std::io::Result<()> {
    // Do not short-circuit: even a broken output stream must not leave raw mode on.
    let cursor = execute!(stdout(), Show);
    let mouse = execute!(stdout(), DisableMouseCapture);
    let paste = execute!(stdout(), DisableBracketedPaste);
    let screen = execute!(stdout(), LeaveAlternateScreen);
    let raw = disable_raw_mode();
    cursor.and(mouse).and(paste).and(screen).and(raw)
}

fn install_panic_hook() {
    let original_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        let _ = leave_terminal();
        original_hook(panic_info);
    }));
}
