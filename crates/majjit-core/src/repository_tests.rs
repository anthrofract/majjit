use crate::{
    CommandOutput, FileToOpen, Info, JjEffect, NodeKind, Reply, Request, Session, Worker,
    WorkerEvent,
    command::{Command, RestoreMode, SetRevsetMode, ViewMode},
    prompt::{Answer, PromptKind},
};
use anyhow::{Result, anyhow, bail, ensure};
use std::{
    env, fs,
    path::Path,
    process::{Command as Process, Output},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

// Start outside the workspace with a private jj config for each test
pub(crate) fn isolate(command: &mut Process, repo: &Path) {
    let home = repo.parent().unwrap();
    command
        .env_clear()
        .env("PATH", env::var_os("PATH").unwrap())
        .env("HOME", home)
        .env("JJ_USER", "Test User")
        .env("JJ_EMAIL", "test@example.org")
        .current_dir(home);
}

fn in_repo(test: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("repo");
    fs::create_dir(&repo)?;
    jj(&repo, &["debug", "init-simple"])?;
    test(&repo)
}

fn jj(repo: &Path, args: &[&str]) -> Result<String> {
    let mut command = Process::new("jj");
    isolate(&mut command, repo);
    let output = command.current_dir(repo).args(args).output()?;
    ensure!(
        output.status.success(),
        "jj {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

fn session(repo: &Path) -> Result<Session> {
    Session::new(repo.to_str().unwrap(), "::@".into())
}

fn dispatch(session: &mut Session, command: Command) -> Result<()> {
    session.dispatch(command, |_| bail!("Unexpected file open"))
}

fn step(session: &mut Session) -> Result<()> {
    session.process_jj_command_queue(|effect| bail!("Unexpected frontend effect: {effect:?}"))
}

fn start(repo: &Path) -> Result<Worker> {
    Worker::start(repo.to_str().unwrap().into(), "::@".into())
}

fn next_event(worker: &mut Worker) -> Result<WorkerEvent> {
    worker
        .wait_timeout(Duration::from_secs(5))?
        .ok_or_else(|| anyhow!("Worker timed out"))
}

fn ready(worker: &mut Worker) -> Result<Box<Session>> {
    let WorkerEvent::Ready(session) = next_event(worker)? else {
        bail!("Expected the session");
    };
    Ok(session)
}

/// Dispatches through the worker, failing on errors it reports in the info area
fn run(worker: &mut Worker, session: Box<Session>, command: Command) -> Result<Box<Session>> {
    worker.submit(session, Request::Dispatch(command))?;
    let session = ready(worker)?;
    if let Some(Info::Error(e)) = session.info() {
        bail!("{e}");
    }
    Ok(session)
}

/// Queues a view and processes it, leaving its jj effect pending
fn pending_view(
    worker: &mut Worker,
    session: Box<Session>,
) -> Result<(Arc<JjEffect>, Reply<Output>)> {
    let view = Command::View {
        mode: ViewMode::Default,
    };
    worker.submit(session, Request::Dispatch(view))?;
    let session = ready(worker)?;
    worker.submit(session, Request::ProcessQueue)?;
    let WorkerEvent::RunJj(effect, reply) = next_event(worker)? else {
        bail!("Expected a jj effect");
    };
    Ok((effect, reply))
}

#[test]
fn worker_holds_the_session_until_the_frontend_replies() -> Result<()> {
    in_repo(|repo| {
        let mut worker = start(repo)?;
        let session = ready(&mut worker)?;

        let (_, reply) = pending_view(&mut worker, session)?;
        assert!(worker.wait_timeout(Duration::ZERO)?.is_none());
        reply.send(Err(anyhow!("viewer failed")))?;
        let session = ready(&mut worker)?;
        assert!(matches!(session.info(), Some(Info::Error(e)) if e.contains("viewer failed")));

        let (_, reply) = pending_view(&mut worker, session)?;
        drop(reply);
        let session = ready(&mut worker)?;
        assert!(matches!(session.info(), Some(Info::Message("Cancelled"))));

        let (effect, reply) = pending_view(&mut worker, session)?;
        let JjEffect::View(spec) = effect.as_ref() else {
            bail!("Expected a view");
        };
        reply.send(Ok(spec.command(&[]).output()?))?;
        assert!(matches!(
            ready(&mut worker)?.info(),
            Some(Info::Commands { running: None, .. })
        ));
        Ok(())
    })
}

#[test]
fn worker_reports_startup_failure_and_stops() -> Result<()> {
    in_repo(|repo| {
        let mut worker = start(&repo.join("missing"))?;
        assert!(worker.wait_timeout(Duration::from_secs(5)).is_err());
        assert!(matches!(next_event(&mut worker), Err(e) if e.to_string() == "Worker stopped"));
        Ok(())
    })
}

#[test]
fn dropping_the_worker_while_a_reply_is_outstanding_stops_it() -> Result<()> {
    in_repo(|repo| {
        let mut worker = start(repo)?;
        let session = ready(&mut worker)?;
        let (_, reply) = pending_view(&mut worker, session)?;
        let (dropped, done) = mpsc::channel();
        thread::spawn(move || {
            drop(worker);
            dropped.send(())
        });
        done.recv_timeout(Duration::from_secs(5))?;
        assert!(reply.send(Err(anyhow!("too late"))).is_err());
        Ok(())
    })
}

#[test]
fn refresh_preserves_expanded_files_but_only_restores_hunks_for_the_same_commit() -> Result<()> {
    in_repo(|repo| {
        let file = repo.join("notes.txt");
        fs::write(&file, "original\n")?;
        let mut s = session(repo)?;
        dispatch(&mut s, Command::MoveIn)?;
        dispatch(&mut s, Command::MoveIn)?;
        let hunk = s.selected().unwrap().clone();
        assert_eq!(hunk.kind(), NodeKind::Hunk);
        dispatch(&mut s, Command::ToggleLogListFold)?;
        dispatch(&mut s, Command::DescribeInline)?;
        s.take_changes();
        dispatch(&mut s, Command::Refresh)?;
        assert!(s.prompt().is_some());
        assert!(!s.take_changes().log_changed);

        jj(repo, &["bookmark", "create", "topic"])?;
        dispatch(&mut s, Command::Refresh)?;
        assert!(s.prompt().is_none());
        assert!(
            s.visible_nodes()
                .any(|n| n.id == hunk && n.folded == Some(true))
        );

        fs::write(file, "rewritten content\n")?;
        dispatch(&mut s, Command::Refresh)?;
        let replacement = s
            .visible_nodes()
            .find(|n| n.id.kind() == NodeKind::Hunk)
            .unwrap();
        assert_eq!(replacement.id.file_path(), Some("notes.txt"));
        assert_ne!(replacement.id, hunk);
        assert_eq!(replacement.folded, Some(false));

        jj(repo, &["describe", "-m", "updated"])?;
        dispatch(&mut s, Command::Refresh)?;
        assert!(s.visible_nodes().any(|n| n.id.kind() == NodeKind::Hunk));
        Ok(())
    })
}

#[test]
fn external_new_keeps_the_selected_revision_and_opens_historical_and_working_copy_files()
-> Result<()> {
    in_repo(|repo| {
        let file = repo.join("notes.txt");
        fs::write(&file, "previous\n")?;
        let mut worker = start(repo)?;
        let s = ready(&mut worker)?;
        let previous = s.selected().unwrap().clone();
        jj(repo, &["new"])?;
        fs::write(&file, "current\n")?;
        let s = run(&mut worker, s, Command::Refresh)?;
        assert_eq!(s.selected(), Some(&previous));
        assert_eq!(
            s.visible_nodes().find(|n| n.id == previous).unwrap().folded,
            Some(true)
        );
        assert_eq!(s.visible_nodes().next().unwrap().folded, Some(false));
        let s = run(&mut worker, s, Command::MoveIn)?;
        worker.submit(s, Request::Dispatch(Command::Open))?;
        let WorkerEvent::OpenFile(
            FileToOpen::Revision {
                path,
                commit_id,
                contents,
                ..
            },
            reply,
        ) = next_event(&mut worker)?
        else {
            bail!("Expected a historical file");
        };
        assert_eq!(path, Path::new("notes.txt"));
        assert_eq!(Some(&*commit_id), previous.commit_id());
        assert_eq!(contents, "previous\n");
        reply.send(Ok(()))?;

        let s = ready(&mut worker)?;
        let s = run(&mut worker, s, Command::MoveIn)?;
        assert!(s.visible_nodes().any(|n| n.id.kind() == NodeKind::Hunk));
        jj(repo, &["edit", "@-"])?;
        let mut s = run(&mut worker, s, Command::Refresh)?;
        let file_id = {
            let mut nodes = s.visible_nodes();
            assert_eq!(nodes.next().unwrap().folded, Some(false));
            let selected = nodes.next().unwrap();
            assert_eq!(selected.id.file_path(), Some("notes.txt"));
            assert_eq!(selected.folded, Some(true));
            selected.id
        };
        s.select(file_id);
        worker.submit(s, Request::Dispatch(Command::Open))?;
        let WorkerEvent::OpenFile(FileToOpen::WorkingCopy(path), reply) = next_event(&mut worker)?
        else {
            bail!("Expected a working copy file");
        };
        assert_eq!(path, file);
        reply.send(Ok(()))?;
        assert!(matches!(
            ready(&mut worker)?.info(),
            Some(Info::Message("Opened notes.txt"))
        ));
        Ok(())
    })
}

#[test]
fn file_view_from_outside_the_workspace_limits_the_diff_to_the_selected_path() -> Result<()> {
    in_repo(|repo| {
        fs::create_dir(repo.join("docs"))?;
        fs::write(repo.join("docs/my notes.txt"), "selected content\n")?;
        fs::write(repo.join("other.txt"), "unrelated content\n")?;
        let mut s = session(repo)?;
        let file = s
            .visible_nodes()
            .find(|n| n.id.file_path() == Some("docs/my notes.txt"))
            .unwrap();
        assert!(matches!(
            file.content,
            crate::NodeContent::File {
                display_path: "docs/my notes.txt",
                ..
            }
        ));
        s.select(file.id);
        dispatch(
            &mut s,
            Command::View {
                mode: ViewMode::Default,
            },
        )?;
        let mut diff = String::new();
        s.process_jj_command_queue(|effect| {
            let JjEffect::View(spec) = effect.as_ref() else {
                bail!("Expected a diff view")
            };
            let output = spec.command(&[]).output()?;
            diff = String::from_utf8_lossy(&output.stdout).into_owned();
            Ok(Some(output))
        })?;
        assert!(diff.contains("selected content"));
        assert!(!diff.contains("unrelated content"));
        Ok(())
    })
}

#[test]
fn restoring_a_literal_file_does_not_touch_files_matching_its_name_as_a_glob() -> Result<()> {
    in_repo(|repo| {
        let selected = "invoice?.txt";
        fs::write(repo.join(selected), "selected\n")?;
        fs::write(repo.join("invoice1.txt"), "keep\n")?;
        let mut s = session(repo)?;
        let file = s
            .visible_nodes()
            .find(|n| n.id.file_path() == Some(selected))
            .unwrap();
        s.select(file.id);
        dispatch(
            &mut s,
            Command::Restore {
                mode: RestoreMode::ChangesIn,
            },
        )?;
        step(&mut s)?;
        assert!(!repo.join(selected).exists());
        assert_eq!(fs::read_to_string(repo.join("invoice1.txt"))?, "keep\n");
        Ok(())
    })
}

#[test]
fn file_picker_and_diff_keep_literal_quotes_and_backslashes() -> Result<()> {
    in_repo(|repo| {
        let path = r#"-say "hello" \ [1].txt "#;
        fs::write(repo.join(path), "contents\n")?;
        let mut s = session(repo)?;
        dispatch(&mut s, Command::FileTrack)?;
        let PromptKind::Select { candidates } = &s.prompt().unwrap().kind else {
            bail!("Expected file choices");
        };
        assert_eq!(candidates[0].display, path);
        s.clear();
        dispatch(&mut s, Command::MoveIn)?;
        dispatch(&mut s, Command::MoveIn)?;
        assert!(s.visible_nodes().any(|node| matches!(node.content,
            crate::NodeContent::Line(text) if text.contains("contents"))));
        Ok(())
    })
}

#[test]
fn custom_commands_and_workspace_destinations_are_relative_to_the_caller() -> Result<()> {
    in_repo(|repo| {
        fs::write(repo.join("notes.txt"), "from the caller\n")?;
        let mut s = session(repo)?;
        dispatch(&mut s, Command::Custom)?;
        s.submit_prompt(Some(Answer::Text("file show repo/notes.txt".into())))?;
        step(&mut s)?;
        assert!(matches!(
            s.info(),
            Some(Info::Commands { finished: [CommandOutput::Command { output, .. }], .. })
                if output == "from the caller\n"
        ));

        dispatch(&mut s, Command::WorkspaceAddPathOnly)?;
        s.submit_prompt(Some(Answer::Text("sibling".into())))?;
        step(&mut s)?;
        assert!(repo.with_file_name("sibling").join(".jj").is_dir());
        Ok(())
    })
}

#[test]
fn file_revsets_resolve_from_the_workspace_root() -> Result<()> {
    in_repo(|repo| {
        fs::write(repo.join("notes.txt"), "selected\n")?;
        let s = Session::new(repo.to_str().unwrap(), r#"files("notes.txt")"#.into())?;
        assert!(
            s.visible_nodes()
                .any(|n| n.id.file_path() == Some("notes.txt"))
        );
        Ok(())
    })
}

#[test]
fn empty_revset_keeps_the_previous_log_and_selection() -> Result<()> {
    in_repo(|repo| {
        let mut s = session(repo)?;
        let before: Vec<_> = s.visible_nodes().map(|n| n.id).collect();
        let selected = s.selected().cloned();
        dispatch(
            &mut s,
            Command::SetRevset {
                mode: SetRevsetMode::Custom,
            },
        )?;
        s.submit_prompt(Some(Answer::Text("none()".into())))?;
        assert!(matches!(s.info(), Some(Info::Error(error)) if error.contains("none()")));
        assert_eq!(s.revset(), "::@");
        assert_eq!(s.selected(), selected.as_ref());
        assert_eq!(s.visible_nodes().map(|n| n.id).collect::<Vec<_>>(), before);
        Ok(())
    })
}

#[test]
fn bookmark_rename_applies_both_prompt_answers_and_refreshes_the_picker() -> Result<()> {
    in_repo(|repo| {
        jj(repo, &["bookmark", "create", "alpha", "other"])?;
        let mut s = session(repo)?;
        dispatch(&mut s, Command::BookmarkRename)?;
        let PromptKind::Select { candidates } = &s.prompt().unwrap().kind else {
            bail!("Expected bookmark choices");
        };
        let alpha = candidates
            .iter()
            .position(|c| c.display == "alpha")
            .unwrap();
        s.submit_prompt(Some(Answer::Choice(alpha)))?;
        s.submit_prompt(Some(Answer::Text("renamed".into())))?;
        step(&mut s)?;
        dispatch(&mut s, Command::SelectByBookmark)?;
        let PromptKind::Select { candidates } = &s.prompt().unwrap().kind else {
            bail!("Expected bookmarks in the refreshed log");
        };
        let mut names: Vec<_> = candidates.iter().map(|c| c.display.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["other", "renamed"]);
        Ok(())
    })
}

#[test]
fn bookmark_picker_keeps_the_original_target_after_navigation() -> Result<()> {
    in_repo(|repo| {
        jj(repo, &["bookmark", "create", "feature"])?;
        jj(repo, &["new"])?;
        let mut s = session(repo)?;
        let original = s.selected().unwrap().clone();
        dispatch(&mut s, Command::BookmarkSet)?;
        let other = s
            .visible_nodes()
            .find(|n| n.id.kind() == NodeKind::Commit && n.id != original)
            .unwrap();
        s.select(other.id);
        s.submit_prompt(Some(Answer::Choice(0)))?;
        step(&mut s)?;
        let target = jj(repo, &["log", "-r", "feature", "-G", "-T", "commit_id"])?;
        assert_eq!(original.commit_id(), Some(target.as_str()));
        Ok(())
    })
}

#[test]
fn stale_workspace_is_updated_before_retrying_the_original_command() -> Result<()> {
    in_repo(|repo| {
        let other = repo.with_file_name("other");
        jj(
            repo,
            &["workspace", "add", "-r", "@", other.to_str().unwrap()],
        )?;
        let mut s = session(&other)?;
        dispatch(&mut s, Command::DescribeInline)?;
        s.submit_prompt(Some(Answer::Text("queued edit".into())))?;

        fs::write(repo.join("new-file"), "from parent\n")?;
        jj(repo, &["util", "snapshot"])?;
        step(&mut s)?;
        assert!(
            matches!(s.info(), Some(Info::Commands { running: Some(args), .. })
            if args == ["workspace", "update-stale"])
        );
        step(&mut s)?;
        assert_eq!(fs::read_to_string(other.join("new-file"))?, "from parent\n");
        step(&mut s)?;
        assert!(!s.has_queued_jj_commands());
        assert_eq!(
            jj(
                &other,
                &[
                    "log",
                    "-r",
                    "@",
                    "--no-graph",
                    "-T",
                    "description.first_line()"
                ]
            )?,
            "queued edit"
        );
        Ok(())
    })
}
