use crate::log_tree::COMMIT_FIELD_MARKER_TEMPLATE;
use anyhow::Result;
use regex::Regex;
use std::{
    borrow::Cow,
    env,
    ffi::OsStr,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{Arc, LazyLock},
    thread,
};

// Capture SGR separately so errors can retain colors without terminal controls
static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(\x1b\[[0-9;]*m)|\x1b(?:\[[0-?]*[ -/]*[@-~]|[\]PX^_].*?(?:\x07|\x1b\\)|[ -/]*[0-~])",
    )
    .unwrap()
});

pub(crate) fn strip_ansi(text: &str) -> Cow<'_, str> {
    ANSI.replace_all(text, "")
}

/// Outcome of a frontend-executed jj command, decoupled from `std::process::Output`
/// so non-process runners (such as a Neovim `:terminal`) can report results portably
#[derive(Debug, Clone)]
pub struct CommandResult {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

impl From<Output> for CommandResult {
    fn from(output: Output) -> Self {
        Self {
            success: output.status.success(),
            stdout: decode_utf8(output.stdout),
            stderr: decode_utf8(output.stderr),
        }
    }
}

fn decode_utf8(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}

const DEFAULT_CONFIGS: &[&str] = &[
    "template-aliases.\"format_short_change_id(id)\"=format_short_id(id)",
    "template-aliases.\"format_short_id(id)\"=id.shortest(8)",
    r#"template-aliases."format_short_signature(signature)"="coalesce(signature.email(), email_placeholder)""#,
    r#"template-aliases."format_timestamp(timestamp)"='timestamp.local().format("%Y-%m-%d %H:%M:%S")'"#,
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
];

#[derive(Debug)]
pub struct JjCommandSpec {
    args: Vec<String>,
    global_args: GlobalArgs,
    return_output: ReturnOutput,
    sync: bool,
    color: bool,
    use_caller_cwd: bool,
}

#[derive(Debug)]
pub enum JjEffect {
    View(JjCommandSpec),
    Editor(JjCommandSpec),
    Interactive(JjCommandSpec),
}

#[derive(Debug)]
pub struct JjCommand(JjCommandSpec);

#[derive(Debug)]
pub enum QueuedJjCommand {
    Frontend(Arc<JjEffect>),
    NonInteractive(JjCommand),
}

#[derive(Debug)]
enum ReturnOutput {
    Combined,
    Stdout,
    Stderr,
}

fn base_jj_command(repository: &str, cwd: &Path, config: Option<&OsStr>) -> Command {
    let mut command = Command::new("jj");
    if let Some(config) = config {
        command.env("JJ_CONFIG", config);
    }
    #[cfg(test)]
    crate::repository_tests::isolate(&mut command, repository.as_ref());
    command.current_dir(cwd);
    command.args(["--repository", repository]);
    command
}

#[derive(Debug, Clone)]
pub(crate) struct GlobalArgs {
    pub repository: Arc<str>,
    pub caller_cwd: Arc<Path>,
    pub ignore_immutable: bool,
    config: Option<Arc<OsStr>>,
}

impl GlobalArgs {
    pub fn new(repository: String, caller_cwd: PathBuf) -> Result<Self> {
        // Keep relative JJ_CONFIG paths anchored to the caller when jj runs in the workspace
        let config = if let Some(paths) = env::var_os("JJ_CONFIG") {
            let paths = env::split_paths(&paths).filter(|p| !p.as_os_str().is_empty());
            Some(Arc::from(env::join_paths(
                paths.map(|p| caller_cwd.join(p)),
            )?))
        } else {
            None
        };
        Ok(Self {
            repository: repository.into(),
            caller_cwd: caller_cwd.into(),
            config,
            ignore_immutable: false,
        })
    }

    fn workspace_command(&self) -> Command {
        base_jj_command(
            &self.repository,
            Path::new(&*self.repository),
            self.config.as_deref(),
        )
    }
}

impl JjCommandSpec {
    fn new(args: &[&str], global_args: GlobalArgs, return_output: ReturnOutput) -> Self {
        Self {
            args: args.iter().map(|a| (*a).to_string()).collect(),
            global_args,
            return_output,
            sync: true,
            color: true,
            use_caller_cwd: false,
        }
    }

    fn new_skip_sync(args: &[&str], global_args: GlobalArgs, return_output: ReturnOutput) -> Self {
        Self {
            sync: false,
            ..Self::new(args, global_args, return_output)
        }
    }

    fn new_no_color(args: &[&str], global_args: GlobalArgs, return_output: ReturnOutput) -> Self {
        Self {
            color: false,
            ..Self::new_skip_sync(args, global_args, return_output)
        }
    }

    fn new_raw(args: &str, global_args: GlobalArgs) -> Result<Self> {
        Ok(Self {
            args: shell_words::split(args)?,
            global_args,
            return_output: ReturnOutput::Combined,
            sync: true,
            color: true,
            use_caller_cwd: true,
        })
    }

    // Literal repository paths must not be interpreted as jj fileset expressions
    fn file(mut self, path: Option<&str>) -> Self {
        if let Some(path) = path {
            let escaped = path.replace('\\', r"\\").replace('"', r#"\""#);
            let kind = if path.ends_with('/') {
                "root"
            } else {
                "root-file"
            };
            self.args.push(format!(r#"{kind}:"{escaped}""#));
        }
        self
    }

    fn output(&self, result: CommandResult) -> Result<String, JjCommandError> {
        if !result.success {
            return Err(JjCommandError::new_failed(&result.stderr));
        }
        Ok(match self.return_output {
            ReturnOutput::Combined => combine_output(result.stdout, result.stderr),
            ReturnOutput::Stdout => result.stdout,
            ReturnOutput::Stderr => result.stderr,
        })
    }

    pub fn program(&self) -> &str {
        "jj"
    }

    pub fn cwd(&self) -> &Path {
        if self.use_caller_cwd {
            &self.global_args.caller_cwd
        } else {
            Path::new(&*self.global_args.repository)
        }
    }

    pub fn jj_config(&self) -> Option<&OsStr> {
        if self.use_caller_cwd {
            None
        } else {
            self.global_args.config.as_deref()
        }
    }

    /// Full argument vector to pass to `jj`, including `--repository`, color, and `--config` flags
    pub fn args(&self, configs: &[&str]) -> Vec<String> {
        let mut argv = Vec::with_capacity(
            4 + DEFAULT_CONFIGS.len() * 2 + configs.len() * 2 + self.args.len() + 1,
        );
        argv.push("--repository".into());
        argv.push(self.global_args.repository.to_string());
        argv.push("--color".into());
        argv.push(if self.color { "always" } else { "never" }.into());
        for config in DEFAULT_CONFIGS {
            argv.push("--config".into());
            argv.push((*config).into());
        }
        if self.global_args.ignore_immutable {
            argv.push("--ignore-immutable".into());
        }
        for config in configs {
            argv.push("--config".into());
            argv.push((*config).into());
        }
        argv.extend(self.args.iter().cloned());
        argv
    }

    pub fn command(&self, configs: &[&str]) -> Command {
        let mut command = Command::new(self.program());
        if let Some(config) = self.jj_config() {
            command.env("JJ_CONFIG", config);
        }
        #[cfg(test)]
        crate::repository_tests::isolate(&mut command, Path::new(&*self.global_args.repository));
        command.current_dir(self.cwd());
        command.args(self.args(configs));
        command
    }

    fn run_streaming(
        &self,
        configs: &[&str],
        on_output: impl FnMut(&str) -> Result<()>,
    ) -> Result<String, JjCommandError> {
        let mut child = self
            .command(configs)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(JjCommandError::new_other)?;
        let stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");

        let streams = match self.return_output {
            ReturnOutput::Stderr => {
                stream_pipes(stderr, stdout, &mut child, on_output).map(|(err, out)| (out, err))
            }
            ReturnOutput::Stdout | ReturnOutput::Combined => {
                stream_pipes(stdout, stderr, &mut child, on_output)
            }
        };
        let (stdout, stderr) = match streams {
            Ok(pair) => pair,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        };
        let status = child.wait().map_err(JjCommandError::new_other)?;
        self.output(CommandResult {
            success: status.success(),
            stdout,
            stderr,
        })
    }
}

impl QueuedJjCommand {
    pub(crate) fn run(
        &self,
        capture_views: bool,
        run_effect: impl FnOnce(Arc<JjEffect>) -> Result<Option<CommandResult>>,
        on_output: impl FnMut(&str) -> Result<()>,
    ) -> Result<Option<String>, JjCommandError> {
        match self {
            Self::Frontend(effect) => match effect.as_ref() {
                JjEffect::View(spec) if capture_views => spec
                    .run_streaming(&["ui.paginate=never", "ui.diff-editor=:builtin"], on_output)
                    .map(Some),
                _ => run_effect(effect.clone())
                    .map_err(JjCommandError::new_other)?
                    .map(|result| effect.spec().output(result))
                    .transpose(),
            },
            Self::NonInteractive(command) => command.0.run_streaming(&[], on_output).map(Some),
        }
    }

    pub fn args(&self) -> &[String] {
        &self.spec().args
    }

    pub(crate) fn display_args(&self, current_repository: &str) -> Cow<'_, [String]> {
        let target = &self.spec().global_args.repository;
        if target.as_ref() == current_repository {
            return Cow::Borrowed(self.args());
        }
        let mut args = Vec::with_capacity(self.args().len() + 2);
        args.push("-R".into());
        args.push(shell_words::quote(target).into_owned());
        args.extend_from_slice(self.args());
        Cow::Owned(args)
    }

    pub fn sync(&self) -> bool {
        self.spec().sync
    }

    pub fn update_stale(&self) -> JjCommand {
        JjCommand::jj_workspace_update_stale(self.spec().global_args.clone())
    }

    fn spec(&self) -> &JjCommandSpec {
        match self {
            Self::Frontend(effect) => effect.spec(),
            Self::NonInteractive(command) => &command.0,
        }
    }
}

impl From<JjEffect> for QueuedJjCommand {
    fn from(command: JjEffect) -> Self {
        Self::Frontend(Arc::new(command))
    }
}

impl From<JjCommand> for QueuedJjCommand {
    fn from(command: JjCommand) -> Self {
        Self::NonInteractive(command)
    }
}

impl JjEffect {
    pub fn spec(&self) -> &JjCommandSpec {
        match self {
            Self::View(spec) | Self::Editor(spec) | Self::Interactive(spec) => spec,
        }
    }

    pub(crate) fn jj_diff_file(change_id: &str, file: &str, global_args: GlobalArgs) -> Self {
        let args = ["diff", "--revisions", change_id];
        Self::View(
            JjCommandSpec::new_skip_sync(&args, global_args, ReturnOutput::Combined)
                .file(Some(file)),
        )
    }

    pub(crate) fn jj_diff_from_to(
        from: &str,
        to: &str,
        file: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let args = ["diff", "--from", from, "--to", to];
        Self::View(
            JjCommandSpec::new_skip_sync(&args, global_args, ReturnOutput::Combined).file(file),
        )
    }

    pub(crate) fn jj_describe(change_id: &str, global_args: GlobalArgs) -> Self {
        let args = ["describe", change_id];
        Self::Editor(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub(crate) fn jj_show(change_id: &str, global_args: GlobalArgs) -> Self {
        let args = ["show", change_id];
        Self::View(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Combined,
        ))
    }

    pub(crate) fn jj_status(global_args: GlobalArgs) -> Self {
        let args = ["status"];
        Self::View(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Combined,
        ))
    }

    pub(crate) fn jj_commit(maybe_file_path: Option<&str>, global_args: GlobalArgs) -> Self {
        let args = ["commit"];
        Self::Editor(
            JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr).file(maybe_file_path),
        )
    }

    pub(crate) fn jj_raw(args: &str, global_args: GlobalArgs) -> Result<Self> {
        Ok(Self::Interactive(JjCommandSpec::new_raw(
            args,
            global_args,
        )?))
    }

    pub(crate) fn jj_split(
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
        Self::Interactive(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub(crate) fn jj_resolve(
        change_id: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let args = ["resolve", "-r", change_id];
        Self::Interactive(
            JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr).file(maybe_file_path),
        )
    }

    pub(crate) fn jj_squash(
        change_id: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let args = ["squash", "--revision", change_id];
        Self::Editor(
            JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr).file(maybe_file_path),
        )
    }

    pub(crate) fn jj_squash_into(
        from_change_id: &str,
        into_change_id: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let args = ["squash", "--from", from_change_id, "--into", into_change_id];
        Self::Editor(
            JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr).file(maybe_file_path),
        )
    }

    pub(crate) fn jj_evolog(change_id: &str, patch: bool, global_args: GlobalArgs) -> Self {
        let mut args = vec!["evolog", "-r", change_id];
        if patch {
            args.push("--patch");
        }
        Self::View(JjCommandSpec::new_skip_sync(
            &args,
            global_args,
            ReturnOutput::Combined,
        ))
    }

    pub(crate) fn jj_interdiff(
        from: &str,
        to: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let args = ["interdiff", "--from", from, "--to", to];
        Self::View(
            JjCommandSpec::new_skip_sync(&args, global_args, ReturnOutput::Combined)
                .file(maybe_file_path),
        )
    }
}

impl JjCommand {
    pub(crate) fn with_caller_cwd(mut self) -> Self {
        self.0.use_caller_cwd = true;
        self
    }

    pub fn run(&self) -> Result<String, JjCommandError> {
        let output = self
            .0
            .command(&[])
            .output()
            .map_err(JjCommandError::new_other)?;
        self.0.output(CommandResult::from(output))
    }

    pub fn jj_log(revset: &str, global_args: GlobalArgs) -> Self {
        let m = COMMIT_FIELD_MARKER_TEMPLATE;
        let escape = |expr: &str| {
            format!(r#"stringify({expr}).replace("\\", "\\\\").replace("{m}", "\\u")"#)
        };
        let template = format!(
            r#"stringify(concat(
                "{m}", change_id.shortest(8), if(divergent, "/" ++ change_offset),
                "{m}", commit_id,
                "{m}", if(current_working_copy, "Y", "N"),
                "{m}", if(empty, "Y", "N"),
                "{m}", if(stringify(builtin_log_compact).lines().len() > 1, "Y", "N"),
                "{m}", {workspaces},
                "{m}", {bookmarks},
                "{m}", {tags},
                "{m}", {description},
                "{m}"
            )) ++ builtin_log_compact"#,
            workspaces = escape("working_copies"),
            bookmarks = escape(
                r#"separate(" ",
                    local_bookmarks.map(|b| b.name()).join(" "),
                    remote_bookmarks.filter(|b| b.remote() != "git").map(|b| b.name() ++ "@" ++ b.remote()).join(" "),
                )"#,
            ),
            tags = escape(r#"tags.map(|t| t.name()).join(" ")"#),
            description = escape("description.first_line()"),
        );
        let args = [
            "log",
            "--ignore-working-copy",
            "--template",
            &template,
            "--revisions",
            revset,
        ];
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

    pub fn jj_diff_stat(commit_id: &str, global_args: GlobalArgs) -> Self {
        let template = r#"diff.stat().files().map(|f| concat(
            f.status_char(), "\0", f.path(), "\0", f.display_diff_path(), "\0",
            f.lines_added(), "\0", f.lines_removed(), "\0"
        )).join("")"#;
        let args = [
            "log",
            "--ignore-working-copy",
            "--no-graph",
            "--template",
            template,
            "--revisions",
            commit_id,
        ];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_diff_file(commit_id: &str, file: &str, global_args: GlobalArgs) -> Self {
        let args = [
            "diff",
            "--ignore-working-copy",
            "--color-words",
            "--revisions",
            commit_id,
        ];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stdout).file(Some(file)))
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
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr).file(maybe_file_path))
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
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr).file(maybe_file_path))
    }

    pub fn jj_squash(
        change_id: &str,
        maybe_file_path: Option<&str>,
        global_args: GlobalArgs,
    ) -> Self {
        let args = ["squash", "--revision", change_id];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr).file(maybe_file_path))
    }

    pub fn jj_edit(change_id: &str, global_args: GlobalArgs) -> Self {
        let args = ["edit", change_id];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr))
    }

    pub fn jj_untracked_status(global_args: GlobalArgs) -> Self {
        let args = ["status"];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_file_show(commit_id: &str, file_path: &str, global_args: GlobalArgs) -> Self {
        let args = [
            "file",
            "show",
            "--ignore-working-copy",
            "--revision",
            commit_id,
        ];
        Self(
            JjCommandSpec::new_no_color(&args, global_args, ReturnOutput::Stdout)
                .file(Some(file_path)),
        )
    }

    pub fn jj_file_track(file_path: &str, global_args: GlobalArgs) -> Self {
        let args = ["file", "track"];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr).file(Some(file_path)))
    }

    pub fn jj_file_untrack(file_path: &str, global_args: GlobalArgs) -> Self {
        let args = ["file", "untrack"];
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr).file(Some(file_path)))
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
        global_args: GlobalArgs,
    ) -> Self {
        let args = [
            "bookmark",
            "move",
            "--from",
            from_change_id,
            "--to",
            to_change_id,
        ];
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

    pub fn jj_bookmark_set(bookmark_names: &str, change_id: &str, global_args: GlobalArgs) -> Self {
        let args = ["bookmark", "set", bookmark_names, "--revision", change_id];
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

    pub fn jj_config_get_revsets_log(global_args: &GlobalArgs) -> Result<String, JjCommandError> {
        let output = global_args
            .workspace_command()
            .args(["config", "get", "revsets.log"])
            .output()
            .map_err(JjCommandError::new_other)?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(JjCommandError::new_failed(&String::from_utf8_lossy(
                &output.stderr,
            )))
        }
    }

    fn jj_workspace_list(template: &str, global_args: GlobalArgs) -> Self {
        let args = ["workspace", "list", "--ignore-working-copy", "-T", template];
        Self(JjCommandSpec::new_no_color(
            &args,
            global_args,
            ReturnOutput::Stdout,
        ))
    }

    pub fn jj_workspace_list_roots(global_args: GlobalArgs) -> Self {
        Self::jj_workspace_list(
            r#"name.substr(0) ++ "\0" ++ if(current_workspace, ".", if(root, root.absolute())) ++ "\0""#,
            global_args,
        )
    }

    pub fn jj_workspace_list_names(global_args: GlobalArgs) -> Self {
        // Render the raw name rather than a quoted revset symbol
        Self::jj_workspace_list(r#"name.substr(0) ++ "\0""#, global_args)
    }

    pub fn jj_workspace_list_current_name(global_args: GlobalArgs) -> Self {
        Self::jj_workspace_list(
            r#"if(target.current_working_copy(), name ++ "\n")"#,
            global_args,
        )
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
        Self(JjCommandSpec::new(&args, global_args, ReturnOutput::Stderr)).with_caller_cwd()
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

    pub fn jj_ensure_valid_repo(
        repository: &str,
        caller_cwd: &Path,
    ) -> Result<String, JjCommandError> {
        let output = base_jj_command(repository, caller_cwd, None)
            .args(["workspace", "root", "--color", "always"])
            .output()
            .map_err(JjCommandError::new_other)?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        } else {
            Err(JjCommandError::new_failed(&String::from_utf8_lossy(
                &output.stderr,
            )))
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
    fn new_failed(stderr: &str) -> Self {
        let stderr = ANSI.replace_all(stderr, "$1").trim().to_owned();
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
            Self::Failed { stderr } | Self::StaleWorkspace { stderr } => write!(f, "{stderr}"),
            Self::Other { err } => err.fmt(f),
        }
    }
}

impl std::error::Error for JjCommandError {}

fn is_stale_workspace_error(message: &str) -> bool {
    strip_ansi(message).contains("Run `jj workspace update-stale` to ")
}

fn combine_output(stdout: String, stderr: String) -> String {
    match (stdout.is_empty(), stderr.is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout,
        (true, false) => stderr,
        (false, false) => format!("{stdout}\n{stderr}"),
    }
}

fn stream_pipes(
    streamed: impl Read,
    drained: impl Read + Send,
    child: &mut Child,
    on_output: impl FnMut(&str) -> Result<()>,
) -> Result<(String, String), JjCommandError> {
    thread::scope(|scope| {
        let background = scope.spawn(|| read_all(drained));
        let foreground = read_lines(streamed, on_output);
        if foreground.is_err() {
            let _ = child.kill();
        }
        let background = background.join().expect("reader thread panicked");
        Ok((foreground?, background?))
    })
}

fn read_all(mut reader: impl Read) -> Result<String, JjCommandError> {
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(JjCommandError::new_other)?;
    Ok(decode_utf8(bytes))
}

fn read_lines(
    reader: impl Read,
    mut on_output: impl FnMut(&str) -> Result<()>,
) -> Result<String, JjCommandError> {
    let mut reader = BufReader::new(reader);
    let mut text = String::new();
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader
            .read_until(b'\n', &mut line)
            .map_err(JjCommandError::new_other)?
            == 0
        {
            break;
        }
        text.push_str(&String::from_utf8_lossy(&line));
        on_output(&text).map_err(JjCommandError::new_other)?;
    }
    Ok(text)
}
