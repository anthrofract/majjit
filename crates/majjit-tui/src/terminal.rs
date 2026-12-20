use crate::{tui::Tui, view::view};
use anyhow::Result;
use crossterm::{
    cursor::Show,
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use majjit_core::{CommandResult, FileToOpen, JjEffect, Session, Worker, WorkerEvent};
use ratatui::backend::CrosstermBackend;
use std::{
    env,
    io::{Stdout, stdout},
    panic,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use terminal_colorsaurus::{ColorPalette, QueryOptions};

pub struct Terminal {
    backend: ratatui::Terminal<CrosstermBackend<Stdout>>,
}

impl Terminal {
    pub fn new() -> Result<Self> {
        install_panic_hook();
        let terminal = Self {
            backend: ratatui::Terminal::new(CrosstermBackend::new(stdout()))?,
        };
        terminal.enter()?;
        Ok(terminal)
    }

    pub fn draw(&mut self, tui: &mut Tui) -> Result<()> {
        self.backend.draw(|frame| view(tui, frame))?;
        Ok(())
    }

    pub fn query_color_palette(&self) -> Option<ColorPalette> {
        terminal_colorsaurus::color_palette(QueryOptions::default()).ok()
    }

    pub fn wait<'a>(
        &mut self,
        worker: &'a mut Worker,
        mut tui: Option<&mut Tui>,
    ) -> Result<&'a mut Session> {
        loop {
            let mut event = worker.wait_timeout(Duration::from_millis(80))?;
            // Discard input pressed while the worker is busy, but redraw on resize
            let mut redraw = false;
            while event::poll(Duration::ZERO)? {
                if matches!(event::read()?, event::Event::Resize(..)) {
                    redraw = true;
                }
            }
            while let Some(current) = event {
                match current {
                    WorkerEvent::Ready => {
                        return Ok(worker.session_mut().expect("ready worker has a session"));
                    }
                    WorkerEvent::Progress {
                        finished,
                        running,
                        output,
                    } => {
                        if let Some(tui) = &mut tui {
                            tui.show_progress(&finished, &running, &output);
                            redraw = true;
                        }
                        event = worker.try_recv()?;
                        continue;
                    }
                    WorkerEvent::OpenFile(file, reply) => {
                        reply.send(self.with_suspended(|| Self::open_file(file))?)?;
                        redraw = true;
                    }
                    WorkerEvent::RunJj(effect, reply) => {
                        reply.send(self.with_suspended(|| Self::run_jj(&effect))?)?;
                        redraw = true;
                    }
                    WorkerEvent::LoadDiff(..) => {
                        unreachable!("the terminal worker loads diffs with jj")
                    }
                }
                break;
            }
            if let Some(tui) = &mut tui
                && (tui.running_row.is_some() || redraw)
            {
                self.draw(tui)?;
            }
        }
    }

    fn open_file(file: FileToOpen) -> Result<()> {
        match file {
            FileToOpen::WorkingCopy { path, .. } => Self::open_in_editor(&path),
            FileToOpen::Revision {
                path,
                change_id,
                commit_id,
                contents,
                ..
            } => {
                let temp_dir = tempfile::Builder::new()
                    .prefix(&format!("majjit-{change_id}-{commit_id}-"))
                    .tempdir()?;
                let target_path = temp_dir.path().join(path);
                if let Some(parent) = target_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&target_path, contents)?;
                Self::open_in_editor(&target_path)
            }
        }
    }

    fn run_jj(effect: &JjEffect) -> Result<CommandResult> {
        let mut command = effect.spec().command(&[
            "ui.pager=:builtin",
            "ui.diff-editor=:builtin",
            "ui.streampager.interface=full-screen-clear-output",
        ]);
        command.stdin(Stdio::inherit()).stdout(Stdio::inherit());
        Ok(CommandResult::from(command.output()?))
    }

    fn open_in_editor(path: &Path) -> Result<()> {
        let editor = env::var("EDITOR").unwrap_or_else(|_| "vim".to_string());
        let status = Command::new(&editor).arg(path).status()?;
        if !status.success() {
            anyhow::bail!(
                "'{editor}' exited with status {status} for '{}'",
                path.display()
            );
        }
        Ok(())
    }

    /// Restores the terminal even when the operation fails to launch.
    fn with_suspended<T>(&mut self, operation: impl FnOnce() -> T) -> Result<T> {
        let result = leave_terminal().map(|()| operation());
        self.enter()?;
        self.backend.clear()?;
        Ok(result?)
    }

    fn enter(&self) -> Result<()> {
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
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = leave_terminal();
    }
}

fn leave_terminal() -> std::io::Result<()> {
    // Do not short-circuit: even a broken output stream must not leave raw mode on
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
