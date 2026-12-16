use crate::shell_out::{GlobalArgs, JjCommand, strip_ansi};
use anyhow::{Result, anyhow, bail};
use indexmap::IndexMap;
use regex::Regex;
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};

mod node;
use node::{Child, EntryId};
pub use node::{NodeContent, NodeId, NodeKind, VisibleNode};

#[cfg(any(test, feature = "test-fixtures"))]
pub(crate) mod fixtures;

type LogTree = IndexMap<EntryId, CommitOrText>;
type Files = IndexMap<Arc<str>, FileDiff>;

#[derive(Debug, Default)]
pub struct JjLog {
    log_tree: LogTree,
}

impl JjLog {
    pub fn load_log_tree(&mut self, global_args: &GlobalArgs, revset: &str) -> Result<()> {
        let mut next = Self {
            log_tree: CommitOrText::load_all(global_args, revset)?,
        };
        if let (Some(old), Some(new)) = (self.get_current_commit(), next.get_current_commit())
            && old.change_id != new.change_id
        {
            next.unfold_current_commit(global_args)?;
        } else {
            self.restore_folds(&mut next.log_tree, global_args)?;
        }
        *self = next;
        Ok(())
    }

    fn restore_folds(&self, tree: &mut LogTree, global_args: &GlobalArgs) -> Result<()> {
        let changes: HashMap<_, _> = self.commits().map(|c| (c.change_id.as_str(), c)).collect();
        for (entry, item) in tree {
            let CommitOrText::Commit(commit) = item else {
                continue;
            };
            let previous = match self.log_tree.get(entry) {
                Some(CommitOrText::Commit(old)) => Some(old),
                _ => changes.get(commit.change_id.as_str()).copied(),
            };
            let new_working_copy = commit.current_working_copy
                && !previous.is_some_and(|old| old.current_working_copy);
            if !new_working_copy && !previous.is_some_and(|old| old.unfolded) {
                continue;
            }
            commit.toggle_fold(global_args)?;
            let Some(old) = previous.filter(|old| old.unfolded) else {
                continue;
            };
            for (path, file) in &mut commit.file_diffs {
                let Some(old_file) = old.file_diffs.get(path).filter(|file| file.unfolded) else {
                    continue;
                };
                file.toggle_fold(global_args)?;
                if old.commit_id == commit.commit_id {
                    for (hunk, old_hunk) in file.diff_hunks.iter_mut().zip(&old_file.diff_hunks) {
                        hunk.unfolded = old_hunk.unfolded;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn commits(&self) -> impl Iterator<Item = &Commit> {
        self.log_tree.values().filter_map(|item| match item {
            CommitOrText::Commit(commit) => Some(commit),
            CommitOrText::InfoText(_) => None,
        })
    }

    pub fn visible_nodes(&self) -> impl Iterator<Item = VisibleNode<'_>> {
        self.log_tree.iter().flat_map(|(entry, item)| {
            let id = NodeId::root(entry.clone());
            let (node, files) = match item {
                CommitOrText::Commit(commit) => {
                    let node = VisibleNode {
                        id,
                        folded: Some(commit.is_folded()),
                        content: NodeContent::Commit {
                            gutter: &commit.gutter,
                            header: &commit.header,
                            description_gutter: &commit.description_gutter,
                            description: &commit.description,
                            files: commit.file_diffs.len(),
                            stat: commit.diff_stat,
                        },
                    };
                    (node, commit.unfolded.then_some(&commit.file_diffs))
                }
                CommitOrText::InfoText(info) => (
                    VisibleNode {
                        id,
                        folded: None,
                        content: NodeContent::Info(info),
                    },
                    None,
                ),
            };
            let children = files
                .into_iter()
                .flat_map(IndexMap::values)
                .flat_map(move |file| file.visible_nodes(entry));
            std::iter::once(node).chain(children)
        })
    }

    pub fn is_visible(&self, id: &NodeId) -> bool {
        let Some(item) = self.log_tree.get(&id.entry) else {
            return false;
        };
        let Some(path) = id.file_path() else {
            return true;
        };
        let CommitOrText::Commit(commit) = item else {
            return false;
        };
        if !commit.unfolded {
            return false;
        }
        let Some(file) = commit.file_diffs.get(path) else {
            return false;
        };
        match id.child {
            Child::Root | Child::File(_) => true,
            Child::Hunk(_, index) => file.unfolded && index < file.diff_hunks.len(),
            Child::Line(_, hunk, line) => {
                file.unfolded
                    && file
                        .diff_hunks
                        .get(hunk)
                        .is_some_and(|h| h.unfolded && line < h.diff_hunk_lines.len())
            }
        }
    }

    pub fn get_tree_commit(&self, id: &NodeId) -> Option<&Commit> {
        match self.log_tree.get(&id.entry)? {
            CommitOrText::Commit(commit) => Some(commit),
            CommitOrText::InfoText(_) => None,
        }
    }

    pub fn get_current_commit(&self) -> Option<&Commit> {
        self.commits().find(|commit| commit.current_working_copy)
    }

    pub fn get_commit(&self, change_id: &str) -> Option<&Commit> {
        self.commits().find(|commit| commit.change_id == change_id)
    }

    pub fn reset_folds(&mut self) {
        for item in self.log_tree.values_mut() {
            let CommitOrText::Commit(commit) = item else {
                continue;
            };
            commit.unfolded = false;
            for file in commit.file_diffs.values_mut() {
                file.unfolded = false;
                for hunk in &mut file.diff_hunks {
                    hunk.unfolded = true;
                }
            }
        }
    }

    pub fn unfold_current_commit(&mut self, global_args: &GlobalArgs) -> Result<()> {
        if let Some(commit) = self.log_tree.values_mut().find_map(|item| match item {
            CommitOrText::Commit(commit) if commit.current_working_copy => Some(commit),
            _ => None,
        }) && commit.is_folded()
        {
            commit.toggle_fold(global_args)?;
        }
        Ok(())
    }

    pub fn toggle_fold(&mut self, global_args: &GlobalArgs, id: &NodeId) -> Result<()> {
        let CommitOrText::Commit(commit) = &mut self.log_tree[&id.entry] else {
            return Ok(());
        };
        match &id.child {
            Child::Root => commit.toggle_fold(global_args),
            Child::File(path) => commit.file_diffs[path].toggle_fold(global_args),
            Child::Hunk(path, hunk) | Child::Line(path, hunk, _) => {
                commit.file_diffs[path].diff_hunks[*hunk].toggle_fold(global_args)
            }
        }
    }

    pub fn move_in(
        &mut self,
        global_args: &GlobalArgs,
        id: &NodeId,
    ) -> Result<(bool, Option<NodeId>)> {
        let CommitOrText::Commit(commit) = &mut self.log_tree[&id.entry] else {
            return Ok((false, None));
        };
        let (expanded, child) = match &id.child {
            Child::Root => {
                let expanded = commit.expand(global_args)?;
                (
                    expanded,
                    commit
                        .file_diffs
                        .first()
                        .map(|(path, _)| Child::File(path.clone())),
                )
            }
            Child::File(path) => {
                let file = &mut commit.file_diffs[path];
                let expanded = file.expand(global_args)?;
                (
                    expanded,
                    file.diff_hunks
                        .first()
                        .map(|_| Child::Hunk(path.clone(), 0)),
                )
            }
            Child::Hunk(path, index) => {
                let hunk = &mut commit.file_diffs[path].diff_hunks[*index];
                let expanded = hunk.expand(global_args)?;
                (
                    expanded,
                    hunk.diff_hunk_lines
                        .first()
                        .map(|_| Child::Line(path.clone(), *index, 0)),
                )
            }
            Child::Line(..) => (false, None),
        };
        Ok((expanded, child.map(|child| id.with_child(child))))
    }
}

trait Foldable {
    fn is_folded(&self) -> bool;
    fn toggle_fold(&mut self, global_args: &GlobalArgs) -> Result<()>;

    fn expand(&mut self, global_args: &GlobalArgs) -> Result<bool> {
        let folded = self.is_folded();
        if folded {
            self.toggle_fold(global_args)?;
        }
        Ok(folded)
    }
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum CommitOrText {
    Commit(Commit),
    InfoText(String),
}

impl CommitOrText {
    fn load_all(global_args: &GlobalArgs, revset: &str) -> Result<LogTree> {
        let output = JjCommand::jj_log(revset, global_args.clone()).run()?;
        Self::parse(&output, revset)
    }

    fn parse(output: &str, revset: &str) -> Result<LogTree> {
        let mut lines = output.trim().lines().peekable();
        if lines.peek().is_none() {
            bail!("Revset '{revset}' is empty");
        }

        let mut entries = LogTree::new();
        let mut after = None;
        let mut ordinal = 0;
        while let Some(line1) = lines.next() {
            if !line1.contains(COMMIT_FIELD_MARKER) {
                let id = EntryId::Info {
                    after: after.clone(),
                    ordinal,
                };
                entries.insert(id, Self::InfoText(line1.to_owned()));
                ordinal += 1;
                continue;
            }
            let line2 = lines.next_if(|next| !next.contains(COMMIT_FIELD_MARKER));
            let commit = Commit::new(line1, line2)?;
            after = Some(commit.commit_id.clone());
            ordinal = 0;
            entries.insert(
                EntryId::Commit(commit.commit_id.clone()),
                Self::Commit(commit),
            );
        }
        Ok(entries)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DiffStat {
    pub lines_added: u64,
    pub lines_deleted: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Copied,
}

#[derive(Debug)]
pub struct Commit {
    pub change_id: String,
    pub commit_id: Arc<str>,
    pub current_working_copy: bool,
    pub workspaces: Vec<String>,
    pub bookmarks: Vec<String>,
    pub tags: Vec<String>,
    pub description_first_line: Option<String>,
    _has_conflict: bool,
    _is_root: bool,
    _email: String,
    _timestamp: String,
    gutter: String,
    header: String,
    description_gutter: String,
    description: String,
    unfolded: bool,
    loaded: bool,
    diff_stat: DiffStat,
    file_diffs: Files,
}

/// Marker delimiting structured fields in our custom `jj log` template
/// output. Emitted via `stringify(...)` so it never carries ANSI styling.
pub const COMMIT_FIELD_MARKER: &str = "_MAJJIT_";

/// Number of structured fields between the leading and trailing markers.
const COMMIT_NUM_FIELDS: usize = 12;

impl Commit {
    pub fn id(&self) -> NodeId {
        NodeId::commit(self.commit_id.clone())
    }

    fn new(line1: &str, line2: Option<&str>) -> Result<Self> {
        let (gutter, fields, header) = split_line1(line1)?;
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

        let (description_gutter, body) = split_line2_gutter(line2.unwrap_or_default());

        Ok(Commit {
            change_id,
            commit_id: commit_id.into(),
            current_working_copy: current_working_copy == "Y",
            _has_conflict: has_conflict == "Y",
            _is_root: is_root == "Y",
            description_first_line: Some(description).filter(|s| !s.is_empty()),
            _email: email,
            _timestamp: timestamp,
            workspaces: workspaces.split_whitespace().map(str::to_string).collect(),
            bookmarks: bookmarks.split_whitespace().map(str::to_string).collect(),
            tags: tags.split_whitespace().map(str::to_string).collect(),
            gutter,
            header,
            description_gutter,
            description: body,
            unfolded: false,
            loaded: empty == "Y",
            diff_stat: DiffStat::default(),
            file_diffs: Files::new(),
        })
    }
}

/// Slice line 1 into gutter, metadata and header using the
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
    let gutter = raw_gutter
        .strip_suffix("  ")
        .unwrap_or(raw_gutter)
        .to_owned();
    let end = last_marker + COMMIT_FIELD_MARKER.len();
    let header = line1[end..].to_owned();
    let marker_block_clean = strip_ansi(&line1[first_marker..end]);

    // Split yields `["", f1, ..., fN, ""]`; trim the empty bookends.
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

    Ok((gutter, fields, header))
}

fn split_line2_gutter(line2_ansi: &str) -> (String, String) {
    static GUTTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^((?:(?:\x1b\[[0-9;]*m)*[ │├┤┬┴╭╮╯╰─┼])*)(.*)").unwrap());
    let caps = GUTTER.captures(line2_ansi).unwrap();
    (caps[1].to_owned(), caps[2].to_owned())
}

impl Foldable for Commit {
    fn is_folded(&self) -> bool {
        !self.unfolded
    }

    fn toggle_fold(&mut self, global_args: &GlobalArgs) -> Result<()> {
        if !self.loaded {
            (self.file_diffs, self.diff_stat) = FileDiff::load_all(global_args, &self.commit_id)?;
            self.loaded = true;
        }
        self.unfolded = !self.unfolded;
        Ok(())
    }
}

#[derive(Debug)]
pub struct FileDiff {
    commit_id: String,
    pub path: Arc<str>,
    status: FileStatus,
    display_path: String,
    diff_stat: DiffStat,
    unfolded: bool,
    loaded: bool,
    diff_hunks: Vec<DiffHunk>,
}

impl FileDiff {
    fn visible_nodes<'a>(&'a self, entry: &'a EntryId) -> impl Iterator<Item = VisibleNode<'a>> {
        let id = move |child| NodeId {
            entry: entry.clone(),
            child,
        };
        let file = VisibleNode {
            id: id(Child::File(self.path.clone())),
            folded: Some(self.is_folded()),
            content: NodeContent::File {
                status: self.status,
                display_path: &self.display_path,
                stat: self.diff_stat,
            },
        };
        let hunks = self
            .unfolded
            .then_some(&self.diff_hunks)
            .into_iter()
            .flatten()
            .enumerate()
            .flat_map(move |(index, hunk)| {
                let header = VisibleNode {
                    id: id(Child::Hunk(self.path.clone(), index)),
                    folded: Some(hunk.is_folded()),
                    content: NodeContent::Hunk {
                        old_start: hunk.old_start,
                        old_end: hunk.old_end,
                        new_start: hunk.new_start,
                        new_end: hunk.new_end,
                    },
                };
                let lines = hunk
                    .unfolded
                    .then_some(&hunk.diff_hunk_lines)
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(move |(line, text)| VisibleNode {
                        id: id(Child::Line(self.path.clone(), index, line)),
                        folded: None,
                        content: match text {
                            DiffHunkLine::Text(text) => NodeContent::Line(text),
                            DiffHunkLine::Divider => NodeContent::Divider,
                        },
                    });
                std::iter::once(header).chain(lines)
            });
        std::iter::once(file).chain(hunks)
    }

    fn new(
        commit_id: &str,
        status: &str,
        path: &str,
        display_path: &str,
        diff_stat: DiffStat,
    ) -> Result<Self> {
        let status = match status {
            "M" => FileStatus::Modified,
            "A" => FileStatus::Added,
            "D" => FileStatus::Deleted,
            "R" => FileStatus::Renamed,
            "C" => FileStatus::Copied,
            _ => bail!("Unknown file diff status: {status}"),
        };
        Ok(Self {
            commit_id: commit_id.to_string(),
            path: path.into(),
            status,
            display_path: display_path.to_string(),
            diff_stat,
            unfolded: false,
            loaded: false,
            diff_hunks: Vec::new(),
        })
    }

    fn load_all(global_args: &GlobalArgs, commit_id: &str) -> Result<(Files, DiffStat)> {
        let output = JjCommand::jj_diff_stat(commit_id, global_args.clone()).run()?;
        Self::parse(&output, commit_id)
    }

    fn parse(output: &str, commit_id: &str) -> Result<(Files, DiffStat)> {
        let mut fields = output.split_terminator('\0');
        let mut file_diffs = Files::new();
        let mut total = DiffStat::default();
        while let Some(status) = fields.next() {
            let (Some(path), Some(display_path), Some(added), Some(deleted)) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                bail!("Incomplete file diff stats for {commit_id}");
            };
            let diff_stat = DiffStat {
                lines_added: added.parse()?,
                lines_deleted: deleted.parse()?,
            };
            total.lines_added += diff_stat.lines_added;
            total.lines_deleted += diff_stat.lines_deleted;
            let file = Self::new(commit_id, status, path, display_path, diff_stat)?;
            file_diffs.insert(file.path.clone(), file);
        }
        Ok((file_diffs, total))
    }
}

impl Foldable for FileDiff {
    fn is_folded(&self) -> bool {
        !self.unfolded
    }

    fn toggle_fold(&mut self, global_args: &GlobalArgs) -> Result<()> {
        if !self.loaded {
            let diff_hunks = DiffHunk::load_all(global_args, &self.commit_id, &self.path)?;
            self.diff_hunks = diff_hunks;
            self.loaded = true;
        }
        self.unfolded = !self.unfolded;
        Ok(())
    }
}

#[derive(Debug)]
struct DiffHunk {
    unfolded: bool,
    diff_hunk_lines: Vec<DiffHunkLine>,
    old_start: u32,
    old_end: u32,
    new_start: u32,
    new_end: u32,
}

#[derive(Debug)]
enum DiffHunkLine {
    Text(String),
    Divider,
}

impl DiffHunk {
    fn new(diff_hunk_lines: Vec<DiffHunkLine>) -> Result<Self> {
        let (old_start, new_start) = Self::find_line_nums(diff_hunk_lines.iter())?;
        let (old_end, new_end) = Self::find_line_nums(diff_hunk_lines.iter().rev())?;
        Ok(Self {
            unfolded: true,
            diff_hunk_lines,
            old_start,
            old_end,
            new_start,
            new_end,
        })
    }

    fn find_line_nums<'a>(lines: impl Iterator<Item = &'a DiffHunkLine>) -> Result<(u32, u32)> {
        static LINE_NUMS: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^\s*(\d+)?\s+(\d+)?:").unwrap());
        let mut old = None;
        let mut new = None;
        for line in lines {
            let DiffHunkLine::Text(line) = line else {
                continue;
            };
            let text = strip_ansi(line);
            let trimmed = text.trim();
            // jj can label omitted context with the enclosing declaration
            let is_context_marker = trimmed
                .strip_prefix("...")
                .is_some_and(|label| label.is_empty() || label.starts_with(char::is_whitespace));
            if matches!(trimmed, "~" | "(binary)" | "(empty)") || is_context_marker {
                continue;
            }
            let captures = LINE_NUMS
                .captures(&text)
                .ok_or_else(|| anyhow!("Cannot parse diff hunk line: {text:?}"))?;
            if old.is_none()
                && let Some(number) = captures.get(1)
            {
                old = Some(number.as_str().parse()?);
            }
            if new.is_none()
                && let Some(number) = captures.get(2)
            {
                new = Some(number.as_str().parse()?);
            }
            if old.is_some() && new.is_some() {
                break;
            }
        }
        Ok((old.unwrap_or(0), new.unwrap_or(0)))
    }

    fn load_all(global_args: &GlobalArgs, commit_id: &str, file: &str) -> Result<Vec<Self>> {
        let output = JjCommand::jj_diff_file(commit_id, file, global_args.clone()).run()?;
        Self::parse(&output)
    }

    fn parse(output: &str) -> Result<Vec<Self>> {
        let mut hunks = Vec::new();
        let mut lines = Vec::new();
        for raw in output.trim().lines().skip(1) {
            if strip_ansi(raw).trim() == "..." {
                if !lines.is_empty() {
                    hunks.push(Self::new(std::mem::take(&mut lines))?);
                }
            } else {
                lines.push(DiffHunkLine::Text(raw.to_owned()));
            }
        }
        if !lines.is_empty() {
            hunks.push(Self::new(lines)?);
        }
        if let Some(last) = hunks.last_mut() {
            last.diff_hunk_lines.push(DiffHunkLine::Divider);
        }
        Ok(hunks)
    }
}

impl Foldable for DiffHunk {
    fn is_folded(&self) -> bool {
        !self.unfolded
    }

    fn toggle_fold(&mut self, _global_args: &GlobalArgs) -> Result<()> {
        self.unfolded = !self.unfolded;
        Ok(())
    }
}
