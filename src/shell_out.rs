use crate::log_tree::COMMIT_FIELD_MARKER;
use crate::model::GlobalArgs;
use crate::terminal::Terminal;
use anyhow::{Result, anyhow};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use regex::Regex;
use std::{env, io::Read, process::Command};

#[derive(Debug)]
struct JjCommandSpec {
    args: Vec<String>,
    global_args: GlobalArgs,
    return_output: ReturnOutput,
    sync: bool,
    color: bool,
}

#[derive(Debug)]
pub struct InteractiveJjCommand(JjCommandSpec);

#[derive(Debug)]
pub struct JjCommand(JjCommandSpec);

#[derive(Debug)]
pub enum QueuedJjCommand {
    Interactive(InteractiveJjCommand),
    NonInteractive(JjCommand),
}

#[derive(Debug)]
enum ReturnOutput {
    Combined,
    Stdout,
    Stderr,
}

#[derive(Debug)]
struct JjCommandOutput {
    stdout: String,
    stderr: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingCopyMode {
    Snapshot,
    Ignore,
}

impl JjCommandSpec {
    fn new(args: &[&str], global_args: GlobalArgs, return_output: ReturnOutput) -> Self {
        Self {
            args: args.iter().map(|a| a.to_string()).collect(),
            global_args,
            return_output,
            sync: true,
            color: true,
        }
    }

    fn new_skip_sync(args: &[&str], global_args: GlobalArgs, return_output: ReturnOutput) -> Self {
        Self {
            args: args.iter().map(|a| a.to_string()).collect(),
            global_args,
            return_output,
            sync: false,
            color: true,
        }
    }

    fn new_no_color(args: &[&str], global_args: GlobalArgs, return_output: ReturnOutput) -> Self {
        Self {
            args: args.iter().map(|a| a.to_string()).collect(),
            global_args,
            return_output,
            sync: false,
            color: false,
        }
    }

    fn new_raw(args: &str, global_args: GlobalArgs) -> Result<Self> {
        Ok(Self {
            args: shell_words::split(args)?,
            global_args,
            return_output: ReturnOutput::Combined,
            sync: true,
            color: true,
        })
    }

    fn to_lines(&self) -> Vec<Line<'static>> {
        let line = Line::from(vec![
            Span::styled("❯", Style::default().fg(Color::Yellow)),
            Span::raw(" jj "),
            Span::raw(self.args.join(" ")),
        ]);
        let blank_line = Line::raw("");
        vec![line, blank_line]
    }

    fn output(&self, output: JjCommandOutput) -> String {
        match self.return_output {
            ReturnOutput::Combined => combine_output(output.stdout, output.stderr),
            ReturnOutput::Stdout => output.stdout,
            ReturnOutput::Stderr => output.stderr,
        }
    }

    fn run_noninteractive(&self) -> Result<JjCommandOutput, JjCommandError> {
        let mut command = self.base_command();
        command.args(&self.args);
        let output = command.output().map_err(JjCommandError::new_other)?;

        let stderr = String::from_utf8_lossy(&output.stderr).into();
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout).into();
            Ok(JjCommandOutput { stdout, stderr })
        } else {
            Err(JjCommandError::new_failed(stderr))
        }
    }

    fn run_interactive(&self, terminal: &mut Terminal) -> Result<JjCommandOutput, JjCommandError> {
        let mut command = self.base_command();
        command.args(&self.args);
        command.stderr(std::process::Stdio::piped());

        let (status, stderr) = terminal
            .with_suspended(|| {
                let mut child = command.spawn().map_err(JjCommandError::new_other)?;
                let mut stderr_handle = child
                    .stderr
                    .take()
                    .ok_or_else(|| JjCommandError::new_other(anyhow!("No stderr handle")))?;
                let mut buf = Vec::new();
                stderr_handle
                    .read_to_end(&mut buf)
                    .map_err(JjCommandError::new_other)?;
                let stderr = strip_non_style_ansi(&String::from_utf8_lossy(&buf));
                let status = child.wait().map_err(JjCommandError::new_other)?;
                Ok::<_, JjCommandError>((status, stderr))
            })
            .map_err(JjCommandError::new_other)??;

        if status.success() {
            Ok(JjCommandOutput {
                stdout: "".to_string(),
                stderr,
            })
        } else {
            Err(JjCommandError::new_failed(stderr))
        }
    }

    fn base_command(&self) -> Command {
        let mut command = Command::new("jj");
        let args = [
            "--color",
            if self.color { "always" } else { "never" },
            "--config",
            "ui.pager=:builtin",
            "--config",
            "ui.diff-editor=:builtin",
            "--config",
            "ui.streampager.interface=full-screen-clear-output",
            "--config",
            r#"revset-aliases."local_trunk()"='coalesce(bookmarks(exact:"main"), bookmarks(exact:"master"), bookmarks(exact:"trunk"), trunk())'"#,
            "--config",
            "template-aliases.\"format_short_change_id(id)\"=format_short_id(id)",
            "--config",
            "template-aliases.\"format_short_id(id)\"=id.shortest(8)",
            "--config",
            r#"template-aliases."format_short_signature(signature)"="coalesce(signature.email(), email_placeholder)""#,
            "--config",
            r#"template-aliases."format_timestamp(timestamp)"='timestamp.local().format("%Y-%m-%d %H:%M:%S")'"#,
            "--config",
            r#"templates.log_node=
                coalesce(
                  if(!self, label("elided", "~")),
                  label(
                    separate(" ",
                      if(current_working_copy, "working_copy"),
                      if(immutable, "immutable"),
                      if(conflict, "conflict"),
                    ),
                    coalesce(
                      if(current_working_copy, "@"),
                      if(root, "┴"),
                      if(immutable, "●"),
                      if(conflict, "⊗"),
                      "○",
                    )
                  )
                )
            "#,
            "--repository",
            &self.global_args.repository,
        ];
        command.args(args);

        if self.global_args.ignore_immutable {
            command.arg("--ignore-immutable");
        }

        command
    }
}

impl QueuedJjCommand {
    pub fn run(&self, terminal: &mut Terminal) -> Result<String, JjCommandError> {
        match self {
            Self::Interactive(command) => command.run(terminal),
            Self::NonInteractive(command) => command.run(),
        }
    }

    pub fn to_lines(&self) -> Vec<Line<'static>> {
        self.spec().to_lines()
    }

    pub fn sync(&self) -> bool {
        self.spec().sync
    }

    fn spec(&self) -> &JjCommandSpec {
        match self {
            Self::Interactive(command) => &command.0,
            Self::NonInteractive(command) => &command.0,
        }
    }
}

impl From<InteractiveJjCommand> for QueuedJjCommand {
    fn from(command: InteractiveJjCommand) -> Self {
        Self::Interactive(command)
    }
}

impl From<JjCommand> for QueuedJjCommand {
    fn from(command: JjCommand) -> Self {
        Self::NonInteractive(command)
    }
}

impl InteractiveJjCommand {
    fn run(&self, terminal: &mut Terminal) -> Result<String, JjCommandError> {
        Ok(self.0.output(self.0.run_interactive(terminal)?))
    }

    pub fn jj_diff_file(change_id: &str, file: &str, global_args: GlobalArgs) -> Self {
        let args = ["diff", "--revisions", change_id, file];
        Self(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Stderr,
        ))
    }

    pub fn jj_diff_from_to(
        from: &str,
        to: &str,
        file: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["diff", "--from", from, "--to", to];
        if let Some(file) = file {
            args.push(file);
        }
        Self(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Stderr,
        ))
    }

    pub fn jj_describe(change_id: &str, global_args: GlobalArgs) -> Self {
        let args = ["describe", change_id];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_show(change_id: &str, global_args: GlobalArgs) -> Self {
        let args = ["show", change_id];
        Self(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Stderr,
        ))
    }

    pub fn jj_status(global_args: GlobalArgs) -> Self {
        let args = ["status"];
        Self(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Stderr,
        ))
    }

    pub fn jj_commit(maybe_file_path: Option<&str>, global_args: GlobalArgs) -> Self {
        let mut args = vec!["commit"];
        if let Some(file_path) = maybe_file_path {
            args.push(file_path);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_raw(args: &str, global_args: GlobalArgs) -> Result<Self> {
        Ok(Self(JjCommandSpec::new_raw(args, global_args)?))
    }

    pub fn jj_split(
        change_id: &str,
        destination_type: Option<&str>,
        destination: Option<&str>,
        parallel: bool,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["split", "--revision", change_id];
        if parallel {
            args.push("--parallel");
        }
        if let (Some(destination_type), Some(destination)) = (destination_type, destination) {
            args.push(destination_type);
            args.push(destination);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_resolve(
        change_id: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["resolve", "-r", change_id];
        if let Some(file_path) = maybe_file_path {
            args.push(file_path);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_squash(
        change_id: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["squash", "--revision", change_id];
        if let Some(file_path) = maybe_file_path {
            args.push(file_path);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_squash_into(
        from_change_id: &str,
        into_change_id: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["squash", "--from", from_change_id, "--into", into_change_id];
        if let Some(file_path) = maybe_file_path {
            args.push(file_path);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_evolog(change_id: &str, patch: bool, global_args: GlobalArgs) -> Self {
        let mut args = vec!["evolog", "-r", change_id];
        if patch {
            args.push("--patch");
        }
        Self(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Stderr,
        ))
    }

    pub fn jj_interdiff(
        from: &str,
        to: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["interdiff", "--from", from, "--to", to];
        if let Some(path) = maybe_file_path {
            args.push(path);
        }
        Self(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Stderr,
        ))
    }
}

impl JjCommand {
    pub fn run(&self) -> Result<String, JjCommandError> {
        Ok(self.0.output(self.0.run_noninteractive()?))
    }

    pub fn jj_log(
        revset: &str,
        global_args: GlobalArgs,
        working_copy_mode: WorkingCopyMode,
    ) -> Self {
        let m = COMMIT_FIELD_MARKER;
        let template = format!(
            r#"stringify(concat(
                "{m}", change_id.shortest(8), if(divergent, "/" ++ change_offset),
                "{m}", commit_id.shortest(8),
                "{m}", if(current_working_copy, "Y", "N"),
                "{m}", if(conflict, "Y", "N"),
                "{m}", if(empty, "Y", "N"),
                "{m}", if(root, "Y", "N"),
                "{m}", working_copies,
                "{m}", local_bookmarks.map(|b| b.name()).join(" "),
                "{m}", tags.map(|t| t.name()).join(" "),
                "{m}", coalesce(author.email(), ""),
                "{m}", author.timestamp().local().format("%Y-%m-%d %H:%M:%S"),
                "{m}", coalesce(description.first_line(), ""),
                "{m}"
            )) ++ builtin_log_compact"#,
        );
        let mut args = vec!["log"];
        if working_copy_mode == WorkingCopyMode::Ignore {
            args.push("--ignore-working-copy");
        }
        args.extend(["--template", &template, "--revisions", revset]);
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stdout))
    }

    pub fn jj_snapshot(global_args: GlobalArgs) -> Self {
        Self(JjCommandSpec::new_no_color(
            &["util", "snapshot"],
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_current_operation_id(global_args: GlobalArgs) -> Self {
        Self(JjCommandSpec::new_no_color(
            &[
                "op",
                "log",
                "--ignore-working-copy",
                "--no-graph",
                "--limit",
                "1",
                "--template",
                "id",
            ],
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_log_targets(revset: &str, global_args: GlobalArgs) -> Self {
        let template = concat!(
            r#"change_id.shortest(8) ++ "\n""#,
            r#" ++ commit_id.shortest(8) ++ "\n""#,
            r#" ++ local_bookmarks.map(|b| b.name()).join("\n") ++ "\n""#,
            r#" ++ remote_bookmarks.filter(|b| b.remote() != "git").map(|b| b.name() ++ "@" ++ b.remote()).join("\n") ++ "\n""#,
            r#" ++ tags.map(|t| t.name()).join("\n") ++ "\n""#,
            r#" ++ working_copies ++ "\n""#,
        );
        let args = vec!["log", "--no-graph", "--revisions", revset, "-T", template];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_diff_summary(change_id: &str, global_args: GlobalArgs) -> Self {
        let args = [
            "diff",
            "--ignore-working-copy",
            "--summary",
            "--revisions",
            change_id,
        ];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stdout))
    }

    pub fn jj_diff_stat(change_id: &str, global_args: GlobalArgs) -> Self {
        let args = [
            "diff",
            "--ignore-working-copy",
            "--stat",
            "--revisions",
            change_id,
        ];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_diff_file(change_id: &str, file: &str, global_args: GlobalArgs) -> Self {
        let args = [
            "diff",
            "--ignore-working-copy",
            "--color-words",
            "--revisions",
            change_id,
            file,
        ];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stdout))
    }

    pub fn jj_describe_with_message(
        change_id: &str,
        message: &str,
        global_args: GlobalArgs,
    ) -> Self {
        let args = ["describe", change_id, "-m", message];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_duplicate(
        change_id: &str,
        destination_type: Option<&str>,
        destination: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["duplicate", change_id];
        if let (Some(destination_type), Some(destination)) = (destination_type, destination) {
            args.push(destination_type);
            args.push(destination);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_new(target: &str, flags: &[&str], global_args: GlobalArgs) -> Self {
        let mut args = vec!["new"];
        args.extend_from_slice(flags);
        args.push(target);
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_parallelize(revset: &str, global_args: GlobalArgs) -> Self {
        let args = ["parallelize", revset];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_next_prev(
        direction: &str,
        mode: Option<&str>,
        offset: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec![direction];
        if let Some(mode) = mode {
            args.push(mode);
        }
        if let Some(offset) = offset {
            args.push(offset);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_abandon(change_id: &str, mode: Option<&str>, global_args: GlobalArgs) -> Self {
        let mut args = vec!["abandon"];
        if let Some(mode) = mode {
            args.push(mode);
        }
        args.push(change_id);
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_absorb(
        from_change_id: &str,
        maybe_into_change_id: Option<&str>,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["absorb", "--from", from_change_id];
        if let Some(into_change_id) = maybe_into_change_id {
            args.push("--into");
            args.push(into_change_id);
        }
        if let Some(file_path) = maybe_file_path {
            args.push(file_path);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_revert(
        revision: &str,
        destination_type: &str,
        destination: &str,
        global_args: GlobalArgs,
    ) -> Self {
        let args = ["revert", "-r", revision, destination_type, destination];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_sign(action: &str, revset: &str, global_args: GlobalArgs) -> Self {
        let args = [action, "-r", revset];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_simplify_parents(revision: &str, mode: &str, global_args: GlobalArgs) -> Self {
        let args = ["simplify-parents", mode, revision];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_undo(global_args: GlobalArgs) -> Self {
        let args = ["undo"];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_redo(global_args: GlobalArgs) -> Self {
        let args = ["redo"];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_rebase(
        source_type: &str,
        source: &str,
        destination_type: &str,
        destination: &str,
        global_args: GlobalArgs,
    ) -> Self {
        let args = vec!["rebase", source_type, source, destination_type, destination];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_raw(args: &str, global_args: GlobalArgs) -> Result<Self> {
        Ok(Self(JjCommandSpec::new_raw(args, global_args)?))
    }

    pub fn jj_restore(
        flags: &[&str],
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["restore"];
        args.extend_from_slice(flags);
        if let Some(file_path) = maybe_file_path {
            args.push(file_path);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_squash(
        change_id: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["squash", "--revision", change_id];
        if let Some(file_path) = maybe_file_path {
            args.push(file_path);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_edit(change_id: &str, global_args: GlobalArgs) -> Self {
        let args = ["edit", change_id];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_file_list(global_args: GlobalArgs) -> Self {
        let args = ["file", "list"];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_file_show(change_id: &str, file_path: &str, global_args: GlobalArgs) -> Self {
        let args = ["file", "show", "--revision", change_id, file_path];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_file_track(file_path: &str, global_args: GlobalArgs) -> Self {
        let args = ["file", "track", file_path];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_file_untrack(file_path: &str, global_args: GlobalArgs) -> Self {
        let args = ["file", "untrack", file_path];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_metaedit(
        change_id: &str,
        flag: &str,
        value: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["metaedit", flag];
        if let Some(value) = value {
            args.push(value);
        }
        args.push(change_id);
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_git_fetch(flag: Option<&str>, value: Option<&str>, global_args: GlobalArgs) -> Self {
        let mut args = vec!["git", "fetch"];
        if let Some(flag) = flag {
            args.push(flag);
        }
        if let Some(value) = value {
            args.push(value);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_git_push(flag: Option<&str>, value: Option<&str>, global_args: GlobalArgs) -> Self {
        let mut args = vec!["git", "push"];
        if let Some(flag) = flag {
            args.push(flag);
        }
        if let Some(value) = value {
            args.push(value);
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_git_remote_list(global_args: GlobalArgs) -> Self {
        let args = ["git", "remote", "list"];
        Self(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_bookmark_create(
        bookmark_names: &str,
        change_id: &str,
        global_args: GlobalArgs,
    ) -> Self {
        let args = [
            "bookmark",
            "create",
            "--revision",
            change_id,
            bookmark_names,
        ];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_bookmark_delete(bookmark_names: &str, global_args: GlobalArgs) -> Self {
        let args = ["bookmark", "delete", bookmark_names];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_bookmark_forget(
        bookmark_names: &str,
        include_remotes: bool,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["bookmark", "forget"];
        if include_remotes {
            args.push("--include-remotes");
        }
        args.push(bookmark_names);
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_bookmark_advance(
        to_change_id: &str,
        skip_empty: bool,
        global_args: GlobalArgs,
    ) -> Self {
        let to = if skip_empty {
            format!("heads(first_ancestors({to_change_id}) ~ empty())")
        } else {
            to_change_id.to_string()
        };
        let args = ["bookmark", "advance", "--to", &to];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_bookmark_list_all_names(global_args: GlobalArgs) -> Self {
        let args = ["bookmark", "list", "--all-remotes", "-T", r#"name ++ "\n""#];
        Self(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_bookmark_list_tracked_remote(global_args: GlobalArgs) -> Self {
        let args = [
            "bookmark",
            "list",
            "--tracked",
            "-T",
            r#"if(remote, name ++ "@" ++ remote ++ "\n")"#,
        ];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_bookmark_list_untracked_remote(global_args: GlobalArgs) -> Self {
        let args = [
            "bookmark",
            "list",
            "--all-remotes",
            "-T",
            r#"if(remote && !tracked, name ++ "@" ++ remote ++ "\n")"#,
        ];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_bookmark_list_all_display(global_args: GlobalArgs) -> Self {
        let args = [
            "bookmark",
            "list",
            "--all-remotes",
            "-T",
            r#"if(remote, name ++ "@" ++ remote, name) ++ "\n""#,
        ];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_bookmark_list_local_only_names(global_args: GlobalArgs) -> Self {
        let args = ["bookmark", "list", "-T", r#"if(!remote, name ++ "\n")"#];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_bookmark_list_conflicted_names(global_args: GlobalArgs) -> Self {
        let args = [
            "bookmark",
            "list",
            "--conflicted",
            "-T",
            r#"if(!remote, name ++ "\n")"#,
        ];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_bookmark_move(
        from_change_id: &str,
        to_change_id: &str,
        allow_backwards: bool,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec![
            "bookmark",
            "move",
            "--from",
            from_change_id,
            "--to",
            to_change_id,
        ];
        if allow_backwards {
            args.push("--allow-backwards");
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_bookmark_rename(
        old_bookmark_name: &str,
        new_bookmark_name: &str,
        global_args: GlobalArgs,
    ) -> Self {
        let args = ["bookmark", "rename", old_bookmark_name, new_bookmark_name];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_bookmark_set(
        bookmark_names: &str,
        change_id: &str,
        allow_backwards: bool,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["bookmark", "set", bookmark_names, "--revision", change_id];
        if allow_backwards {
            args.push("--allow-backwards");
        }
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_bookmark_track(bookmark_at_remote: &str, global_args: GlobalArgs) -> Self {
        let args = ["bookmark", "track", bookmark_at_remote];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_bookmark_untrack(bookmark_at_remote: &str, global_args: GlobalArgs) -> Self {
        let args = ["bookmark", "untrack", bookmark_at_remote];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_config_get_revsets_log(repository: &str) -> Result<String, JjCommandError> {
        let args = ["--repository", repository, "config", "get", "revsets.log"];
        let output = Command::new("jj")
            .args(args)
            .output()
            .map_err(JjCommandError::new_other)?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout)
                .to_string()
                .trim()
                .to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).into();
            Err(JjCommandError::new_failed(stderr))
        }
    }

    pub fn jj_workspace_list_names(global_args: GlobalArgs) -> Self {
        let args = [
            "workspace",
            "list",
            "--ignore-working-copy",
            "-T",
            r#"name ++ "\n""#,
        ];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_workspace_list_current_name(global_args: GlobalArgs) -> Self {
        let args = [
            "workspace",
            "list",
            "--ignore-working-copy",
            "-T",
            r#"if(target.current_working_copy(), name ++ "\n")"#,
        ];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_workspace_add(
        destination: &str,
        name: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let mut args = vec!["workspace", "add"];
        if let Some(n) = name {
            args.push("--name");
            args.push(n);
        }
        args.push(destination);
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_workspace_forget(names: &[&str], global_args: GlobalArgs) -> Self {
        let mut args = vec!["workspace", "forget"];
        args.extend(names);
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_workspace_rename(new_name: &str, global_args: GlobalArgs) -> Self {
        let args = ["workspace", "rename", new_name];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_workspace_update_stale(global_args: GlobalArgs) -> Self {
        let args = ["workspace", "update-stale"];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_ensure_valid_repo(repository: &str) -> Result<String, JjCommandError> {
        let args = [
            "--repository",
            repository,
            "workspace",
            "root",
            "--color",
            "always",
        ];
        let output = Command::new("jj")
            .args(args)
            .output()
            .map_err(JjCommandError::new_other)?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout)
                .to_string()
                .trim()
                .to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).into();
            Err(JjCommandError::new_failed(stderr))
        }
    }
}

#[derive(Debug)]
pub enum JjCommandError {
    Failed { stderr: String },
    StaleWorkspace { stderr: String },
    Other { err: anyhow::Error },
}

impl JjCommandError {
    fn new_failed(stderr: String) -> Self {
        let stderr = stderr.trim().to_string();
        if is_stale_workspace_error(&stderr) {
            Self::StaleWorkspace { stderr }
        } else {
            Self::Failed { stderr }
        }
    }

    fn new_other(err: impl Into<anyhow::Error>) -> Self {
        Self::Other { err: err.into() }
    }
}

impl std::fmt::Display for JjCommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed { stderr } | Self::StaleWorkspace { stderr } => {
                write!(f, "{stderr}")
            }
            Self::Other { err } => err.fmt(f),
        }
    }
}

impl std::error::Error for JjCommandError {}

fn is_stale_workspace_error(message: &str) -> bool {
    let message = strip_ansi(message);
    message.contains("Run `jj workspace update-stale` to ")
}

fn combine_output(stdout: String, stderr: String) -> String {
    match (stdout.is_empty(), stderr.is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout,
        (true, false) => stderr,
        (false, false) => format!("{stdout}\n{stderr}"),
    }
}

pub fn open_file_in_editor(terminal: &mut Terminal, file_path: &str) -> Result<()> {
    let editor = env::var("EDITOR").unwrap_or_else(|_| "vim".to_string());
    let status = terminal.with_suspended(|| Command::new(&editor).arg(file_path).status())??;
    if !status.success() {
        anyhow::bail!("'{editor}' exited with status {status} for '{file_path}'");
    }
    Ok(())
}

fn strip_non_style_ansi(str: &str) -> String {
    let non_style_ansi_regex =
        Regex::new(r"\x1b(\[[0-9;?]*[ -/]*([@-l]|[n-~])|\].*?(\x07|\x1b\\)|P.*?\x1b\\)").unwrap();
    non_style_ansi_regex.replace_all(str, "").to_string()
}

fn strip_ansi(str: &str) -> String {
    let ansi_regex =
        Regex::new(r"\x1b(\[[0-9;?]*[ -/]*[@-~]|\].*?(\x07|\x1b\\)|P.*?\x1b\\)").unwrap();
    ansi_regex.replace_all(str, "").to_string()
}
