use crate::command::{
    AbandonMode, AbsorbMode, Command, DuplicateDestination, DuplicateDestinationType, GitFetchMode,
    GitPushMode, InterdiffMode, MetaeditAction, NewMode, NextPrevDirection, NextPrevMode,
    ParallelizeSource, RebaseDestination, RebaseDestinationType, RebaseSourceType, RestoreMode,
    RevertDestination, RevertDestinationType, RevertRevision, SetRevsetMode, SignAction,
    SimplifyParentsMode, SplitDestination, SplitDestinationType, SquashMode, ViewMode,
};
use indexmap::IndexMap;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Enter,
}

#[derive(Debug, Clone, Copy)]
pub struct HelpEntry {
    pub key: Key,
    pub text: &'static str,
}

#[derive(Debug, Clone)]
pub struct CommandTreeNodeChildren {
    nodes: HashMap<Key, CommandTreeNode>,
    help: IndexMap<&'static str, Vec<HelpEntry>>,
}

impl CommandTreeNodeChildren {
    fn new() -> Self {
        Self {
            nodes: HashMap::new(),
            help: IndexMap::new(),
        }
    }

    /// Help entries grouped by heading, in binding order.
    pub fn help_groups(&self) -> impl Iterator<Item = (&'static str, &[HelpEntry])> {
        self.help
            .iter()
            .map(|(group, entries)| (*group, entries.as_slice()))
    }

    fn add_child(
        &mut self,
        help_group: &'static str,
        help_text: &'static str,
        key: Key,
        node: CommandTreeNode,
    ) {
        self.nodes.insert(key, node);
        self.help.entry(help_group).or_default().push(HelpEntry {
            key,
            text: help_text,
        });
    }
}

#[derive(Debug, Clone)]
pub struct CommandTreeNode {
    pub children: Option<CommandTreeNodeChildren>,
    pub action: Option<Command>,
}

impl CommandTreeNode {
    fn new_children() -> Self {
        Self {
            children: Some(CommandTreeNodeChildren::new()),
            action: None,
        }
    }

    fn new_action(action: Command) -> Self {
        Self {
            children: None,
            action: Some(action),
        }
    }

    fn new_action_with_children(action: Command) -> Self {
        let mut node = Self::new_children();
        node.action = Some(action);
        node
    }

    fn descendant(&self, keys: &[Key]) -> Option<&Self> {
        keys.iter()
            .try_fold(self, |node, key| node.children.as_ref()?.nodes.get(key))
    }

    fn descendant_mut(&mut self, keys: &[Key]) -> Option<&mut Self> {
        keys.iter()
            .try_fold(self, |node, key| node.children.as_mut()?.nodes.get_mut(key))
    }
}

#[derive(Debug)]
pub struct CommandTree {
    root: CommandTreeNode,
    prefix: Vec<Key>,
}

impl CommandTree {
    fn add_children(
        &mut self,
        entries: Vec<(&'static str, &'static str, Vec<Key>, CommandTreeNode)>,
    ) {
        for (help_group, help_text, keys, node) in entries {
            let (last_key, rest_keys) = keys.split_last().unwrap();
            let dest_node = self.root.descendant_mut(rest_keys).unwrap();
            let children = dest_node.children.as_mut().unwrap();
            children.add_child(help_group, help_text, *last_key, node)
        }
    }

    /// Top-level bindings.
    pub fn children(&self) -> &CommandTreeNodeChildren {
        self.root.children.as_ref().unwrap()
    }

    /// Looks up `key` after the pending prefix. An unbound key returns `None` and keeps the
    /// prefix; a submenu (even one with an action) extends the prefix; a leaf clears it.
    pub fn press(&mut self, key: Key) -> Option<&CommandTreeNode> {
        let Self { root, prefix } = self;
        let node = root
            .descendant(prefix)?
            .children
            .as_ref()?
            .nodes
            .get(&key)?;
        if node.children.is_some() {
            prefix.push(key);
        } else {
            prefix.clear();
        }
        Some(node)
    }

    pub fn clear(&mut self) {
        self.prefix.clear();
    }

    pub fn is_pending(&self) -> bool {
        !self.prefix.is_empty()
    }

    pub(crate) fn new() -> Self {
        let items = vec![
            (
                "Commands",
                "Abandon",
                vec![Key::Char('a')],
                CommandTreeNode::new_children(),
            ),
            (
                "Abandon",
                "Selection",
                vec![Key::Char('a'), Key::Char('a')],
                CommandTreeNode::new_action(Command::Abandon {
                    mode: AbandonMode::Default,
                }),
            ),
            (
                "Abandon",
                "Selection (retain bookmarks)",
                vec![Key::Char('a'), Key::Char('b')],
                CommandTreeNode::new_action(Command::Abandon {
                    mode: AbandonMode::RetainBookmarks,
                }),
            ),
            (
                "Abandon",
                "Selection (restore descendants)",
                vec![Key::Char('a'), Key::Char('d')],
                CommandTreeNode::new_action(Command::Abandon {
                    mode: AbandonMode::RestoreDescendants,
                }),
            ),
            (
                "Commands",
                "Absorb",
                vec![Key::Char('A')],
                CommandTreeNode::new_children(),
            ),
            (
                "Absorb",
                "From selection",
                vec![Key::Char('A'), Key::Char('a')],
                CommandTreeNode::new_action(Command::Absorb {
                    mode: AbsorbMode::Default,
                }),
            ),
            (
                "Absorb",
                "From selection into destination",
                vec![Key::Char('A'), Key::Char('i')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Absorb into",
                "Select destination",
                vec![Key::Char('A'), Key::Char('i'), Key::Enter],
                CommandTreeNode::new_action(Command::Absorb {
                    mode: AbsorbMode::Into,
                }),
            ),
            (
                "Commands",
                "Bookmark",
                vec![Key::Char('b')],
                CommandTreeNode::new_children(),
            ),
            (
                "Commands",
                "Custom",
                vec![Key::Char('C')],
                CommandTreeNode::new_action(Command::Custom),
            ),
            (
                "Bookmark",
                "Advance to selection (skip empty)",
                vec![Key::Char('b'), Key::Char('a')],
                CommandTreeNode::new_action(Command::BookmarkAdvance { skip_empty: true }),
            ),
            (
                "Bookmark",
                "Advance to selection",
                vec![Key::Char('b'), Key::Char('A')],
                CommandTreeNode::new_action(Command::BookmarkAdvance { skip_empty: false }),
            ),
            (
                "Bookmark",
                "Create at selection",
                vec![Key::Char('b'), Key::Char('c')],
                CommandTreeNode::new_action(Command::BookmarkCreate),
            ),
            (
                "Bookmark",
                "List",
                vec![Key::Char('b'), Key::Char('L')],
                CommandTreeNode::new_children(),
            ),
            (
                "Bookmark list",
                "All",
                vec![Key::Char('b'), Key::Char('L'), Key::Char('a')],
                CommandTreeNode::new_action(Command::BookmarkListAll),
            ),
            (
                "Bookmark list",
                "Local only",
                vec![Key::Char('b'), Key::Char('L'), Key::Char('L')],
                CommandTreeNode::new_action(Command::BookmarkListLocal),
            ),
            (
                "Bookmark list",
                "Tracked remote",
                vec![Key::Char('b'), Key::Char('L'), Key::Char('t')],
                CommandTreeNode::new_action(Command::BookmarkListTracked),
            ),
            (
                "Bookmark list",
                "Untracked remote",
                vec![Key::Char('b'), Key::Char('L'), Key::Char('u')],
                CommandTreeNode::new_action(Command::BookmarkListUntracked),
            ),
            (
                "Bookmark list",
                "Conflicted",
                vec![Key::Char('b'), Key::Char('L'), Key::Char('c')],
                CommandTreeNode::new_action(Command::BookmarkListConflicted),
            ),
            (
                "Bookmark",
                "Move",
                vec![Key::Char('b'), Key::Char('m')],
                CommandTreeNode::new_children(),
            ),
            (
                "Bookmark move",
                "Selected bookmark to destination",
                vec![Key::Char('b'), Key::Char('m'), Key::Char('m')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Move bookmark to",
                "Select destination",
                vec![Key::Char('b'), Key::Char('m'), Key::Char('m'), Key::Enter],
                CommandTreeNode::new_action(Command::BookmarkMove),
            ),
            (
                "Bookmark",
                "Rename",
                vec![Key::Char('b'), Key::Char('r')],
                CommandTreeNode::new_action(Command::BookmarkRename),
            ),
            (
                "Bookmark",
                "Track",
                vec![Key::Char('b'), Key::Char('t')],
                CommandTreeNode::new_action(Command::BookmarkTrack),
            ),
            (
                "Bookmark",
                "Untrack",
                vec![Key::Char('b'), Key::Char('u')],
                CommandTreeNode::new_action(Command::BookmarkUntrack),
            ),
            (
                "Bookmark",
                "Delete",
                vec![Key::Char('b'), Key::Char('d')],
                CommandTreeNode::new_action(Command::BookmarkDelete),
            ),
            (
                "Bookmark",
                "Forget",
                vec![Key::Char('b'), Key::Char('f')],
                CommandTreeNode::new_action(Command::BookmarkForget {
                    include_remotes: false,
                }),
            ),
            (
                "Bookmark",
                "Forget (including remotes)",
                vec![Key::Char('b'), Key::Char('F')],
                CommandTreeNode::new_action(Command::BookmarkForget {
                    include_remotes: true,
                }),
            ),
            (
                "Bookmark",
                "Set to selection",
                vec![Key::Char('b'), Key::Char('s')],
                CommandTreeNode::new_action(Command::BookmarkSet),
            ),
            (
                "Commands",
                "Commit",
                vec![Key::Char('c')],
                CommandTreeNode::new_children(),
            ),
            (
                "Commit",
                "Selection",
                vec![Key::Char('c'), Key::Char('c')],
                CommandTreeNode::new_action(Command::Commit),
            ),
            (
                "Commands",
                "Describe",
                vec![Key::Char('d')],
                CommandTreeNode::new_children(),
            ),
            (
                "Describe",
                "Selection",
                vec![Key::Char('d'), Key::Char('d')],
                CommandTreeNode::new_action(Command::DescribeInline),
            ),
            (
                "Describe",
                "Selection in editor",
                vec![Key::Char('d'), Key::Char('D')],
                CommandTreeNode::new_action(Command::Describe),
            ),
            (
                "Describe",
                "Clear description",
                vec![Key::Char('d'), Key::Char('c')],
                CommandTreeNode::new_action(Command::ClearDescription),
            ),
            (
                "Commands",
                "Duplicate",
                vec![Key::Char('D')],
                CommandTreeNode::new_children(),
            ),
            (
                "Duplicate",
                "Selection",
                vec![Key::Char('D'), Key::Char('d')],
                CommandTreeNode::new_action(Command::Duplicate {
                    destination_type: DuplicateDestinationType::Default,
                    destination: DuplicateDestination::Default,
                }),
            ),
            (
                "Commands",
                "Select",
                vec![Key::Char('/')],
                CommandTreeNode::new_children(),
            ),
            (
                "Select",
                "Target",
                vec![Key::Char('/'), Key::Char('/')],
                CommandTreeNode::new_action(Command::SelectInRevset),
            ),
            (
                "Select",
                "Bookmark",
                vec![Key::Char('/'), Key::Char('b')],
                CommandTreeNode::new_action(Command::SelectByBookmark),
            ),
            (
                "Select",
                "Description",
                vec![Key::Char('/'), Key::Char('d')],
                CommandTreeNode::new_action(Command::SelectByDescription),
            ),
            (
                "Select",
                "Tag",
                vec![Key::Char('/'), Key::Char('t')],
                CommandTreeNode::new_action(Command::SelectByTag),
            ),
            (
                "Duplicate",
                "Selection onto destination",
                vec![Key::Char('D'), Key::Char('o')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Duplicate onto",
                "Select destination",
                vec![Key::Char('D'), Key::Char('o'), Key::Enter],
                CommandTreeNode::new_action(Command::Duplicate {
                    destination_type: DuplicateDestinationType::Onto,
                    destination: DuplicateDestination::Selection,
                }),
            ),
            (
                "Duplicate",
                "Selection insert after destination",
                vec![Key::Char('D'), Key::Char('a')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Duplicate insert after",
                "Select destination",
                vec![Key::Char('D'), Key::Char('a'), Key::Enter],
                CommandTreeNode::new_action(Command::Duplicate {
                    destination_type: DuplicateDestinationType::InsertAfter,
                    destination: DuplicateDestination::Selection,
                }),
            ),
            (
                "Duplicate",
                "Selection insert before destination",
                vec![Key::Char('D'), Key::Char('b')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Duplicate insert before",
                "Select destination",
                vec![Key::Char('D'), Key::Char('b'), Key::Enter],
                CommandTreeNode::new_action(Command::Duplicate {
                    destination_type: DuplicateDestinationType::InsertBefore,
                    destination: DuplicateDestination::Selection,
                }),
            ),
            (
                "Commands",
                "Edit",
                vec![Key::Char('e')],
                CommandTreeNode::new_children(),
            ),
            (
                "Edit",
                "Selection",
                vec![Key::Char('e'), Key::Char('e')],
                CommandTreeNode::new_action(Command::Edit),
            ),
            (
                "Edit",
                "Target",
                vec![Key::Char('e'), Key::Char('/')],
                CommandTreeNode::new_action(Command::EditTarget),
            ),
            (
                "Commands",
                "Evolog",
                vec![Key::Char('E')],
                CommandTreeNode::new_children(),
            ),
            (
                "Evolog",
                "Selection",
                vec![Key::Char('E'), Key::Char('e')],
                CommandTreeNode::new_action(Command::Evolog { patch: false }),
            ),
            (
                "Evolog",
                "Selection (patch)",
                vec![Key::Char('E'), Key::Char('E')],
                CommandTreeNode::new_action(Command::Evolog { patch: true }),
            ),
            (
                "Commands",
                "File",
                vec![Key::Char('f')],
                CommandTreeNode::new_children(),
            ),
            (
                "File",
                "Track (enter filepath)",
                vec![Key::Char('f'), Key::Char('t')],
                CommandTreeNode::new_action(Command::FileTrack),
            ),
            (
                "File",
                "Untrack selection (must be ignored)",
                vec![Key::Char('f'), Key::Char('u')],
                CommandTreeNode::new_action(Command::FileUntrack),
            ),
            (
                "Commands",
                "Git",
                vec![Key::Char('g')],
                CommandTreeNode::new_children(),
            ),
            (
                "Git",
                "Fetch",
                vec![Key::Char('g'), Key::Char('f')],
                CommandTreeNode::new_children(),
            ),
            (
                "Git fetch",
                "Default",
                vec![Key::Char('g'), Key::Char('f'), Key::Char('f')],
                CommandTreeNode::new_action(Command::GitFetch {
                    mode: GitFetchMode::Default,
                }),
            ),
            (
                "Git fetch",
                "All remotes",
                vec![Key::Char('g'), Key::Char('f'), Key::Char('a')],
                CommandTreeNode::new_action(Command::GitFetch {
                    mode: GitFetchMode::AllRemotes,
                }),
            ),
            (
                "Git fetch",
                "Tracked bookmarks",
                vec![Key::Char('g'), Key::Char('f'), Key::Char('t')],
                CommandTreeNode::new_action(Command::GitFetch {
                    mode: GitFetchMode::Tracked,
                }),
            ),
            (
                "Git fetch",
                "Branch by name",
                vec![Key::Char('g'), Key::Char('f'), Key::Char('b')],
                CommandTreeNode::new_action(Command::GitFetch {
                    mode: GitFetchMode::Branch,
                }),
            ),
            (
                "Git fetch",
                "Remote by name",
                vec![Key::Char('g'), Key::Char('f'), Key::Char('r')],
                CommandTreeNode::new_action(Command::GitFetch {
                    mode: GitFetchMode::Remote,
                }),
            ),
            (
                "Git",
                "Push",
                vec![Key::Char('g'), Key::Char('p')],
                CommandTreeNode::new_children(),
            ),
            (
                "Git push",
                "Default",
                vec![Key::Char('g'), Key::Char('p'), Key::Char('p')],
                CommandTreeNode::new_action(Command::GitPush {
                    mode: GitPushMode::Default,
                }),
            ),
            (
                "Git push",
                "All bookmarks",
                vec![Key::Char('g'), Key::Char('p'), Key::Char('a')],
                CommandTreeNode::new_action(Command::GitPush {
                    mode: GitPushMode::All,
                }),
            ),
            (
                "Git push",
                "Bookmarks at selection",
                vec![Key::Char('g'), Key::Char('p'), Key::Char('r')],
                CommandTreeNode::new_action(Command::GitPush {
                    mode: GitPushMode::Revision,
                }),
            ),
            (
                "Git push",
                "Tracked bookmarks",
                vec![Key::Char('g'), Key::Char('p'), Key::Char('t')],
                CommandTreeNode::new_action(Command::GitPush {
                    mode: GitPushMode::Tracked,
                }),
            ),
            (
                "Git push",
                "Deleted bookmarks",
                vec![Key::Char('g'), Key::Char('p'), Key::Char('d')],
                CommandTreeNode::new_action(Command::GitPush {
                    mode: GitPushMode::Deleted,
                }),
            ),
            (
                "Git push",
                "New bookmark for selection",
                vec![Key::Char('g'), Key::Char('p'), Key::Char('c')],
                CommandTreeNode::new_action(Command::GitPush {
                    mode: GitPushMode::Change,
                }),
            ),
            (
                "Git push",
                "New named bookmark for selection",
                vec![Key::Char('g'), Key::Char('p'), Key::Char('n')],
                CommandTreeNode::new_action(Command::GitPush {
                    mode: GitPushMode::Named,
                }),
            ),
            (
                "Git push",
                "Bookmark by name",
                vec![Key::Char('g'), Key::Char('p'), Key::Char('b')],
                CommandTreeNode::new_action(Command::GitPush {
                    mode: GitPushMode::Bookmark,
                }),
            ),
            (
                "Commands",
                "Interdiff",
                vec![Key::Char('i')],
                CommandTreeNode::new_children(),
            ),
            (
                "Interdiff",
                "From @ to selection",
                vec![Key::Char('i'), Key::Char('t')],
                CommandTreeNode::new_action(Command::Interdiff {
                    mode: InterdiffMode::ToSelection,
                }),
            ),
            (
                "Interdiff",
                "From selection to @",
                vec![Key::Char('i'), Key::Char('f')],
                CommandTreeNode::new_action(Command::Interdiff {
                    mode: InterdiffMode::FromSelection,
                }),
            ),
            (
                "Interdiff",
                "From selection to destination",
                vec![Key::Char('i'), Key::Char('i')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Interdiff to destination",
                "Select destination",
                vec![Key::Char('i'), Key::Char('i'), Key::Enter],
                CommandTreeNode::new_action(Command::Interdiff {
                    mode: InterdiffMode::FromSelectionToDestination,
                }),
            ),
            (
                "Commands",
                "Metaedit",
                vec![Key::Char('m')],
                CommandTreeNode::new_children(),
            ),
            (
                "Metaedit",
                "Update change-id",
                vec![Key::Char('m'), Key::Char('c')],
                CommandTreeNode::new_action(Command::Metaedit {
                    action: MetaeditAction::UpdateChangeId,
                }),
            ),
            (
                "Metaedit",
                "Update author timestamp to now",
                vec![Key::Char('m'), Key::Char('t')],
                CommandTreeNode::new_action(Command::Metaedit {
                    action: MetaeditAction::UpdateAuthorTimestamp,
                }),
            ),
            (
                "Metaedit",
                "Update author to configured user",
                vec![Key::Char('m'), Key::Char('a')],
                CommandTreeNode::new_action(Command::Metaedit {
                    action: MetaeditAction::UpdateAuthor,
                }),
            ),
            (
                "Metaedit",
                "Set author",
                vec![Key::Char('m'), Key::Char('A')],
                CommandTreeNode::new_action(Command::Metaedit {
                    action: MetaeditAction::SetAuthor,
                }),
            ),
            (
                "Metaedit",
                "Set author timestamp",
                vec![Key::Char('m'), Key::Char('T')],
                CommandTreeNode::new_action(Command::Metaedit {
                    action: MetaeditAction::SetAuthorTimestamp,
                }),
            ),
            (
                "Metaedit",
                "Force rewrite",
                vec![Key::Char('m'), Key::Char('r')],
                CommandTreeNode::new_action(Command::Metaedit {
                    action: MetaeditAction::ForceRewrite,
                }),
            ),
            (
                "Commands",
                "Log revset",
                vec![Key::Char('L')],
                CommandTreeNode::new_children(),
            ),
            (
                "Log revset",
                "Default",
                vec![Key::Char('L'), Key::Char('d')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::Default,
                }),
            ),
            (
                "Log revset",
                "Jj default",
                vec![Key::Char('L'), Key::Char('D')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::JjDefault,
                }),
            ),
            (
                "Log revset",
                "Custom",
                vec![Key::Char('L'), Key::Char('L')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::Custom,
                }),
            ),
            (
                "Log revset",
                "All commits",
                vec![Key::Char('L'), Key::Char('a')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::All,
                }),
            ),
            (
                "Log revset",
                "Mutable",
                vec![Key::Char('L'), Key::Char('m')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::Mutable,
                }),
            ),
            (
                "Log revset",
                "Current stack",
                vec![Key::Char('L'), Key::Char('s')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::Stack,
                }),
            ),
            (
                "Log revset",
                "Conflicts",
                vec![Key::Char('L'), Key::Char('c')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::Conflicts,
                }),
            ),
            (
                "Log revset",
                "@ ancestry",
                vec![Key::Char('L'), Key::Char('w')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::WorkingCopyAncestry,
                }),
            ),
            (
                "Log revset",
                "Mine",
                vec![Key::Char('L'), Key::Char('i')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::Mine,
                }),
            ),
            (
                "Log revset",
                "Bookmarks and tags",
                vec![Key::Char('L'), Key::Char('b')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::Bookmarks,
                }),
            ),
            (
                "Log revset",
                "Recent",
                vec![Key::Char('L'), Key::Char('r')],
                CommandTreeNode::new_action(Command::SetRevset {
                    mode: SetRevsetMode::Recent,
                }),
            ),
            (
                "Commands",
                "New",
                vec![Key::Char('n')],
                CommandTreeNode::new_children(),
            ),
            (
                "New",
                "After selection",
                vec![Key::Char('n'), Key::Char('n')],
                CommandTreeNode::new_action(Command::New {
                    mode: NewMode::Default,
                }),
            ),
            (
                "New",
                "After selection (rebase children)",
                vec![Key::Char('n'), Key::Char('a')],
                CommandTreeNode::new_action(Command::New {
                    mode: NewMode::InsertAfter,
                }),
            ),
            (
                "New",
                "Before selection (rebase children)",
                vec![Key::Char('n'), Key::Char('b')],
                CommandTreeNode::new_action(Command::New {
                    mode: NewMode::Before,
                }),
            ),
            (
                "New",
                "After trunk",
                vec![Key::Char('n'), Key::Char('m')],
                CommandTreeNode::new_action(Command::New {
                    mode: NewMode::AfterTrunk,
                }),
            ),
            (
                "New",
                "After trunk (sync)",
                vec![Key::Char('n'), Key::Char('M')],
                CommandTreeNode::new_action(Command::NewAfterTrunkSync),
            ),
            (
                "New",
                "After target",
                vec![Key::Char('n'), Key::Char('/')],
                CommandTreeNode::new_action(Command::NewAtTarget),
            ),
            (
                "New",
                "After revsets",
                vec![Key::Char('n'), Key::Char('r')],
                CommandTreeNode::new_action(Command::NewRevsets),
            ),
            (
                "Commands",
                "Next",
                vec![Key::Char('N')],
                CommandTreeNode::new_children(),
            ),
            (
                "Commands",
                "Open",
                vec![Key::Char('o')],
                CommandTreeNode::new_action(Command::Open),
            ),
            (
                "Commands",
                "Resolve",
                vec![Key::Char('O')],
                CommandTreeNode::new_action(Command::Resolve),
            ),
            (
                "Commands",
                "Parallelize",
                vec![Key::Char('p')],
                CommandTreeNode::new_children(),
            ),
            (
                "Parallelize",
                "Selection with parent",
                vec![Key::Char('p'), Key::Char('p')],
                CommandTreeNode::new_action(Command::Parallelize {
                    source: ParallelizeSource::Selection,
                }),
            ),
            (
                "Parallelize",
                "From selection to destination",
                vec![Key::Char('p'), Key::Char('P')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Parallelize range",
                "Select destination",
                vec![Key::Char('p'), Key::Char('P'), Key::Enter],
                CommandTreeNode::new_action(Command::Parallelize {
                    source: ParallelizeSource::Range,
                }),
            ),
            (
                "Parallelize",
                "Revset",
                vec![Key::Char('p'), Key::Char('r')],
                CommandTreeNode::new_action(Command::Parallelize {
                    source: ParallelizeSource::Revset,
                }),
            ),
            (
                "Next",
                "Next",
                vec![Key::Char('N'), Key::Char('n')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Next,
                    mode: NextPrevMode::Default,
                    offset: false,
                }),
            ),
            (
                "Next",
                "Nth next",
                vec![Key::Char('N'), Key::Char('N')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Next,
                    mode: NextPrevMode::Default,
                    offset: true,
                }),
            ),
            (
                "Next",
                "Next (edit)",
                vec![Key::Char('N'), Key::Char('e')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Next,
                    mode: NextPrevMode::Edit,
                    offset: false,
                }),
            ),
            (
                "Next",
                "Nth next (edit)",
                vec![Key::Char('N'), Key::Char('E')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Next,
                    mode: NextPrevMode::Edit,
                    offset: true,
                }),
            ),
            (
                "Next",
                "Next (no-edit)",
                vec![Key::Char('N'), Key::Char('x')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Next,
                    mode: NextPrevMode::NoEdit,
                    offset: false,
                }),
            ),
            (
                "Next",
                "Nth next (no-edit)",
                vec![Key::Char('N'), Key::Char('X')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Next,
                    mode: NextPrevMode::NoEdit,
                    offset: true,
                }),
            ),
            (
                "Next",
                "Next conflict",
                vec![Key::Char('N'), Key::Char('c')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Next,
                    mode: NextPrevMode::Conflict,
                    offset: false,
                }),
            ),
            (
                "Commands",
                "Previous",
                vec![Key::Char('P')],
                CommandTreeNode::new_children(),
            ),
            (
                "Previous",
                "Previous",
                vec![Key::Char('P'), Key::Char('p')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Prev,
                    mode: NextPrevMode::Default,
                    offset: false,
                }),
            ),
            (
                "Previous",
                "Nth previous",
                vec![Key::Char('P'), Key::Char('P')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Prev,
                    mode: NextPrevMode::Default,
                    offset: true,
                }),
            ),
            (
                "Previous",
                "Previous (edit)",
                vec![Key::Char('P'), Key::Char('e')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Prev,
                    mode: NextPrevMode::Edit,
                    offset: false,
                }),
            ),
            (
                "Previous",
                "Nth previous (edit)",
                vec![Key::Char('P'), Key::Char('E')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Prev,
                    mode: NextPrevMode::Edit,
                    offset: true,
                }),
            ),
            (
                "Previous",
                "Previous (no-edit)",
                vec![Key::Char('P'), Key::Char('x')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Prev,
                    mode: NextPrevMode::NoEdit,
                    offset: false,
                }),
            ),
            (
                "Previous",
                "Nth previous (no-edit)",
                vec![Key::Char('P'), Key::Char('X')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Prev,
                    mode: NextPrevMode::NoEdit,
                    offset: true,
                }),
            ),
            (
                "Previous",
                "Previous conflict",
                vec![Key::Char('P'), Key::Char('c')],
                CommandTreeNode::new_action(Command::NextPrev {
                    direction: NextPrevDirection::Prev,
                    mode: NextPrevMode::Conflict,
                    offset: false,
                }),
            ),
            (
                "Commands",
                "Squash",
                vec![Key::Char('s')],
                CommandTreeNode::new_children(),
            ),
            (
                "Squash",
                "Selection into parent",
                vec![Key::Char('s'), Key::Char('s')],
                CommandTreeNode::new_action(Command::Squash {
                    mode: SquashMode::Default,
                }),
            ),
            (
                "Squash",
                "Selection into destination",
                vec![Key::Char('s'), Key::Char('i')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Squash into",
                "Select destination",
                vec![Key::Char('s'), Key::Char('i'), Key::Enter],
                CommandTreeNode::new_action(Command::Squash {
                    mode: SquashMode::Into,
                }),
            ),
            (
                "Commands",
                "Split",
                vec![Key::Char('S')],
                CommandTreeNode::new_children(),
            ),
            (
                "Split",
                "Selection",
                vec![Key::Char('S'), Key::Char('s')],
                CommandTreeNode::new_action(Command::Split {
                    destination_type: SplitDestinationType::Default,
                    destination: SplitDestination::Default,
                    parallel: false,
                }),
            ),
            (
                "Split",
                "Custom",
                vec![Key::Char('S'), Key::Char('c')],
                CommandTreeNode::new_action(Command::SplitCustom),
            ),
            (
                "Split",
                "Selection (parallel)",
                vec![Key::Char('S'), Key::Char('S')],
                CommandTreeNode::new_action(Command::Split {
                    destination_type: SplitDestinationType::Default,
                    destination: SplitDestination::Default,
                    parallel: true,
                }),
            ),
            (
                "Split",
                "Selection onto destination",
                vec![Key::Char('S'), Key::Char('o')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Split onto",
                "Select destination",
                vec![Key::Char('S'), Key::Char('o'), Key::Enter],
                CommandTreeNode::new_action(Command::Split {
                    destination_type: SplitDestinationType::Onto,
                    destination: SplitDestination::Selection,
                    parallel: false,
                }),
            ),
            (
                "Split",
                "Selection after destination",
                vec![Key::Char('S'), Key::Char('a')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Split after",
                "Select destination",
                vec![Key::Char('S'), Key::Char('a'), Key::Enter],
                CommandTreeNode::new_action(Command::Split {
                    destination_type: SplitDestinationType::InsertAfter,
                    destination: SplitDestination::Selection,
                    parallel: false,
                }),
            ),
            (
                "Split",
                "Selection before destination",
                vec![Key::Char('S'), Key::Char('b')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Split before",
                "Select destination",
                vec![Key::Char('S'), Key::Char('b'), Key::Enter],
                CommandTreeNode::new_action(Command::Split {
                    destination_type: SplitDestinationType::InsertBefore,
                    destination: SplitDestination::Selection,
                    parallel: false,
                }),
            ),
            (
                "Split",
                "Selection onto destination (parallel)",
                vec![Key::Char('S'), Key::Char('O')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Split onto",
                "Select destination (parallel)",
                vec![Key::Char('S'), Key::Char('O'), Key::Enter],
                CommandTreeNode::new_action(Command::Split {
                    destination_type: SplitDestinationType::Onto,
                    destination: SplitDestination::Selection,
                    parallel: true,
                }),
            ),
            (
                "Split",
                "Selection after destination (parallel)",
                vec![Key::Char('S'), Key::Char('A')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Split after",
                "Select destination (parallel)",
                vec![Key::Char('S'), Key::Char('A'), Key::Enter],
                CommandTreeNode::new_action(Command::Split {
                    destination_type: SplitDestinationType::InsertAfter,
                    destination: SplitDestination::Selection,
                    parallel: true,
                }),
            ),
            (
                "Split",
                "Selection before destination (parallel)",
                vec![Key::Char('S'), Key::Char('B')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Split before",
                "Select destination (parallel)",
                vec![Key::Char('S'), Key::Char('B'), Key::Enter],
                CommandTreeNode::new_action(Command::Split {
                    destination_type: SplitDestinationType::InsertBefore,
                    destination: SplitDestination::Selection,
                    parallel: true,
                }),
            ),
            (
                "Commands",
                "Status",
                vec![Key::Char('t')],
                CommandTreeNode::new_action(Command::Status),
            ),
            (
                "Commands",
                "Sign",
                vec![Key::Char('G')],
                CommandTreeNode::new_children(),
            ),
            (
                "Sign",
                "Selection",
                vec![Key::Char('G'), Key::Char('s')],
                CommandTreeNode::new_action(Command::Sign {
                    action: SignAction::Sign,
                    range: false,
                }),
            ),
            (
                "Sign",
                "From selection to destination",
                vec![Key::Char('G'), Key::Char('G')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Sign range",
                "Select destination",
                vec![Key::Char('G'), Key::Char('G'), Key::Enter],
                CommandTreeNode::new_action(Command::Sign {
                    action: SignAction::Sign,
                    range: true,
                }),
            ),
            (
                "Sign",
                "Unsign selection",
                vec![Key::Char('G'), Key::Char('u')],
                CommandTreeNode::new_action(Command::Sign {
                    action: SignAction::Unsign,
                    range: false,
                }),
            ),
            (
                "Sign",
                "Unsign from selection to destination",
                vec![Key::Char('G'), Key::Char('U')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Unsign range",
                "Select destination",
                vec![Key::Char('G'), Key::Char('U'), Key::Enter],
                CommandTreeNode::new_action(Command::Sign {
                    action: SignAction::Unsign,
                    range: true,
                }),
            ),
            (
                "Commands",
                "Simplify parents",
                vec![Key::Char('y')],
                CommandTreeNode::new_children(),
            ),
            (
                "Simplify parents of",
                "Selection",
                vec![Key::Char('y'), Key::Char('y')],
                CommandTreeNode::new_action(Command::SimplifyParents {
                    mode: SimplifyParentsMode::Revisions,
                }),
            ),
            (
                "Simplify parents of",
                "Selection with descendants",
                vec![Key::Char('y'), Key::Char('Y')],
                CommandTreeNode::new_action(Command::SimplifyParents {
                    mode: SimplifyParentsMode::Source,
                }),
            ),
            (
                "Commands",
                "Rebase",
                vec![Key::Char('r')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase",
                "Selected branch",
                vec![Key::Char('r'), Key::Char('b')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Rebase",
                "Selected branch onto trunk",
                vec![Key::Char('r'), Key::Char('m')],
                CommandTreeNode::new_action(Command::RebaseSelectedBranchOntoTrunk),
            ),
            (
                "Rebase",
                "Selected branch onto trunk (sync)",
                vec![Key::Char('r'), Key::Char('M')],
                CommandTreeNode::new_action(Command::RebaseSelectedBranchOntoTrunkSync),
            ),
            (
                "Rebase",
                "Selected source",
                vec![Key::Char('r'), Key::Char('s')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Rebase",
                "Selected revision",
                vec![Key::Char('r'), Key::Char('r')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Rebase",
                "Custom",
                vec![Key::Char('r'), Key::Char('c')],
                CommandTreeNode::new_action(Command::RebaseCustom),
            ),
            (
                "Rebase branch",
                "Insert after",
                vec![Key::Char('r'), Key::Char('b'), Key::Char('a')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase branch",
                "Insert before",
                vec![Key::Char('r'), Key::Char('b'), Key::Char('b')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase branch",
                "Onto",
                vec![Key::Char('r'), Key::Char('b'), Key::Char('o')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase branch after",
                "Select destination",
                vec![Key::Char('r'), Key::Char('b'), Key::Char('a'), Key::Enter],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::InsertAfter,
                    destination: RebaseDestination::Selection,
                }),
            ),
            (
                "Rebase branch after",
                "Trunk",
                vec![
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('a'),
                    Key::Char('m'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::InsertAfter,
                    destination: RebaseDestination::Trunk,
                }),
            ),
            (
                "Rebase branch after",
                "@",
                vec![
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('a'),
                    Key::Char('c'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::InsertAfter,
                    destination: RebaseDestination::Current,
                }),
            ),
            (
                "Rebase branch after",
                "Target",
                vec![
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('a'),
                    Key::Char('/'),
                ],
                CommandTreeNode::new_action(Command::RebaseTargetFuzzy {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::InsertAfter,
                }),
            ),
            (
                "Rebase branch before",
                "Select destination",
                vec![Key::Char('r'), Key::Char('b'), Key::Char('b'), Key::Enter],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::InsertBefore,
                    destination: RebaseDestination::Selection,
                }),
            ),
            (
                "Rebase branch before",
                "Trunk",
                vec![
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('b'),
                    Key::Char('m'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::InsertBefore,
                    destination: RebaseDestination::Trunk,
                }),
            ),
            (
                "Rebase branch before",
                "@",
                vec![
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('b'),
                    Key::Char('c'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::InsertBefore,
                    destination: RebaseDestination::Current,
                }),
            ),
            (
                "Rebase branch before",
                "Target",
                vec![
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('b'),
                    Key::Char('/'),
                ],
                CommandTreeNode::new_action(Command::RebaseTargetFuzzy {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::InsertBefore,
                }),
            ),
            (
                "Rebase branch onto",
                "Select destination",
                vec![Key::Char('r'), Key::Char('b'), Key::Char('o'), Key::Enter],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::Onto,
                    destination: RebaseDestination::Selection,
                }),
            ),
            (
                "Rebase branch onto",
                "Trunk",
                vec![
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('o'),
                    Key::Char('m'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::Onto,
                    destination: RebaseDestination::Trunk,
                }),
            ),
            (
                "Rebase branch onto",
                "@",
                vec![
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('o'),
                    Key::Char('c'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::Onto,
                    destination: RebaseDestination::Current,
                }),
            ),
            (
                "Rebase branch onto",
                "Target",
                vec![
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('o'),
                    Key::Char('/'),
                ],
                CommandTreeNode::new_action(Command::RebaseTargetFuzzy {
                    source_type: RebaseSourceType::Branch,
                    destination_type: RebaseDestinationType::Onto,
                }),
            ),
            (
                "Rebase source",
                "Insert after",
                vec![Key::Char('r'), Key::Char('s'), Key::Char('a')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase source",
                "Insert before",
                vec![Key::Char('r'), Key::Char('s'), Key::Char('b')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase source",
                "Onto",
                vec![Key::Char('r'), Key::Char('s'), Key::Char('o')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase source after",
                "Select destination",
                vec![Key::Char('r'), Key::Char('s'), Key::Char('a'), Key::Enter],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::InsertAfter,
                    destination: RebaseDestination::Selection,
                }),
            ),
            (
                "Rebase source after",
                "Trunk",
                vec![
                    Key::Char('r'),
                    Key::Char('s'),
                    Key::Char('a'),
                    Key::Char('m'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::InsertAfter,
                    destination: RebaseDestination::Trunk,
                }),
            ),
            (
                "Rebase source after",
                "@",
                vec![
                    Key::Char('r'),
                    Key::Char('s'),
                    Key::Char('a'),
                    Key::Char('c'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::InsertAfter,
                    destination: RebaseDestination::Current,
                }),
            ),
            (
                "Rebase source after",
                "Target",
                vec![
                    Key::Char('r'),
                    Key::Char('s'),
                    Key::Char('a'),
                    Key::Char('/'),
                ],
                CommandTreeNode::new_action(Command::RebaseTargetFuzzy {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::InsertAfter,
                }),
            ),
            (
                "Rebase source before",
                "Select destination",
                vec![Key::Char('r'), Key::Char('s'), Key::Char('b'), Key::Enter],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::InsertBefore,
                    destination: RebaseDestination::Selection,
                }),
            ),
            (
                "Rebase source before",
                "Trunk",
                vec![
                    Key::Char('r'),
                    Key::Char('s'),
                    Key::Char('b'),
                    Key::Char('m'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::InsertBefore,
                    destination: RebaseDestination::Trunk,
                }),
            ),
            (
                "Rebase source before",
                "@",
                vec![
                    Key::Char('r'),
                    Key::Char('s'),
                    Key::Char('b'),
                    Key::Char('c'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::InsertBefore,
                    destination: RebaseDestination::Current,
                }),
            ),
            (
                "Rebase source before",
                "Target",
                vec![
                    Key::Char('r'),
                    Key::Char('s'),
                    Key::Char('b'),
                    Key::Char('/'),
                ],
                CommandTreeNode::new_action(Command::RebaseTargetFuzzy {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::InsertBefore,
                }),
            ),
            (
                "Rebase source onto",
                "Select destination",
                vec![Key::Char('r'), Key::Char('s'), Key::Char('o'), Key::Enter],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::Onto,
                    destination: RebaseDestination::Selection,
                }),
            ),
            (
                "Rebase source onto",
                "Trunk",
                vec![
                    Key::Char('r'),
                    Key::Char('s'),
                    Key::Char('o'),
                    Key::Char('m'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::Onto,
                    destination: RebaseDestination::Trunk,
                }),
            ),
            (
                "Rebase source onto",
                "@",
                vec![
                    Key::Char('r'),
                    Key::Char('s'),
                    Key::Char('o'),
                    Key::Char('c'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::Onto,
                    destination: RebaseDestination::Current,
                }),
            ),
            (
                "Rebase source onto",
                "Target",
                vec![
                    Key::Char('r'),
                    Key::Char('s'),
                    Key::Char('o'),
                    Key::Char('/'),
                ],
                CommandTreeNode::new_action(Command::RebaseTargetFuzzy {
                    source_type: RebaseSourceType::Source,
                    destination_type: RebaseDestinationType::Onto,
                }),
            ),
            (
                "Rebase revision",
                "Insert after",
                vec![Key::Char('r'), Key::Char('r'), Key::Char('a')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase revision",
                "Insert before",
                vec![Key::Char('r'), Key::Char('r'), Key::Char('b')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase revision",
                "Onto",
                vec![Key::Char('r'), Key::Char('r'), Key::Char('o')],
                CommandTreeNode::new_children(),
            ),
            (
                "Rebase revision after",
                "Select destination",
                vec![Key::Char('r'), Key::Char('r'), Key::Char('a'), Key::Enter],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::InsertAfter,
                    destination: RebaseDestination::Selection,
                }),
            ),
            (
                "Rebase revision after",
                "Trunk",
                vec![
                    Key::Char('r'),
                    Key::Char('r'),
                    Key::Char('a'),
                    Key::Char('m'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::InsertAfter,
                    destination: RebaseDestination::Trunk,
                }),
            ),
            (
                "Rebase revision after",
                "@",
                vec![
                    Key::Char('r'),
                    Key::Char('r'),
                    Key::Char('a'),
                    Key::Char('c'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::InsertAfter,
                    destination: RebaseDestination::Current,
                }),
            ),
            (
                "Rebase revision after",
                "Target",
                vec![
                    Key::Char('r'),
                    Key::Char('r'),
                    Key::Char('a'),
                    Key::Char('/'),
                ],
                CommandTreeNode::new_action(Command::RebaseTargetFuzzy {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::InsertAfter,
                }),
            ),
            (
                "Rebase revision before",
                "Select destination",
                vec![Key::Char('r'), Key::Char('r'), Key::Char('b'), Key::Enter],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::InsertBefore,
                    destination: RebaseDestination::Selection,
                }),
            ),
            (
                "Rebase revision before",
                "Trunk",
                vec![
                    Key::Char('r'),
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('m'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::InsertBefore,
                    destination: RebaseDestination::Trunk,
                }),
            ),
            (
                "Rebase revision before",
                "@",
                vec![
                    Key::Char('r'),
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('c'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::InsertBefore,
                    destination: RebaseDestination::Current,
                }),
            ),
            (
                "Rebase revision before",
                "Target",
                vec![
                    Key::Char('r'),
                    Key::Char('r'),
                    Key::Char('b'),
                    Key::Char('/'),
                ],
                CommandTreeNode::new_action(Command::RebaseTargetFuzzy {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::InsertBefore,
                }),
            ),
            (
                "Rebase revision onto",
                "Select destination",
                vec![Key::Char('r'), Key::Char('r'), Key::Char('o'), Key::Enter],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::Onto,
                    destination: RebaseDestination::Selection,
                }),
            ),
            (
                "Rebase revision onto",
                "Trunk",
                vec![
                    Key::Char('r'),
                    Key::Char('r'),
                    Key::Char('o'),
                    Key::Char('m'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::Onto,
                    destination: RebaseDestination::Trunk,
                }),
            ),
            (
                "Rebase revision onto",
                "@",
                vec![
                    Key::Char('r'),
                    Key::Char('r'),
                    Key::Char('o'),
                    Key::Char('c'),
                ],
                CommandTreeNode::new_action(Command::Rebase {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::Onto,
                    destination: RebaseDestination::Current,
                }),
            ),
            (
                "Rebase revision onto",
                "Target",
                vec![
                    Key::Char('r'),
                    Key::Char('r'),
                    Key::Char('o'),
                    Key::Char('/'),
                ],
                CommandTreeNode::new_action(Command::RebaseTargetFuzzy {
                    source_type: RebaseSourceType::Revisions,
                    destination_type: RebaseDestinationType::Onto,
                }),
            ),
            (
                "Commands",
                "Restore",
                vec![Key::Char('R')],
                CommandTreeNode::new_children(),
            ),
            (
                "Restore",
                "Changes in selection",
                vec![Key::Char('R'), Key::Char('r')],
                CommandTreeNode::new_action(Command::Restore {
                    mode: RestoreMode::ChangesIn,
                }),
            ),
            (
                "Restore",
                "Changes in selection (restore descendants)",
                vec![Key::Char('R'), Key::Char('d')],
                CommandTreeNode::new_action(Command::Restore {
                    mode: RestoreMode::ChangesInRestoreDescendants,
                }),
            ),
            (
                "Restore",
                "From selection into @",
                vec![Key::Char('R'), Key::Char('f')],
                CommandTreeNode::new_action(Command::Restore {
                    mode: RestoreMode::From,
                }),
            ),
            (
                "Restore",
                "From @ into selection",
                vec![Key::Char('R'), Key::Char('i')],
                CommandTreeNode::new_action(Command::Restore {
                    mode: RestoreMode::Into,
                }),
            ),
            (
                "Restore",
                "From selection into destination",
                vec![Key::Char('R'), Key::Char('R')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Restore into",
                "Select destination",
                vec![Key::Char('R'), Key::Char('R'), Key::Enter],
                CommandTreeNode::new_action(Command::Restore {
                    mode: RestoreMode::FromInto,
                }),
            ),
            (
                "Commands",
                "View",
                vec![Key::Char('v')],
                CommandTreeNode::new_children(),
            ),
            (
                "View",
                "Selection",
                vec![Key::Char('v'), Key::Char('v')],
                CommandTreeNode::new_action(Command::View {
                    mode: ViewMode::Default,
                }),
            ),
            (
                "View",
                "From selection to @",
                vec![Key::Char('v'), Key::Char('f')],
                CommandTreeNode::new_action(Command::View {
                    mode: ViewMode::FromSelection,
                }),
            ),
            (
                "View",
                "From trunk to selection",
                vec![Key::Char('v'), Key::Char('m')],
                CommandTreeNode::new_action(Command::View {
                    mode: ViewMode::FromTrunkToSelection,
                }),
            ),
            (
                "View",
                "From @ to selection",
                vec![Key::Char('v'), Key::Char('t')],
                CommandTreeNode::new_action(Command::View {
                    mode: ViewMode::ToSelection,
                }),
            ),
            (
                "View",
                "From selection to destination",
                vec![Key::Char('v'), Key::Char('V')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "View to destination",
                "Select destination",
                vec![Key::Char('v'), Key::Char('V'), Key::Enter],
                CommandTreeNode::new_action(Command::View {
                    mode: ViewMode::FromSelectionToDestination,
                }),
            ),
            (
                "Commands",
                "Revert",
                vec![Key::Char('V')],
                CommandTreeNode::new_children(),
            ),
            (
                "Revert",
                "Selection onto @",
                vec![Key::Char('V'), Key::Char('v')],
                CommandTreeNode::new_action(Command::Revert {
                    revision: RevertRevision::Selection,
                    destination_type: RevertDestinationType::Onto,
                    destination: RevertDestination::Current,
                }),
            ),
            (
                "Revert",
                "Selection onto destination",
                vec![Key::Char('V'), Key::Char('o')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Revert onto",
                "Select destination",
                vec![Key::Char('V'), Key::Char('o'), Key::Enter],
                CommandTreeNode::new_action(Command::Revert {
                    revision: RevertRevision::Saved,
                    destination_type: RevertDestinationType::Onto,
                    destination: RevertDestination::Selection,
                }),
            ),
            (
                "Revert",
                "Selection after destination",
                vec![Key::Char('V'), Key::Char('a')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Revert after",
                "Select destination",
                vec![Key::Char('V'), Key::Char('a'), Key::Enter],
                CommandTreeNode::new_action(Command::Revert {
                    revision: RevertRevision::Saved,
                    destination_type: RevertDestinationType::InsertAfter,
                    destination: RevertDestination::Selection,
                }),
            ),
            (
                "Revert",
                "Selection before destination",
                vec![Key::Char('V'), Key::Char('b')],
                CommandTreeNode::new_action_with_children(Command::SaveSelection),
            ),
            (
                "Revert before",
                "Select destination",
                vec![Key::Char('V'), Key::Char('b'), Key::Enter],
                CommandTreeNode::new_action(Command::Revert {
                    revision: RevertRevision::Saved,
                    destination_type: RevertDestinationType::InsertBefore,
                    destination: RevertDestination::Selection,
                }),
            ),
            (
                "Commands",
                "Workspace",
                vec![Key::Char('w')],
                CommandTreeNode::new_children(),
            ),
            (
                "Workspace",
                "Add",
                vec![Key::Char('w'), Key::Char('a')],
                CommandTreeNode::new_children(),
            ),
            (
                "Workspace add",
                "By path (name from path)",
                vec![Key::Char('w'), Key::Char('a'), Key::Char('a')],
                CommandTreeNode::new_action(Command::WorkspaceAddPathOnly),
            ),
            (
                "Workspace add",
                "By name and path",
                vec![Key::Char('w'), Key::Char('a'), Key::Char('n')],
                CommandTreeNode::new_action(Command::WorkspaceAddNamed),
            ),
            (
                "Workspace",
                "Forget",
                vec![Key::Char('w'), Key::Char('f')],
                CommandTreeNode::new_children(),
            ),
            (
                "Workspace forget",
                "Current",
                vec![Key::Char('w'), Key::Char('f'), Key::Char('c')],
                CommandTreeNode::new_action(Command::WorkspaceForgetCurrent),
            ),
            (
                "Workspace forget",
                "Target",
                vec![Key::Char('w'), Key::Char('f'), Key::Char('/')],
                CommandTreeNode::new_action(Command::WorkspaceForgetFuzzy),
            ),
            (
                "Workspace forget",
                "All at selected change",
                vec![Key::Char('w'), Key::Char('f'), Key::Char('f')],
                CommandTreeNode::new_action(Command::WorkspaceForgetAtSelection),
            ),
            (
                "Workspace",
                "List",
                vec![Key::Char('w'), Key::Char('L')],
                CommandTreeNode::new_action(Command::WorkspaceList),
            ),
            (
                "Workspace",
                "Rename current",
                vec![Key::Char('w'), Key::Char('r')],
                CommandTreeNode::new_action(Command::WorkspaceRename),
            ),
            (
                "Workspace",
                "Update stale",
                vec![Key::Char('w'), Key::Char('u')],
                CommandTreeNode::new_action(Command::WorkspaceUpdateStale),
            ),
            (
                "Commands",
                "Undo/Redo",
                vec![Key::Char('u')],
                CommandTreeNode::new_children(),
            ),
            (
                "Undo",
                "Undo last operation",
                vec![Key::Char('u'), Key::Char('u')],
                CommandTreeNode::new_action(Command::Undo),
            ),
            (
                "Undo",
                "Redo last operation",
                vec![Key::Char('u'), Key::Char('r')],
                CommandTreeNode::new_action(Command::Redo),
            ),
        ];

        let mut tree = Self {
            root: CommandTreeNode::new_children(),
            prefix: Vec::new(),
        };
        tree.add_children(items);
        tree
    }
}

#[cfg(test)]
mod tests {
    use super::{AbsorbMode, Command, CommandTree, Key};

    #[test]
    fn unbound_suffix_keeps_the_destination_prompt_until_confirmation_or_cancellation() {
        let mut tree = CommandTree::new();
        for confirm in [true, false] {
            tree.press(Key::Char('A'));
            let into = tree.press(Key::Char('i')).unwrap();
            assert_eq!(into.action, Some(Command::SaveSelection));
            assert!(tree.press(Key::Char('!')).is_none());

            if confirm {
                assert_eq!(
                    tree.press(Key::Enter).unwrap().action,
                    Some(Command::Absorb {
                        mode: AbsorbMode::Into
                    })
                );
            } else {
                tree.clear();
            }
            assert!(tree.press(Key::Enter).is_none());
        }
    }
}
