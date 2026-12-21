use crate::{
    command::{Command, ViewMode},
    log_tree::{Commit, DiffLine, DiffLoader, JjLog, NodeId, NodeKind, VisibleNode},
    prompt::{Answer, Candidate, Prompt, PromptId, PromptKind},
    shell_out::{CommandResult, GlobalArgs, JjCommand, JjCommandError, JjEffect, QueuedJjCommand},
};
use anyhow::Result;
use std::{collections::VecDeque, path::PathBuf, sync::Arc};

mod actions;
#[cfg(test)]
mod tests;

pub const DEFAULT_REVSET: &str =
    "present(@) | ancestors(immutable_heads().., 32) | remote_bookmarks() | root()";

#[derive(Default)]
pub struct Changes {
    pub log_changed: bool,
    pub selection_changed: bool,
    pub cleared: bool,
    pub info_changed: bool,
}

/// Feedback retained after a request finishes
pub enum Info {
    Message(String),
    Error(String),
    Commands(Vec<Arc<CommandOutput>>),
}

/// Output recorded while working through the jj command queue, including ANSI styling
pub enum CommandOutput {
    Command {
        args: Vec<String>,
        output: String,
    },
    /// A stale workspace reported outside a queued command, recovered by `update-stale`
    StaleWorkspace(String),
}

struct PendingPrompt {
    prompt: Prompt,
    on_submit: OnSubmit,
}

type OnSubmit = Box<dyn FnOnce(&mut Session, String) -> Result<()> + Send>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffTarget {
    Revset(String),
    Range { from: String, to: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewTarget {
    pub target: DiffTarget,
    pub file: Option<String>,
}

#[derive(Debug)]
pub enum FileToOpen {
    WorkingCopy {
        path: PathBuf,
        line: Option<u32>,
    },
    Revision {
        path: PathBuf,
        change_id: String,
        commit_id: Arc<str>,
        contents: String,
        line: Option<u32>,
    },
}

pub struct Session {
    global_args: GlobalArgs,
    revset: String,
    changes: Changes,
    queued_jj_commands: VecDeque<QueuedJjCommand>,
    command_output: Vec<Arc<CommandOutput>>,
    saved: Option<NodeId>,
    edit_workspace: Option<String>,
    jj_log: JjLog,
    operation_id: Option<String>,
    selected: Option<NodeId>,
    info: Option<Info>,
    pending_prompt: Option<PendingPrompt>,
    next_prompt_id: u64,
}

#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) fn fixture() -> Result<Session> {
    let log = crate::log_tree::fixtures::expanded_log()?;
    let mut session = Session::with_log(
        "demo".into(),
        PathBuf::from("demo"),
        "@ | root()".into(),
        log,
    )?;
    session.reset_selection(None);
    Ok(session)
}

impl Session {
    pub(crate) fn new(
        repository: &str,
        caller_cwd: PathBuf,
        revset: String,
        diff_loader: DiffLoader,
    ) -> Result<Self> {
        let repository = JjCommand::jj_ensure_valid_repo(repository, &caller_cwd)?;
        let mut session = Self::with_log(repository, caller_cwd, revset, JjLog::new(diff_loader))?;
        session.sync().or_else(|err| session.handle_error(err))?;
        Ok(session)
    }

    fn with_log(
        repository: String,
        caller_cwd: PathBuf,
        revset: String,
        jj_log: JjLog,
    ) -> Result<Self> {
        Ok(Self {
            changes: Changes::default(),
            queued_jj_commands: VecDeque::new(),
            command_output: Vec::new(),
            saved: None,
            edit_workspace: None,
            jj_log,
            operation_id: None,
            selected: None,
            info: None,
            pending_prompt: None,
            next_prompt_id: 1,
            global_args: GlobalArgs::new(repository, caller_cwd)?,
            revset,
        })
    }

    pub fn repository(&self) -> &str {
        &self.global_args.repository
    }

    pub fn revset(&self) -> &str {
        &self.revset
    }

    pub fn ignore_immutable(&self) -> bool {
        self.global_args.ignore_immutable
    }

    pub fn visible_nodes(&self) -> impl Iterator<Item = VisibleNode<'_>> {
        self.jj_log.visible_nodes()
    }

    pub fn info(&self) -> Option<&Info> {
        self.info.as_ref()
    }

    pub fn dismiss_info(&mut self) {
        self.set_info(None);
    }

    fn set_info(&mut self, info: Option<Info>) {
        self.info = info;
        self.changes.info_changed = true;
    }

    pub fn show_message(&mut self, message: impl Into<String>) {
        self.set_info(Some(Info::Message(message.into())));
    }

    pub fn selected(&self) -> Option<&NodeId> {
        self.selected.as_ref()
    }

    /// Returns false without changing the selection if the node is no longer visible.
    /// Only dispatch a command targeting this node if selection succeeded.
    pub fn select(&mut self, id: NodeId) -> bool {
        if !self.jj_log.is_visible(&id) {
            return false;
        }
        self.selected = Some(id);
        self.changes.selection_changed = true;
        true
    }

    pub fn take_changes(&mut self) -> Changes {
        std::mem::take(&mut self.changes)
    }

    /// Whether the commit of `id` is still in the loaded log
    pub fn contains_commit(&self, id: &NodeId) -> bool {
        self.jj_log.get_tree_commit(id).is_some()
    }

    pub fn saved(&self) -> Option<&NodeId> {
        self.saved.as_ref()
    }

    pub fn get_selected_change_id(&self) -> Option<&str> {
        Some(&self.selected_commit()?.change_id)
    }

    pub fn selected_diff_line(&self) -> Option<DiffLine> {
        self.jj_log.diff_line(self.selected()?)
    }

    pub(crate) fn selected_open_line(&mut self) -> Option<u32> {
        self.jj_log.open_line(self.selected.as_ref()?)
    }

    pub fn view_target(&self, mode: ViewMode) -> Option<ViewTarget> {
        match mode {
            ViewMode::Default => Some(ViewTarget {
                target: DiffTarget::Revset(self.get_selected_change_id()?.to_owned()),
                file: self.get_selected_file_path().map(str::to_owned),
            }),
            ViewMode::FromSelection => Some(ViewTarget {
                target: DiffTarget::Range {
                    from: self.get_selected_change_id()?.to_owned(),
                    to: "@".to_owned(),
                },
                file: self.get_selected_file_path().map(str::to_owned),
            }),
            ViewMode::ToSelection => Some(ViewTarget {
                target: DiffTarget::Range {
                    from: "@".to_owned(),
                    to: self.get_selected_change_id()?.to_owned(),
                },
                file: self.get_selected_file_path().map(str::to_owned),
            }),
            ViewMode::FromSelectionToDestination => Some(ViewTarget {
                target: DiffTarget::Range {
                    from: self.get_saved_change_id()?.to_owned(),
                    to: self.get_selected_change_id()?.to_owned(),
                },
                file: self
                    .get_selected_file_path()
                    .or_else(|| self.get_saved_file_path())
                    .map(str::to_owned),
            }),
            ViewMode::FromTrunkToSelection => {
                let to = self.get_selected_change_id()?.to_owned();
                Some(ViewTarget {
                    target: DiffTarget::Range {
                        from: format!("fork_point(trunk()|{to})"),
                        to,
                    },
                    file: self.get_selected_file_path().map(str::to_owned),
                })
            }
        }
    }

    pub fn prompt(&self) -> Option<&Prompt> {
        self.pending_prompt.as_ref().map(|pending| &pending.prompt)
    }

    /// Whether `command` can run synchronously on the already-loaded tree without spawning `jj`
    pub fn is_local(&self, command: &Command) -> bool {
        match command {
            Command::ToggleIgnoreImmutable
            | Command::SelectCurrentWorkingCopy
            | Command::SelectParentNode
            | Command::SaveSelection
            | Command::MoveOut => true,
            Command::MoveIn => self.selected().is_none_or(|id| self.jj_log.is_loaded(id)),
            Command::ToggleLogListFold => self.toggle_fold_is_local(),
            _ => false,
        }
    }

    /// Executes a command that needs no `jj` subprocess calls (see [`Self::is_local`])
    pub fn dispatch_local(&mut self, command: Command) -> Result<()> {
        debug_assert!(self.is_local(&command));
        self.dispatch(command, |_| unreachable!("local commands never open files"))?;
        debug_assert!(self.queued_jj_commands.is_empty());
        Ok(())
    }

    fn toggle_fold_is_local(&self) -> bool {
        let Some(id) = self.selected() else {
            return true;
        };
        let target = if id.kind() == NodeKind::Line {
            id.parent().unwrap()
        } else {
            id.clone()
        };
        self.jj_log.is_loaded(&target)
    }

    fn reset_selection(&mut self, preferred_change: Option<&str>) {
        if preferred_change.is_some()
            && let Some(selected) = self.selected.as_ref()
            && self.jj_log.is_visible(selected)
        {
            self.changes.log_changed = true;
            self.changes.selection_changed = true;
            return;
        }
        let preferred = preferred_change.and_then(|change| {
            self.selected()
                .and_then(|id| self.jj_log.get_tree_commit(id))
                .or_else(|| self.jj_log.get_commit(change))
        });
        self.selected = preferred
            .or_else(|| self.jj_log.get_current_commit())
            .map(Commit::id)
            .or_else(|| self.visible_nodes().next().map(|node| node.id));
        self.changes.log_changed = true;
        self.changes.selection_changed = true;
    }

    fn sync(&mut self) -> Result<()> {
        let operation_id = self.current_operation_id()?;
        self.load_log(operation_id, None)
    }

    fn load_log(&mut self, operation_id: String, selected_change_id: Option<&str>) -> Result<()> {
        self.jj_log.load_log_tree(&self.global_args, &self.revset)?;
        self.reset_selection(selected_change_id);
        // Capture the operation before loading the log so a concurrent external
        // operation cannot be mistaken for one already displayed
        self.operation_id = Some(operation_id);
        Ok(())
    }

    fn current_operation_id(&self) -> Result<String> {
        JjCommand::jj_snapshot(self.global_args.clone()).run()?;
        Ok(JjCommand::jj_current_operation_id(self.global_args.clone())
            .run()?
            .trim()
            .to_string())
    }

    fn refresh(&mut self) -> Result<()> {
        let operation_id = self.current_operation_id()?;
        if self.operation_id.as_deref() == Some(operation_id.as_str()) {
            return Ok(());
        }
        self.clear();
        let selected_change_id = self.get_selected_change_id().map(String::from);
        self.load_log(operation_id, selected_change_id.as_deref())
    }

    fn toggle_ignore_immutable(&mut self) {
        self.global_args.ignore_immutable = !self.global_args.ignore_immutable;
    }

    fn selected_commit(&self) -> Option<&Commit> {
        self.jj_log.get_tree_commit(self.selected()?)
    }

    fn get_saved_change_id(&self) -> Option<&str> {
        Some(&self.jj_log.get_tree_commit(self.saved.as_ref()?)?.change_id)
    }

    fn get_selected_workspaces(&self) -> Vec<String> {
        let Some(commit) = self.selected_commit() else {
            return Vec::new();
        };
        commit
            .workspaces
            .iter()
            .map(|w| w.strip_suffix('@').unwrap_or(w).to_string())
            .collect()
    }

    fn get_selected_file_path(&self) -> Option<&str> {
        self.selected()?.file_path()
    }

    fn get_saved_file_path(&self) -> Option<&str> {
        self.saved.as_ref()?.file_path()
    }

    fn is_selected_working_copy(&self) -> bool {
        self.selected_commit()
            .is_some_and(|commit| commit.current_working_copy)
    }

    fn select_current_working_copy(&mut self) {
        if let Some(commit) = self.jj_log.get_current_commit() {
            self.select(commit.id());
        }
    }

    fn reset_log_view(&mut self) -> Result<()> {
        self.jj_log.reset_folds();
        self.jj_log.unfold_current_commit(&self.global_args)?;
        self.reset_selection(None);
        Ok(())
    }

    fn select_parent_node(&mut self) {
        if let Some(parent) = self.selected().and_then(NodeId::parent) {
            self.select(parent);
        }
    }

    fn move_in(&mut self) -> Result<()> {
        let Some(id) = &self.selected else {
            return Ok(());
        };
        let (expanded, child) = self.jj_log.move_in(&self.global_args, id)?;
        self.changes.log_changed |= expanded;
        if let Some(child) = child {
            self.select(child);
        }
        Ok(())
    }

    fn move_out(&mut self) -> Result<()> {
        if let Some(parent) = self.selected().and_then(NodeId::parent) {
            self.toggle_fold(parent)?;
        }
        Ok(())
    }

    fn toggle_current_fold(&mut self) -> Result<()> {
        let Some(id) = self.selected() else {
            return Ok(());
        };
        let target = if id.kind() == NodeKind::Line {
            id.parent().unwrap()
        } else {
            id.clone()
        };
        self.toggle_fold(target)
    }

    fn toggle_fold(&mut self, id: NodeId) -> Result<()> {
        self.jj_log.toggle_fold(&self.global_args, &id)?;
        self.changes.log_changed = true;
        self.select(id);
        Ok(())
    }

    fn save_selection(&mut self) {
        if self.selected_commit().is_none() {
            self.clear();
            self.show_message("Invalid selection");
            return;
        }
        self.saved = self.selected.clone();
    }

    pub fn clear(&mut self) {
        self.changes.cleared = true;
        self.pending_prompt = None;
        self.set_info(None);
        self.saved = None;
        self.edit_workspace = None;
        self.queued_jj_commands.clear();
        self.command_output.clear();
    }

    /// User cancelled an action (e.g., closed editor without entering input)
    fn cancelled(&mut self) -> Result<()> {
        self.clear();
        self.show_message("Cancelled");
        Ok(())
    }

    /// The selected or saved change is invalid for this operation (e.g., no
    /// change selected, or the saved selection from a two-step command is missing)
    fn invalid_selection(&mut self) -> Result<()> {
        self.show_message("Invalid selection");
        Ok(())
    }

    pub(crate) fn display_error_lines(&mut self, err: &anyhow::Error) {
        self.set_info(Some(Info::Error(err.to_string())));
    }

    fn start_prompt(
        &mut self,
        title: &'static str,
        kind: PromptKind,
        on_submit: impl FnOnce(&mut Session, String) -> Result<()> + Send + 'static,
    ) {
        self.set_info(None);
        let id = PromptId(self.next_prompt_id);
        self.next_prompt_id += 1;
        self.pending_prompt = Some(PendingPrompt {
            prompt: Prompt { id, title, kind },
            on_submit: Box::new(on_submit),
        });
    }

    fn start_text_prompt(
        &mut self,
        title: &'static str,
        initial: impl Into<String>,
        on_submit: impl FnOnce(&mut Session, String) -> Result<()> + Send + 'static,
    ) {
        self.start_prompt(
            title,
            PromptKind::Text {
                initial: initial.into(),
            },
            on_submit,
        );
    }

    fn start_selection(
        &mut self,
        title: &'static str,
        mut candidates: Vec<Candidate>,
        allow_custom: bool,
        on_submit: impl FnOnce(&mut Session, String) -> Result<()> + Send + 'static,
    ) {
        if candidates.is_empty() && !allow_custom {
            self.clear();
            self.show_message(format!("No matches for {title}"));
            return;
        }
        candidates.sort_by(|a, b| a.display.cmp(&b.display));
        candidates.dedup();
        self.start_prompt(
            title,
            PromptKind::Select {
                candidates: candidates.into(),
                allow_custom,
            },
            on_submit,
        );
    }

    pub(crate) fn submit_prompt(&mut self, answer: Option<Answer>) -> Result<()> {
        let Some(pending) = self.pending_prompt.take() else {
            return Ok(());
        };
        let Some(answer) = answer else {
            return self.cancelled();
        };
        let Some(value) = pending.prompt.resolve(answer)? else {
            return self.cancelled();
        };
        (pending.on_submit)(self, value).or_else(|err| self.handle_error(err))
    }

    fn queue_jj_command(&mut self, cmd: impl Into<QueuedJjCommand>) -> Result<()> {
        self.queue_jj_commands(vec![cmd.into()])
    }

    fn queue_jj_commands(&mut self, cmds: Vec<QueuedJjCommand>) -> Result<()> {
        self.queued_jj_commands = cmds.into();
        Ok(())
    }

    fn handle_error(&mut self, err: anyhow::Error) -> Result<()> {
        let stderr = stale_workspace_stderr(err)?;
        self.command_output
            .push(Arc::new(CommandOutput::StaleWorkspace(stderr)));
        self.queued_jj_commands
            .push_front(JjCommand::jj_workspace_update_stale(self.global_args.clone()).into());
        Ok(())
    }

    /// Drain the queue, reporting progress before each command, on retries, and as output streams
    pub(crate) fn process_jj_command_queue(
        &mut self,
        capture_views: bool,
        mut progress: impl FnMut(&[Arc<CommandOutput>], &[String], &str) -> Result<()>,
        mut run_effect: impl FnMut(Arc<JjEffect>) -> Result<Option<CommandResult>>,
    ) -> Result<()> {
        if self.queued_jj_commands.is_empty() {
            return Ok(());
        }
        let mut retried_stale = false;
        while let Some(cmd) = self.queued_jj_commands.pop_front() {
            let args = cmd.display_args(&self.global_args.repository);
            progress(&self.command_output, &args, "")?;
            let result = cmd.run(capture_views, &mut run_effect, |output| {
                progress(&self.command_output, &args, output)
            });
            let record = |output| {
                Arc::new(CommandOutput::Command {
                    args: args.into_owned(),
                    output,
                })
            };
            match result {
                Ok(None) => return self.cancelled(),
                Ok(Some(output)) => {
                    let is_update_stale = cmd.args() == ["workspace", "update-stale"];
                    if !is_update_stale {
                        retried_stale = false;
                    }
                    self.command_output.push(record(output));
                    if self.queued_jj_commands.is_empty()
                        && cmd.sync()
                        && let Err(err) = self.sync()
                    {
                        if retried_stale {
                            return Err(err);
                        }
                        retried_stale = true;
                        self.handle_error(err)?;
                    }
                }
                Err(JjCommandError::Other { err }) => return Err(err),
                Err(JjCommandError::Failed { stderr }) => {
                    self.command_output.push(record(stderr));
                    break;
                }
                Err(JjCommandError::StaleWorkspace { stderr }) => {
                    self.command_output.push(record(stderr));
                    if retried_stale {
                        break;
                    }
                    retried_stale = true;
                    let update_stale = cmd.update_stale();
                    self.queued_jj_commands.push_front(cmd);
                    self.queued_jj_commands.push_front(update_stale.into());
                }
            }
        }
        let output = std::mem::take(&mut self.command_output);
        self.clear();
        self.set_info(Some(Info::Commands(output)));
        Ok(())
    }
}

fn stale_workspace_stderr(err: anyhow::Error) -> Result<String> {
    match err.downcast::<JjCommandError>() {
        Ok(JjCommandError::StaleWorkspace { stderr }) => Ok(stderr),
        Ok(err) => Err(err.into()),
        Err(err) => Err(err),
    }
}
