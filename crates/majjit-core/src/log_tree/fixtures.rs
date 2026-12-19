use super::*;

const LOG: &str = concat!(
    "\x1b[32m@\x1b[0m  \x1fqpzmwktr\x1fabc12345\x1fY\x1fN\x1fY",
    "\x1fdefault@\x1ftopic main@origin\x1fv1\x1fRename parser\x1f",
    "\x1b[35mqpzmwktr\x1b[0m topic abc12345\n",
    "│  Rename parser\n",
    "~\n",
    "┴  \x1fzzzzzzzz\x1f00000000\x1fN\x1fY\x1fN",
    "\x1f\x1f\x1f\x1f\x1froot()\n",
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
    expanded_log_with(DIFF)
}

fn expanded_log_with(diff: &str) -> Result<JjLog> {
    let mut log_tree = CommitOrText::parse(LOG, "@ | root()")?;
    let CommitOrText::Commit(commit) = &mut log_tree[0] else {
        bail!("Expected working copy");
    };
    (commit.file_diffs, commit.diff_stat) = FileDiff::parse(STATS, &commit.commit_id)?;
    commit.loaded = true;
    commit.unfolded = true;
    let file = &mut commit.file_diffs[0];
    file.diff_hunks = DiffHunk::parse(diff)?;
    file.loaded = true;
    file.unfolded = true;
    Ok(JjLog {
        log_tree,
        ..JjLog::default()
    })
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
        ..JjLog::default()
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
fn escaped_unit_separators_and_spoofed_description_headers_parse_cleanly() -> Result<()> {
    let spoofed = "@  \x1fdeadbeef\x1f01234567\x1fY\x1fN\x1fY\x1f\x1f\x1f\x1ffake\x1fheader";
    let escaped_spoofed = spoofed.replace('\\', "\\\\").replace('\x1f', "\\u");
    let log_str = format!(
        concat!(
            "@  \x1fqpzmwktr\x1fabc12345\x1fY\x1fY\x1fY\x1f\x1f\x1f\x1f{}\x1f",
            "qpzmwktr \x1f header\n",
            "│  {}\n",
        ),
        escaped_spoofed, spoofed
    );
    let log = JjLog {
        log_tree: CommitOrText::parse(&log_str, "@")?,
        ..JjLog::default()
    };
    assert_eq!(log.commits().count(), 1);
    assert_eq!(
        log.get_current_commit()
            .unwrap()
            .description_first_line
            .as_deref(),
        Some(spoofed)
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
fn diff_targets_distinguish_deleted_lines_from_their_replacements() -> Result<()> {
    let log = expanded_log_with(concat!(
        "Modified regular file src/new.rs:\n",
        "   1     : removed\n",
        "    ...\n",
        "  12   11: context\n",
        "  13     : old\n",
        "       12: new\n",
    ))?;
    let targets = log
        .visible_nodes()
        .filter(|node| matches!(node.id.kind(), NodeKind::Hunk | NodeKind::Line))
        .map(|node| log.diff_line(&node.id))
        .collect::<Vec<_>>();
    assert_eq!(
        targets,
        [
            Some(DiffLine::Old(1)),
            Some(DiffLine::Old(1)),
            Some(DiffLine::New(11)),
            Some(DiffLine::New(11)),
            Some(DiffLine::Old(13)),
            Some(DiffLine::New(12)),
            None,
        ]
    );
    Ok(())
}

#[test]
fn diff_lines_keep_their_text_and_number_each_side_independently() -> Result<()> {
    let cases = [
        (
            concat!(
                "\x1b[31m   9\x1b[0m \x1b[32m   9\x1b[0m: context\n",
                "  10   10: \x1b[31mold\x1b[32mnew\x1b[0m\n",
                "\x1b[31m  11\x1b[0m     : gone\n",
                "     \x1b[32m  11\x1b[0m: added\n",
                "    ...    fn helper(x: u32) {\n",
                "9999 10000: }\n10000     : ",
            ),
            vec![(9, 10000, 9, 10000)],
            vec![
                (Some(9), Some(9)),
                (Some(10), Some(10)),
                (Some(11), None),
                (None, Some(11)),
                (None, None),
                (Some(9999), Some(10000)),
                (Some(10000), None),
            ],
        ),
        (
            DIFF.split_once('\n').unwrap().1,
            vec![(10, 11, 10, 11), (0, 0, 30, 30)],
            vec![(Some(10), Some(10)), (Some(11), Some(11)), (None, Some(30))],
        ),
        (
            "        1: hello\n        2: ",
            vec![(0, 0, 1, 2)],
            vec![(None, Some(1)), (None, Some(2))],
        ),
        (
            "   1     : bye\n   2     : ",
            vec![(1, 2, 0, 0)],
            vec![(Some(1), None), (Some(2), None)],
        ),
        (
            "    \x1b[33m(empty)\x1b[0m",
            vec![(0, 0, 0, 0)],
            vec![(None, None)],
        ),
        (
            "    \x1b[33m(binary)\x1b[0m",
            vec![(0, 0, 0, 0)],
            vec![(None, None)],
        ),
    ];
    for (body, hunks, numbers) in cases {
        let log = expanded_log_with(&format!("Modified regular file src/new.rs:\n{body}"))?;
        let mut ranges = Vec::new();
        let mut lines = Vec::new();
        for node in log.visible_nodes() {
            match node.content {
                NodeContent::Hunk {
                    old_start,
                    old_end,
                    new_start,
                    new_end,
                } => {
                    ranges.push((old_start, old_end, new_start, new_end));
                }
                NodeContent::Line {
                    text: Some(text),
                    source,
                } => {
                    lines.push((text, (source.old_line, source.new_line)));
                }
                _ => {}
            }
        }
        assert_eq!(ranges, hunks, "{body}");
        let source = body.trim_end().lines().filter(|line| line.trim() != "...");
        assert_eq!(lines, source.zip(numbers).collect::<Vec<_>>(), "{body}");
    }
    Ok(())
}

#[test]
fn first_change_line_skips_leading_context() {
    let row = |old_line, new_line| SourceLine { old_line, new_line };
    let cases = [
        (vec![row(Some(10), Some(10)), row(None, Some(11))], Some(11)),
        (
            vec![
                row(Some(4), Some(4)),
                row(Some(5), None),
                row(None, Some(5)),
            ],
            Some(5),
        ),
        (
            vec![
                row(Some(1), Some(1)),
                row(Some(2), None),
                row(Some(3), Some(2)),
            ],
            Some(2),
        ),
        (vec![row(Some(1), None), row(Some(2), Some(1))], Some(1)),
        (vec![row(Some(8), Some(8)), row(Some(9), None)], Some(9)),
        (vec![row(None, None)], None),
    ];
    for (rows, expected) in cases {
        let hunk = &DiffHunk::from_source(vec![rows])[0];
        assert_eq!(hunk.first_change_line(), expected);
    }
}
