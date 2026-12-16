use super::{CommandOutput, FileToOpen, Info, Session, fixture};
use crate::{
    NodeId, NodeKind,
    command::{Command, SquashMode},
    prompt::Answer,
    shell_out::JjEffect,
};
use anyhow::Result;
use std::{
    path::Path,
    process::{ExitStatus, Output},
};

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

/// Finished commands with their output text, and the running command
fn command_feedback(session: &Session) -> (Vec<(String, &str)>, Option<String>) {
    let Some(Info::Commands { finished, running }) = session.info() else {
        panic!("Expected command feedback");
    };
    let finished = finished
        .iter()
        .map(|entry| match entry {
            CommandOutput::Command { args, output } => (args.join(" "), output.as_str()),
            CommandOutput::StaleWorkspace(_) => panic!("Unexpected stale workspace"),
        })
        .collect();
    (finished, running.map(|args| args.join(" ")))
}

#[test]
fn folding_a_saved_file_does_not_move_its_highlight_to_the_next_row() -> Result<()> {
    let mut session = fixture()?;
    let commit = session.selected().unwrap().clone();
    session.move_in()?;
    let file = session.selected().unwrap().clone();
    session.save_selection()?;
    session.move_out()?;

    let highlighted: Vec<_> = session
        .visible_nodes()
        .filter(|node| node.id.is_saved(session.saved()))
        .map(|node| node.id)
        .collect();
    assert_eq!(highlighted, [commit]);
    assert_eq!(session.get_saved_file_path(), Some("src/new.rs"));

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
    let crate::prompt::PromptKind::Select { candidates } = &session.prompt().unwrap().kind else {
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
fn named_workspace_keeps_the_first_answer_while_asking_for_the_path() -> Result<()> {
    let mut model = fixture()?;
    model.jj_workspace_add_named()?;
    model.submit_prompt(Some(Answer::Text("  feature  ".into())))?;
    assert_eq!(model.prompt().unwrap().title, "Workspace path");
    assert!(!model.has_queued_jj_commands());

    model.submit_prompt(Some(Answer::Text("../work".into())))?;
    assert!(model.prompt().is_none());
    assert_eq!(
        command_feedback(&model),
        (
            vec![],
            Some("workspace add --name feature ../work".to_string())
        )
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

    model.process_jj_command_queue(|effect| {
        assert!(matches!(effect.as_ref(), JjEffect::Interactive(_)));
        Ok(Some(Output {
            status: ExitStatus::default(),
            stdout: Vec::new(),
            stderr: b"\x1b[1mUpdated description\x1b[0m\n".to_vec(),
        }))
    })?;
    let describe = (
        "describe qpzmwktr".to_string(),
        "\x1b[1mUpdated description\x1b[0m\n",
    );
    assert_eq!(
        command_feedback(&model),
        (vec![describe.clone()], Some("status".to_string()))
    );

    model.process_jj_command_queue(|effect| {
        assert!(matches!(effect.as_ref(), JjEffect::View(_)));
        Ok(Some(Output {
            status: ExitStatus::default(),
            stdout: Vec::new(),
            stderr: b"Workspace is clean\n".to_vec(),
        }))
    })?;
    let status = ("status".to_string(), "Workspace is clean\n");
    assert_eq!(command_feedback(&model), (vec![describe, status], None));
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
        command_feedback(&session),
        (
            vec![],
            Some(r#"squash --from qpzmwktr --into zzzzzzzz root-file:"src/new.rs""#.to_string())
        )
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
        Some(Info::Message("Invalid selection"))
    ));
    assert!(!session.has_queued_jj_commands());
    Ok(())
}

#[test]
fn cancelling_the_second_workspace_prompt_queues_nothing() -> Result<()> {
    let mut session = fixture()?;
    dispatch(&mut session, Command::WorkspaceAddNamed)?;
    session.submit_prompt(Some(Answer::Text("feature".into())))?;
    session.submit_prompt(None)?;

    assert!(session.prompt().is_none());
    assert!(matches!(session.info(), Some(Info::Message("Cancelled"))));
    assert!(!session.has_queued_jj_commands());
    Ok(())
}

// Constructing a failed exit status needs a platform extension
#[cfg(unix)]
#[test]
fn a_failed_command_drops_the_rest_of_the_queue_and_shows_its_error() -> Result<()> {
    use std::os::unix::process::ExitStatusExt;

    let mut model = fixture()?;
    model.queue_jj_commands(vec![
        JjEffect::jj_describe("qpzmwktr", model.global_args.clone()).into(),
        JjEffect::jj_status(model.global_args.clone()).into(),
    ])?;
    model.process_jj_command_queue(|_| {
        Ok(Some(Output {
            status: ExitStatus::from_raw(1 << 8),
            stdout: Vec::new(),
            stderr: b"Error: Commit abc12345 is immutable\n".to_vec(),
        }))
    })?;

    assert_eq!(
        command_feedback(&model),
        (
            vec![(
                "describe qpzmwktr".to_string(),
                "Error: Commit abc12345 is immutable"
            )],
            None
        )
    );
    assert!(!model.has_queued_jj_commands());
    Ok(())
}

#[test]
fn a_diff_line_in_the_working_copy_acts_on_its_file() -> Result<()> {
    let mut session = fixture()?;
    let line = first_visible(&session, |id| id.kind() == NodeKind::Line);
    session.select(line);

    session.dispatch(Command::Open, |_| Ok(None))?;
    assert!(matches!(session.info(), Some(Info::Message("Cancelled"))));

    let mut opened = None;
    session.dispatch(Command::Open, |file| {
        let FileToOpen::WorkingCopy(path) = file else {
            panic!("Expected the working copy file");
        };
        opened = Some(path);
        Ok(Some(()))
    })?;
    assert_eq!(opened, Some(Path::new("demo").join("src/new.rs")));
    assert!(matches!(
        session.info(),
        Some(Info::Message("Opened src/new.rs"))
    ));

    dispatch(&mut session, Command::Commit)?;
    assert_eq!(
        command_feedback(&session),
        (vec![], Some(r#"commit root-file:"src/new.rs""#.to_string()))
    );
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
        assert_eq!(
            command_feedback(&session),
            (vec![], Some(expected.to_string()))
        );
    }
    Ok(())
}
