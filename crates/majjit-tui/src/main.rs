mod help;
mod input;
mod log_list;
mod terminal;
#[cfg(test)]
mod tests;
mod text;
mod tui;
mod update;
mod view;

use crate::tui::Tui;
use crate::update::update;

use anyhow::Result;
use clap::Parser;
use majjit_core::{DEFAULT_REVSET, OperationMonitor, Worker};
use terminal::Terminal;

#[derive(Parser, Debug)]
#[command(
    name = "majjit",
    version,
    about = "Majjit: A TUI to manipulate the Jujutsu DAG"
)]
struct Args {
    /// Path to repository to operate on
    #[arg(short = 'R', long, default_value = ".")]
    repository: String,

    /// Which revisions to show
    #[arg(short = 'r', long, value_name = "REVSETS", default_value = DEFAULT_REVSET)]
    revisions: String,
}

fn main() {
    let result = run();
    if let Err(err) = result {
        // Avoids a redundant message "Error: Error:"
        eprintln!("{err}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args = Args::parse();
    let caller_cwd = std::env::current_dir()?;
    let repository = majjit_core::resolve_repository(&args.repository, &caller_cwd)?;
    let operations = OperationMonitor::start(&repository)?;
    let mut terminal = Terminal::new()?;
    let mut worker = Worker::start(repository, caller_cwd, args.revisions)?;
    let mut session = terminal.wait(&mut worker, None)?;
    let mut tui = Tui::new(session, terminal.query_color_palette().as_ref());
    while !tui.quit {
        terminal.draw(&mut tui)?;
        if let Some(request) = update(&mut tui, session, &operations)? {
            worker.submit(request)?;
            session = terminal.wait(&mut worker, Some(&mut tui))?;
            tui.sync(session, false);
        }
    }
    Ok(())
}
