use super::{DEFAULT_REVSET, FileToOpen, Session};
use crate::{
    command::{
        AbandonMode, AbsorbMode, Command, DuplicateDestination, DuplicateDestinationType,
        GitFetchMode, GitPushMode, InterdiffMode, MetaeditAction, NewMode, NextPrevDirection,
        NextPrevMode, ParallelizeSource, RebaseDestination, RebaseDestinationType,
        RebaseSourceType, RestoreMode, RevertDestination, RevertDestinationType, RevertRevision,
        SetRevsetMode, SignAction, SimplifyParentsMode, SplitDestination, SplitDestinationType,
        SquashMode, ViewMode,
    },
    log_tree::NodeId,
    prompt::Candidate,
    shell_out::{JjCommand, JjEffect, QueuedJjCommand},
};
use anyhow::Result;
use std::{fs, path::Path};

impl Session {
    /// Return `Ok(None)` from `open` if the frontend cancels opening the file
    pub(crate) fn dispatch(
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
            Command::MoveIn => self.move_in(),
            Command::ToggleLogListFold => self.toggle_current_fold(),
            Command::Abandon { mode } => self.jj_abandon(mode),
            Command::Absorb { mode } => self.jj_absorb(mode),
            Command::BookmarkDelete => self.jj_bookmark_delete(),
            Command::BookmarkForget { include_remotes } => self.jj_bookmark_forget(include_remotes),
            Command::BookmarkAdvance { skip_empty } => self.jj_bookmark_advance(skip_empty),
            Command::BookmarkListAll => self.jj_bookmark_list(
                "Bookmarks (all)",
                JjCommand::jj_bookmark_list_all_display(self.global_args.clone()),
                false,
            ),
            Command::BookmarkListLocal => self.jj_bookmark_list(
                "Bookmarks (local)",
                JjCommand::jj_bookmark_list_local_only_names(self.global_args.clone()),
                false,
            ),
            Command::BookmarkListTracked => self.jj_bookmark_list(
                "Bookmarks (tracked remote)",
                JjCommand::jj_bookmark_list_tracked_remote(self.global_args.clone()),
                true,
            ),
            Command::BookmarkListUntracked => self.jj_bookmark_list(
                "Bookmarks (untracked remote)",
                JjCommand::jj_bookmark_list_untracked_remote(self.global_args.clone()),
                true,
            ),
            Command::BookmarkListConflicted => self.jj_bookmark_list(
                "Bookmarks (conflicted)",
                JjCommand::jj_bookmark_list_conflicted_names(self.global_args.clone()),
                false,
            ),
            Command::BookmarkMove => self.jj_bookmark_move(),
            Command::BookmarkRename => self.jj_bookmark_rename(),
            Command::BookmarkSet => self.jj_bookmark_set(),
            Command::BookmarkTrack => self.jj_bookmark_track(),
            Command::BookmarkUntrack => self.jj_bookmark_untrack(),
            Command::Commit => self.jj_commit(),
            Command::Describe => self.jj_describe(),
            Command::ClearDescription => self.clear_description(),
            Command::Duplicate {
                destination_type,
                destination,
            } => self.jj_duplicate(destination_type, destination),
            Command::Edit => self.jj_edit(),
            Command::Evolog { patch } => self.jj_evolog(patch),
            Command::FileTrack => self.jj_file_track(),
            Command::FileUntrack => self.jj_file_untrack(),
            Command::GitFetch { mode } => self.jj_git_fetch(mode),
            Command::GitPush { mode } => self.jj_git_push(mode),
            Command::Interdiff { mode } => self.jj_interdiff(mode),
            Command::Metaedit { action } => self.jj_metaedit(action),
            Command::New { mode } => self.jj_new(mode),
            Command::NewAfterTrunkSync => self.jj_new_after_trunk_sync(),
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
            Command::Redo => self.jj_redo(),
            Command::Resolve => self.jj_resolve(),
            Command::Restore { mode } => self.jj_restore(mode),
            Command::Revert {
                revision,
                destination_type,
                destination,
            } => self.jj_revert(revision, destination_type, destination),
            Command::Sign { action, range } => self.jj_sign(action, range),
            Command::SimplifyParents { mode } => self.jj_simplify_parents(mode),
            Command::Squash { mode } => self.jj_squash(mode),
            Command::Split {
                destination_type,
                destination,
                parallel,
            } => self.jj_split(destination_type, destination, parallel),
            Command::Status => self.jj_status(),
            Command::Undo => self.jj_undo(),
            Command::View { mode } => self.jj_view(mode),
            Command::WorkspaceEdit => self.jj_workspace_edit(false),
            Command::WorkspaceEditDefault => self.jj_workspace_edit(true),
            Command::WorkspaceEditConfirm => self.jj_workspace_edit_confirm(false),
            Command::WorkspaceNewAfterTrunk => self.jj_workspace_edit_confirm(true),
            Command::WorkspaceForgetAtSelection => self.jj_workspace_forget_at_selection(),
            Command::WorkspaceForgetCurrent => self.jj_workspace_forget_current(),
            Command::WorkspaceForgetFuzzy => self.jj_workspace_forget_fuzzy(),
            Command::WorkspaceList => self.jj_workspace_list(),
            Command::WorkspaceRename => self.jj_workspace_rename(),
            Command::WorkspaceUpdateStale => self.jj_workspace_update_stale(),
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
            Command::SelectParentNode => {
                self.select_parent_node();
                Ok(())
            }
            Command::SaveSelection => {
                self.save_selection();
                Ok(())
            }
            Command::MoveOut => self.move_out(),
            Command::Custom => {
                self.jj_custom();
                Ok(())
            }
            Command::RebaseCustom => {
                self.jj_rebase_custom();
                Ok(())
            }
            Command::SplitCustom => {
                self.jj_split_custom();
                Ok(())
            }
            Command::DescribeInline => {
                self.start_describe_input();
                Ok(())
            }
            Command::BookmarkCreate => {
                self.jj_bookmark_create();
                Ok(())
            }
            Command::NewRevsets => {
                self.jj_new_revsets();
                Ok(())
            }
            Command::WorkspaceAddPathOnly => {
                self.jj_workspace_add_path_only();
                Ok(())
            }
            Command::WorkspaceAddNamed => {
                self.jj_workspace_add_named();
                Ok(())
            }
            Command::EditTarget => {
                self.jj_edit_target();
                Ok(())
            }
            Command::NewAtTarget => {
                self.jj_new_at_target();
                Ok(())
            }
            Command::RebaseTargetFuzzy {
                source_type,
                destination_type,
            } => {
                self.jj_rebase_target_fuzzy(source_type, destination_type);
                Ok(())
            }
        }
    }

    fn run_lines(&self, cmd: JjCommand, sort_dedup: bool) -> Result<Vec<String>> {
        let output = cmd.run()?;
        let mut lines: Vec<String> = output
            .lines()
            .map(|line| line.trim().to_string())
            .filter(|line| !line.is_empty())
            .collect();
        if sort_dedup {
            lines.sort();
            lines.dedup();
        }
        Ok(lines)
    }

    fn get_bookmark_names(&self) -> Result<Vec<String>> {
        self.run_lines(
            JjCommand::jj_bookmark_list_all_names(self.global_args.clone()),
            true,
        )
    }

    fn workspace_candidates(&self) -> Result<Vec<Candidate>> {
        let names = JjCommand::jj_workspace_list_names(self.global_args.clone()).run()?;
        Ok(names
            .split_terminator('\0')
            .map(|name| Candidate::from_display(name.to_owned()))
            .collect())
    }

    fn get_git_remote_names(&self) -> Result<Vec<String>> {
        let output = JjCommand::jj_git_remote_list(self.global_args.clone()).run()?;
        Ok(output
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .map(str::to_owned)
            .collect())
    }

    fn log_revset_candidates(&self, for_selection: bool) -> Vec<Candidate> {
        let mut candidates = Vec::new();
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

    pub(super) fn select_in_revset(&mut self) {
        let candidates = self.log_revset_candidates(true);
        self.start_selection("Select", candidates, false, Self::select_commit_id);
    }

    pub(super) fn select_by_description(&mut self) {
        let candidates = self
            .jj_log
            .commits()
            .filter_map(|commit| {
                Some(Candidate {
                    display: commit.description_first_line.clone()?,
                    target: Some(commit.commit_id.clone()),
                })
            })
            .collect();
        self.start_selection("Select", candidates, false, Self::select_commit_id);
    }

    pub(super) fn select_by_bookmark(&mut self) {
        let candidates = self
            .jj_log
            .commits()
            .flat_map(|commit| {
                let target = Some(commit.commit_id.clone());
                commit.bookmarks.iter().map(move |bookmark| Candidate {
                    display: bookmark.clone(),
                    target: target.clone(),
                })
            })
            .collect();
        self.start_selection("Select", candidates, false, Self::select_commit_id);
    }

    pub(super) fn select_by_tag(&mut self) {
        let candidates = self
            .jj_log
            .commits()
            .flat_map(|commit| {
                let target = Some(commit.commit_id.clone());
                commit.tags.iter().map(move |tag| Candidate {
                    display: tag.clone(),
                    target: target.clone(),
                })
            })
            .collect();
        self.start_selection("Select", candidates, false, Self::select_commit_id);
    }

    fn select_commit_id(&mut self, commit_id: String) -> Result<()> {
        if !self.select(NodeId::commit(commit_id.into())) {
            return self.invalid_selection();
        }
        Ok(())
    }

    fn apply_set_revset(&mut self, new_revset: String) -> Result<()> {
        let old_revset = std::mem::replace(&mut self.revset, new_revset);
        match self.sync() {
            Err(err) => {
                self.display_error_lines(&err);
                self.revset = old_revset;
            }
            Ok(()) => {
                self.changes.header_changed |= self.revset != old_revset;
                self.show_message(format!("Revset set to '{}'", self.revset));
            }
        }
        Ok(())
    }

    pub(super) fn set_revset(&mut self, mode: SetRevsetMode) {
        let revset = match mode {
            SetRevsetMode::Custom => {
                self.start_text_prompt("Revset", self.revset.clone(), Self::apply_set_revset);
                return;
            }
            SetRevsetMode::Default => DEFAULT_REVSET.to_string(),
            SetRevsetMode::JjDefault => {
                match JjCommand::jj_config_get_revsets_log(&self.global_args) {
                    Ok(revset) => revset,
                    Err(err) => {
                        self.display_error_lines(&anyhow::anyhow!("{err}"));
                        return;
                    }
                }
            }
            SetRevsetMode::All => "all()".into(),
            SetRevsetMode::Mutable => "mutable()".into(),
            SetRevsetMode::Stack => "trunk() | (trunk()..@)::".into(),
            SetRevsetMode::Conflicts => "conflicts()".into(),
            SetRevsetMode::WorkingCopyAncestry => "::@".into(),
            SetRevsetMode::Mine => "mine()".into(),
            SetRevsetMode::Bookmarks => "bookmarks() | remote_bookmarks() | tags()".into(),
            SetRevsetMode::Recent => r#"committer_date(after:"1 week ago")"#.into(),
        };
        let _ = self.apply_set_revset(revset);
    }

    pub(super) fn start_describe_input(&mut self) {
        let Some(commit) = self.selected_commit() else {
            let _ = self.invalid_selection();
            return;
        };
        let change_id = commit.change_id.clone();
        let initial = commit.description_first_line.clone().unwrap_or_default();
        self.start_text_prompt("Describe", initial, move |session, message| {
            let cmd = JjCommand::jj_describe_with_message(
                &change_id,
                &message,
                session.global_args.clone(),
            );
            session.queue_jj_command(cmd)
        });
    }

    fn clear_description(&mut self) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let cmd = JjCommand::jj_describe_with_message(change_id, "", self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn open_file(&mut self, open: impl FnOnce(FileToOpen) -> Result<Option<()>>) -> Result<()> {
        let line = self.selected_open_line();
        let (Some(commit), Some(file_path)) =
            (self.selected_commit(), self.get_selected_file_path())
        else {
            return self.invalid_selection();
        };

        let working_copy_path = Path::new(&*self.global_args.repository).join(file_path);
        let contents = if commit.current_working_copy {
            None
        } else {
            let contents =
                JjCommand::jj_file_show(&commit.commit_id, file_path, self.global_args.clone())
                    .run()?;
            (!matches_working_copy(&working_copy_path, &contents)).then_some(contents)
        };
        let (file, message) = match contents {
            None => (
                FileToOpen::WorkingCopy {
                    path: working_copy_path,
                    line,
                },
                format!("Opened {file_path}"),
            ),
            Some(contents) => (
                FileToOpen::Revision {
                    path: file_path.into(),
                    change_id: commit.change_id.clone(),
                    commit_id: commit.commit_id.clone(),
                    contents,
                    line,
                },
                format!("Opened {file_path} @ {} (read-only copy)", commit.change_id),
            ),
        };
        if open(file)?.is_none() {
            return self.cancelled();
        }
        self.show_message(message);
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
                let (Some(from_change_id), Some(into_change_id)) =
                    (self.get_saved_change_id(), self.get_selected_change_id())
                else {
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

    pub(super) fn jj_bookmark_create(&mut self) {
        let Some(change_id) = self.get_selected_change_id().map(str::to_owned) else {
            let _ = self.invalid_selection();
            return;
        };
        self.start_text_prompt("Bookmark create", "", move |session, names| {
            let cmd =
                JjCommand::jj_bookmark_create(&names, &change_id, session.global_args.clone());
            session.queue_jj_command(cmd)
        });
    }

    fn jj_bookmark_delete(&mut self) -> Result<()> {
        let candidates = self
            .get_bookmark_names()?
            .into_iter()
            .map(Candidate::from_display)
            .collect();
        self.start_selection("Bookmark delete", candidates, false, |session, names| {
            let cmd = JjCommand::jj_bookmark_delete(&names, session.global_args.clone());
            session.queue_jj_command(cmd)
        });
        Ok(())
    }

    fn jj_bookmark_forget(&mut self, include_remotes: bool) -> Result<()> {
        let candidates = self
            .get_bookmark_names()?
            .into_iter()
            .map(Candidate::from_display)
            .collect();
        self.start_selection(
            "Bookmark forget",
            candidates,
            false,
            move |session, names| {
                let cmd = JjCommand::jj_bookmark_forget(
                    &names,
                    include_remotes,
                    session.global_args.clone(),
                );
                session.queue_jj_command(cmd)
            },
        );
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
        let (Some(from_change_id), Some(to_change_id)) =
            (self.get_saved_change_id(), self.get_selected_change_id())
        else {
            return self.invalid_selection();
        };
        let cmd =
            JjCommand::jj_bookmark_move(from_change_id, to_change_id, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_bookmark_rename(&mut self) -> Result<()> {
        let candidates = self
            .get_bookmark_names()?
            .into_iter()
            .map(Candidate::from_display)
            .collect();
        self.start_selection(
            "Bookmark rename from",
            candidates,
            false,
            |session, old_name| {
                session.start_text_prompt("Bookmark to", "", move |session, new_name| {
                    let cmd = JjCommand::jj_bookmark_rename(
                        &old_name,
                        &new_name,
                        session.global_args.clone(),
                    );
                    session.queue_jj_command(cmd)
                });
                Ok(())
            },
        );
        Ok(())
    }

    fn jj_bookmark_set(&mut self) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id().map(str::to_owned) else {
            return self.invalid_selection();
        };
        let candidates = self
            .get_bookmark_names()?
            .into_iter()
            .map(Candidate::from_display)
            .collect();
        self.start_selection("Bookmark set", candidates, true, move |session, names| {
            let cmd = JjCommand::jj_bookmark_set(&names, &change_id, session.global_args.clone());
            session.queue_jj_command(cmd)
        });
        Ok(())
    }

    fn jj_bookmark_track(&mut self) -> Result<()> {
        let candidates = self
            .run_lines(
                JjCommand::jj_bookmark_list_untracked_remote(self.global_args.clone()),
                true,
            )?
            .into_iter()
            .map(Candidate::from_display)
            .collect();
        self.start_selection("Bookmark track", candidates, false, |session, target| {
            let cmd = JjCommand::jj_bookmark_track(&target, session.global_args.clone());
            session.queue_jj_command(cmd)
        });
        Ok(())
    }

    fn jj_bookmark_untrack(&mut self) -> Result<()> {
        let candidates = self
            .run_lines(
                JjCommand::jj_bookmark_list_tracked_remote(self.global_args.clone()),
                true,
            )?
            .into_iter()
            .map(Candidate::from_display)
            .collect();
        self.start_selection("Bookmark untrack", candidates, false, |session, target| {
            let cmd = JjCommand::jj_bookmark_untrack(&target, session.global_args.clone());
            session.queue_jj_command(cmd)
        });
        Ok(())
    }

    fn jj_bookmark_list(
        &mut self,
        title: &'static str,
        cmd: JjCommand,
        sort_dedup: bool,
    ) -> Result<()> {
        let candidates = self
            .run_lines(cmd, sort_dedup)?
            .into_iter()
            .map(Candidate::from_display)
            .collect();
        self.start_selection(title, candidates, false, |_, _| Ok(()));
        Ok(())
    }

    fn jj_commit(&mut self) -> Result<()> {
        let cmd = JjEffect::jj_commit(self.get_selected_file_path(), self.global_args.clone());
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
            self.get_saved_change_id()
        } else {
            self.get_selected_change_id()
        };
        let Some(change_id) = change_id else {
            return self.invalid_selection();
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

    pub(super) fn jj_edit_target(&mut self) {
        let candidates = self.log_revset_candidates(false);
        self.start_selection("Edit", candidates, true, |session, target| {
            let cmd = JjCommand::jj_edit(&target, session.global_args.clone());
            session.queue_jj_command(cmd)
        });
    }

    fn jj_evolog(&mut self, patch: bool) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let cmd = JjEffect::jj_evolog(change_id, patch, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_file_track(&mut self) -> Result<()> {
        // jj status collapses wholly untracked directories to a single path ending in /
        let status = JjCommand::jj_untracked_status(self.global_args.clone()).run()?;
        let candidates = status
            .lines()
            .skip_while(|line| *line != "Untracked paths:")
            .skip(1)
            .map_while(|line| line.strip_prefix("? "))
            .map(|path| Candidate::from_display(path.to_owned()))
            .collect();
        self.start_selection("File track", candidates, true, |session, file_path| {
            let cmd = JjCommand::jj_file_track(&file_path, session.global_args.clone());
            session.queue_jj_command(cmd)
        });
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

    fn jj_git_fetch(&mut self, mode: GitFetchMode) -> Result<()> {
        let flag = match mode {
            GitFetchMode::Default => None,
            GitFetchMode::AllRemotes => Some("--all-remotes"),
            GitFetchMode::Tracked => Some("--tracked"),
            GitFetchMode::Branch => {
                let candidates = self
                    .get_bookmark_names()?
                    .into_iter()
                    .map(Candidate::from_display)
                    .collect();
                self.start_selection("Fetch branch", candidates, true, |session, branch| {
                    let cmd = JjCommand::jj_git_fetch(
                        Some("-b"),
                        Some(&branch),
                        session.global_args.clone(),
                    );
                    session.queue_jj_command(cmd)
                });
                return Ok(());
            }
            GitFetchMode::Remote => {
                let candidates = self
                    .get_git_remote_names()?
                    .into_iter()
                    .map(Candidate::from_display)
                    .collect();
                self.start_selection("Fetch remote", candidates, false, |session, remote| {
                    let cmd = JjCommand::jj_git_fetch(
                        Some("--remote"),
                        Some(&remote),
                        session.global_args.clone(),
                    );
                    session.queue_jj_command(cmd)
                });
                return Ok(());
            }
        };
        let cmd = JjCommand::jj_git_fetch(flag, None, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    pub(super) fn jj_git_push(&mut self, mode: GitPushMode) -> Result<()> {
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
                let Some(change_id) = self.get_selected_change_id().map(str::to_owned) else {
                    return self.invalid_selection();
                };
                self.start_text_prompt("Bookmark name", "", move |session, name| {
                    let value = format!("{name}={change_id}");
                    let cmd = JjCommand::jj_git_push(
                        Some("--named"),
                        Some(&value),
                        session.global_args.clone(),
                    );
                    session.queue_jj_command(cmd)
                });
                return Ok(());
            }
            GitPushMode::Bookmark => {
                let candidates = self
                    .get_bookmark_names()?
                    .into_iter()
                    .map(Candidate::from_display)
                    .collect();
                self.start_selection("Push bookmark", candidates, false, |session, bookmark| {
                    let cmd = JjCommand::jj_git_push(
                        Some("-b"),
                        Some(&bookmark),
                        session.global_args.clone(),
                    );
                    session.queue_jj_command(cmd)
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
                let (Some(from_change_id), Some(to_change_id)) =
                    (self.get_saved_change_id(), self.get_selected_change_id())
                else {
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

    pub(super) fn jj_metaedit(&mut self, action: MetaeditAction) -> Result<()> {
        let Some(change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };

        let flag = match action {
            MetaeditAction::UpdateChangeId => "--update-change-id",
            MetaeditAction::UpdateAuthorTimestamp => "--update-author-timestamp",
            MetaeditAction::UpdateAuthor => "--update-author",
            MetaeditAction::ForceRewrite => "--force-rewrite",
            MetaeditAction::SetAuthor => {
                let change_id = change_id.to_string();
                self.start_text_prompt("Author", "", move |session, author| {
                    let cmd = JjCommand::jj_metaedit(
                        &change_id,
                        "--author",
                        Some(&author),
                        session.global_args.clone(),
                    );
                    session.queue_jj_command(cmd)
                });
                return Ok(());
            }
            MetaeditAction::SetAuthorTimestamp => {
                let change_id = change_id.to_string();
                self.start_text_prompt("Author timestamp", "", move |session, timestamp| {
                    let cmd = JjCommand::jj_metaedit(
                        &change_id,
                        "--author-timestamp",
                        Some(&timestamp),
                        session.global_args.clone(),
                    );
                    session.queue_jj_command(cmd)
                });
                return Ok(());
            }
        };

        let cmd = JjCommand::jj_metaedit(change_id, flag, None, self.global_args.clone());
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
            NewMode::AfterTrunk => JjCommand::jj_new("trunk()", &[], self.global_args.clone()),
            NewMode::Before => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                JjCommand::jj_new(change_id, &["--insert-before"], self.global_args.clone())
            }
            NewMode::BeforeDefaultWorkspace => {
                JjCommand::jj_new("default@", &["--insert-before"], self.global_args.clone())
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
        let new_cmd = JjCommand::jj_new("trunk()", &[], self.global_args.clone());
        self.queue_jj_commands(vec![fetch_cmd.into(), new_cmd.into()])
    }

    pub(super) fn jj_new_at_target(&mut self) {
        let candidates = self.log_revset_candidates(false);
        self.start_selection("New after", candidates, true, Self::queue_new_at);
    }

    fn queue_new_at(&mut self, target: String) -> Result<()> {
        let cmd = JjCommand::jj_new(&target, &[], self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    pub(super) fn jj_new_revsets(&mut self) {
        self.start_text_prompt("Revsets", "", Self::queue_new_at);
    }

    pub(super) fn jj_next_prev(
        &mut self,
        direction: NextPrevDirection,
        mode: NextPrevMode,
        offset: bool,
    ) -> Result<()> {
        let mode_flag = match mode {
            NextPrevMode::Conflict => Some("--conflict"),
            NextPrevMode::Default => None,
            NextPrevMode::Edit => Some("--edit"),
            NextPrevMode::NoEdit => Some("--no-edit"),
        };
        let dir_cmd = match direction {
            NextPrevDirection::Next => "next",
            NextPrevDirection::Prev => "prev",
        };
        if offset {
            self.start_text_prompt("Offset", "", move |session, offset| {
                let cmd = JjCommand::jj_next_prev(
                    dir_cmd,
                    mode_flag,
                    Some(&offset),
                    session.global_args.clone(),
                );
                session.queue_jj_command(cmd)
            });
            return Ok(());
        }
        let cmd = JjCommand::jj_next_prev(dir_cmd, mode_flag, None, self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    pub(super) fn jj_parallelize(&mut self, source: ParallelizeSource) -> Result<()> {
        let revset = match source {
            ParallelizeSource::Range => {
                let (Some(from_change_id), Some(to_change_id)) =
                    (self.get_saved_change_id(), self.get_selected_change_id())
                else {
                    return self.invalid_selection();
                };
                format!("{from_change_id}::{to_change_id}")
            }
            ParallelizeSource::Revset => {
                self.start_text_prompt("Parallelize revset", "", |session, revset| {
                    let cmd = JjCommand::jj_parallelize(&revset, session.global_args.clone());
                    session.queue_jj_command(cmd)
                });
                return Ok(());
            }
            ParallelizeSource::Selection => {
                let Some(change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                format!("{change_id}-::{change_id}")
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
        let destination = match destination {
            RebaseDestination::Selection => {
                let Some(dest_change_id) = self.get_selected_change_id() else {
                    return self.invalid_selection();
                };
                dest_change_id
            }
            RebaseDestination::Trunk => "trunk()",
            RebaseDestination::Current => "@",
        };

        let cmd = JjCommand::jj_rebase(
            rebase_source_flag(source_type),
            source_change_id,
            rebase_dest_flag(destination_type),
            destination,
            self.global_args.clone(),
        );
        self.queue_jj_command(cmd)
    }

    pub(super) fn jj_rebase_target_fuzzy(
        &mut self,
        source_type: RebaseSourceType,
        destination_type: RebaseDestinationType,
    ) {
        let candidates = self.log_revset_candidates(false);
        self.start_selection("Rebase target", candidates, true, move |session, dest| {
            let Some(source_change_id) = session.get_saved_change_id() else {
                return session.invalid_selection();
            };
            let cmd = JjCommand::jj_rebase(
                rebase_source_flag(source_type),
                source_change_id,
                rebase_dest_flag(destination_type),
                &dest,
                session.global_args.clone(),
            );
            session.queue_jj_command(cmd)
        });
    }

    pub(super) fn jj_custom(&mut self) {
        self.start_text_prompt("Jj args", "", |session, args| {
            let cmd = JjCommand::jj_raw(&args, session.global_args.clone())?;
            session.queue_jj_command(cmd)
        });
    }

    pub(super) fn jj_rebase_custom(&mut self) {
        self.start_text_prompt("Rebase args", "", |session, args| {
            let cmd = JjCommand::jj_raw(&format!("rebase {args}"), session.global_args.clone())?;
            session.queue_jj_command(cmd)
        });
    }

    fn jj_rebase_selected_branch_onto_trunk(&mut self) -> Result<()> {
        let Some(source_change_id) = self.get_selected_change_id() else {
            return self.invalid_selection();
        };
        let cmd = JjCommand::jj_rebase(
            "--branch",
            source_change_id,
            "--onto",
            "trunk()",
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
            "trunk()",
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
        let cmd = JjEffect::jj_resolve(
            change_id,
            self.get_selected_file_path(),
            self.global_args.clone(),
        );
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
                let (Some(from_change_id), Some(into_change_id)) =
                    (self.get_saved_change_id(), self.get_selected_change_id())
                else {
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
            RevertRevision::Saved => self.get_saved_change_id(),
            RevertRevision::Selection => self.get_selected_change_id(),
        };
        let Some(revision) = revision else {
            return self.invalid_selection();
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
            let (Some(from_change_id), Some(to_change_id)) =
                (self.get_saved_change_id(), self.get_selected_change_id())
            else {
                return self.invalid_selection();
            };
            format!("{from_change_id}::{to_change_id}")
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
                let (Some(from_change_id), Some(into_change_id)) =
                    (self.get_saved_change_id(), self.get_selected_change_id())
                else {
                    return self.invalid_selection();
                };
                JjEffect::jj_squash_into(
                    from_change_id,
                    into_change_id,
                    self.get_saved_file_path(),
                    self.global_args.clone(),
                )
                .into()
            }
        };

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

    pub(super) fn jj_split_custom(&mut self) {
        self.start_text_prompt("Split args", "", |session, args| {
            let cmd = JjEffect::jj_raw(&format!("split {args}"), session.global_args.clone())?;
            session.queue_jj_command(cmd)
        });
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
        let Some(view) = self.view_target(mode) else {
            return self.invalid_selection();
        };
        let cmd = match view.target {
            super::DiffTarget::Revset(change_id) => match view.file {
                Some(file_path) => {
                    JjEffect::jj_diff_file(&change_id, &file_path, self.global_args.clone())
                }
                None => JjEffect::jj_show(&change_id, self.global_args.clone()),
            },
            super::DiffTarget::Range { from, to } => JjEffect::jj_diff_from_to(
                &from,
                &to,
                view.file.as_deref(),
                self.global_args.clone(),
            ),
        };
        self.queue_jj_command(cmd)
    }

    pub(super) fn jj_workspace_add_path_only(&mut self) {
        self.start_text_prompt("Workspace path", "", |session, path| {
            let cmd = JjCommand::jj_workspace_add(&path, None, session.global_args.clone());
            session.queue_jj_command(cmd)
        });
    }

    pub(super) fn jj_workspace_add_named(&mut self) {
        self.start_text_prompt("Workspace name", "", |session, name| {
            session.start_text_prompt("Workspace path", "", move |session, path| {
                let cmd =
                    JjCommand::jj_workspace_add(&path, Some(&name), session.global_args.clone());
                session.queue_jj_command(cmd)
            });
            Ok(())
        });
    }

    fn jj_workspace_edit(&mut self, default_only: bool) -> Result<()> {
        let listing = JjCommand::jj_workspace_list_roots(self.global_args.clone()).run()?;
        let mut fields = listing.split_terminator('\0');
        let mut workspaces = std::iter::from_fn(|| Some((fields.next()?, fields.next()?)));
        if default_only {
            let Some((_, root)) = workspaces.find(|(name, _)| *name == "default") else {
                anyhow::bail!("No workspace named default");
            };
            return self.select_edit_workspace(root.to_owned());
        }
        let candidates = workspaces
            .map(|(name, root)| Candidate {
                display: name.to_owned(),
                target: Some(root.into()),
            })
            .collect();
        self.start_selection(
            "Edit workspace @",
            candidates,
            false,
            Self::select_edit_workspace,
        );
        Ok(())
    }

    fn select_edit_workspace(&mut self, root: String) -> Result<()> {
        anyhow::ensure!(!root.is_empty(), "Workspace has no recorded path");
        self.edit_workspace = Some(root);
        Ok(())
    }

    fn jj_workspace_edit_confirm(&mut self, new_after_trunk: bool) -> Result<()> {
        let Some(root) = self.edit_workspace.take() else {
            return self.invalid_selection();
        };
        let mut args = self.global_args.clone();
        // The recorded path can be stale after moving the current workspace
        if root != "." {
            args.repository = root.into();
        }
        let cmd = if new_after_trunk {
            JjCommand::jj_new("trunk()", &[], args)
        } else {
            let Some(change_id) = self.get_selected_change_id() else {
                return self.invalid_selection();
            };
            JjCommand::jj_edit(change_id, args)
        };
        self.queue_jj_command(cmd.with_caller_cwd())
    }

    fn jj_workspace_forget_current(&mut self) -> Result<()> {
        let cmd = JjCommand::jj_workspace_forget(&[], self.global_args.clone());
        self.queue_jj_command(cmd)
    }

    fn jj_workspace_forget_fuzzy(&mut self) -> Result<()> {
        let candidates = self.workspace_candidates()?;
        self.start_selection("Workspace forget", candidates, false, |session, name| {
            let cmd = JjCommand::jj_workspace_forget(&[&name], session.global_args.clone());
            session.queue_jj_command(cmd)
        });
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
        let candidates = self.workspace_candidates()?;
        self.start_selection("Workspaces", candidates, false, |_, _| Ok(()));
        Ok(())
    }

    fn jj_workspace_rename(&mut self) -> Result<()> {
        let current = self
            .run_lines(
                JjCommand::jj_workspace_list_current_name(self.global_args.clone()),
                false,
            )?
            .into_iter()
            .next()
            .unwrap_or_default();
        self.start_text_prompt(
            "Rename current workspace to",
            current,
            |session, new_name| {
                let cmd = JjCommand::jj_workspace_rename(&new_name, session.global_args.clone());
                session.queue_jj_command(cmd)
            },
        );
        Ok(())
    }

    fn jj_workspace_update_stale(&mut self) -> Result<()> {
        let cmd = JjCommand::jj_workspace_update_stale(self.global_args.clone());
        self.queue_jj_command(cmd)
    }
}

fn rebase_source_flag(source_type: RebaseSourceType) -> &'static str {
    match source_type {
        RebaseSourceType::Branch => "--branch",
        RebaseSourceType::Source => "--source",
        RebaseSourceType::Revisions => "--revisions",
    }
}

fn rebase_dest_flag(destination_type: RebaseDestinationType) -> &'static str {
    match destination_type {
        RebaseDestinationType::InsertAfter => "--insert-after",
        RebaseDestinationType::InsertBefore => "--insert-before",
        RebaseDestinationType::Onto => "--onto",
    }
}

fn matches_working_copy(path: &Path, contents: &str) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.len() == contents.len() as u64)
        && fs::read(path).is_ok_and(|bytes| bytes == contents.as_bytes())
}
