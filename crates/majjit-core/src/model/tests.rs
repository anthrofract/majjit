use super::{CommandOutput, FileToOpen, Info, Session, fixture};
use crate::{
    CommandResult, NodeId, NodeKind,
    command::{Command, SquashMode, ViewMode},
    prompt::{Answer, PromptKind},
    shell_out::JjEffect,
};
use anyhow::Result;
use std::path::Path;

fn dispatch(session: &mut Session, command: Command) -> Result<()> {
    session.dispatch(command, |_| panic!("Unexpected file open"))
}

fn first_visible(session: &Session, predicate: impl Fn(&NodeId) -> bool) -> NodeId {
    session
        .visible_nodes()
        .map(|node| node.id)
        .find(predicate)
        .unwrap()
}

fn queued_command(session: &Session) -> String {
    assert_eq!(session.queued_jj_commands.len(), 1);
    session.queued_jj_commands[0].args().join(" ")
}

fn command_feedback(session: &Session) -> Vec<(String, &str)> {
    let Some(Info::Commands(finished)) = session.info() else {
        panic!("Expected command feedback");
    };
    finished
        .iter()
        .map(|entry| match entry.as_ref() {
            CommandOutput::Command { args, output } => (args.join(" "), output.as_str()),
            CommandOutput::StaleWorkspace(_) => panic!("Unexpected stale workspace"),
        })
        .collect()
}

#[test]
fn folding_a_saved_file_does_not_move_its_highlight_to_the_next_row() -> Result<()> {
    let mut session = fixture()?;
    let commit = session.selected().unwrap().clone();
    session.move_in()?;
    let file = session.selected().unwrap().clone();
    session.save_selection();
    session.move_out()?;

    let highlighted: Vec<_> = session
        .visible_nodes()
        .filter(|node| node.id.is_saved(session.saved()))
        .map(|node| node.id)
        .collect();
    assert_eq!(highlighted, std::slice::from_ref(&commit));
    assert_eq!(session.get_saved_file_path(), Some("src/new.rs"));

    session.take_changes();
    assert!(!session.select(file.clone()));
    assert_eq!(session.selected(), Some(&commit));
    assert!(!session.take_changes().selection_changed);
    session.move_in()?;
    assert_eq!(session.selected(), Some(&file));
    assert!(file.is_saved(session.saved()));
    Ok(())
}

#[test]
fn a_picker_target_survives_expansion_above_it() -> Result<()> {
    let mut session = fixture()?;
    session.toggle_current_fold()?;
    session.select_in_revset();
    let PromptKind::Select { candidates, .. } = &session.prompt().unwrap().kind else {
        panic!("Expected revision choices");
    };
    let root = candidates
        .iter()
        .position(|candidate| candidate.display == "zzzzzzzz")
        .unwrap();

    session.toggle_current_fold()?;
    session.submit_prompt(Some(Answer::Choice(root)))?;
    assert_eq!(session.get_selected_change_id(), Some("zzzzzzzz"));
    Ok(())
}

#[test]
fn named_workspace_keeps_the_first_answer_and_advances_prompt_id() -> Result<()> {
    let mut model = fixture()?;
    model.jj_workspace_add_named();
    let first_id = model.prompt().unwrap().id;
    model.submit_prompt(Some(Answer::Text("  feature  ".into())))?;
    let second = model.prompt().unwrap();
    assert_eq!(second.title, "Workspace path");
    assert_ne!(second.id, first_id);
    assert!(model.queued_jj_commands.is_empty());

    model.submit_prompt(Some(Answer::Text("../work".into())))?;
    assert!(model.prompt().is_none());
    assert_eq!(
        queued_command(&model),
        "workspace add --name feature ../work"
    );
    Ok(())
}

#[test]
fn queue_shows_progress_between_effects_and_keeps_their_output() -> Result<()> {
    let mut model = fixture()?;
    model.queue_jj_commands(vec![
        JjEffect::jj_describe("qpzmwktr", model.global_args.clone()).into(),
        JjEffect::jj_status(model.global_args.clone()).into(),
    ])?;

    let mut progress = Vec::new();
    let description = "\x1b[1mUpdated description\x1b[0m\n";
    let status = "Workspace is clean\n";
    model.process_jj_command_queue(
        false,
        |finished, args, _| {
            if let Some(first) = finished.first() {
                assert!(matches!(first.as_ref(),
                    CommandOutput::Command { output, .. } if output == description));
            }
            progress.push((finished.len(), args.join(" ")));
            Ok(())
        },
        |effect| {
            let stderr = match effect.as_ref() {
                JjEffect::Editor(_) | JjEffect::Interactive(_) => description,
                JjEffect::View(_) => status,
            };
            Ok(Some(CommandResult {
                success: true,
                stdout: String::new(),
                stderr: stderr.into(),
            }))
        },
    )?;
    assert_eq!(
        progress,
        [(0, "describe qpzmwktr".into()), (1, "status".into())]
    );
    assert_eq!(
        command_feedback(&model),
        [
            ("describe qpzmwktr".into(), description),
            ("status".into(), status)
        ]
    );
    Ok(())
}

#[test]
fn a_saved_file_is_squashed_into_another_revision_after_folding() -> Result<()> {
    let mut session = fixture()?;
    dispatch(&mut session, Command::MoveIn)?;
    dispatch(&mut session, Command::SaveSelection)?;
    dispatch(&mut session, Command::MoveOut)?;
    let root = first_visible(&session, |id| id.commit_id() == Some("00000000"));
    session.select(root);

    dispatch(
        &mut session,
        Command::Squash {
            mode: SquashMode::Into,
        },
    )?;
    assert_eq!(
        queued_command(&session),
        r#"squash --from qpzmwktr --into zzzzzzzz root-file:"src/new.rs""#
    );

    session.clear();
    dispatch(
        &mut session,
        Command::Squash {
            mode: SquashMode::Into,
        },
    )?;
    assert!(matches!(
        session.info(),
        Some(Info::Message(message)) if message == "Invalid selection"
    ));
    assert!(session.queued_jj_commands.is_empty());
    Ok(())
}

#[test]
fn view_from_trunk_to_selection_uses_fork_point() -> Result<()> {
    let mut session = fixture()?;
    dispatch(
        &mut session,
        Command::View {
            mode: ViewMode::FromTrunkToSelection,
        },
    )?;
    assert_eq!(
        queued_command(&session),
        "diff --from fork_point(trunk()|qpzmwktr) --to qpzmwktr"
    );
    Ok(())
}

#[test]
fn view_from_selection_to_destination_preserves_saved_file_path() -> Result<()> {
    let mut session = fixture()?;
    dispatch(&mut session, Command::MoveIn)?;
    dispatch(&mut session, Command::SaveSelection)?;
    let root = first_visible(&session, |id| id.commit_id() == Some("00000000"));
    session.select(root);

    dispatch(
        &mut session,
        Command::View {
            mode: ViewMode::FromSelectionToDestination,
        },
    )?;
    assert_eq!(
        queued_command(&session),
        r#"diff --from qpzmwktr --to zzzzzzzz root-file:"src/new.rs""#
    );
    Ok(())
}

#[test]
fn cancelling_the_second_workspace_prompt_queues_nothing() -> Result<()> {
    let mut session = fixture()?;
    dispatch(&mut session, Command::WorkspaceAddNamed)?;
    session.submit_prompt(Some(Answer::Text("feature".into())))?;
    session.submit_prompt(None)?;

    assert!(session.prompt().is_none());
    assert!(matches!(session.info(), Some(Info::Message(message)) if message == "Cancelled"));
    assert!(session.queued_jj_commands.is_empty());
    Ok(())
}

#[test]
fn cancelling_an_effect_skips_the_rest_of_the_queue() -> Result<()> {
    let mut model = fixture()?;
    model.queue_jj_commands(vec![
        JjEffect::jj_describe("qpzmwktr", model.global_args.clone()).into(),
        JjEffect::jj_status(model.global_args.clone()).into(),
    ])?;
    model.process_jj_command_queue(
        false,
        |_, args, _| {
            assert_eq!(args, ["describe", "qpzmwktr"]);
            Ok(())
        },
        |_| Ok(None),
    )?;
    assert!(matches!(model.info(), Some(Info::Message(message)) if message == "Cancelled"));
    assert!(model.queued_jj_commands.is_empty());
    Ok(())
}

#[test]
fn a_failed_command_drops_the_rest_of_the_queue_and_shows_its_error() -> Result<()> {
    let mut model = fixture()?;
    model.queue_jj_commands(vec![
        JjEffect::jj_describe("qpzmwktr", model.global_args.clone()).into(),
        JjEffect::jj_status(model.global_args.clone()).into(),
    ])?;
    model.process_jj_command_queue(
        false,
        |_, _, _| Ok(()),
        |_| {
            Ok(Some(CommandResult {
                success: false,
                stdout: String::new(),
                stderr: "Error: Commit abc12345 is immutable\n".into(),
            }))
        },
    )?;

    assert_eq!(
        command_feedback(&model),
        [(
            "describe qpzmwktr".into(),
            "Error: Commit abc12345 is immutable"
        )]
    );
    assert!(model.queued_jj_commands.is_empty());
    Ok(())
}

#[test]
fn a_diff_line_in_the_working_copy_opens_at_its_line_number() -> Result<()> {
    let mut session = fixture()?;
    let line = first_visible(&session, |id| id.kind() == NodeKind::Line);
    session.select(line);

    session.dispatch(Command::Open, |_| Ok(None))?;
    assert!(matches!(session.info(), Some(Info::Message(message)) if message == "Cancelled"));

    let mut opened = None;
    session.dispatch(Command::Open, |file| {
        let FileToOpen::WorkingCopy { path, line } = file else {
            panic!("Expected the working copy file");
        };
        opened = Some((path, line));
        Ok(Some(()))
    })?;
    assert_eq!(
        opened,
        Some((Path::new("demo").join("src/new.rs"), Some(10)))
    );
    assert!(matches!(
        session.info(),
        Some(Info::Message(message)) if message == "Opened src/new.rs"
    ));

    dispatch(&mut session, Command::Commit)?;
    assert_eq!(queued_command(&session), r#"commit root-file:"src/new.rs""#);
    Ok(())
}

#[test]
fn a_prompt_acts_on_the_revision_selected_when_it_opened() -> Result<()> {
    for (command, answer, expected) in [
        (Command::DescribeInline, "msg", "describe qpzmwktr -m msg"),
        (
            Command::BookmarkCreate,
            "feature",
            "bookmark create --revision qpzmwktr feature",
        ),
    ] {
        let mut session = fixture()?;
        dispatch(&mut session, command)?;
        let root = first_visible(&session, |id| id.commit_id() == Some("00000000"));
        session.select(root);

        session.submit_prompt(Some(Answer::Text(answer.into())))?;
        assert_eq!(queued_command(&session), expected);
    }
    Ok(())
}

#[test]
fn local_dispatch_handles_loaded_navigation_and_custom_revset_pickers() -> Result<()> {
    let mut session = fixture()?;
    // Loaded commit/file navigation runs locally without queueing on the worker
    for command in [Command::MoveIn, Command::SaveSelection, Command::MoveOut] {
        assert!(session.is_local(&command));
        session.dispatch_local(command)?;
    }

    // Prompts and I/O commands stay on the worker path
    assert!(!session.is_local(&Command::EditTarget));
    assert!(!session.is_local(&Command::Refresh));

    // Custom revset answers work on Select prompts with allow_custom
    dispatch(&mut session, Command::EditTarget)?;
    let PromptKind::Select {
        candidates,
        allow_custom,
    } = &session.prompt().unwrap().kind
    else {
        panic!("Expected select prompt");
    };
    assert!(allow_custom);
    assert!(
        candidates
            .windows(2)
            .all(|pair| pair[0].display <= pair[1].display)
    );
    session.submit_prompt(Some(Answer::Text("@--".into())))?;
    assert_eq!(queued_command(&session), "edit @--");
    Ok(())
}
