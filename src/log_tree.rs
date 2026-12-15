use crate::model::GlobalArgs;
use crate::shell_out::JjCommand;
use ansi_to_tui::IntoText;
use anyhow::{Error, Result, anyhow, bail};
use ratatui::{
    style::{Color, Style},
    text::{Line, Span, Text},
};
use regex::Regex;
use std::{collections::HashSet, fmt};

#[derive(Debug)]
pub struct JjLog {
    pub log_tree: Vec<CommitOrText>,
}

impl JjLog {
    pub fn new() -> Result<Self> {
        Ok(JjLog {
            log_tree: Vec::new(),
        })
    }

    pub fn load_log_tree(&mut self, global_args: &GlobalArgs, revset: &str) -> Result<()> {
        let mut tree = CommitOrText::load_all(global_args, revset)?;
        FoldSnapshot::capture(&self.log_tree).restore(&mut tree, global_args)?;
        self.log_tree = tree;
        Ok(())
    }

    pub fn flatten_log(&mut self) -> Result<(Vec<Text<'static>>, Vec<TreePosition>)> {
        let mut log_list = Vec::new();
        let mut log_list_tree_positions = Vec::new();

        for (commit_or_text_idx, commit_or_text) in self.log_tree.iter_mut().enumerate() {
            commit_or_text.flatten(
                vec![commit_or_text_idx],
                &mut log_list,
                &mut log_list_tree_positions,
            )?;
        }

        Ok((log_list, log_list_tree_positions))
    }

    pub fn get_tree_node(&mut self, tree_pos: &TreePosition) -> Result<&mut dyn LogTreeNode> {
        // Traverse to commit
        let commit_or_text = &mut self.log_tree[tree_pos[COMMIT_OR_TEXT_IDX]];
        let commit = match commit_or_text {
            CommitOrText::InfoText(info_text) => {
                return Ok(info_text);
            }
            CommitOrText::Commit(commit) => commit,
        };

        let file_diff_idx = if tree_pos.len() <= FILE_DIFF_IDX {
            return Ok(commit);
        } else {
            tree_pos[FILE_DIFF_IDX]
        };

        // Traverse to file diff
        if !commit.loaded {
            bail!("Trying to get unloaded file diffs for commit");
        }
        let file_diff = &mut commit.file_diffs[file_diff_idx];
        let diff_hunk_idx = if tree_pos.len() <= DIFF_HUNK_IDX {
            return Ok(file_diff);
        } else {
            tree_pos[DIFF_HUNK_IDX]
        };

        // Traverse to diff hunk
        if !file_diff.loaded {
            bail!("Trying to get unloaded diff hunks for file diff");
        }
        let diff_hunk = &mut file_diff.diff_hunks[diff_hunk_idx];
        let diff_hunk_line_idx = if tree_pos.len() <= DIFF_HUNK_LINE_IDX {
            return Ok(diff_hunk);
        } else {
            tree_pos[DIFF_HUNK_LINE_IDX]
        };

        // Traverse to diff hunk line
        let diff_hunk_line = &mut diff_hunk.diff_hunk_lines[diff_hunk_line_idx];
        Ok(diff_hunk_line)
    }

    pub fn get_tree_commit(&self, tree_pos: &TreePosition) -> Option<&Commit> {
        let commit_or_text = &self.log_tree[tree_pos[COMMIT_OR_TEXT_IDX]];
        match commit_or_text {
            CommitOrText::InfoText(_) => None,
            CommitOrText::Commit(commit) => Some(commit),
        }
    }

    pub fn get_commit_and_file_diff(
        &self,
        tree_pos: &TreePosition,
    ) -> Option<(&Commit, &FileDiff)> {
        let file_idx = *tree_pos.get(FILE_DIFF_IDX)?;
        let commit = self.get_tree_commit(tree_pos)?;
        Some((commit, &commit.file_diffs[file_idx]))
    }

    pub fn get_current_commit(&self) -> Option<&Commit> {
        // TODO: cache this instead of looping each time?
        self.log_tree.iter().find_map(|item| match item {
            CommitOrText::Commit(commit) if commit.current_working_copy => Some(commit),
            _ => None,
        })
    }

    pub fn reset_folds(&mut self) {
        for item in &mut self.log_tree {
            let CommitOrText::Commit(commit) = item else {
                continue;
            };
            commit.unfolded = false;
            for file_diff in &mut commit.file_diffs {
                file_diff.unfolded = false;
                for diff_hunk in &mut file_diff.diff_hunks {
                    diff_hunk.unfolded = true;
                }
            }
        }
    }

    pub fn unfold_current_commit(&mut self, global_args: &GlobalArgs) -> Result<()> {
        let current_commit = self.log_tree.iter_mut().find_map(|item| match item {
            CommitOrText::Commit(commit) if commit.current_working_copy => Some(commit),
            _ => None,
        });
        if let Some(commit) = current_commit
            && commit.is_folded()
        {
            commit.toggle_fold(global_args)?;
        }
        Ok(())
    }

    pub fn get_commit(&self, change_id: &str) -> Option<&Commit> {
        self.log_tree.iter().find_map(|item| match item {
            CommitOrText::Commit(commit) if commit.change_id == change_id => Some(commit),
            _ => None,
        })
    }

    pub fn toggle_fold(
        &mut self,
        global_args: &GlobalArgs,
        tree_pos: &TreePosition,
    ) -> Result<usize> {
        let mut tree_pos = tree_pos.clone();
        tree_pos.truncate(DIFF_HUNK_IDX + 1);
        let node = self.get_tree_node(&tree_pos)?;
        node.toggle_fold(global_args)?;
        Ok(node.flat_log_idx())
    }
}

#[derive(Default)]
struct FoldSnapshot<'a> {
    folded_working_copy: Option<&'a str>,
    expanded_changes: HashSet<&'a str>,
    expanded_files: HashSet<(&'a str, &'a str)>,
    collapsed_hunks: HashSet<(&'a str, &'a str, usize)>,
}

impl<'a> FoldSnapshot<'a> {
    fn capture(tree: &'a [CommitOrText]) -> Self {
        let mut folds = Self::default();
        for item in tree {
            let CommitOrText::Commit(commit) = item else {
                continue;
            };
            let id = commit.change_id.as_str();
            if commit.is_folded() {
                if commit.current_working_copy {
                    folds.folded_working_copy = Some(id);
                }
                continue;
            }
            folds.expanded_changes.insert(id);
            for file in &commit.file_diffs {
                if file.is_folded() {
                    continue;
                }
                folds.expanded_files.insert((id, &file.path));
                for (index, hunk) in file.diff_hunks.iter().enumerate() {
                    if hunk.is_folded() {
                        folds
                            .collapsed_hunks
                            .insert((&commit.commit_id, &file.path, index));
                    }
                }
            }
        }
        folds
    }

    fn restore(&self, tree: &mut [CommitOrText], global_args: &GlobalArgs) -> Result<()> {
        for item in tree {
            let CommitOrText::Commit(commit) = item else {
                continue;
            };
            let id = commit.change_id.as_str();
            let new_working_copy =
                commit.current_working_copy && self.folded_working_copy != Some(id);
            if !new_working_copy && !self.expanded_changes.contains(id) {
                continue;
            }

            commit.toggle_fold(global_args)?;
            for file in &mut commit.file_diffs {
                let key = (commit.change_id.as_str(), file.path.as_str());
                if !self.expanded_files.contains(&key) {
                    continue;
                }
                file.toggle_fold(global_args)?;
                for (index, hunk) in file.diff_hunks.iter_mut().enumerate() {
                    let key = (commit.commit_id.as_str(), file.path.as_str(), index);
                    hunk.unfolded = !self.collapsed_hunks.contains(&key);
                }
            }
        }
        Ok(())
    }
}

pub trait LogTreeNode {
    fn render(&self) -> Result<Text<'static>>;
    fn flatten(
        &mut self,
        tree_pos: TreePosition,
        log_list: &mut Vec<Text<'static>>,
        log_list_tree_positions: &mut Vec<TreePosition>,
    ) -> Result<()>;
    fn flat_log_idx(&self) -> usize;
    fn is_folded(&self) -> bool {
        false
    }
    fn toggle_fold(&mut self, global_args: &GlobalArgs) -> Result<()>;
}

pub type TreePosition = Vec<usize>;
const COMMIT_OR_TEXT_IDX: usize = 0;
const FILE_DIFF_IDX: usize = 1;
const DIFF_HUNK_IDX: usize = 2;
const DIFF_HUNK_LINE_IDX: usize = 3;

pub fn get_parent_tree_position(tree_pos: &TreePosition) -> Option<TreePosition> {
    let mut tree_pos = tree_pos.clone();
    if tree_pos.len() > 1 {
        tree_pos.pop();
        Some(tree_pos)
    } else {
        None
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum CommitOrText {
    Commit(Commit),
    InfoText(InfoText),
}

impl CommitOrText {
    fn load_all(global_args: &GlobalArgs, revset: &str) -> Result<Vec<Self>> {
        let output = JjCommand::jj_log(revset, global_args.clone()).run()?;
        let mut lines = output.trim().lines().peekable();
        if lines.peek().is_none() {
            bail!("Revset '{revset}' is empty");
        }

        let mut commits_or_texts = Vec::new();
        while let Some(line1) = lines.next() {
            if !line1.contains(COMMIT_FIELD_MARKER) {
                commits_or_texts.push(Self::InfoText(InfoText::new(line1.to_string())));
                continue;
            }

            let line2 = lines
                .next_if(|next| !next.contains(COMMIT_FIELD_MARKER))
                .map(str::to_string);
            commits_or_texts.push(Self::Commit(Commit::new(line1.to_string(), line2)?));
        }

        Ok(commits_or_texts)
    }

    fn flatten(
        &mut self,
        tree_pos: TreePosition,
        log_list: &mut Vec<Text<'static>>,
        log_list_tree_positions: &mut Vec<TreePosition>,
    ) -> Result<()> {
        match self {
            CommitOrText::Commit(commit) => {
                commit.flatten(tree_pos, log_list, log_list_tree_positions)
            }
            CommitOrText::InfoText(info_text) => {
                info_text.flatten(tree_pos, log_list, log_list_tree_positions)
            }
        }
    }
}

#[derive(Debug)]
struct DiffStat {
    files_changed: u64,
    lines_added: u64,
    lines_deleted: u64,
}

impl DiffStat {
    fn load(global_args: &GlobalArgs, commit_id: &str) -> Result<Self> {
        let diff_stat_re = Regex::new(
            r"^(?<files>\d+) files? changed, (?<added>\d+) insertions?\(\+\), (?<deleted>\d+) deletions?\(-\)$",
        )?;

        let output = JjCommand::jj_diff_stat(commit_id, global_args.clone()).run()?;
        let line = output
            .trim_end()
            .lines()
            .next_back()
            .ok_or_else(|| anyhow!("Diff stat output is empty"))?;
        let captures = diff_stat_re
            .captures(line)
            .ok_or_else(|| anyhow!("Cannot parse diff stat output: {line:?}"))?;
        Ok(Self {
            files_changed: captures["files"].parse()?,
            lines_added: captures["added"].parse()?,
            lines_deleted: captures["deleted"].parse()?,
        })
    }

    fn render(&self, graph_indent: &[Span<'static>]) -> Line<'static> {
        let mut spans = graph_indent.to_vec();
        spans.extend([
            Span::raw("  "),
            Span::styled(
                format!("~{}", self.files_changed),
                Style::default().fg(Color::White),
            ),
            Span::raw(" "),
            Span::styled(
                format!("+{}", self.lines_added),
                Style::default().fg(Color::Green),
            ),
            Span::raw(" "),
            Span::styled(
                format!("-{}", self.lines_deleted),
                Style::default().fg(Color::Red),
            ),
        ]);
        Line::from(spans)
    }
}

#[derive(Debug)]
pub struct Commit {
    pub change_id: String,
    pub commit_id: String,
    pub current_working_copy: bool,
    pub workspaces: Vec<String>,
    pub bookmarks: Vec<String>,
    pub tags: Vec<String>,
    pub description_first_line: Option<String>,
    _has_conflict: bool,
    empty: bool,
    _is_root: bool,
    _email: String,
    _timestamp: String,
    /// Line 1 graph gutter (graph chars + symbol), ANSI styling preserved.
    line1_gutter_ansi: String,
    /// Line 2 graph gutter, ANSI styling preserved.
    line2_gutter_ansi: String,
    /// Line 1 styled display portion (after the trailing marker).
    line1_ansi: String,
    /// Line 2 styled display portion (the description).
    line2_ansi: String,
    /// Indent prefix for child rows so they line up under this commit's gutter.
    graph_indent: Vec<Span<'static>>,
    unfolded: bool,
    loaded: bool,
    diff_stat: Option<DiffStat>,
    file_diffs: Vec<FileDiff>,
    flat_log_idx: usize,
}

/// Marker delimiting structured fields in our custom `jj log` template
/// output. Emitted via `stringify(...)` so it never carries ANSI styling.
pub const COMMIT_FIELD_MARKER: &str = "_MAJJIT_";

/// Number of structured fields between the leading and trailing markers.
const COMMIT_NUM_FIELDS: usize = 12;

impl Commit {
    fn new(line1: String, line2: Option<String>) -> Result<Self> {
        let (line1_gutter_ansi, fields, line1_ansi) = split_line1(&line1)?;
        let [
            change_id,
            commit_id,
            current_working_copy,
            has_conflict,
            empty,
            is_root,
            workspaces,
            bookmarks,
            tags,
            email,
            timestamp,
            description,
        ] = fields;

        // Line 2 is optional (the root commit is single-line).
        let (line2_gutter_ansi, line2_ansi) =
            line2.as_deref().map(split_line2_gutter).unwrap_or_default();
        let graph_indent = derive_graph_indent(
            &styled_chars(&line1_gutter_ansi)?,
            &styled_chars(&line2_gutter_ansi)?,
        );

        Ok(Commit {
            change_id,
            commit_id,
            current_working_copy: current_working_copy == "Y",
            _has_conflict: has_conflict == "Y",
            empty: empty == "Y",
            _is_root: is_root == "Y",
            description_first_line: Some(description).filter(|s| !s.is_empty()),
            _email: email,
            _timestamp: timestamp,
            workspaces: workspaces.split_whitespace().map(str::to_string).collect(),
            bookmarks: bookmarks.split_whitespace().map(str::to_string).collect(),
            tags: tags.split_whitespace().map(str::to_string).collect(),
            line1_gutter_ansi,
            line2_gutter_ansi,
            line1_ansi,
            line2_ansi,
            graph_indent,
            unfolded: false,
            loaded: false,
            diff_stat: None,
            file_diffs: Vec::new(),
            flat_log_idx: 0,
        })
    }
}

/// Slice line 1 into `(gutter_ansi, [field; N], line1_ansi)` using the
/// `COMMIT_FIELD_MARKER` markers. The gutter strips jj's standard `  `
/// separator but keeps any extra alignment padding.
fn split_line1(line1: &str) -> Result<(String, [String; COMMIT_NUM_FIELDS], String)> {
    let first_marker = line1.find(COMMIT_FIELD_MARKER).ok_or_else(|| {
        anyhow!("Commit line 1 missing leading {COMMIT_FIELD_MARKER} marker: {line1:?}")
    })?;
    let last_marker = line1.rfind(COMMIT_FIELD_MARKER).ok_or_else(|| {
        anyhow!("Commit line 1 missing trailing {COMMIT_FIELD_MARKER} marker: {line1:?}")
    })?;
    if first_marker == last_marker {
        bail!("Commit line 1 has only one {COMMIT_FIELD_MARKER} marker: {line1:?}");
    }

    let raw_gutter = &line1[..first_marker];
    let gutter_ansi = raw_gutter
        .strip_suffix("  ")
        .unwrap_or(raw_gutter)
        .to_string();
    let marker_block_ansi = &line1[first_marker..last_marker + COMMIT_FIELD_MARKER.len()];
    let line1_ansi = line1[last_marker + COMMIT_FIELD_MARKER.len()..].to_string();

    // Split yields `["", f1, ..., fN, ""]`; trim the empty bookends.
    let marker_block_clean = strip_ansi(marker_block_ansi);
    let parts: Vec<&str> = marker_block_clean.split(COMMIT_FIELD_MARKER).collect();
    let fields: [&str; COMMIT_NUM_FIELDS] = parts
        .get(1..=COMMIT_NUM_FIELDS)
        .filter(|_| parts.len() == COMMIT_NUM_FIELDS + 2)
        .and_then(|fields| fields.as_array())
        .copied()
        .ok_or_else(|| {
            anyhow!(
                "Commit marker block has {} fields, expected {}: {marker_block_clean:?}",
                parts.len().saturating_sub(2),
                COMMIT_NUM_FIELDS,
            )
        })?;
    let fields = fields.map(str::to_string);

    Ok((gutter_ansi, fields, line1_ansi))
}

/// Build a child-row indent prefix. Vertical connectors in line 2 are
/// surviving branches; a `─` sweep over a line 1 `│` also keeps that branch.
/// Each connector keeps the color of the branch it continues. The trailing
/// space jj puts before line 2's content is dropped.
fn derive_graph_indent(line1: &[(char, Style)], line2: &[(char, Style)]) -> Vec<Span<'static>> {
    let line2_trimmed = &line2[..line2.len().saturating_sub(1)];
    let mut spans: Vec<Span<'static>> = Vec::new();
    for (i, &(c2, style2)) in line2_trimmed.iter().enumerate() {
        let (c1, style1) = line1.get(i).copied().unwrap_or((' ', Style::default()));
        let (c, style) = match (c2, c1) {
            ('│' | '├' | '┤' | '┬' | '╭' | '╮' | '┼', _) => ('│', style2),
            ('─', '│') => ('│', style1),
            _ => (' ', Style::default()),
        };
        match spans.last_mut() {
            Some(last) if last.style == style => last.content.to_mut().push(c),
            _ => spans.push(Span::styled(c.to_string(), style)),
        }
    }
    spans
}

/// Split an ANSI string's first line into characters with their styles.
fn styled_chars(ansi: &str) -> Result<Vec<(char, Style)>> {
    let mut chars = Vec::new();
    if let Some(line) = ansi.into_text()?.lines.into_iter().next() {
        for span in line.spans {
            chars.extend(span.content.chars().map(|c| (c, span.style)));
        }
    }
    Ok(chars)
}

/// Split a line 2 ANSI string into its leading graph gutter and the styled
/// description. Gutter chars may carry graph line colors.
fn split_line2_gutter(line2_ansi: &str) -> (String, String) {
    let re = Regex::new(r"^((?:(?:\x1b\[[0-9;]*m)*[ │├┤┬┴╭╮╯╰─┼])*)(.*)").unwrap();
    let caps = re.captures(line2_ansi).unwrap();
    (caps[1].to_string(), caps[2].to_string())
}

impl LogTreeNode for Commit {
    fn render(&self) -> Result<Text<'static>> {
        // Render the gutter from jj's ANSI output to keep its symbol coloring.
        let gutter_text = self.line1_gutter_ansi.into_text()?;
        let mut line1 = Line::from(Vec::new());
        if let Some(gutter_line) = gutter_text.lines.into_iter().next() {
            line1.spans.extend(gutter_line.spans);
        }
        line1
            .spans
            .extend([Span::raw(" "), fold_symbol(self.unfolded), Span::raw(" ")]);
        line1.extend(self.line1_ansi.into_text()?.lines[0].spans.clone());
        let mut lines = vec![line1];
        if !self.line2_ansi.is_empty() {
            let mut line2 = Line::from(Vec::new());
            if let Some(gutter_line) = self.line2_gutter_ansi.into_text()?.lines.into_iter().next()
            {
                line2.spans.extend(gutter_line.spans);
            }
            line2.spans.push(Span::raw(" "));
            line2.extend(self.line2_ansi.into_text()?.lines[0].spans.clone());
            lines.push(line2);
        };
        if self.unfolded
            && let Some(diff_stat) = &self.diff_stat
        {
            lines.push(diff_stat.render(&self.graph_indent));
        }
        Ok(Text::from(lines))
    }

    fn flatten(
        &mut self,
        tree_pos: TreePosition,
        log_list: &mut Vec<Text<'static>>,
        log_list_tree_positions: &mut Vec<TreePosition>,
    ) -> Result<()> {
        self.flat_log_idx = log_list.len();
        log_list.push(self.render()?);
        log_list_tree_positions.push(tree_pos.clone());

        if !self.unfolded {
            return Ok(());
        }

        for (file_diff_idx, file_diff) in self.file_diffs.iter_mut().enumerate() {
            let mut new_pos = tree_pos.clone();
            new_pos.push(file_diff_idx);
            file_diff.flatten(new_pos, log_list, log_list_tree_positions)?;
        }

        Ok(())
    }

    fn flat_log_idx(&self) -> usize {
        self.flat_log_idx
    }

    fn is_folded(&self) -> bool {
        !self.unfolded
    }

    fn toggle_fold(&mut self, global_args: &GlobalArgs) -> Result<()> {
        self.unfolded = !self.unfolded;
        if !self.unfolded {
            return Ok(());
        }

        if !self.loaded {
            let file_diffs = FileDiff::load_all(global_args, &self.commit_id, &self.graph_indent)?;
            let diff_stat = if self.empty {
                None
            } else {
                Some(DiffStat::load(global_args, &self.commit_id)?)
            };
            self.file_diffs = file_diffs;
            self.diff_stat = diff_stat;
            self.loaded = true;
        }

        Ok(())
    }
}

#[derive(Debug)]
pub struct InfoText {
    ansi_string: String,
    flat_log_idx: usize,
}

impl InfoText {
    fn new(ansi_string: String) -> Self {
        Self {
            ansi_string,
            flat_log_idx: 0,
        }
    }
}

impl LogTreeNode for InfoText {
    fn render(&self) -> Result<Text<'static>> {
        Ok(self.ansi_string.into_text()?)
    }

    fn flatten(
        &mut self,
        tree_pos: TreePosition,
        log_list: &mut Vec<Text<'static>>,
        log_list_tree_positions: &mut Vec<TreePosition>,
    ) -> Result<()> {
        self.flat_log_idx = log_list.len();
        log_list.push(self.render()?);
        log_list_tree_positions.push(tree_pos.clone());
        Ok(())
    }

    fn flat_log_idx(&self) -> usize {
        self.flat_log_idx
    }

    fn toggle_fold(&mut self, _global_args: &GlobalArgs) -> Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
pub struct FileDiff {
    commit_id: String,
    pub path: String,
    description: String,
    status: FileDiffStatus,
    graph_indent: Vec<Span<'static>>,
    unfolded: bool,
    loaded: bool,
    diff_hunks: Vec<DiffHunk>,
    flat_log_idx: usize,
}

impl FileDiff {
    fn new(
        commit_id: String,
        ansi_string: String,
        graph_indent: Vec<Span<'static>>,
    ) -> Result<Self> {
        let clean_string = strip_ansi(&ansi_string);
        let re = Regex::new(r"^([MADRC])\s+(.+)$").unwrap();

        let captures = re
            .captures(&clean_string)
            .ok_or_else(|| anyhow!("Cannot parse file diff string: {clean_string}"))?;
        let status = captures
            .get(1)
            .ok_or_else(|| anyhow!("Cannot parse file diff status"))?
            .as_str()
            .parse::<FileDiffStatus>()?;
        let description: String = captures
            .get(2)
            .ok_or_else(|| anyhow!("Cannot parse file diff path"))?
            .as_str()
            .into();

        let path = match status {
            FileDiffStatus::Renamed | FileDiffStatus::Copied => {
                let rename_regex = Regex::new(r"^(.*)\{(.+?)\s*=>\s*(.+?)\}(.*)$").unwrap();
                let captures = rename_regex.captures(&description).ok_or_else(|| {
                    anyhow!("Cannot parse file diff rename/copied paths: {description}")
                })?;
                let path_prefix = captures
                    .get(1)
                    .ok_or_else(|| anyhow!("Cannot parse file diff rename/copied path prefix"))?
                    .as_str();
                let path_new_end = captures
                    .get(3)
                    .ok_or_else(|| anyhow!("Cannot parse file diff rename/copied path new end"))?
                    .as_str();
                let path_suffix = captures
                    .get(4)
                    .ok_or_else(|| anyhow!("Cannot parse file diff rename/copied path suffix"))?
                    .as_str();

                format!("{path_prefix}{path_new_end}{path_suffix}")
            }
            _ => description.clone(),
        };

        Ok(Self {
            commit_id,
            path,
            description,
            status,
            graph_indent,
            unfolded: false,
            loaded: false,
            diff_hunks: Vec::new(),
            flat_log_idx: 0,
        })
    }

    fn load_all(
        global_args: &GlobalArgs,
        commit_id: &str,
        graph_indent: &[Span<'static>],
    ) -> Result<Vec<Self>> {
        let output = JjCommand::jj_diff_summary(commit_id, global_args.clone()).run()?;
        let lines: Vec<&str> = output.trim().lines().collect();

        let mut file_diffs = Vec::new();
        for line in lines {
            file_diffs.push(Self::new(
                commit_id.to_string(),
                line.to_string(),
                graph_indent.to_vec(),
            )?);
        }

        Ok(file_diffs)
    }
}

impl LogTreeNode for FileDiff {
    fn render(&self) -> Result<Text<'static>> {
        let mut spans = self.graph_indent.clone();
        spans.extend([
            fold_symbol(self.unfolded),
            Span::raw(" "),
            Span::styled(
                format!("{} {}", self.status, self.description),
                Style::default().fg(Color::LightBlue),
            ),
        ]);
        let line = Line::from(spans);
        Ok(Text::from(line))
    }

    fn flatten(
        &mut self,
        tree_pos: TreePosition,
        log_list: &mut Vec<Text<'static>>,
        log_list_tree_positions: &mut Vec<TreePosition>,
    ) -> Result<()> {
        self.flat_log_idx = log_list.len();
        log_list.push(self.render()?);
        log_list_tree_positions.push(tree_pos.clone());

        if !self.unfolded {
            return Ok(());
        }

        for (diff_hunk_idx, diff_hunk) in self.diff_hunks.iter_mut().enumerate() {
            let mut new_pos = tree_pos.clone();
            new_pos.push(diff_hunk_idx);
            diff_hunk.flatten(new_pos, log_list, log_list_tree_positions)?;
        }

        Ok(())
    }

    fn flat_log_idx(&self) -> usize {
        self.flat_log_idx
    }

    fn is_folded(&self) -> bool {
        !self.unfolded
    }

    fn toggle_fold(&mut self, global_args: &GlobalArgs) -> Result<()> {
        self.unfolded = !self.unfolded;

        if !self.loaded {
            let diff_hunks =
                DiffHunk::load_all(global_args, &self.commit_id, &self.path, &self.graph_indent)?;
            self.diff_hunks = diff_hunks;
            self.loaded = true;
        }

        Ok(())
    }
}

#[derive(Debug)]
enum FileDiffStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
}

impl std::str::FromStr for FileDiffStatus {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "M" => Ok(FileDiffStatus::Modified),
            "A" => Ok(FileDiffStatus::Added),
            "D" => Ok(FileDiffStatus::Deleted),
            "R" => Ok(FileDiffStatus::Renamed),
            "C" => Ok(FileDiffStatus::Copied),
            _ => Err(anyhow!("Unknown file diff status: {}", s)),
        }
    }
}

impl fmt::Display for FileDiffStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let word = match self {
            FileDiffStatus::Modified => "modified",
            FileDiffStatus::Added => "new file",
            FileDiffStatus::Deleted => "deleted ",
            FileDiffStatus::Renamed => "renamed ",
            FileDiffStatus::Copied => "copied  ",
        };
        write!(f, "{word}")
    }
}

#[derive(Debug)]
struct DiffHunk {
    graph_indent: Vec<Span<'static>>,
    unfolded: bool,
    diff_hunk_lines: Vec<DiffHunkLine>,
    red_start: u32,
    red_end: u32,
    green_start: u32,
    green_end: u32,
    flat_log_idx: usize,
}

enum SearchDirection {
    Down,
    Up,
}

impl DiffHunk {
    fn new(graph_indent: Vec<Span<'static>>, diff_hunk_lines: Vec<DiffHunkLine>) -> Result<Self> {
        let (red_start, green_start) =
            Self::find_line_nums(&diff_hunk_lines, SearchDirection::Down)?;
        let (red_end, green_end) = Self::find_line_nums(&diff_hunk_lines, SearchDirection::Up)?;

        // Align line nums
        let max_line_num = red_end.max(green_end);
        let line_num_chars_len = max_line_num.checked_ilog10().unwrap_or(0) as usize;
        let mut diff_hunk_lines = diff_hunk_lines;
        for line in diff_hunk_lines.iter_mut() {
            line.ansi_string = line.ansi_string.replacen(
                &" ".repeat(3_usize.saturating_sub(line_num_chars_len)),
                "",
                1,
            );
        }

        Ok(Self {
            graph_indent,
            unfolded: true,
            diff_hunk_lines,
            red_start,
            red_end,
            green_start,
            green_end,
            flat_log_idx: 0,
        })
    }

    fn find_line_nums(
        diff_hunk_lines: &[DiffHunkLine],
        direction: SearchDirection,
    ) -> Result<(u32, u32)> {
        let line_nums_regex = Regex::new(r"^\s*(\d+)?\s+(\d+)?:").unwrap();
        let mut red: Option<String> = None;
        let mut green: Option<String> = None;

        let hunk_lines: Vec<&DiffHunkLine> = match direction {
            SearchDirection::Down => diff_hunk_lines.iter().collect(),
            SearchDirection::Up => diff_hunk_lines.iter().rev().collect(),
        };
        for line in hunk_lines.iter().map(|l| strip_ansi(&l.ansi_string)) {
            let trimmed = line.trim();
            // Jujutsu can label omitted context with the enclosing declaration.
            // These lines remain visible, but have no old/new line coordinates.
            let is_context_marker = trimmed
                .strip_prefix("...")
                .is_some_and(|label| label.is_empty() || label.starts_with(char::is_whitespace));
            if matches!(trimmed, "~" | "(binary)" | "(empty)") || is_context_marker {
                continue;
            }
            let captures = line_nums_regex
                .captures(&line)
                .ok_or_else(|| anyhow!("Cannot parse diff hunk line: {line:?}"))?;
            if red.is_none()
                && let Some(num_match) = captures.get(1)
                && !num_match.is_empty()
            {
                red = Some(num_match.as_str().to_string())
            }
            if green.is_none()
                && let Some(num_match) = captures.get(2)
                && !num_match.is_empty()
            {
                green = Some(num_match.as_str().to_string())
            }

            if red.is_some() && green.is_some() {
                break;
            }
        }

        if red.is_none() {
            red = Some("0".to_string());
        }
        if green.is_none() {
            green = Some("0".to_string());
        }

        Ok((red.unwrap().parse()?, green.unwrap().parse()?))
    }

    fn load_all(
        global_args: &GlobalArgs,
        commit_id: &str,
        file: &str,
        graph_indent: &[Span<'static>],
    ) -> Result<Vec<Self>> {
        let output = JjCommand::jj_diff_file(commit_id, file, global_args.clone()).run()?;
        let output_lines: Vec<&str> = output.trim().lines().skip(1).collect();

        let separator_regex = Regex::new(r"^\s*\.\.\.\s*$")?;
        let mut diff_hunks: Vec<DiffHunk> = Vec::new();
        let mut diff_hunk_lines = Vec::new();

        let mut push_diff_hunk = |diff_hunk_lines: Vec<DiffHunkLine>| -> Result<()> {
            if !diff_hunk_lines.is_empty() {
                diff_hunks.push(Self::new(graph_indent.to_vec(), diff_hunk_lines)?);
            }
            Ok(())
        };

        for line in output_lines {
            let clean_line = strip_ansi(line);

            if separator_regex.is_match(&clean_line) {
                push_diff_hunk(diff_hunk_lines)?;
                diff_hunk_lines = Vec::new();
            } else {
                diff_hunk_lines.push(DiffHunkLine::new(line.to_string(), graph_indent.to_vec()));
            }
        }

        push_diff_hunk(diff_hunk_lines)?;

        // Visual divider between hunk diff and next item in log list
        if !diff_hunks.is_empty() {
            diff_hunks
                .last_mut()
                .unwrap()
                .diff_hunk_lines
                .push(DiffHunkLine::new(
                    "\x1b[35m~\x1b[0m".to_string(),
                    graph_indent.to_vec(),
                ));
        }

        Ok(diff_hunks)
    }
}

impl LogTreeNode for DiffHunk {
    fn render(&self) -> Result<Text<'static>> {
        let red_num_lines = if self.red_end == 0 {
            0
        } else {
            self.red_end - self.red_start + 1
        };
        let green_num_lines = if self.green_end == 0 {
            0
        } else {
            self.green_end - self.green_start + 1
        };

        let mut spans = self.graph_indent.clone();
        spans.extend([
            fold_symbol(self.unfolded),
            Span::raw(" "),
            Span::styled(
                format!(
                    "@@ -{},{} +{},{} @@",
                    self.red_start, red_num_lines, self.green_start, green_num_lines,
                ),
                Style::default().fg(Color::Magenta),
            ),
        ]);
        let line = Line::from(spans);
        Ok(Text::from(line))
    }

    fn flatten(
        &mut self,
        tree_pos: TreePosition,
        log_list: &mut Vec<Text<'static>>,
        log_list_tree_positions: &mut Vec<TreePosition>,
    ) -> Result<()> {
        self.flat_log_idx = log_list.len();
        log_list.push(self.render()?);
        log_list_tree_positions.push(tree_pos.clone());

        if !self.unfolded {
            return Ok(());
        }

        for (diff_hunk_line_idx, diff_hunk_line) in self.diff_hunk_lines.iter_mut().enumerate() {
            let mut new_pos = tree_pos.clone();
            new_pos.push(diff_hunk_line_idx);
            diff_hunk_line.flatten(new_pos, log_list, log_list_tree_positions)?;
        }

        Ok(())
    }

    fn flat_log_idx(&self) -> usize {
        self.flat_log_idx
    }

    fn is_folded(&self) -> bool {
        !self.unfolded
    }

    fn toggle_fold(&mut self, _global_args: &GlobalArgs) -> Result<()> {
        self.unfolded = !self.unfolded;
        Ok(())
    }
}

#[derive(Debug)]
struct DiffHunkLine {
    ansi_string: String,
    graph_indent: Vec<Span<'static>>,
    flat_log_idx: usize,
}

impl DiffHunkLine {
    fn new(ansi_string: String, graph_indent: Vec<Span<'static>>) -> Self {
        Self {
            ansi_string,
            graph_indent,
            flat_log_idx: 0,
        }
    }
}

impl LogTreeNode for DiffHunkLine {
    fn render(&self) -> Result<Text<'static>> {
        let clean_string = strip_ansi(&self.ansi_string);
        let mut line = Line::from(self.graph_indent.clone());
        line.spans.push(Span::raw("  "));
        for mut span in self.ansi_string.into_text()?.lines[0].spans.clone() {
            if span.content.contains('\t') {
                span.content = span.content.replace('\t', "    ").into();
            }

            let span = if clean_string.starts_with("+") || clean_string.starts_with("-") {
                let style = span.style.bold();
                span.style(style)
            } else {
                span
            };
            line.spans.push(span);
        }

        Ok(Text::from(line))
    }

    fn flatten(
        &mut self,
        tree_pos: TreePosition,
        log_list: &mut Vec<Text<'static>>,
        log_list_tree_positions: &mut Vec<TreePosition>,
    ) -> Result<()> {
        self.flat_log_idx = log_list.len();
        log_list.push(self.render()?);
        log_list_tree_positions.push(tree_pos);
        Ok(())
    }

    fn flat_log_idx(&self) -> usize {
        self.flat_log_idx
    }

    fn toggle_fold(&mut self, _global_args: &GlobalArgs) -> Result<()> {
        Ok(())
    }
}

fn fold_symbol(unfolded: bool) -> Span<'static> {
    let symbol = if unfolded { "▾" } else { "▸" };
    Span::styled(symbol, Style::default().fg(Color::DarkGray))
}

fn strip_ansi(ansi_str: &str) -> String {
    let ansi_regex = Regex::new(r"\x1b\[[0-9;]*m").unwrap();
    ansi_regex.replace_all(ansi_str, "").to_string()
}
