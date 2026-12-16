mod help;
mod input;
mod log_list;
mod log_render;
mod terminal;
#[cfg(test)]
mod tests;
mod tui;
mod update;
mod view;

use crate::tui::Tui;
use crate::update::update;
use crate::view::view;

use anyhow::Result;
use clap::Parser;
use majjit_core::{DEFAULT_REVSET, OperationMonitor, Session};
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
    let session = Session::new(&args.repository, args.revisions)?;
    let mut terminal = Terminal::new()?;
    let operations = OperationMonitor::start(session.repository())?;
    let mut tui = Tui::new(session, terminal.query_color_palette().as_ref())?;
    while !tui.quit {
        terminal.draw(|f| view(&mut tui, f))?;
        update(&mut terminal, &mut tui, &operations)?;
    }
    Ok(())
}
