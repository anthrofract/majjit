use super::*;

const LOG: &str = concat!(
    "\x1b[32m@\x1b[0m  _MAJJIT_qpzmwktr_MAJJIT_abc12345_MAJJIT_Y_MAJJIT_N_MAJJIT_N_MAJJIT_N",
    "_MAJJIT_default@_MAJJIT_topic main@origin_MAJJIT_v1_MAJJIT_dev@example.org",
    "_MAJJIT_2026-01-01 12:00:00_MAJJIT_Rename parser_MAJJIT_",
    "\x1b[35mqpzmwktr\x1b[0m topic abc12345\n",
    "│  Rename parser\n",
    "~\n",
    "┴  _MAJJIT_zzzzzzzz_MAJJIT_00000000_MAJJIT_N_MAJJIT_N_MAJJIT_Y_MAJJIT_Y",
    "_MAJJIT__MAJJIT__MAJJIT__MAJJIT__MAJJIT__MAJJIT__MAJJIT_root()\n",
);

const STATS: &str = concat!(
    "R\0src/new.rs\0src/{old => new}.rs\0",
    "2\0",
    "1\0",
    "A\0test data\0test data\0",
    "3\0",
    "0\0",
);

const DIFF: &str = concat!(
    "Modified regular file src/new.rs:\n",
    "  10   10: fn \x1b[31mold\x1b[0m\x1b[32mnew\x1b[0m() {\n",
    "  11   11: }\n",
    "    ...\n",
    "       30: // added\n",
);

pub(crate) fn expanded_log() -> Result<JjLog> {
    let mut log_tree = CommitOrText::parse(LOG, "@ | root()")?;
    let CommitOrText::Commit(commit) = &mut log_tree[0] else {
        bail!("Expected working copy");
    };
    (commit.file_diffs, commit.diff_stat) = FileDiff::parse(STATS, &commit.commit_id)?;
    commit.loaded = true;
    commit.unfolded = true;
    let file = &mut commit.file_diffs[0];
    file.diff_hunks = DiffHunk::parse(DIFF)?;
    file.loaded = true;
    file.unfolded = true;
    Ok(JjLog { log_tree })
}

#[test]
fn diff_line_identity_survives_reordered_revisions_and_files() -> Result<()> {
    let log = expanded_log()?;
    let first_line = |log: &JjLog| {
        log.visible_nodes()
            .find(|node| node.id.kind() == NodeKind::Line)
            .unwrap()
            .id
    };
    let id = first_line(&log);
    let mut refreshed = expanded_log()?;
    let CommitOrText::Commit(commit) = &mut refreshed.log_tree[0] else {
        bail!("Expected working copy");
    };
    commit.file_diffs.move_index(0, 1);
    refreshed.log_tree.move_index(2, 0);
    assert_eq!(first_line(&refreshed), id);
    assert!(refreshed.is_visible(&id));
    assert_eq!(id.file_path(), Some("src/new.rs"));
    assert_eq!(id.parent().unwrap().kind(), NodeKind::Hunk);
    Ok(())
}

#[test]
fn log_keeps_revision_targets_separate_from_display_text() -> Result<()> {
    let log = JjLog {
        log_tree: CommitOrText::parse(LOG, "@ | root()")?,
    };
    let current = log.get_current_commit().unwrap();
    assert_eq!(current.change_id, "qpzmwktr");
    assert_eq!(current.commit_id.as_ref(), "abc12345");
    assert_eq!(current.bookmarks, ["topic", "main@origin"]);
    assert_eq!(current.tags, ["v1"]);
    assert_eq!(current.workspaces, ["default@"]);
    assert_eq!(
        current.description_first_line.as_deref(),
        Some("Rename parser")
    );
    assert!(
        log.get_commit("zzzzzzzz")
            .unwrap()
            .description_first_line
            .is_none()
    );
    Ok(())
}

#[test]
fn rename_uses_the_destination_path_and_both_files_count_toward_totals() -> Result<()> {
    let (files, total) = FileDiff::parse(STATS, "abc12345")?;
    assert_eq!(files[0].path.as_ref(), "src/new.rs");
    assert_eq!(files[1].path.as_ref(), "test data");
    assert_eq!((total.lines_added, total.lines_deleted), (5, 1));
    Ok(())
}

#[test]
fn context_gap_separates_a_replacement_from_a_pure_insertion() -> Result<()> {
    let hunks = DiffHunk::parse(DIFF)?;
    let ranges: Vec<_> = hunks
        .iter()
        .map(|h| (h.old_start, h.old_end, h.new_start, h.new_end))
        .collect();
    assert_eq!(ranges, [(10, 11, 10, 11), (0, 0, 30, 30)]);
    Ok(())
}
