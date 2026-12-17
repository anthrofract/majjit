use super::{DiffStat, FileStatus, SourceLine};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum EntryId {
    Commit(Arc<str>),
    // Graph-only rows belong to the preceding revision, not its current screen row
    Info {
        after: Option<Arc<str>>,
        ordinal: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Child {
    Root,
    File(Arc<str>),
    Hunk(Arc<str>, usize),
    Line(Arc<str>, usize, usize),
}

/// Paths and hunk/line ordinals are relative to an immutable jj commit
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NodeId {
    pub(super) entry: EntryId,
    pub(super) child: Child,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Commit,
    File,
    Hunk,
    Line,
    Info,
}

impl NodeId {
    pub(crate) fn commit(id: Arc<str>) -> Self {
        Self::root(EntryId::Commit(id))
    }

    pub(super) fn root(entry: EntryId) -> Self {
        Self {
            entry,
            child: Child::Root,
        }
    }

    pub(super) fn with_child(&self, child: Child) -> Self {
        Self {
            entry: self.entry.clone(),
            child,
        }
    }

    pub fn parent(&self) -> Option<Self> {
        Some(self.with_child(match &self.child {
            Child::Root => return None,
            Child::File(_) => Child::Root,
            Child::Hunk(path, _) => Child::File(path.clone()),
            Child::Line(path, hunk, _) => Child::Hunk(path.clone(), *hunk),
        }))
    }

    pub fn kind(&self) -> NodeKind {
        match self.child {
            Child::Root => match self.entry {
                EntryId::Commit(_) => NodeKind::Commit,
                EntryId::Info { .. } => NodeKind::Info,
            },
            Child::File(_) => NodeKind::File,
            Child::Hunk(_, _) => NodeKind::Hunk,
            Child::Line(_, _, _) => NodeKind::Line,
        }
    }

    pub fn is_saved(&self, saved: Option<&Self>) -> bool {
        saved.is_some_and(|saved| {
            self.commit_id() == saved.commit_id()
                && (self.kind() == NodeKind::Commit
                    || (self.kind() == NodeKind::File && self.file_path() == saved.file_path()))
        })
    }

    pub fn depth(&self) -> usize {
        match self.child {
            Child::Root => 0,
            Child::File(_) => 1,
            Child::Hunk(_, _) => 2,
            Child::Line(_, _, _) => 3,
        }
    }

    pub fn commit_id(&self) -> Option<&str> {
        match &self.entry {
            EntryId::Commit(id) => Some(id),
            EntryId::Info { .. } => None,
        }
    }

    pub fn file_path(&self) -> Option<&str> {
        match &self.child {
            Child::Root => None,
            Child::File(path) | Child::Hunk(path, _) | Child::Line(path, _, _) => Some(path),
        }
    }

    /// For the first line of a hunk, its file node and zero-based hunk ordinal
    pub fn hunk_start(&self) -> Option<(Self, usize)> {
        match &self.child {
            Child::Line(path, hunk, 0) => Some((self.with_child(Child::File(path.clone())), *hunk)),
            _ => None,
        }
    }
}

pub struct VisibleNode<'a> {
    pub id: NodeId,
    pub folded: Option<bool>,
    pub content: NodeContent<'a>,
}

/// Text from jj retains its ANSI styling
#[derive(Clone, Copy)]
pub enum NodeContent<'a> {
    Commit {
        gutter: &'a str,
        header: &'a str,
        description_gutter: &'a str,
        description: &'a str,
        files: usize,
        stat: DiffStat,
    },
    File {
        status: FileStatus,
        display_path: &'a str,
        stat: DiffStat,
    },
    Hunk {
        old_start: u32,
        old_end: u32,
        new_start: u32,
        new_end: u32,
    },
    /// The frontend supplies the line's contents when `text` is absent
    Line {
        source: SourceLine,
        text: Option<&'a str>,
    },
    Divider,
    Info(&'a str),
}
