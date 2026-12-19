use crate::shell_out::{GlobalArgs, JjCommand, strip_ansi};
use anyhow::{Result, bail};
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

/// A one-based source line on one side of a diff
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLine {
    Old(u32),
    New(u32),
}

/// One-based source line numbers; both are absent for markers such as a binary file message
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SourceLine {
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
}

/// Returns the hunks of the file node, each with its lines in display order;
/// absent to parse `jj diff` instead
pub(crate) type DiffLoader =
    Option<Arc<dyn Fn(NodeId) -> Result<Vec<Vec<SourceLine>>> + Send + Sync>>;

#[derive(Default)]
pub struct JjLog {
    log_tree: LogTree,
    diff_loader: DiffLoader,
}

impl JjLog {
    pub(crate) fn new(diff_loader: DiffLoader) -> Self {
        Self {
            log_tree: LogTree::new(),
            diff_loader,
        }
    }

    pub fn load_log_tree(&mut self, global_args: &GlobalArgs, revset: &str) -> Result<()> {
        let mut next = Self {
            log_tree: CommitOrText::load_all(global_args, revset)?,
            diff_loader: self.diff_loader.clone(),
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

    fn restore_folds(&mut self, tree: &mut LogTree, global_args: &GlobalArgs) -> Result<()> {
        let old_by_change: HashMap<&str, &Commit> = self
            .commits()
            .map(|commit| (commit.change_id.as_str(), commit))
            .collect();

        // Perform all fallible diff reloads while keeping `self.log_tree` intact
        for (entry, item) in tree.iter_mut() {
            let CommitOrText::Commit(commit) = item else {
                continue;
            };
            if let Some(CommitOrText::Commit(old)) = self.log_tree.get(entry) {
                let new_working_copy = commit.current_working_copy && !old.current_working_copy;
                if !old.loaded && new_working_copy {
                    commit.toggle_fold(global_args)?;
                }
                continue;
            }
            let previous = old_by_change.get(commit.change_id.as_str()).copied();
            let new_working_copy = commit.current_working_copy
                && !previous.is_some_and(|old| old.current_working_copy);
            if !new_working_copy && !previous.is_some_and(|old| old.unfolded) {
                continue;
            }
            commit.toggle_fold(global_args)?;
            let Some(old) = previous.filter(|old| old.unfolded) else {
                continue;
            };
            let commit_id = commit.commit_id.clone();
            for (path, file) in &mut commit.file_diffs {
                if old.file_diffs.get(path).is_some_and(|file| file.unfolded) {
                    file.toggle_fold(global_args, &self.diff_loader, &commit_id)?;
                }
            }
        }

        // All subprocesses succeeded; move cached diffs for unchanged commits
        let mut old_tree = std::mem::take(&mut self.log_tree);
        for (entry, item) in tree.iter_mut() {
            let CommitOrText::Commit(commit) = item else {
                continue;
            };
            let Some(CommitOrText::Commit(old)) = old_tree.swap_remove(entry) else {
                continue;
            };
            if old.loaded {
                let new_working_copy = commit.current_working_copy && !old.current_working_copy;
                commit.file_diffs = old.file_diffs;
                commit.diff_stat = old.diff_stat;
                commit.loaded = true;
                commit.unfolded = old.unfolded || new_working_copy;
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

    /// Returns true if folding or expanding `id` requires no `jj` subprocess calls
    pub fn is_loaded(&self, id: &NodeId) -> bool {
        let Some(CommitOrText::Commit(commit)) = self.log_tree.get(&id.entry) else {
            return true;
        };
        match &id.child {
            Child::Root => commit.loaded,
            Child::File(path) => commit.file_diffs.get(path).is_none_or(|file| file.loaded),
            Child::Hunk(..) | Child::Line(..) => true,
        }
    }

    /// Prefer the new version when both sides have a source line
    pub fn diff_line(&self, id: &NodeId) -> Option<DiffLine> {
        let CommitOrText::Commit(commit) = self.log_tree.get(&id.entry)? else {
            return None;
        };
        match &id.child {
            Child::Root | Child::File(_) => None,
            Child::Hunk(path, index) => {
                let hunk = commit.file_diffs.get(path)?.diff_hunks.get(*index)?;
                (hunk.new_start != 0)
                    .then_some(DiffLine::New(hunk.new_start))
                    .or((hunk.old_start != 0).then_some(DiffLine::Old(hunk.old_start)))
            }
            Child::Line(path, hunk, line) => {
                let hunk = commit.file_diffs.get(path)?.diff_hunks.get(*hunk)?;
                let DiffHunkLine::Line { source, .. } = hunk.diff_hunk_lines.get(*line)? else {
                    return None;
                };
                source
                    .new_line
                    .map(DiffLine::New)
                    .or_else(|| source.old_line.map(DiffLine::Old))
            }
        }
    }

    /// Source line to place the cursor on when opening a file, loading frontend diffs on demand
    pub fn open_line(&mut self, id: &NodeId) -> Option<u32> {
        if let Some(load) = self.diff_loader.as_ref()
            && let CommitOrText::Commit(commit) = self.log_tree.get_mut(&id.entry)?
        {
            match &id.child {
                Child::File(path) => {
                    let file = commit.file_diffs.get_mut(path)?;
                    if file.status == FileStatus::Deleted {
                        return None;
                    }
                    if !file.loaded
                        && let Ok(hunks) = load(id.clone())
                    {
                        file.diff_hunks = DiffHunk::from_source(hunks);
                        file.loaded = true;
                    }
                    return file.diff_hunks.iter().find_map(DiffHunk::first_change_line);
                }
                Child::Hunk(path, index) => {
                    if let Some(line) = commit
                        .file_diffs
                        .get(path)?
                        .diff_hunks
                        .get(*index)?
                        .first_change_line()
                    {
                        return Some(line);
                    }
                }
                Child::Root | Child::Line(..) => {}
            }
        }
        self.diff_line(id).map(|line| match line {
            DiffLine::Old(n) | DiffLine::New(n) => n,
        })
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
        let Some(CommitOrText::Commit(commit)) = self.log_tree.get_mut(&id.entry) else {
            return Ok(());
        };
        let commit_id = commit.commit_id.clone();
        match &id.child {
            Child::Root => commit.toggle_fold(global_args),
            Child::File(path) => {
                if let Some(file) = commit.file_diffs.get_mut(path) {
                    file.toggle_fold(global_args, &self.diff_loader, &commit_id)?;
                }
                Ok(())
            }
            Child::Hunk(path, hunk) | Child::Line(path, hunk, _) => {
                if let Some(hunk) = commit
                    .file_diffs
                    .get_mut(path)
                    .and_then(|file| file.diff_hunks.get_mut(*hunk))
                {
                    hunk.toggle_fold();
                }
                Ok(())
            }
        }
    }

    pub fn move_in(
        &mut self,
        global_args: &GlobalArgs,
        id: &NodeId,
    ) -> Result<(bool, Option<NodeId>)> {
        let Some(CommitOrText::Commit(commit)) = self.log_tree.get_mut(&id.entry) else {
            return Ok((false, None));
        };
        let commit_id = commit.commit_id.clone();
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
                let Some(file) = commit.file_diffs.get_mut(path) else {
                    return Ok((false, None));
                };
                let expanded = file.expand(global_args, &self.diff_loader, &commit_id)?;
                (
                    expanded,
                    file.diff_hunks
                        .first()
                        .map(|_| Child::Hunk(path.clone(), 0)),
                )
            }
            Child::Hunk(path, index) => {
                let Some(hunk) = commit
                    .file_diffs
                    .get_mut(path)
                    .and_then(|file| file.diff_hunks.get_mut(*index))
                else {
                    return Ok((false, None));
                };
                let expanded = hunk.expand();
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
            let Some((gutter, fields, header)) = try_split_line1(line1) else {
                let id = EntryId::Info {
                    after: after.clone(),
                    ordinal,
                };
                entries.insert(id, Self::InfoText(line1.to_owned()));
                ordinal += 1;
                continue;
            };
            // Consume line 2 unconditionally when the template emitted one so user text is never scanned for markers
            let line2 = (fields[4] == "Y").then(|| lines.next()).flatten();
            let commit = Commit::from_parts(gutter, fields, header, line2);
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
    gutter: String,
    header: String,
    description_gutter: String,
    description: String,
    unfolded: bool,
    loaded: bool,
    diff_stat: DiffStat,
    file_diffs: Files,
}

/// ASCII Unit Separator delimiting structured fields in our custom `jj log` template output.
/// Emitted via `stringify(...)` so it never carries ANSI styling or collides with commit text.
pub const COMMIT_FIELD_MARKER: &str = "\x1f";
pub(crate) const COMMIT_FIELD_MARKER_TEMPLATE: &str = r"\x1f";

/// Number of structured fields between the leading and trailing markers.
const COMMIT_NUM_FIELDS: usize = 9;

impl Commit {
    pub fn id(&self) -> NodeId {
        NodeId::commit(self.commit_id.clone())
    }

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

    fn expand(&mut self, global_args: &GlobalArgs) -> Result<bool> {
        let folded = self.is_folded();
        if folded {
            self.toggle_fold(global_args)?;
        }
        Ok(folded)
    }

    fn from_parts(
        gutter: String,
        fields: [String; COMMIT_NUM_FIELDS],
        header: String,
        line2: Option<&str>,
    ) -> Self {
        let [
            change_id,
            commit_id,
            current_working_copy,
            empty,
            _has_body_line,
            workspaces,
            bookmarks,
            tags,
            description,
        ] = fields;

        let (description_gutter, body) = split_line2_gutter(line2.unwrap_or_default());

        Commit {
            change_id,
            commit_id: commit_id.into(),
            current_working_copy: current_working_copy == "Y",
            description_first_line: Some(description).filter(|s| !s.is_empty()),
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
        }
    }
}

/// Slice line 1 into gutter, metadata and header using the
/// `COMMIT_FIELD_MARKER` markers. The gutter strips jj's standard `  `
/// separator but keeps any extra alignment padding.
fn try_split_line1(line1: &str) -> Option<(String, [String; COMMIT_NUM_FIELDS], String)> {
    let first_marker = line1.find(COMMIT_FIELD_MARKER)?;
    let raw_gutter = &line1[..first_marker];
    let gutter = raw_gutter
        .strip_suffix("  ")
        .unwrap_or(raw_gutter)
        .to_owned();

    let mut rest = &line1[first_marker + COMMIT_FIELD_MARKER.len()..];
    let mut fields = Vec::with_capacity(COMMIT_NUM_FIELDS);
    for _ in 0..COMMIT_NUM_FIELDS {
        let (field, next) = rest.split_once(COMMIT_FIELD_MARKER)?;
        fields.push(unescape_field(&strip_ansi(field)));
        rest = next;
    }
    let fields: [String; COMMIT_NUM_FIELDS] = fields.try_into().ok()?;
    let commit_id = &fields[1];
    let is_flag = |s: &str| s == "Y" || s == "N";
    if commit_id.is_empty()
        || !commit_id.bytes().all(|b| b.is_ascii_hexdigit())
        || !is_flag(&fields[2])
        || !is_flag(&fields[3])
        || !is_flag(&fields[4])
    {
        return None;
    }

    Some((gutter, fields, rest.to_owned()))
}

fn unescape_field(text: &str) -> String {
    if !text.contains('\\') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('u') => out.push('\x1f'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn split_line2_gutter(line2_ansi: &str) -> (String, String) {
    static GUTTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^((?:(?:\x1b\[[0-9;]*m)*[ │├┤┬┴╭╮╯╰─┼])*)(.*)").unwrap());
    let caps = GUTTER.captures(line2_ansi).unwrap();
    (caps[1].to_owned(), caps[2].to_owned())
}

#[derive(Debug)]
pub struct FileDiff {
    pub path: Arc<str>,
    status: FileStatus,
    display_path: String,
    diff_stat: DiffStat,
    unfolded: bool,
    loaded: bool,
    diff_hunks: Vec<DiffHunk>,
}

impl FileDiff {
    fn is_folded(&self) -> bool {
        !self.unfolded
    }

    fn toggle_fold(
        &mut self,
        global_args: &GlobalArgs,
        diff_loader: &DiffLoader,
        commit_id: &Arc<str>,
    ) -> Result<()> {
        if !self.loaded {
            self.diff_hunks = match diff_loader {
                None => DiffHunk::load_all(global_args, commit_id, &self.path)?,
                Some(load) => {
                    let file = NodeId::commit(commit_id.clone())
                        .with_child(Child::File(self.path.clone()));
                    DiffHunk::from_source(load(file)?)
                }
            };
            self.loaded = true;
        }
        self.unfolded = !self.unfolded;
        Ok(())
    }

    fn expand(
        &mut self,
        global_args: &GlobalArgs,
        diff_loader: &DiffLoader,
        commit_id: &Arc<str>,
    ) -> Result<bool> {
        let folded = self.is_folded();
        if folded {
            self.toggle_fold(global_args, diff_loader, commit_id)?;
        }
        Ok(folded)
    }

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
                    .map(move |(line, content)| VisibleNode {
                        id: id(Child::Line(self.path.clone(), index, line)),
                        folded: None,
                        content: match content {
                            DiffHunkLine::Line { source, text } => NodeContent::Line {
                                source: *source,
                                text: text.as_deref(),
                            },
                            DiffHunkLine::Divider => NodeContent::Divider,
                        },
                    });
                std::iter::once(header).chain(lines)
            });
        std::iter::once(file).chain(hunks)
    }

    fn new(status: &str, path: &str, display_path: &str, diff_stat: DiffStat) -> Result<Self> {
        let status = match status {
            "M" => FileStatus::Modified,
            "A" => FileStatus::Added,
            "D" => FileStatus::Deleted,
            "R" => FileStatus::Renamed,
            "C" => FileStatus::Copied,
            _ => bail!("Unknown file diff status: {status}"),
        };
        Ok(Self {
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
            let file = Self::new(status, path, display_path, diff_stat)?;
            file_diffs.insert(file.path.clone(), file);
        }
        Ok((file_diffs, total))
    }
}

#[derive(Debug, Default)]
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
    Line {
        source: SourceLine,
        text: Option<String>,
    },
    Divider,
}

/// Reads the source line numbers of one `jj diff --color-words` line. jj
/// prefixes source lines with `{old:>4} {new:>4}: `, blanking the number of a
/// side the line is absent from, so a lone number is old when blanks follow it
/// and new otherwise. Markers such as `...` (optionally labeled), `(empty)`,
/// `(binary)` and conflict headers have no prefix and no line numbers.
fn line_numbers(plain: &str) -> Result<(Option<u32>, Option<u32>)> {
    let Some((prefix, _)) = plain
        .split_once(':')
        .filter(|(prefix, _)| prefix.bytes().all(|b| b == b' ' || b.is_ascii_digit()))
    else {
        return Ok((None, None));
    };
    let mut numbers = prefix.split_whitespace();
    Ok(match (numbers.next(), numbers.next(), numbers.next()) {
        (Some(old), Some(new), None) => (Some(old.parse()?), Some(new.parse()?)),
        (Some(old), None, None) if prefix.ends_with(' ') => (Some(old.parse()?), None),
        (Some(new), None, None) => (None, Some(new.parse()?)),
        _ => bail!("Cannot parse diff hunk line: {plain:?}"),
    })
}

impl DiffHunk {
    fn new() -> Self {
        Self {
            unfolded: true,
            ..Self::default()
        }
    }

    fn is_folded(&self) -> bool {
        !self.unfolded
    }

    fn toggle_fold(&mut self) {
        self.unfolded = !self.unfolded;
    }

    fn expand(&mut self) -> bool {
        let folded = self.is_folded();
        self.unfolded = true;
        folded
    }

    fn first_change_line(&self) -> Option<u32> {
        let mut last_new = 0;
        for line in &self.diff_hunk_lines {
            let DiffHunkLine::Line { source, .. } = line else {
                continue;
            };
            match (source.old_line, source.new_line) {
                (Some(_), Some(new)) => last_new = new,
                (None, Some(new)) => return Some(new),
                (Some(_), None) => return Some(last_new + 1),
                (None, None) => {}
            }
        }
        None
    }

    /// Line numbers start at 1, so a zero start marks a side without lines
    fn push(&mut self, source: SourceLine, text: Option<String>) {
        for (line, start, end) in [
            (source.old_line, &mut self.old_start, &mut self.old_end),
            (source.new_line, &mut self.new_start, &mut self.new_end),
        ] {
            if let Some(line) = line {
                if *start == 0 {
                    *start = line;
                }
                *end = line;
            }
        }
        self.diff_hunk_lines
            .push(DiffHunkLine::Line { source, text });
    }

    fn from_source(source: Vec<Vec<SourceLine>>) -> Vec<Self> {
        let hunks = source
            .into_iter()
            .map(|lines| {
                let mut hunk = Self::new();
                hunk.diff_hunk_lines.reserve(lines.len() + 1);
                for line in lines {
                    hunk.push(line, None);
                }
                hunk
            })
            .collect();
        Self::end_with_divider(hunks)
    }

    fn end_with_divider(mut hunks: Vec<Self>) -> Vec<Self> {
        if let Some(last) = hunks.last_mut() {
            last.diff_hunk_lines.push(DiffHunkLine::Divider);
        }
        hunks
    }

    fn load_all(global_args: &GlobalArgs, commit_id: &str, file: &str) -> Result<Vec<Self>> {
        let output = JjCommand::jj_diff_file(commit_id, file, global_args.clone()).run()?;
        Self::parse(&output)
    }

    fn parse(output: &str) -> Result<Vec<Self>> {
        let mut hunks = Vec::new();
        let mut hunk = None;
        for raw in output.trim().lines().skip(1) {
            let plain = strip_ansi(raw);
            if plain.trim() == "..." {
                hunks.extend(hunk.take());
            } else {
                let (old_line, new_line) = line_numbers(&plain)?;
                hunk.get_or_insert_with(Self::new)
                    .push(SourceLine { old_line, new_line }, Some(raw.to_owned()));
            }
        }
        hunks.extend(hunk);
        Ok(Self::end_with_divider(hunks))
    }
}
