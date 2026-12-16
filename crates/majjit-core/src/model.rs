use crate::{
    command::{
        AbandonMode, AbsorbMode, Command, DuplicateDestination, DuplicateDestinationType,
        GitFetchMode, GitPushMode, InterdiffMode, MetaeditAction, NewMode, NextPrevDirection,
        NextPrevMode, ParallelizeSource, RebaseDestination, RebaseDestinationType,
        RebaseSourceType, RestoreMode, RevertDestination, RevertDestinationType, RevertRevision,
        SetRevsetMode, SignAction, SimplifyParentsMode, SplitDestination, SplitDestinationType,
        SquashMode, ViewMode,
    },
    command_tree::CommandTree,
    log_tree::{Commit, JjLog, NodeId, NodeKind, VisibleNode},
    prompt::{Answer, Candidate, Prompt, PromptKind},
    shell_out::{GlobalArgs, JjCommand, JjCommandError, JjEffect, QueuedJjCommand},
};
use anyhow::Result;
use std::{
    path::{Path, PathBuf},
    process::Output,
    sync::Arc,
};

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

/// Feedback for the info area
pub enum Info<'a> {
    Message(&'a str),
    Error(&'a str),
    Commands {
        finished: &'a [CommandOutput],
        running: Option<&'a [String]>,
    },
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

enum InfoState {
    Message(String),
    Error(String),
    /// Output so far plus the next queued command
    Progress,
    Finished(Vec<CommandOutput>),
}

struct PendingPrompt {
    prompt: Prompt,
    on_submit: OnSubmit,
}

type OnSubmit = Box<dyn FnOnce(&mut Session, String) -> Result<()> + Send>;

#[derive(Debug)]
pub enum FileToOpen {
    WorkingCopy(PathBuf),
    Revision {
        path: PathBuf,
        change_id: String,
        commit_id: Arc<str>,
        contents: String,
    },
}

pub struct Session {
    global_args: GlobalArgs,
    revset: String,
    changes: Changes,
    pub command_tree: CommandTree,
    queued_jj_commands: Vec<QueuedJjCommand>,
    command_output: Vec<CommandOutput>,
    saved: Option<NodeId>,
    jj_log: JjLog,
    operation_id: Option<String>,
    selected: Option<NodeId>,
    info: Option<InfoState>,
    pending_prompt: Option<PendingPrompt>,
}

#[cfg(any(test, feature = "test-fixtures"))]
pub fn fixture() -> Result<Session> {
    let log = crate::log_tree::fixtures::expanded_log()?;
    let mut session = Session::with_log("demo".into(), "@ | root()".into(), log)?;
    session.reset_selection(None);
    Ok(session)
}

impl Session {
    pub fn new(repository: &str, revset: String) -> Result<Self> {
        let repository = JjCommand::jj_ensure_valid_repo(repository)?;
        let mut session = Self::with_log(repository, revset, JjLog::default())?;
        session.sync().or_else(|err| session.handle_error(err))?;
        Ok(session)
    }

    fn with_log(repository: String, revset: String, jj_log: JjLog) -> Result<Self> {
        Ok(Self {
            changes: Changes::default(),
            command_tree: CommandTree::new(),
            queued_jj_commands: Vec::new(),
            command_output: Vec::new(),
            saved: None,
            jj_log,
            operation_id: None,
            selected: None,
            info: None,
            pending_prompt: None,
            global_args: GlobalArgs::new(repository)?,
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

    pub fn info(&self) -> Option<Info<'_>> {
        Some(match self.info.as_ref()? {
            InfoState::Message(message) => Info::Message(message),
            InfoState::Error(error) => Info::Error(error),
            InfoState::Progress => Info::Commands {
                finished: &self.command_output,
                running: self.queued_jj_commands.first().map(QueuedJjCommand::args),
            },
            InfoState::Finished(output) => Info::Commands {
                finished: output,
                running: None,
            },
        })
    }

    pub fn dismiss_info(&mut self) {
        self.set_info(None);
    }

    fn set_info(&mut self, info: Option<InfoState>) {
        self.info = info;
        self.changes.info_changed = true;
    }

    fn show_message(&mut self, message: impl Into<String>) {
        self.set_info(Some(InfoState::Message(message.into())));
    }

    pub fn selected(&self) -> Option<&NodeId> {
        self.selected.as_ref()
    }

    pub fn select(&mut self, id: NodeId) {
        if self.jj_log.is_visible(&id) {
            self.selected = Some(id);
            self.changes.selection_changed = true;
        }
    }

    pub fn take_changes(&mut self) -> Changes {
        std::mem::take(&mut self.changes)
    }

    /// Return `Ok(None)` from `open` if the frontend cancels opening the file
    pub fn dispatch(
        &mut self,
        command: Command,
        open: impl FnOnce(FileToOpen) -> Result<Option<()>>,
    ) -> Result<()> {
        match command {
            Command::Refresh => self.refresh(),
            Command::ResetLogView => self.reset_log_view(),
            Command::SetRevset { mode } => {
                self.set_revset(mode);
                Ok(())
            }
            Command::ToggleIgnoreImmutable => {
                self.toggle_ignore_immutable();
                Ok(())
            }
            Command::SelectByBookmark => {
                self.select_by_bookmark();
                Ok(())
            }
            Command::SelectByDescription => {
                self.select_by_description();
                Ok(())
            }
            Command::SelectByTag => {
                self.select_by_tag();
                Ok(())
            }
            Command::SelectCurrentWorkingCopy => {
                self.select_current_working_copy();
                Ok(())
            }
            Command::SelectInRevset => {
                self.select_in_revset();
                Ok(())
            }
            Command::MoveIn => self.move_in(),
            Command::SelectParentNode => self.select_parent_node(),
            Command::MoveOut => self.move_out(),
            Command::ToggleLogListFold => self.toggle_current_fold(),
            Command::Abandon { mode } => self.jj_abandon(mode),
            Command::Absorb { mode } => self.jj_absorb(mode),
            Command::BookmarkCreate => self.jj_bookmark_create(),
            Command::BookmarkDelete => self.jj_bookmark_delete(),
            Command::BookmarkForget { include_remotes } => self.jj_bookmark_forget(include_remotes),
            Command::BookmarkAdvance { skip_empty } => self.jj_bookmark_advance(skip_empty),
            Command::BookmarkListAll => self.jj_bookmark_list_all(),
            Command::BookmarkListLocal => self.jj_bookmark_list_local(),
            Command::BookmarkListTracked => self.jj_bookmark_list_tracked(),
            Command::BookmarkListUntracked => self.jj_bookmark_list_untracked(),
            Command::BookmarkListConflicted => self.jj_bookmark_list_conflicted(),
            Command::BookmarkMove => self.jj_bookmark_move(),
            Command::BookmarkRename => self.jj_bookmark_rename(),
            Command::BookmarkSet => self.jj_bookmark_set(),
            Command::BookmarkTrack => self.jj_bookmark_track(),
            Command::BookmarkUntrack => self.jj_bookmark_untrack(),
            Command::Commit => self.jj_commit(),
            Command::Custom => self.jj_custom(),
            Command::Describe => self.jj_describe(),
            Command::DescribeInline => self.start_describe_input(),
            Command::ClearDescription => self.clear_description(),
            Command::Duplicate {
                destination_type,
                destination,
            } => self.jj_duplicate(destination_type, destination),
            Command::Edit => self.jj_edit(),
            Command::EditTarget => self.jj_edit_target(),
            Command::Evolog { patch } => self.jj_evolog(patch),
            Command::FileTrack => self.jj_file_track(),
            Command::FileUntrack => self.jj_file_untrack(),
            Command::GitFetch { mode } => self.jj_git_fetch(mode),
            Command::GitPush { mode } => self.jj_git_push(mode),
            Command::Interdiff { mode } => self.jj_interdiff(mode),
            Command::Metaedit { action } => self.jj_metaedit(action),
            Command::New { mode } => self.jj_new(mode),
            Command::NewAfterTrunkSync => self.jj_new_after_trunk_sync(),
            Command::NewAtTarget => self.jj_new_at_target(),
            Command::NewRevsets => self.jj_new_revsets(),
            Command::NextPrev {
                direction,
                mode,
                offset,
            } => self.jj_next_prev(direction, mode, offset),
            Command::Open => self.open_file(open),
            Command::Parallelize { source } => self.jj_parallelize(source),
            Command::Rebase {
                source_type,
                destination_type,
                destination,
            } => self.jj_rebase(source_type, destination_type, destination),
            Command::RebaseSelectedBranchOntoTrunk => self.jj_rebase_selected_branch_onto_trunk(),
            Command::RebaseSelectedBranchOntoTrunkSync => {
                self.jj_rebase_selected_branch_onto_trunk_sync()
            }
            Command::RebaseCustom => self.jj_rebase_custom(),
            Command::RebaseTargetFuzzy {
                source_type,
                destination_type,
            } => self.jj_rebase_target_fuzzy(source_type, destination_type),
            Command::Redo => self.jj_redo(),
            Command::Resolve => self.jj_resolve(),
            Command::Restore { mode } => self.jj_restore(mode),
            Command::Revert {
                revision,
                destination_type,
                destination,
            } => self.jj_revert(revision, destination_type, destination),
            Command::SaveSelection => self.save_selection(),
            Command::Sign { action, range } => self.jj_sign(action, range),
            Command::SimplifyParents { mode } => self.jj_simplify_parents(mode),
            Command::Squash { mode } => self.jj_squash(mode),
            Command::Split {
                destination_type,
                destination,
                parallel,
            } => self.jj_split(destination_type, destination, parallel),
            Command::SplitCustom => self.jj_split_custom(),
            Command::Status => self.jj_status(),
            Command::Undo => self.jj_undo(),
            Command::View { mode } => self.jj_view(mode),
            Command::WorkspaceAddPathOnly => self.jj_workspace_add_path_only(),
            Command::WorkspaceAddNamed => self.jj_workspace_add_named(),
            Command::WorkspaceForgetAtSelection => self.jj_workspace_forget_at_selection(),
            Command::WorkspaceForgetCurrent => self.jj_workspace_forget_current(),
            Command::WorkspaceForgetFuzzy => self.jj_workspace_forget_fuzzy(),
            Command::WorkspaceList => self.jj_workspace_list(),
            Command::WorkspaceRename => self.jj_workspace_rename(),
            Command::WorkspaceUpdateStale => self.jj_workspace_update_stale(),
        }
        .or_else(|err| self.handle_error(err))
    }

    fn reset_selection(&mut self, preferred_change: Option<&str>) {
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
        // operation cannot be mistaken for one already displayed.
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

    pub fn has_queued_jj_commands(&self) -> bool {
        !self.queued_jj_commands.is_empty()
    }

    fn toggle_ignore_immutable(&mut self) {
        self.global_args.ignore_immutable = !self.global_args.ignore_immutable;
    }

    fn selected_commit(&self) -> Option<&Commit> {
        self.jj_log.get_tree_commit(self.selected()?)
    }

    pub fn get_selected_change_id(&self) -> Option<&str> {
        Some(&self.selected_commit()?.change_id)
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

    pub fn saved(&self) -> Option<&NodeId> {
        self.saved.as_ref()
    }

    fn is_selected_working_copy(&self) -> bool {
        self.selected_commit()
            .is_some_and(|commit| commit.current_working_copy)
    }

    fn get_bookmark_names(&self) -> Result<Vec<String>> {
        let cmd = JjCommand::jj_bookmark_list_all_names(self.global_args.clone());
        let output = cmd.run()?;
        let mut names: Vec<String> = output
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    fn get_workspace_names(&self) -> Result<Vec<String>> {
        let cmd = JjCommand::jj_workspace_list_names(self.global_args.clone());
        let output = cmd.run()?;
        let mut names: Vec<String> = output
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    fn get_current_workspace_name(&self) -> Result<String> {
        let cmd = JjCommand::jj_workspace_list_current_name(self.global_args.clone());
        let output = cmd.run()?;
        Ok(output
            .lines()
            .map(|line| line.trim().to_string())
            .find(|s| !s.is_empty())
            .unwrap_or_default())
    }

    fn get_tracked_remote_bookmarks(&self) -> Result<Vec<String>> {
        let cmd = JjCommand::jj_bookmark_list_tracked_remote(self.global_args.clone());
        let output = cmd.run()?;
        let mut names: Vec<String> = output
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    fn get_untracked_remote_bookmarks(&self) -> Result<Vec<String>> {
        let cmd = JjCommand::jj_bookmark_list_untracked_remote(self.global_args.clone());
        let output = cmd.run()?;
        let mut names: Vec<String> = output
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    fn get_all_bookmark_display_names(&self) -> Result<Vec<String>> {
        let cmd = JjCommand::jj_bookmark_list_all_display(self.global_args.clone());
        let output = cmd.run()?;
        let names: Vec<String> = output
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Ok(names)
    }

    fn get_local_only_bookmark_names(&self) -> Result<Vec<String>> {
        let cmd = JjCommand::jj_bookmark_list_local_only_names(self.global_args.clone());
        let output = cmd.run()?;
        let names: Vec<String> = output
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Ok(names)
    }

    fn get_conflicted_bookmark_names(&self) -> Result<Vec<String>> {
        let cmd = JjCommand::jj_bookmark_list_conflicted_names(self.global_args.clone());
        let output = cmd.run()?;
        let names: Vec<String> = output
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Ok(names)
    }

    fn get_git_remote_names(&self) -> Result<Vec<String>> {
        let cmd = JjCommand::jj_git_remote_list(self.global_args.clone());
        let output = cmd.run()?;
        let remotes = output
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .map(|s| s.to_string())
            .collect();
        Ok(remotes)
    }

    fn get_file_list(&self) -> Result<Vec<String>> {
        let output = JjCommand::jj_file_list(self.global_args.clone()).run()?;
        Ok(output.split_terminator('\0').map(str::to_owned).collect())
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

    fn log_revset_candidates(&self, for_selection: bool) -> Vec<Candidate> {
        let mut candidates: Vec<Candidate> = Vec::new();

        for commit in self.jj_log.commits() {
            let target = for_selection.then(|| commit.commit_id.clone());
            for display in [commit.change_id.as_str(), commit.commit_id.as_ref()]
                .into_iter()
                .chain(
                    commit
                        .bookmarks
                        .iter()
                        .chain(&commit.tags)
                        .chain(&commit.workspaces)
                        .map(String::as_str),
                )
            {
                candidates.push(Candidate {
                    display: display.to_owned(),
                    target: target.clone(),
                });
            }
        }

        candidates
    }

    fn select_in_revset(&mut self) {
        let candidates = self.log_revset_candidates(true);
        self.start_selection(
            "Select",
            candidates,
            Self::apply_select_in_revset_from_input,
        );
    }

    fn select_by_description(&mut self) {
        let mut candidates: Vec<Candidate> = Vec::new();

        for commit in self.jj_log.commits() {
            let Some(description) = &commit.description_first_line else {
                continue;
            };
            candidates.push(Candidate {
                display: description.clone(),
                target: Some(commit.commit_id.clone()),
            });
        }

        self.start_selection(
            "Select",
            candidates,
            Self::apply_select_in_revset_from_input,
        );
    }

    fn select_by_bookmark(&mut self) {
        let mut candidates: Vec<Candidate> = Vec::new();

        for commit in self.jj_log.commits() {
            let target = Some(commit.commit_id.clone());
            for bookmark in &commit.bookmarks {
                candidates.push(Candidate {
                    display: bookmark.clone(),
                    target: target.clone(),
                });
            }
        }

        self.start_selection(
            "Select",
            candidates,
            Self::apply_select_in_revset_from_input,
        );
    }

    fn select_by_tag(&mut self) {
        let mut candidates: Vec<Candidate> = Vec::new();

        for commit in self.jj_log.commits() {
            let target = Some(commit.commit_id.clone());
            for tag in &commit.tags {
                candidates.push(Candidate {
                    display: tag.clone(),
                    target: target.clone(),
                });
            }
        }

        self.start_selection(
            "Select",
            candidates,
            Self::apply_select_in_revset_from_input,
        );
    }

    fn select_parent_node(&mut self) -> Result<()> {
        if let Some(parent) = self.selected().and_then(NodeId::parent) {
            self.select(parent);
        }
        Ok(())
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

    pub fn clear(&mut self) {
        self.changes.cleared = true;
        self.pending_prompt = None;
        self.set_info(None);
        self.saved = None;
        self.command_tree.clear();
        self.queued_jj_commands.clear();
        self.command_output.clear();
    }

    /// User cancelled an action (e.g., closed editor without entering input).
    fn cancelled(&mut self) -> Result<()> {
        self.show_message("Cancelled");
        Ok(())
    }

    /// The selected or saved change is invalid for this operation (e.g., no
    /// change selected, or the saved selection from a two-step command is missing).
    fn invalid_selection(&mut self) -> Result<()> {
        self.show_message("Invalid selection");
        Ok(())
    }

    pub(crate) fn display_error_lines(&mut self, err: &anyhow::Error) {
        self.set_info(Some(InfoState::Error(err.to_string())));
    }

    pub fn prompt(&self) -> Option<&Prompt> {
        self.pending_prompt.as_ref().map(|pending| &pending.prompt)
    }

    fn start_prompt(
        &mut self,
        title: &'static str,
        kind: PromptKind,
        on_submit: impl FnOnce(&mut Session, String) -> Result<()> + Send + 'static,
    ) {
        self.set_info(None);
        self.pending_prompt = Some(PendingPrompt {
            prompt: Prompt { title, kind },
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
        on_submit: impl FnOnce(&mut Session, String) -> Result<()> + Send + 'static,
    ) {
        if candidates.is_empty() {
            self.start_text_prompt(title, "", on_submit);
            return;
        }
        candidates.sort_by(|a, b| b.display.cmp(&a.display));
        candidates.dedup();
        self.start_prompt(
            title,
            PromptKind::Select {
                candidates: candidates.into(),
            },
            on_submit,
        );
    }

    pub fn submit_prompt(&mut self, answer: Option<Answer>) -> Result<()> {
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

    fn apply_set_revset_from_input(&mut self, new_revset: String) -> Result<()> {
        let old_revset = self.revset.clone();
        self.revset = new_revset;

        match self.sync() {
            Err(err) => {
                self.display_error_lines(&err);
                self.revset = old_revset;
            }
            Ok(()) => {
                self.show_message(format!("Revset set to '{}'", self.revset));
            }
        }
        Ok(())
    }

    fn set_revset(&mut self, mode: SetRevsetMode) {
        match mode {
            SetRevsetMode::Custom => {
                self.start_text_prompt(
                    "Revset",
                    self.revset.clone(),
                    Self::apply_set_revset_from_input,
                );
            }
            SetRevsetMode::Default => {
                let _ = self.apply_set_revset_from_input(DEFAULT_REVSET.to_string());
            }
            SetRevsetMode::JjDefault => {
                match JjCommand::jj_config_get_revsets_log(&self.global_args) {
                    Ok(revset) => {
                        let _ = self.apply_set_revset_from_input(revset);
                    }
                    Err(err) => {
                        self.display_error_lines(&anyhow::anyhow!("{}", err));
                    }
                }
            }
            SetRevsetMode::All => {
                let _ = self.apply_set_revset_from_input("all()".to_string());
            }
            SetRevsetMode::Mutable => {
                let _ = self.apply_set_revset_from_input("mutable()".to_string());
            }
            SetRevsetMode::Stack => {
                let _ = self.apply_set_revset_from_input(
                    "local_trunk() | (local_trunk()..@)::".to_string(),
                );
            }
            SetRevsetMode::Conflicts => {
                let _ = self.apply_set_revset_from_input("conflicts()".to_string());
            }
            SetRevsetMode::WorkingCopyAncestry => {
                let _ = self.apply_set_revset_from_input("::@".to_string());
            }
            SetRevsetMode::Mine => {
                let _ = self.apply_set_revset_from_input("mine()".to_string());
            }
            SetRevsetMode::Bookmarks => {
                let _ = self.apply_set_revset_from_input(
                    "bookmarks() | remote_bookmarks() | tags()".to_string(),
                );
            }
            SetRevsetMode::Recent => {
                let _ = self.apply_set_revset_from_input(
                    "committer_date(after:\"1 week ago\")".to_string(),
                );
            }
        }
    }

    fn start_describe_input(&mut self) -> Result<()> {
        let Some(commit) = self.selected_commit() else {
            return self.invalid_selection();
        };
        let change_id = commit.change_id.clone();
        let initial = commit.description_first_line.clone().unwrap_or_default();
        self.start_text_prompt("Describe", initial, move |model, message| {
            let cmd = JjCommand::jj_describe_with_message(
                &change_id,
                &message,
                model.global_args.clone(),
            );
            model.queue_jj_command(cmd)
        });
        Ok(())
    }

    fn clear_description(&mut self) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let cmd = JjCommand::jj_describe_with_message(change_id, "", self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn apply_select_in_revset_from_input(&mut self, commit_id: String) -> Result<()> {
        self.select(NodeId::commit(commit_id.into()));
        Ok(())
    }

    fn save_selection(&mut self) -> Result<()> {
        if self.selected_commit().is_none() {
            self.clear();
            return self.invalid_selection();
        }
        self.saved = self.selected.clone();
        Ok(())
    }

    fn open_file(&mut self, open: impl FnOnce(FileToOpen) -> Result<Option<()>>) -> Result<()> {
        let (Some(commit), Some(file_path)) =
            (self.selected_commit(), self.get_selected_file_path())
        else {
            return self.invalid_selection();
        };

        let file = if commit.current_working_copy {
            FileToOpen::WorkingCopy(Path::new(&self.global_args.repository).join(file_path))
        } else {
            FileToOpen::Revision {
                path: file_path.into(),
                change_id: commit.change_id.clone(),
                commit_id: commit.commit_id.clone(),
                contents: JjCommand::jj_file_show(
                    &commit.commit_id,
                    file_path,
                    self.global_args.clone(),
                )
                .run()?,
            }
        };
        if open(file)?.is_none() {
            self.clear();
            return self.cancelled();
        }
        self.show_message(if commit.current_working_copy {
            format!("Opened {file_path}")
        } else {
            format!("Opened {file_path} @ {} (read-only copy)", commit.change_id)
        });
        Ok(())
    }

    fn jj_abandon(&mut self, mode: AbandonMode) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let mode = match mode {
            AbandonMode::Default => None,
            AbandonMode::RetainBookmarks => Some("--retain-bookmarks"),
            AbandonMode::RestoreDescendants => Some("--restore-descendants"),
        };
        let cmd = JjCommand::jj_abandon(change_id, mode, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_absorb(&mut self, mode: AbsorbMode) -> Result<()> {
        let (from_change_id, maybe_into_change_id, maybe_file_path) = match mode {
            AbsorbMode::Default => {
                let Some(from_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (from_change_id, None, self.get_selected_file_path())
            }
            AbsorbMode::Into => {
                let Some(from_change_id) = self.get_saved_change_id() else {
                    return self.invalid_selection();
                };
                let Some(into_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (
                    from_change_id,
                    Some(into_change_id),
                    self.get_saved_file_path(),
                )
            }
        };

        let cmd = JjCommand::jj_absorb(
            from_change_id,
            maybe_into_change_id,
            maybe_file_path,
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    fn jj_bookmark_create(&mut self) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id().map(str::to_owned) else {
            return self.invalid_selection();
        };
        self.start_text_prompt("Bookmark create", "", move |model, names| {
            let cmd = JjCommand::jj_bookmark_create(&names, &change_id, model.global_args.clone());
            model.queue_jj_command(cmd)
        });
        Ok(())
    }

    fn apply_bookmark_delete_from_input(&mut self, bookmark_names: String) -> Result<()> {
        let cmd = JjCommand::jj_bookmark_delete(&bookmark_names, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_bookmark_delete(&mut self) -> Result<()> {
        let bookmarks = self.get_bookmark_names()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection(
            "Bookmark delete",
            candidates,
            Self::apply_bookmark_delete_from_input,
        );
        Ok(())
    }

    fn apply_bookmark_forget_from_input(
        &mut self,
        bookmark_names: String,
        include_remotes: bool,
    ) -> Result<()> {
        let cmd = JjCommand::jj_bookmark_forget(
            &bookmark_names,
            include_remotes,
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    fn jj_bookmark_forget(&mut self, include_remotes: bool) -> Result<()> {
        let bookmarks = self.get_bookmark_names()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection("Bookmark forget", candidates, move |model, names| {
            model.apply_bookmark_forget_from_input(names, include_remotes)
        });
        Ok(())
    }

    fn jj_bookmark_advance(&mut self, skip_empty: bool) -> Result<()> {
        let Some(to_change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let cmd =
            JjCommand::jj_bookmark_advance(to_change_id, skip_empty, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_bookmark_move(&mut self) -> Result<()> {
        let Some(from_change_id) = self.get_saved_change_id() else {
            return self.invalid_selection();
        };
        let Some(to_change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let cmd =
            JjCommand::jj_bookmark_move(from_change_id, to_change_id, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn apply_bookmark_rename_from_input(
        &mut self,
        old_bookmark_name: String,
        new_bookmark_name: String,
    ) -> Result<()> {
        let cmd = JjCommand::jj_bookmark_rename(
            &old_bookmark_name,
            &new_bookmark_name,
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    fn jj_bookmark_rename(&mut self) -> Result<()> {
        let bookmarks = self.get_bookmark_names()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection("Bookmark rename from", candidates, |model, old_name| {
            model.start_text_prompt("Bookmark to", "", move |model, new_name| {
                model.apply_bookmark_rename_from_input(old_name, new_name)
            });
            Ok(())
        });
        Ok(())
    }

    fn jj_bookmark_set(&mut self) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id().map(str::to_owned) else {
            return self.invalid_selection();
        };
        let bookmarks = self.get_bookmark_names()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection("Bookmark set", candidates, move |model, names| {
            let cmd = JjCommand::jj_bookmark_set(&names, &change_id, model.global_args.clone());
            model.queue_jj_command(cmd)
        });
        Ok(())
    }

    fn apply_bookmark_track_from_input(&mut self, bookmark_at_remote: String) -> Result<()> {
        let cmd = JjCommand::jj_bookmark_track(&bookmark_at_remote, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_bookmark_track(&mut self) -> Result<()> {
        let bookmarks = self.get_untracked_remote_bookmarks()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection(
            "Bookmark track",
            candidates,
            Self::apply_bookmark_track_from_input,
        );
        Ok(())
    }

    fn apply_bookmark_untrack_from_input(&mut self, bookmark_at_remote: String) -> Result<()> {
        let cmd = JjCommand::jj_bookmark_untrack(&bookmark_at_remote, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_bookmark_untrack(&mut self) -> Result<()> {
        let bookmarks = self.get_tracked_remote_bookmarks()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection(
            "Bookmark untrack",
            candidates,
            Self::apply_bookmark_untrack_from_input,
        );
        Ok(())
    }

    fn jj_bookmark_list_all(&mut self) -> Result<()> {
        let bookmarks = self.get_all_bookmark_display_names()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection("Bookmarks (all)", candidates, |_, _| Ok(()));
        Ok(())
    }

    fn jj_bookmark_list_local(&mut self) -> Result<()> {
        let bookmarks = self.get_local_only_bookmark_names()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection("Bookmarks (local)", candidates, |_, _| Ok(()));
        Ok(())
    }

    fn jj_bookmark_list_tracked(&mut self) -> Result<()> {
        let bookmarks = self.get_tracked_remote_bookmarks()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection("Bookmarks (tracked remote)", candidates, |_, _| Ok(()));
        Ok(())
    }

    fn jj_bookmark_list_untracked(&mut self) -> Result<()> {
        let bookmarks = self.get_untracked_remote_bookmarks()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection("Bookmarks (untracked remote)", candidates, |_, _| Ok(()));
        Ok(())
    }

    fn jj_bookmark_list_conflicted(&mut self) -> Result<()> {
        let bookmarks = self.get_conflicted_bookmark_names()?;
        let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
        self.start_selection("Bookmarks (conflicted)", candidates, |_, _| Ok(()));
        Ok(())
    }

    fn jj_commit(&mut self) -> Result<()> {
        let maybe_file_path = self.get_selected_file_path();
        let cmd = JjEffect::jj_commit(maybe_file_path, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_describe(&mut self) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let cmd = JjEffect::jj_describe(change_id, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_duplicate(
        &mut self,
        destination_type: DuplicateDestinationType,
        destination: DuplicateDestination,
    ) -> Result<()> {
        let destination_type = match destination_type {
            DuplicateDestinationType::Default => None,
            DuplicateDestinationType::Onto => Some("--onto"),
            DuplicateDestinationType::InsertAfter => Some("--insert-after"),
            DuplicateDestinationType::InsertBefore => Some("--insert-before"),
        };

        let change_id = if destination_type.is_some() {
            let Some(change_id) = self.get_saved_change_id() else {
                return self.invalid_selection();
            };
            change_id
        } else {
            let Some(change_id) = self.get_selected_change_id() else {
                return self.invalid_selection();
            };
            change_id
        };

        let destination = match destination {
            DuplicateDestination::Default => None,
            DuplicateDestination::Selection => {
                let Some(dest_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                Some(dest_change_id)
            }
        };

        let cmd = JjCommand::jj_duplicate(
            change_id,
            destination_type,
            destination,
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    fn jj_edit(&mut self) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let cmd = JjCommand::jj_edit(change_id, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn apply_edit_target_from_input(&mut self, target: String) -> Result<()> {
        let cmd = JjCommand::jj_edit(&target, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_edit_target(&mut self) -> Result<()> {
        let candidates = self.log_revset_candidates(false);
        self.start_selection("Edit", candidates, Self::apply_edit_target_from_input);
        Ok(())
    }

    fn jj_evolog(&mut self, patch: bool) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let cmd = JjEffect::jj_evolog(change_id, patch, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn apply_file_track_from_input(&mut self, file_path: String) -> Result<()> {
        let cmd = JjCommand::jj_file_track(&file_path, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_file_track(&mut self) -> Result<()> {
        let files = self.get_file_list()?;
        let candidates = files.into_iter().map(Candidate::from_display).collect();
        self.start_selection("File track", candidates, Self::apply_file_track_from_input);
        Ok(())
    }

    fn jj_file_untrack(&mut self) -> Result<()> {
        let Some(file_path) = self.get_selected_file_path() else {
            return self.invalid_selection();
        };
        if !self.is_selected_working_copy() {
            return self.invalid_selection();
        }
        let cmd = JjCommand::jj_file_untrack(file_path, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn apply_git_fetch_from_input(&mut self, flag: Option<&str>, value: String) -> Result<()> {
        let cmd = JjCommand::jj_git_fetch(flag, Some(&value), self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_git_fetch(&mut self, mode: GitFetchMode) -> Result<()> {
        let (flag, value): (Option<&str>, Option<String>) = match mode {
            GitFetchMode::Default => (None, None),
            GitFetchMode::AllRemotes => (Some("--all-remotes"), None),
            GitFetchMode::Tracked => (Some("--tracked"), None),
            GitFetchMode::Branch => {
                let bookmarks = self.get_bookmark_names()?;
                let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
                self.start_selection("Fetch branch", candidates, |model, branch| {
                    model.apply_git_fetch_from_input(Some("-b"), branch)
                });
                return Ok(());
            }
            GitFetchMode::Remote => {
                let remotes = self.get_git_remote_names()?;
                let candidates = remotes.into_iter().map(Candidate::from_display).collect();
                self.start_selection("Fetch remote", candidates, |model, remote| {
                    model.apply_git_fetch_from_input(Some("--remote"), remote)
                });
                return Ok(());
            }
        };
        let cmd = JjCommand::jj_git_fetch(flag, value.as_deref(), self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn apply_git_push_named_from_input(
        &mut self,
        change_id: String,
        bookmark_name: String,
    ) -> Result<()> {
        let value = format!("{}={}", bookmark_name, change_id);
        let cmd = JjCommand::jj_git_push(Some("--named"), Some(&value), self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn apply_git_push_from_input(&mut self, flag: Option<&str>, value: String) -> Result<()> {
        let cmd = JjCommand::jj_git_push(flag, Some(&value), self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_git_push(&mut self, mode: GitPushMode) -> Result<()> {
        let (flag, value) = match mode {
            GitPushMode::Default => (None, None),
            GitPushMode::All => (Some("--all"), None),
            GitPushMode::Tracked => (Some("--tracked"), None),
            GitPushMode::Deleted => (Some("--deleted"), None),
            GitPushMode::Revision => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (Some("-r"), Some(change_id.to_string()))
            }
            GitPushMode::Change => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (Some("-c"), Some(change_id.to_string()))
            }
            GitPushMode::Named => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                let change_id = change_id.to_string();
                self.start_text_prompt("Bookmark name", "", move |model, name| {
                    model.apply_git_push_named_from_input(change_id, name)
                });
                return Ok(());
            }
            GitPushMode::Bookmark => {
                let bookmarks = self.get_bookmark_names()?;
                let candidates = bookmarks.into_iter().map(Candidate::from_display).collect();
                self.start_selection("Push bookmark", candidates, |model, bookmark| {
                    model.apply_git_push_from_input(Some("-b"), bookmark)
                });
                return Ok(());
            }
        };
        let cmd = JjCommand::jj_git_push(flag, value.as_deref(), self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_interdiff(&mut self, mode: InterdiffMode) -> Result<()> {
        let (from, to, maybe_file_path) = match mode {
            InterdiffMode::FromSelection => {
                let Some(from_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (from_change_id, "@", self.get_selected_file_path())
            }
            InterdiffMode::FromSelectionToDestination => {
                let Some(from_change_id) = self.get_saved_change_id() else {
                    return self.invalid_selection();
                };
                let Some(to_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (from_change_id, to_change_id, self.get_saved_file_path())
            }
            InterdiffMode::ToSelection => {
                let Some(to_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                ("@", to_change_id, self.get_selected_file_path())
            }
        };

        let cmd = JjEffect::jj_interdiff(from, to, maybe_file_path, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn apply_metaedit_from_input(
        &mut self,
        change_id: String,
        flag: &str,
        value: String,
    ) -> Result<()> {
        let cmd = JjCommand::jj_metaedit(&change_id, flag, Some(&value), self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_metaedit(&mut self, action: MetaeditAction) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };

        let (flag, value): (&str, Option<String>) = match action {
            MetaeditAction::UpdateChangeId => ("--update-change-id", None),
            MetaeditAction::UpdateAuthorTimestamp => ("--update-author-timestamp", None),
            MetaeditAction::UpdateAuthor => ("--update-author", None),
            MetaeditAction::ForceRewrite => ("--force-rewrite", None),
            MetaeditAction::SetAuthor => {
                let change_id = change_id.to_string();
                self.start_text_prompt("Author", "", move |model, author| {
                    model.apply_metaedit_from_input(change_id, "--author", author)
                });
                return Ok(());
            }
            MetaeditAction::SetAuthorTimestamp => {
                let change_id = change_id.to_string();
                self.start_text_prompt("Author timestamp", "", move |model, timestamp| {
                    model.apply_metaedit_from_input(change_id, "--author-timestamp", timestamp)
                });
                return Ok(());
            }
        };

        let cmd =
            JjCommand::jj_metaedit(change_id, flag, value.as_deref(), self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_new(&mut self, mode: NewMode) -> Result<()> {
        let cmd = match mode {
            NewMode::Default => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                JjCommand::jj_new(change_id, &[], self.global_args.clone())
            }
            NewMode::AfterTrunk => {
                JjCommand::jj_new("local_trunk()", &[], self.global_args.clone())
            }
            NewMode::Before => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                JjCommand::jj_new(
                    change_id,
                    &["--no-edit", "--insert-before"],
                    self.global_args.clone(),
                )
            }
            NewMode::InsertAfter => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                JjCommand::jj_new(change_id, &["--insert-after"], self.global_args.clone())
            }
        };
        self.queue_jj_command(cmd)
    }

    fn jj_new_after_trunk_sync(&mut self) -> Result<()> {
        let fetch_cmd = JjCommand::jj_git_fetch(None, None, self.global_args.clone());
        let new_cmd = JjCommand::jj_new("local_trunk()", &[], self.global_args.clone());
        self.queue_jj_commands(vec![fetch_cmd.into(), new_cmd.into()])
    }

    fn jj_new_at_target(&mut self) -> Result<()> {
        let candidates = self.log_revset_candidates(false);
        self.start_selection("New after", candidates, Self::apply_new_from_input);
        Ok(())
    }

    fn apply_new_from_input(&mut self, value: String) -> Result<()> {
        let cmd = JjCommand::jj_new(&value, &[], self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_new_revsets(&mut self) -> Result<()> {
        self.start_text_prompt("Revsets", "", Self::apply_new_from_input);
        Ok(())
    }

    fn apply_next_prev_from_input(
        &mut self,
        direction: NextPrevDirection,
        mode: NextPrevMode,
        offset: String,
    ) -> Result<()> {
        let mode = match mode {
            NextPrevMode::Conflict => Some("--conflict"),
            NextPrevMode::Default => None,
            NextPrevMode::Edit => Some("--edit"),
            NextPrevMode::NoEdit => Some("--no-edit"),
        };

        let direction = match direction {
            NextPrevDirection::Next => "next",
            NextPrevDirection::Prev => "prev",
        };
        let cmd = JjCommand::jj_next_prev(direction, mode, Some(&offset), self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_next_prev(
        &mut self,
        direction: NextPrevDirection,
        mode: NextPrevMode,
        offset: bool,
    ) -> Result<()> {
        if offset {
            self.start_text_prompt("Offset", "", move |model, offset| {
                model.apply_next_prev_from_input(direction, mode, offset)
            });
            return Ok(());
        }

        let mode = match mode {
            NextPrevMode::Conflict => Some("--conflict"),
            NextPrevMode::Default => None,
            NextPrevMode::Edit => Some("--edit"),
            NextPrevMode::NoEdit => Some("--no-edit"),
        };

        let direction = match direction {
            NextPrevDirection::Next => "next",
            NextPrevDirection::Prev => "prev",
        };
        let cmd = JjCommand::jj_next_prev(direction, mode, None, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn apply_parallelize_from_input(&mut self, revset: String) -> Result<()> {
        let cmd = JjCommand::jj_parallelize(&revset, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_parallelize(&mut self, source: ParallelizeSource) -> Result<()> {
        let revset = match source {
            ParallelizeSource::Range => {
                let Some(from_change_id) = self.get_saved_change_id() else {
                    return self.invalid_selection();
                };
                let Some(to_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                format!("{}::{}", from_change_id, to_change_id)
            }
            ParallelizeSource::Revset => {
                self.start_text_prompt(
                    "Parallelize revset",
                    "",
                    Self::apply_parallelize_from_input,
                );
                return Ok(());
            }
            ParallelizeSource::Selection => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                format!("{}-::{}", change_id, change_id)
            }
        };
        let cmd = JjCommand::jj_parallelize(&revset, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_rebase(
        &mut self,
        source_type: RebaseSourceType,
        destination_type: RebaseDestinationType,
        destination: RebaseDestination,
    ) -> Result<()> {
        let Some(source_change_id) = self.get_saved_change_id() else {
            return self.invalid_selection();
        };
        let source_type = match source_type {
            RebaseSourceType::Branch => "--branch",
            RebaseSourceType::Source => "--source",
            RebaseSourceType::Revisions => "--revisions",
        };
        let destination_type = match destination_type {
            RebaseDestinationType::InsertAfter => "--insert-after",
            RebaseDestinationType::InsertBefore => "--insert-before",
            RebaseDestinationType::Onto => "--onto",
        };
        let destination = match destination {
            RebaseDestination::Selection => {
                let Some(dest_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                dest_change_id
            }
            RebaseDestination::Trunk => "local_trunk()",
            RebaseDestination::Current => "@",
        };

        let cmd = JjCommand::jj_rebase(
            source_type,
            source_change_id,
            destination_type,
            destination,
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    fn jj_rebase_target_fuzzy(
        &mut self,
        source_type: RebaseSourceType,
        destination_type: RebaseDestinationType,
    ) -> Result<()> {
        let candidates = self.log_revset_candidates(false);
        self.start_selection("Rebase target", candidates, move |model, destination| {
            model.apply_rebase_target_from_input(source_type, destination_type, destination)
        });
        Ok(())
    }

    fn apply_rebase_custom_from_input(&mut self, args: String) -> Result<()> {
        let cmd = JjCommand::jj_raw(&format!("rebase {args}"), self.global_args.clone())?;
        self.queue_jj_command(cmd)
    }

    fn apply_custom_from_input(&mut self, args: String) -> Result<()> {
        let cmd = JjCommand::jj_raw(&args, self.global_args.clone())?;
        self.queue_jj_command(cmd)
    }

    fn jj_custom(&mut self) -> Result<()> {
        self.start_text_prompt("Jj args", "", Self::apply_custom_from_input);
        Ok(())
    }

    fn jj_rebase_custom(&mut self) -> Result<()> {
        self.start_text_prompt("Rebase args", "", Self::apply_rebase_custom_from_input);
        Ok(())
    }

    fn apply_rebase_target_from_input(
        &mut self,
        source_type: RebaseSourceType,
        destination_type: RebaseDestinationType,
        destination: String,
    ) -> Result<()> {
        let Some(source_change_id) = self.get_saved_change_id() else {
            return self.invalid_selection();
        };
        let source_type = match source_type {
            RebaseSourceType::Branch => "--branch",
            RebaseSourceType::Source => "--source",
            RebaseSourceType::Revisions => "--revisions",
        };
        let destination_type = match destination_type {
            RebaseDestinationType::InsertAfter => "--insert-after",
            RebaseDestinationType::InsertBefore => "--insert-before",
            RebaseDestinationType::Onto => "--onto",
        };
        let cmd = JjCommand::jj_rebase(
            source_type,
            source_change_id,
            destination_type,
            &destination,
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    fn jj_rebase_selected_branch_onto_trunk(&mut self) -> Result<()> {
        let Some(source_change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };

        let cmd = JjCommand::jj_rebase(
            "--branch",
            source_change_id,
            "--onto",
            "local_trunk()",
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    fn jj_rebase_selected_branch_onto_trunk_sync(&mut self) -> Result<()> {
        let Some(source_change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };

        let fetch_cmd = JjCommand::jj_git_fetch(None, None, self.global_args.clone());
        let rebase_cmd = JjCommand::jj_rebase(
            "--branch",
            source_change_id,
            "--onto",
            "local_trunk()",
            self.global_args.clone(),
        );
        self.queue_jj_commands(vec![fetch_cmd.into(), rebase_cmd.into()])
    }

    fn jj_redo(&mut self) -> Result<()> {
        let cmd = JjCommand::jj_redo(self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_resolve(&mut self) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let maybe_file_path = self.get_selected_file_path();
        let cmd = JjEffect::jj_resolve(change_id, maybe_file_path, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_restore(&mut self, mode: RestoreMode) -> Result<()> {
        let (flags, maybe_file_path) = match mode {
            RestoreMode::ChangesIn => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (
                    vec!["--changes-in", change_id],
                    self.get_selected_file_path(),
                )
            }
            RestoreMode::ChangesInRestoreDescendants => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (
                    vec!["--changes-in", change_id, "--restore-descendants"],
                    self.get_selected_file_path(),
                )
            }
            RestoreMode::From => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (vec!["--from", change_id], self.get_selected_file_path())
            }
            RestoreMode::Into => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (vec!["--into", change_id], self.get_selected_file_path())
            }
            RestoreMode::FromInto => {
                let Some(from_change_id) = self.get_saved_change_id() else {
                    return self.invalid_selection();
                };
                let Some(into_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                (
                    vec!["--from", from_change_id, "--into", into_change_id],
                    self.get_saved_file_path(),
                )
            }
        };

        let cmd = JjCommand::jj_restore(&flags, maybe_file_path, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_revert(
        &mut self,
        revision: RevertRevision,
        destination_type: RevertDestinationType,
        destination: RevertDestination,
    ) -> Result<()> {
        let revision = match revision {
            RevertRevision::Saved => {
                let Some(revision) = self.get_saved_change_id() else {
                    return self.invalid_selection();
                };
                revision
            }
            RevertRevision::Selection => {
                let Some(revision) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                revision
            }
        };
        let destination_type = match destination_type {
            RevertDestinationType::Onto => "--onto",
            RevertDestinationType::InsertAfter => "--insert-after",
            RevertDestinationType::InsertBefore => "--insert-before",
        };
        let destination = match destination {
            RevertDestination::Current => "@",
            RevertDestination::Selection => {
                let Some(destination) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                destination
            }
        };

        let cmd = JjCommand::jj_revert(
            revision,
            destination_type,
            destination,
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    fn jj_sign(&mut self, action: SignAction, range: bool) -> Result<()> {
        let revset = if range {
            let Some(from_change_id) = self.get_saved_change_id() else {
                return self.invalid_selection();
            };
            let Some(to_change_id) = self.get_selected_change_id() else {
                return self.invalid_selection();
            };
            format!("{}::{}", from_change_id, to_change_id)
        } else {
            let Some(change_id) = self.get_selected_change_id() else {
                return self.invalid_selection();
            };
            change_id.to_string()
        };

        let action = match action {
            SignAction::Sign => "sign",
            SignAction::Unsign => "unsign",
        };
        let cmd = JjCommand::jj_sign(action, &revset, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_simplify_parents(&mut self, mode: SimplifyParentsMode) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let mode = match mode {
            SimplifyParentsMode::Revisions => "-r",
            SimplifyParentsMode::Source => "-s",
        };
        let cmd = JjCommand::jj_simplify_parents(change_id, mode, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_squash(&mut self, mode: SquashMode) -> Result<()> {
        let cmd: QueuedJjCommand = match mode {
            SquashMode::Default => {
                let Some(commit) = self.selected_commit() else {
                    return self.invalid_selection();
                };
                let maybe_file_path = self.get_selected_file_path();

                if commit.description_first_line.is_none() {
                    JjCommand::jj_squash(
                        &commit.change_id,
                        maybe_file_path,
                        self.global_args.clone(),
                    )
                    .into()
                } else {
                    JjEffect::jj_squash(
                        &commit.change_id,
                        maybe_file_path,
                        self.global_args.clone(),
                    )
                    .into()
                }
            }
            SquashMode::Into => {
                let Some(from_change_id) = self.get_saved_change_id() else {
                    return self.invalid_selection();
                };
                let maybe_file_path = self.get_saved_file_path();
                let Some(into_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                JjEffect::jj_squash_into(
                    from_change_id,
                    into_change_id,
                    maybe_file_path,
                    self.global_args.clone(),
                )
                .into()
            }
        };

        self.queue_jj_command(cmd)
    }

    fn apply_split_custom_from_input(&mut self, args: String) -> Result<()> {
        let cmd = JjEffect::jj_raw(&format!("split {args}"), self.global_args.clone())?;
        self.queue_jj_command(cmd)
    }

    fn jj_split(
        &mut self,
        destination_type: SplitDestinationType,
        destination: SplitDestination,
        parallel: bool,
    ) -> Result<()> {
        let (change_id, destination_type) = match destination_type {
            SplitDestinationType::Default => (self.get_selected_change_id(), None),
            SplitDestinationType::InsertAfter => {
                (self.get_saved_change_id(), Some("--insert-after"))
            }
            SplitDestinationType::InsertBefore => {
                (self.get_saved_change_id(), Some("--insert-before"))
            }
            SplitDestinationType::Onto => (self.get_saved_change_id(), Some("--onto")),
        };
        let Some(change_id) = change_id else {
            return self.invalid_selection();
        };
        let destination = match destination {
            SplitDestination::Default => None,
            SplitDestination::Selection => {
                let Some(destination) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                Some(destination)
            }
        };

        let cmd = JjEffect::jj_split(
            change_id,
            destination_type,
            destination,
            parallel,
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    fn jj_split_custom(&mut self) -> Result<()> {
        self.start_text_prompt("Split args", "", Self::apply_split_custom_from_input);
        Ok(())
    }

    fn jj_status(&mut self) -> Result<()> {
        let cmd = JjEffect::jj_status(self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_undo(&mut self) -> Result<()> {
        let cmd = JjCommand::jj_undo(self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_view(&mut self, mode: ViewMode) -> Result<()> {
        let cmd = match mode {
            ViewMode::Default => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                match self.get_selected_file_path() {
                    Some(file_path) => {
                        JjEffect::jj_diff_file(change_id, file_path, self.global_args.clone())
                    }
                    None => JjEffect::jj_show(change_id, self.global_args.clone()),
                }
            }
            ViewMode::FromSelection => {
                let Some(from_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                let file = self.get_selected_file_path();
                JjEffect::jj_diff_from_to(from_change_id, "@", file, self.global_args.clone())
            }
            ViewMode::FromSelectionToDestination => {
                let Some(from_change_id) = self.get_saved_change_id() else {
                    return self.invalid_selection();
                };
                let Some(to_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                let file = self.get_selected_file_path();
                JjEffect::jj_diff_from_to(
                    from_change_id,
                    to_change_id,
                    file,
                    self.global_args.clone(),
                )
            }
            ViewMode::FromTrunkToSelection => {
                let Some(to_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                let file = self.get_selected_file_path();
                JjEffect::jj_diff_from_to(
                    "local_trunk()",
                    to_change_id,
                    file,
                    self.global_args.clone(),
                )
            }
            ViewMode::ToSelection => {
                let Some(to_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                let file = self.get_selected_file_path();
                JjEffect::jj_diff_from_to("@", to_change_id, file, self.global_args.clone())
            }
        };
        self.queue_jj_command(cmd)
    }

    fn apply_workspace_add_from_input(&mut self, path: String, name: Option<String>) -> Result<()> {
        if path.is_empty() {
            return self.cancelled();
        }
        let name_ref = name.as_deref().filter(|s| !s.is_empty());
        let cmd = JjCommand::jj_workspace_add(&path, name_ref, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_workspace_add_path_only(&mut self) -> Result<()> {
        self.start_text_prompt("Workspace path", "", |model, path| {
            model.apply_workspace_add_from_input(path, None)
        });
        Ok(())
    }

    fn jj_workspace_add_named(&mut self) -> Result<()> {
        self.start_text_prompt("Workspace name", "", |model, name| {
            model.start_text_prompt("Workspace path", "", move |model, path| {
                model.apply_workspace_add_from_input(path, Some(name))
            });
            Ok(())
        });
        Ok(())
    }

    fn apply_workspace_forget_from_input(&mut self, name: String) -> Result<()> {
        if name.is_empty() {
            return self.cancelled();
        }
        let cmd = JjCommand::jj_workspace_forget(&[&name], self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_workspace_forget_current(&mut self) -> Result<()> {
        let cmd = JjCommand::jj_workspace_forget(&[], self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_workspace_forget_fuzzy(&mut self) -> Result<()> {
        let workspaces = self.get_workspace_names()?;
        let candidates = workspaces
            .into_iter()
            .map(Candidate::from_display)
            .collect();
        self.start_selection(
            "Workspace forget",
            candidates,
            Self::apply_workspace_forget_from_input,
        );
        Ok(())
    }

    fn jj_workspace_forget_at_selection(&mut self) -> Result<()> {
        let workspaces = self.get_selected_workspaces();
        if workspaces.is_empty() {
            return self.invalid_selection();
        }
        let refs: Vec<&str> = workspaces.iter().map(String::as_str).collect();
        let cmd = JjCommand::jj_workspace_forget(&refs, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_workspace_list(&mut self) -> Result<()> {
        let workspaces = self.get_workspace_names()?;
        let candidates = workspaces
            .into_iter()
            .map(Candidate::from_display)
            .collect();
        self.start_selection("Workspaces", candidates, |_, _| Ok(()));
        Ok(())
    }

    fn apply_workspace_rename_from_input(&mut self, new_name: String) -> Result<()> {
        if new_name.is_empty() {
            return self.cancelled();
        }
        let cmd = JjCommand::jj_workspace_rename(&new_name, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_workspace_rename(&mut self) -> Result<()> {
        let current = self.get_current_workspace_name()?;
        self.start_text_prompt(
            "Rename current workspace to",
            current,
            Self::apply_workspace_rename_from_input,
        );
        Ok(())
    }

    fn jj_workspace_update_stale(&mut self) -> Result<()> {
        let cmd = JjCommand::jj_workspace_update_stale(self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn queue_jj_command(&mut self, cmd: impl Into<QueuedJjCommand>) -> Result<()> {
        self.queue_jj_commands(vec![cmd.into()])
    }

    fn queue_jj_commands(&mut self, cmds: Vec<QueuedJjCommand>) -> Result<()> {
        self.command_output.clear();
        self.queued_jj_commands = cmds;
        self.show_queue_progress();
        Ok(())
    }

    fn show_queue_progress(&mut self) {
        self.set_info(Some(InfoState::Progress));
    }

    fn handle_error(&mut self, err: anyhow::Error) -> Result<()> {
        let stderr = stale_workspace_stderr(err)?;
        self.command_output
            .push(CommandOutput::StaleWorkspace(stderr));
        self.queued_jj_commands.insert(
            0,
            JjCommand::jj_workspace_update_stale(self.global_args.clone()).into(),
        );
        self.show_queue_progress();
        Ok(())
    }

    fn finish_command_queue(&mut self) {
        let output = std::mem::take(&mut self.command_output);
        self.clear();
        self.set_info(Some(InfoState::Finished(output)));
    }

    /// Run one queue step. `Ok(None)` from the frontend cancels the remaining queue.
    pub fn process_jj_command_queue(
        &mut self,
        run_effect: impl FnOnce(Arc<JjEffect>) -> Result<Option<Output>>,
    ) -> Result<()> {
        if self.queued_jj_commands.is_empty() {
            return Ok(());
        }

        let cmd = self.queued_jj_commands.remove(0);
        let result = cmd.run(run_effect);
        let record = |output| CommandOutput::Command {
            args: cmd.args().to_vec(),
            output,
        };

        match result {
            Ok(None) => {
                self.clear();
                return self.cancelled();
            }
            Ok(Some(output)) => {
                self.command_output.push(record(output));
                if self.queued_jj_commands.is_empty() {
                    if cmd.sync()
                        && let Err(err) = self.sync()
                    {
                        return self.handle_error(err);
                    }
                    self.finish_command_queue();
                } else {
                    self.show_queue_progress();
                }
            }
            Err(JjCommandError::Other { err }) => return Err(err),
            Err(JjCommandError::Failed { stderr }) => {
                self.command_output.push(record(stderr));
                self.finish_command_queue();
            }
            Err(JjCommandError::StaleWorkspace { stderr }) => {
                self.command_output.push(record(stderr));
                self.queued_jj_commands.insert(0, cmd);
                self.queued_jj_commands.insert(
                    0,
                    JjCommand::jj_workspace_update_stale(self.global_args.clone()).into(),
                );
                self.show_queue_progress();
            }
        }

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
