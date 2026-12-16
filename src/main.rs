mod command_tree;
mod log_list;
mod log_tree;
mod model;
mod op_heads;
mod shell_out;
mod terminal;
mod update;
mod view;

use crate::model::{Model, State};
use crate::update::update;
use crate::view::view;

use anyhow::Result;
use clap::Parser;
use model::DEFAULT_REVSET;
use op_heads::OperationMonitor;
use shell_out::JjCommand;
use terminal::Terminal;

#[derive(Parser, Debug)]
#[command(version, about = "Majjit: A TUI to manipulate the Jujutsu DAG")]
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
    let repository = JjCommand::jj_ensure_valid_repo(&args.repository)?;
    let mut terminal = Terminal::new()?;
    let model = Model::new(
        repository.clone(),
        args.revisions,
        terminal.query_color_palette(),
    )?;
    let operations = OperationMonitor::start(&repository)?;
    tui_loop(model, &mut terminal, &operations)
}

fn tui_loop(
    mut model: Model,
    terminal: &mut Terminal,
    operations: &OperationMonitor,
) -> Result<()> {
    while model.state != State::Quit {
        terminal.draw(|f| view(&mut model, f))?;
        update(terminal, &mut model, operations)?;
    }
    Ok(())
}
