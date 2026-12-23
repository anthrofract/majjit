use crate::{
    CommandResult, FileToOpen, Info, JjEffect, NodeKind, OperationMonitor, Reply, Request, Session,
    Worker, WorkerEvent,
    command::{Command, RestoreMode, SetRevsetMode, ViewMode},
    prompt::{Answer, PromptKind},
};
use anyhow::{Result, anyhow, bail, ensure};
use std::{
    env, fs,
    path::Path,
    process::Command as Process,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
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
    Session::new(
        repo.to_str().unwrap(),
        repo.parent().unwrap().to_path_buf(),
        "::@".into(),
        Default::default(),
    )
}

fn dispatch(session: &mut Session, command: Command) -> Result<()> {
    session.dispatch(command, |_| bail!("Unexpected file open"))
}

fn drain(session: &mut Session) -> Result<()> {
    session.process_jj_command_queue(
        false,
        |_, _, _| Ok(()),
        |effect| bail!("Unexpected frontend effect: {effect:?}"),
    )
}

fn start(repo: &Path) -> Result<Worker> {
    Worker::start(
        repo.to_str().unwrap().into(),
        repo.parent().unwrap().to_path_buf(),
        "::@".into(),
    )
}

fn next_event(worker: &mut Worker) -> Result<WorkerEvent> {
    worker
        .wait_timeout(Duration::from_secs(5))?
        .ok_or_else(|| anyhow!("Worker timed out"))
}

fn ready(worker: &mut Worker) -> Result<&mut Session> {
    let WorkerEvent::Ready = next_event(worker)? else {
        bail!("Expected the session");
    };
    Ok(worker.session_mut().unwrap())
}

/// Dispatches through the worker, failing on errors it reports in the info area
fn run(worker: &mut Worker, command: Command) -> Result<&mut Session> {
    worker.submit(Request::Dispatch(command))?;
    let session = ready(worker)?;
    if let Some(Info::Error(e)) = session.info() {
        bail!("{e}");
    }
    Ok(session)
}

/// Dispatches a view, leaving its jj effect pending
fn pending_view(worker: &mut Worker) -> Result<(Arc<JjEffect>, Reply<CommandResult>)> {
    let view = Command::View {
        mode: ViewMode::Default,
    };
    worker.submit(Request::Dispatch(view))?;
    assert!(matches!(
        next_event(worker)?,
        WorkerEvent::Progress {
            finished,
            running,
            output,
        } if finished.is_empty() && running[0] == "show" && output.is_empty()
    ));
    let WorkerEvent::RunJj(effect, reply) = next_event(worker)? else {
        bail!("Expected a jj effect");
    };
    Ok((effect, reply))
}

#[test]
fn worker_holds_the_session_until_the_frontend_replies() -> Result<()> {
    in_repo(|repo| {
        let mut worker = start(repo)?;
        assert!(worker.session().is_none());
        ready(&mut worker)?;
        let selected = worker.session().unwrap().selected().cloned();

        let (_, reply) = pending_view(&mut worker)?;
        assert!(worker.session().is_none());
        assert!(worker.submit(Request::Dispatch(Command::Refresh)).is_err());
        assert!(worker.wait_timeout(Duration::ZERO)?.is_none());
        reply.send(Err(anyhow!("viewer failed")))?;
        let session = ready(&mut worker)?;
        assert_eq!(session.selected(), selected.as_ref());
        assert!(matches!(session.info(), Some(Info::Error(e)) if e.contains("viewer failed")));

        let (_, reply) = pending_view(&mut worker)?;
        drop(reply);
        let session = ready(&mut worker)?;
        assert!(matches!(session.info(), Some(Info::Message(message)) if message == "Cancelled"));

        let (effect, reply) = pending_view(&mut worker)?;
        let JjEffect::View(spec) = effect.as_ref() else {
            bail!("Expected a view");
        };
        assert_eq!(spec.program(), "jj");
        assert_eq!(spec.cwd(), repo);
        assert!(spec.args(&[]).iter().any(|arg| arg == "show"));
        reply.send(Ok(CommandResult::from(spec.command(&[]).output()?)))?;
        assert!(matches!(
            ready(&mut worker)?.info(),
            Some(Info::Commands(_))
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
        ready(&mut worker)?;
        let (_, reply) = pending_view(&mut worker)?;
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
fn operation_monitor_ignores_initial_state_and_wakes_on_external_operation() -> Result<()> {
    in_repo(|repo| {
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_clone = wakes.clone();
        let (tx, rx) = mpsc::channel();
        let monitor = OperationMonitor::start_with_wake(repo.to_str().unwrap(), move || {
            wakes_clone.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(());
        })?;
        // No spurious change before an operation happens
        assert!(!monitor.take_change()?);
        assert_eq!(wakes.load(Ordering::SeqCst), 0);

        jj(repo, &["bookmark", "create", "watch-test"])?;
        rx.recv_timeout(Duration::from_secs(5))?;
        assert!(monitor.take_change()?);
        assert!(wakes.load(Ordering::SeqCst) >= 1);
        Ok(())
    })
}

#[test]
fn refresh_keeps_command_output_until_dismissed() -> Result<()> {
    in_repo(|repo| {
        fs::write(repo.join("notes.txt"), "original\n")?;
        let mut s = session(repo)?;
        dispatch(&mut s, Command::Custom)?;
        s.submit_prompt(Some(Answer::Text("status".into())))?;
        drain(&mut s)?;

        jj(repo, &["new"])?;
        dispatch(&mut s, Command::Refresh)?;
        assert!(matches!(
            s.info(),
            Some(Info::Commands(finished)) if finished[0].output.contains("notes.txt")
        ));
        s.clear();
        assert!(s.info().is_none());
        Ok(())
    })
}

#[test]
fn refresh_preserves_expanded_files_and_selection_for_unchanged_commits() -> Result<()> {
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
        assert_eq!(s.selected(), Some(&hunk));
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
fn commit_message_with_majjit_text_loads_cleanly() -> Result<()> {
    in_repo(|repo| {
        jj(repo, &["describe", "-m", "Remove _MAJJIT_ delimiter"])?;
        let s = session(repo)?;
        assert!(s.selected().is_some());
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
        let previous_file = s
            .visible_nodes()
            .find(|n| n.id.kind() == NodeKind::File)
            .unwrap()
            .id;
        jj(repo, &["new"])?;
        fs::write(&file, "current\n")?;
        let s = run(&mut worker, Command::Refresh)?;
        assert!(!s.select(previous_file));
        assert_eq!(s.selected(), Some(&previous));
        assert_eq!(
            s.visible_nodes().find(|n| n.id == previous).unwrap().folded,
            Some(true)
        );
        assert_eq!(s.visible_nodes().next().unwrap().folded, Some(false));
        run(&mut worker, Command::MoveIn)?;
        worker.submit(Request::Dispatch(Command::Open))?;
        let WorkerEvent::OpenFile(
            FileToOpen::Revision {
                path,
                commit_id,
                contents,
                line,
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
        assert_eq!(line, None);
        reply.send(Ok(()))?;

        ready(&mut worker)?;
        let s = run(&mut worker, Command::MoveIn)?;
        assert!(s.visible_nodes().any(|n| n.id.kind() == NodeKind::Hunk));
        jj(repo, &["edit", "@-"])?;
        let s = run(&mut worker, Command::Refresh)?;
        let file_id = {
            let mut nodes = s.visible_nodes();
            assert_eq!(nodes.next().unwrap().folded, Some(false));
            let selected = nodes.next().unwrap();
            assert_eq!(selected.id.file_path(), Some("notes.txt"));
            assert_eq!(selected.folded, Some(true));
            selected.id
        };
        assert!(s.select(file_id));
        worker.submit(Request::Dispatch(Command::Open))?;
        let WorkerEvent::OpenFile(FileToOpen::WorkingCopy { path, line }, reply) =
            next_event(&mut worker)?
        else {
            bail!("Expected a working copy file");
        };
        assert_eq!(path, file);
        assert_eq!(line, None);
        reply.send(Ok(()))?;
        assert!(matches!(
            ready(&mut worker)?.info(),
            Some(Info::Message(message)) if message == "Opened notes.txt"
        ));
        Ok(())
    })
}

#[test]
fn opening_a_non_working_copy_file_opens_the_working_copy_when_unchanged_on_disk() -> Result<()> {
    in_repo(|repo| {
        let file = repo.join("notes.txt");
        fs::write(&file, "same\n")?;
        jj(repo, &["new"])?;
        let mut worker = start(repo)?;
        let s = ready(&mut worker)?;
        let parent = s
            .visible_nodes()
            .find(|n| n.id.kind() == NodeKind::Commit && s.selected() != Some(&n.id))
            .unwrap()
            .id;
        assert!(s.select(parent));
        run(&mut worker, Command::MoveIn)?;

        worker.submit(Request::Dispatch(Command::Open))?;
        let WorkerEvent::OpenFile(FileToOpen::WorkingCopy { path, line }, reply) =
            next_event(&mut worker)?
        else {
            bail!("Expected a working copy file");
        };
        assert_eq!(path, file);
        assert_eq!(line, None);
        reply.send(Ok(()))?;
        assert!(matches!(
            ready(&mut worker)?.info(),
            Some(Info::Message(message)) if message == "Opened notes.txt"
        ));

        // Once the disk copy diverges (even before jj snapshots), fall back to a read-only revision
        fs::write(&file, "edited on disk\n")?;
        worker.submit(Request::Dispatch(Command::Open))?;
        let WorkerEvent::OpenFile(
            FileToOpen::Revision {
                path,
                contents,
                line,
                ..
            },
            reply,
        ) = next_event(&mut worker)?
        else {
            bail!("Expected a historical file after disk edit");
        };
        assert_eq!(path, Path::new("notes.txt"));
        assert_eq!(contents, "same\n");
        assert_eq!(line, None);
        reply.send(Ok(()))?;
        ready(&mut worker)?;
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
        s.process_jj_command_queue(
            false,
            |_, _, _| Ok(()),
            |effect| {
                let JjEffect::View(spec) = effect.as_ref() else {
                    bail!("Expected a diff view")
                };
                let result = CommandResult::from(spec.command(&[]).output()?);
                diff = result.stdout.clone();
                Ok(Some(result))
            },
        )?;
        assert!(diff.contains("selected content"));
        assert!(!diff.contains("unrelated content"));
        Ok(())
    })
}

#[test]
fn operation_monitor_resolves_repo_from_subdirectory() -> Result<()> {
    in_repo(|repo| {
        let nested = repo.join("a/b/c");
        fs::create_dir_all(&nested)?;
        let monitor = OperationMonitor::start(nested.to_str().unwrap())?;
        assert!(!monitor.take_change()?);
        jj(repo, &["describe", "-m", "from outside"])?;
        let mut saw_change = false;
        for _ in 0..20 {
            if monitor.take_change()? {
                saw_change = true;
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        assert!(saw_change);
        Ok(())
    })
}

#[test]
fn commit_description_with_unit_separator_and_backslash_loads_cleanly() -> Result<()> {
    in_repo(|repo| {
        let desc = "keep \\ and \x1f intact";
        jj(repo, &["describe", "-m", desc])?;
        let mut s = session(repo)?;
        dispatch(&mut s, Command::DescribeInline)?;
        assert!(matches!(
            &s.prompt().unwrap().kind,
            PromptKind::Text { initial } if initial == desc
        ));
        Ok(())
    })
}

#[test]
fn bookmark_delete_picker_rejects_custom_input() -> Result<()> {
    in_repo(|repo| {
        jj(repo, &["bookmark", "create", "main", "-r", "@"])?;
        let mut s = session(repo)?;
        dispatch(&mut s, Command::BookmarkDelete)?;
        let prompt = s.prompt().unwrap();
        assert!(matches!(
            prompt.kind,
            PromptKind::Select {
                allow_custom: false,
                ..
            }
        ));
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
        drain(&mut s)?;
        assert!(!repo.join(selected).exists());
        assert_eq!(fs::read_to_string(repo.join("invoice1.txt"))?, "keep\n");
        Ok(())
    })
}

#[test]
fn file_picker_and_diff_keep_literal_quotes_and_backslashes() -> Result<()> {
    in_repo(|repo| {
        jj(
            repo,
            &["config", "set", "--repo", "snapshot.auto-track", "none()"],
        )?;
        let path = r#"-say "hello" \ [1].txt "#;
        fs::write(repo.join(path), "contents\n")?;
        let mut s = session(repo)?;
        dispatch(&mut s, Command::FileTrack)?;
        let PromptKind::Select { candidates, .. } = &s.prompt().unwrap().kind else {
            bail!("Expected file choices");
        };
        assert_eq!(candidates[0].display, path);
        s.submit_prompt(Some(Answer::Choice(0)))?;
        drain(&mut s)?;
        dispatch(&mut s, Command::MoveIn)?;
        dispatch(&mut s, Command::MoveIn)?;
        assert!(s.visible_nodes().any(|node| matches!(node.content,
            crate::NodeContent::Line { text: Some(text), source: crate::SourceLine { old_line: None, new_line: Some(1) } } if text.contains("contents"))));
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
        drain(&mut s)?;
        assert!(matches!(
            s.info(),
            Some(Info::Commands(finished)) if finished[0].output == "from the caller\n"
        ));

        dispatch(&mut s, Command::WorkspaceAddPathOnly)?;
        s.submit_prompt(Some(Answer::Text("sibling".into())))?;
        drain(&mut s)?;
        assert!(repo.with_file_name("sibling").join(".jj").is_dir());
        Ok(())
    })
}

#[test]
fn workspace_edit_uses_the_change_selected_at_confirmation() -> Result<()> {
    in_repo(|repo| {
        jj(repo, &["workspace", "add", "-r", "@", "../other workspace"])?;
        fs::write(repo.join("notes.txt"), "parent\n")?;
        jj(repo, &["commit", "-m", "parent"])?;
        let mut s = session(repo)?;
        let current = s.selected().unwrap().clone();
        dispatch(&mut s, Command::WorkspaceEdit)?;
        s.submit_prompt(Some(Answer::Choice(1)))?;
        drain(&mut s)?;
        let other = repo.with_file_name("other workspace");
        assert!(!other.join("notes.txt").exists());

        let parent = s
            .visible_nodes()
            .find(|n| n.id.kind() == NodeKind::Commit && n.id != current)
            .unwrap()
            .id;
        assert!(s.select(parent.clone()));
        dispatch(&mut s, Command::WorkspaceEditConfirm)?;
        drain(&mut s)?;
        let lines = crate::render::info(s.info().unwrap());
        let header = shell_words::split(lines[0].text())?;
        assert_eq!(&header[..3], ["❯", "jj", "-R"]);
        assert_eq!(Path::new(&header[3]), other.canonicalize()?);
        assert_eq!(header[4], "edit");
        let edited = jj(&other, &["log", "-r", "@", "-G", "-T", "commit_id"])?;
        assert_eq!(parent.commit_id(), Some(edited.as_str()));
        assert_eq!(s.selected(), Some(&current));
        Ok(())
    })
}

#[test]
fn workspace_new_checks_out_a_child_of_immutable_trunk_in_the_chosen_workspace() -> Result<()> {
    in_repo(|repo| {
        jj(repo, &["commit", "-m", "base"])?;
        jj(repo, &["bookmark", "create", "base", "-r", "@-"])?;
        jj(
            repo,
            &[
                "config",
                "set",
                "--repo",
                r#"revset-aliases."trunk()""#,
                "base",
            ],
        )?;
        jj(repo, &["workspace", "add", "-r", "@", "../other"])?;
        let id = |rev| jj(repo, &["log", "-G", "-r", rev, "-T", "commit_id"]);
        let current = id("@")?;
        let mut s = session(repo)?;
        dispatch(&mut s, Command::WorkspaceEdit)?;
        s.submit_prompt(Some(Answer::Choice(1)))?;
        dispatch(&mut s, Command::WorkspaceNewAfterTrunk)?;
        drain(&mut s)?;

        assert_eq!(id("@")?, current);
        assert_ne!(id("other@")?, current);
        assert_eq!(id("other@-")?, id("trunk() & immutable()")?);
        Ok(())
    })
}

#[test]
fn file_revsets_resolve_from_the_workspace_root() -> Result<()> {
    in_repo(|repo| {
        fs::write(repo.join("notes.txt"), "selected\n")?;
        let s = Session::new(
            repo.to_str().unwrap(),
            repo.parent().unwrap().to_path_buf(),
            r#"files("notes.txt")"#.into(),
            Default::default(),
        )?;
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
        let PromptKind::Select { candidates, .. } = &s.prompt().unwrap().kind else {
            bail!("Expected bookmark choices");
        };
        let alpha = candidates
            .iter()
            .position(|c| c.display == "alpha")
            .unwrap();
        s.submit_prompt(Some(Answer::Choice(alpha)))?;
        s.submit_prompt(Some(Answer::Text("renamed".into())))?;
        drain(&mut s)?;
        dispatch(&mut s, Command::SelectByBookmark)?;
        let PromptKind::Select { candidates, .. } = &s.prompt().unwrap().kind else {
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
        drain(&mut s)?;
        let target = jj(repo, &["log", "-r", "feature", "-G", "-T", "commit_id"])?;
        assert_eq!(original.commit_id(), Some(target.as_str()));
        Ok(())
    })
}

#[test]
fn stale_workspace_updates_on_startup_refresh_and_prompt_submission() -> Result<()> {
    in_repo(|repo| {
        let other = repo.with_file_name("other");
        jj(
            repo,
            &["workspace", "add", "-r", "@", other.to_str().unwrap()],
        )?;
        fs::write(repo.join("notes"), "initial\n")?;
        jj(repo, &["util", "snapshot"])?;
        let mut worker = start(&other)?;
        ready(&mut worker)?;
        assert_eq!(fs::read_to_string(other.join("notes"))?, "initial\n");

        fs::write(repo.join("notes"), "updated\n")?;
        jj(repo, &["util", "snapshot"])?;
        assert!(run(&mut worker, Command::Refresh)?.info().is_none());
        assert_eq!(fs::read_to_string(other.join("notes"))?, "updated\n");
        run(&mut worker, Command::DescribeInline)?;
        fs::write(repo.join("new-file"), "from parent\n")?;
        jj(repo, &["util", "snapshot"])?;
        worker.submit(Request::SubmitPrompt(Some(Answer::Text(
            "queued edit".into(),
        ))))?;

        let mut commands = Vec::new();
        let mut streamed_output = false;
        let s = loop {
            match next_event(&mut worker)? {
                WorkerEvent::Ready => break worker.session_mut().unwrap(),
                WorkerEvent::Progress {
                    finished,
                    running,
                    output,
                } => {
                    if !output.is_empty() {
                        streamed_output = true;
                    } else {
                        commands.push((finished.len(), running));
                    }
                }
                _ => bail!("Unexpected worker event"),
            }
        };
        assert!(streamed_output);
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].0, 0);
        assert_eq!(commands[0].1[0], "describe");
        assert!(matches!(s.info(), Some(Info::Commands(finished)) if finished.len() == 1));
        assert_eq!(fs::read_to_string(other.join("new-file"))?, "from parent\n");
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

#[test]
fn capture_views_streams_view_commands_without_frontend_effects() -> Result<()> {
    in_repo(|repo| {
        let mut worker = Worker::start_with_wake(
            repo.to_str().unwrap().into(),
            repo.parent().unwrap().to_path_buf(),
            "::@".into(),
            false,
            true,
            || {},
        )?;
        ready(&mut worker)?;
        worker.submit(Request::Dispatch(Command::Status))?;
        let mut streamed = String::new();
        let s = loop {
            match next_event(&mut worker)? {
                WorkerEvent::Ready => break worker.session_mut().unwrap(),
                WorkerEvent::Progress {
                    running, output, ..
                } => {
                    assert_eq!(running, ["status"]);
                    streamed = output;
                }
                _ => bail!("Unexpected worker event"),
            }
        };
        assert!(streamed.contains("The working copy has no changes."));
        assert!(matches!(s.info(), Some(Info::Commands(finished)) if finished.len() == 1));
        Ok(())
    })
}
