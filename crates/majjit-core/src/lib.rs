pub mod command;
pub mod command_tree;
mod log_tree;
mod model;
mod op_heads;
pub mod prompt;
pub mod render;
#[cfg(test)]
mod repository_tests;
mod shell_out;
mod worker;

pub use log_tree::{
    DiffLine, DiffStat, FileStatus, NodeContent, NodeId, NodeKind, SourceLine, VisibleNode,
};

pub use model::{
    Changes, CommandOutput, DEFAULT_REVSET, DiffTarget, FileToOpen, Info, Session, ViewTarget,
};
pub use op_heads::OperationMonitor;
pub use shell_out::{CommandResult, JjCommandSpec, JjEffect};

/// Validates `repository` with `jj` and returns the canonical workspace root path
pub fn resolve_repository(
    repository: &str,
    caller_cwd: &std::path::Path,
) -> anyhow::Result<String> {
    Ok(shell_out::JjCommand::jj_ensure_valid_repo(
        repository, caller_cwd,
    )?)
}

#[cfg(feature = "test-fixtures")]
pub use worker::fixture;
pub use worker::{Reply, Request, Worker, WorkerEvent};
