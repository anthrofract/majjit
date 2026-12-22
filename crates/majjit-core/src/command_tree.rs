use crate::command::{
    AbandonMode, AbsorbMode, Command, DuplicateDestination, DuplicateDestinationType, GitFetchMode,
    GitPushMode, InterdiffMode, MetaeditAction, NewMode, NextPrevDirection, NextPrevMode,
    ParallelizeSource, RebaseDestination, RebaseDestinationType, RebaseSourceType, RestoreMode,
    RevertDestination, RevertDestinationType, RevertRevision, SetRevsetMode, SignAction,
    SimplifyParentsMode, SplitDestination, SplitDestinationType, SquashMode, ViewMode,
};
use indexmap::IndexMap;
use std::{collections::HashMap, sync::LazyLock};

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

    pub fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        self.nodes.keys().copied()
    }

    fn bind(&mut self, key: Key, node: CommandTreeNode) {
        assert!(
            self.nodes.insert(key, node).is_none(),
            "Duplicate keybinding {key:?}"
        );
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
        self.bind(key, node);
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

    fn descendant(&self, keys: &[Key]) -> Option<&Self> {
        keys.iter()
            .try_fold(self, |node, key| node.children.as_ref()?.nodes.get(key))
    }
}

struct MenuBuilder<'a> {
    group: &'static str,
    children: &'a mut CommandTreeNodeChildren,
}

impl MenuBuilder<'_> {
    fn action(&mut self, key: Key, text: &'static str, command: Command) {
        self.children
            .add_child(self.group, text, key, CommandTreeNode::new_action(command));
    }

    fn cmd(&mut self, key: char, text: &'static str, command: Command) {
        self.action(Key::Char(key), text, command);
    }

    fn menu(
        &mut self,
        key: char,
        text: &'static str,
        submenu_group: &'static str,
        build: impl FnOnce(&mut MenuBuilder<'_>),
    ) {
        self.menu_with_action(key, text, submenu_group, None, build);
    }

    fn menu_with_action(
        &mut self,
        key: char,
        text: &'static str,
        submenu_group: &'static str,
        action: Option<Command>,
        build: impl FnOnce(&mut MenuBuilder<'_>),
    ) {
        let mut node = CommandTreeNode::new_children();
        node.action = action;
        build(&mut MenuBuilder {
            group: submenu_group,
            children: node.children.as_mut().unwrap(),
        });
        self.children
            .add_child(self.group, text, Key::Char(key), node);
    }

    fn select_dest(
        &mut self,
        key: char,
        text: &'static str,
        dest_group: &'static str,
        dest_text: &'static str,
        command: Command,
    ) {
        self.menu_with_action(key, text, dest_group, Some(Command::SaveSelection), |m| {
            m.action(Key::Enter, dest_text, command);
        });
    }
}

static ROOT: LazyLock<CommandTreeNode> = LazyLock::new(build_bindings);

/// Tracks the active prefix cursor over the static command binding tree
#[derive(Debug, Default, Clone)]
pub struct CommandTree {
    prefix: Vec<Key>,
}

impl CommandTree {
    pub fn new() -> Self {
        Self::default()
    }

    /// Top-level bindings
    pub fn children(&self) -> &'static CommandTreeNodeChildren {
        ROOT.children.as_ref().unwrap()
    }

    /// Bindings for the currently pending submenu, or top-level bindings when idle
    pub fn current_children(&self) -> &'static CommandTreeNodeChildren {
        ROOT.descendant(&self.prefix)
            .and_then(|node| node.children.as_ref())
            .unwrap_or_else(|| self.children())
    }

    /// Looks up `key` after the pending prefix. An unbound key returns `None` and keeps the
    /// prefix; a submenu (even one with an action) extends the prefix; a leaf clears it.
    pub fn press(&mut self, key: Key) -> Option<&'static CommandTreeNode> {
        let node = ROOT
            .descendant(&self.prefix)?
            .children
            .as_ref()?
            .nodes
            .get(&key)?;
        if node.children.is_some() {
            self.prefix.push(key);
        } else {
            self.prefix.clear();
        }
        Some(node)
    }

    pub fn clear(&mut self) {
        self.prefix.clear();
    }

    pub fn is_pending(&self) -> bool {
        !self.prefix.is_empty()
    }
}

fn add_next_prev(m: &mut MenuBuilder<'_>, direction: NextPrevDirection) {
    let (lower, upper, labels) = match direction {
        NextPrevDirection::Next => (
            'n',
            'N',
            [
                "Next",
                "Nth next",
                "Next (edit)",
                "Nth next (edit)",
                "Next (no-edit)",
                "Nth next (no-edit)",
                "Next conflict",
            ],
        ),
        NextPrevDirection::Prev => (
            'p',
            'P',
            [
                "Previous",
                "Nth previous",
                "Previous (edit)",
                "Nth previous (edit)",
                "Previous (no-edit)",
                "Nth previous (no-edit)",
                "Previous conflict",
            ],
        ),
    };
    let mk = |mode, offset| Command::NextPrev {
        direction,
        mode,
        offset,
    };
    m.cmd(lower, labels[0], mk(NextPrevMode::Default, false));
    m.cmd(upper, labels[1], mk(NextPrevMode::Default, true));
    m.cmd('e', labels[2], mk(NextPrevMode::Edit, false));
    m.cmd('E', labels[3], mk(NextPrevMode::Edit, true));
    m.cmd('x', labels[4], mk(NextPrevMode::NoEdit, false));
    m.cmd('X', labels[5], mk(NextPrevMode::NoEdit, true));
    m.cmd('c', labels[6], mk(NextPrevMode::Conflict, false));
}

fn add_rebase_source(
    m: &mut MenuBuilder<'_>,
    key: char,
    text: &'static str,
    source_type: RebaseSourceType,
    group: &'static str,
    [after_group, before_group, onto_group]: [&'static str; 3],
) {
    m.menu_with_action(key, text, group, Some(Command::SaveSelection), |m| {
        for (dest_key, dest_label, dest_group, destination_type) in [
            (
                'a',
                "Insert after",
                after_group,
                RebaseDestinationType::InsertAfter,
            ),
            (
                'b',
                "Insert before",
                before_group,
                RebaseDestinationType::InsertBefore,
            ),
            ('o', "Onto", onto_group, RebaseDestinationType::Onto),
        ] {
            m.menu(dest_key, dest_label, dest_group, |m| {
                m.action(
                    Key::Enter,
                    "Select destination",
                    Command::Rebase {
                        source_type,
                        destination_type,
                        destination: RebaseDestination::Selection,
                    },
                );
                m.cmd(
                    'm',
                    "Trunk",
                    Command::Rebase {
                        source_type,
                        destination_type,
                        destination: RebaseDestination::Trunk,
                    },
                );
                m.cmd(
                    'c',
                    "@",
                    Command::Rebase {
                        source_type,
                        destination_type,
                        destination: RebaseDestination::Current,
                    },
                );
                m.cmd(
                    '/',
                    "Target",
                    Command::RebaseTargetFuzzy {
                        source_type,
                        destination_type,
                    },
                );
            });
        }
    });
}

fn build_bindings() -> CommandTreeNode {
    let mut root = CommandTreeNode::new_children();
    let mut m = MenuBuilder {
        group: "Commands",
        children: root.children.as_mut().unwrap(),
    };

    m.menu('a', "Abandon", "Abandon", |m| {
        m.cmd(
            'a',
            "Selection",
            Command::Abandon {
                mode: AbandonMode::Default,
            },
        );
        m.cmd(
            'b',
            "Selection (retain bookmarks)",
            Command::Abandon {
                mode: AbandonMode::RetainBookmarks,
            },
        );
        m.cmd(
            'd',
            "Selection (restore descendants)",
            Command::Abandon {
                mode: AbandonMode::RestoreDescendants,
            },
        );
    });

    m.menu('A', "Absorb", "Absorb", |m| {
        m.cmd(
            'a',
            "From selection",
            Command::Absorb {
                mode: AbsorbMode::Default,
            },
        );
        m.select_dest(
            'i',
            "From selection into destination",
            "Absorb into",
            "Select destination",
            Command::Absorb {
                mode: AbsorbMode::Into,
            },
        );
    });

    m.menu('b', "Bookmark", "Bookmark", |m| {
        m.cmd(
            'a',
            "Advance to selection (skip empty)",
            Command::BookmarkAdvance { skip_empty: true },
        );
        m.cmd(
            'A',
            "Advance to selection",
            Command::BookmarkAdvance { skip_empty: false },
        );
        m.cmd('c', "Create at selection", Command::BookmarkCreate);
        m.menu('L', "List", "Bookmark list", |m| {
            m.cmd('a', "All", Command::BookmarkListAll);
            m.cmd('L', "Local only", Command::BookmarkListLocal);
            m.cmd('t', "Tracked remote", Command::BookmarkListTracked);
            m.cmd('u', "Untracked remote", Command::BookmarkListUntracked);
            m.cmd('c', "Conflicted", Command::BookmarkListConflicted);
        });
        m.menu('m', "Move", "Bookmark move", |m| {
            m.select_dest(
                'm',
                "Selected bookmark to destination",
                "Move bookmark to",
                "Select destination",
                Command::BookmarkMove,
            );
        });
        m.cmd('r', "Rename", Command::BookmarkRename);
        m.cmd('t', "Track", Command::BookmarkTrack);
        m.cmd('u', "Untrack", Command::BookmarkUntrack);
        m.cmd('d', "Delete", Command::BookmarkDelete);
        m.cmd(
            'f',
            "Forget",
            Command::BookmarkForget {
                include_remotes: false,
            },
        );
        m.cmd(
            'F',
            "Forget (including remotes)",
            Command::BookmarkForget {
                include_remotes: true,
            },
        );
        m.cmd('s', "Set to selection", Command::BookmarkSet);
    });

    m.cmd('C', "Custom", Command::Custom);

    m.menu('c', "Commit", "Commit", |m| {
        m.cmd('c', "Selection", Command::Commit);
    });

    m.menu('d', "Describe", "Describe", |m| {
        m.cmd('d', "Selection", Command::DescribeInline);
        m.cmd('D', "Selection in editor", Command::Describe);
        m.cmd('c', "Clear description", Command::ClearDescription);
    });

    m.menu('D', "Duplicate", "Duplicate", |m| {
        m.cmd(
            'd',
            "Selection",
            Command::Duplicate {
                destination_type: DuplicateDestinationType::Default,
                destination: DuplicateDestination::Default,
            },
        );
        m.select_dest(
            'o',
            "Selection onto destination",
            "Duplicate onto",
            "Select destination",
            Command::Duplicate {
                destination_type: DuplicateDestinationType::Onto,
                destination: DuplicateDestination::Selection,
            },
        );
        m.select_dest(
            'a',
            "Selection insert after destination",
            "Duplicate insert after",
            "Select destination",
            Command::Duplicate {
                destination_type: DuplicateDestinationType::InsertAfter,
                destination: DuplicateDestination::Selection,
            },
        );
        m.select_dest(
            'b',
            "Selection insert before destination",
            "Duplicate insert before",
            "Select destination",
            Command::Duplicate {
                destination_type: DuplicateDestinationType::InsertBefore,
                destination: DuplicateDestination::Selection,
            },
        );
    });

    m.menu('/', "Select", "Select", |m| {
        m.cmd('/', "Target", Command::SelectInRevset);
        m.cmd('b', "Bookmark", Command::SelectByBookmark);
        m.cmd('d', "Description", Command::SelectByDescription);
        m.cmd('t', "Tag", Command::SelectByTag);
    });

    m.menu('e', "Edit", "Edit", |m| {
        m.cmd('e', "Selection", Command::Edit);
        m.cmd('/', "Target", Command::EditTarget);
    });

    m.menu('E', "Evolog", "Evolog", |m| {
        m.cmd('e', "Selection", Command::Evolog { patch: false });
        m.cmd('E', "Selection (patch)", Command::Evolog { patch: true });
    });

    m.menu('f', "File", "File", |m| {
        m.cmd('t', "Track an untracked path", Command::FileTrack);
        m.cmd(
            'u',
            "Untrack selection (must be ignored)",
            Command::FileUntrack,
        );
    });

    m.menu('g', "Git", "Git", |m| {
        m.menu('f', "Fetch", "Git fetch", |m| {
            m.cmd(
                'f',
                "Default",
                Command::GitFetch {
                    mode: GitFetchMode::Default,
                },
            );
            m.cmd(
                'a',
                "All remotes",
                Command::GitFetch {
                    mode: GitFetchMode::AllRemotes,
                },
            );
            m.cmd(
                't',
                "Tracked bookmarks",
                Command::GitFetch {
                    mode: GitFetchMode::Tracked,
                },
            );
            m.cmd(
                'b',
                "Branch by name",
                Command::GitFetch {
                    mode: GitFetchMode::Branch,
                },
            );
            m.cmd(
                'r',
                "Remote by name",
                Command::GitFetch {
                    mode: GitFetchMode::Remote,
                },
            );
        });
        m.menu('p', "Push", "Git push", |m| {
            m.cmd(
                'p',
                "Default",
                Command::GitPush {
                    mode: GitPushMode::Default,
                },
            );
            m.cmd(
                'a',
                "All bookmarks",
                Command::GitPush {
                    mode: GitPushMode::All,
                },
            );
            m.cmd(
                'r',
                "Bookmarks at selection",
                Command::GitPush {
                    mode: GitPushMode::Revision,
                },
            );
            m.cmd(
                't',
                "Tracked bookmarks",
                Command::GitPush {
                    mode: GitPushMode::Tracked,
                },
            );
            m.cmd(
                'd',
                "Deleted bookmarks",
                Command::GitPush {
                    mode: GitPushMode::Deleted,
                },
            );
            m.cmd(
                'c',
                "New bookmark for selection",
                Command::GitPush {
                    mode: GitPushMode::Change,
                },
            );
            m.cmd(
                'n',
                "New named bookmark for selection",
                Command::GitPush {
                    mode: GitPushMode::Named,
                },
            );
            m.cmd(
                'b',
                "Bookmark by name",
                Command::GitPush {
                    mode: GitPushMode::Bookmark,
                },
            );
        });
    });

    m.menu('i', "Interdiff", "Interdiff", |m| {
        m.cmd(
            't',
            "From @ to selection",
            Command::Interdiff {
                mode: InterdiffMode::ToSelection,
            },
        );
        m.cmd(
            'f',
            "From selection to @",
            Command::Interdiff {
                mode: InterdiffMode::FromSelection,
            },
        );
        m.select_dest(
            'i',
            "From selection to destination",
            "Interdiff to destination",
            "Select destination",
            Command::Interdiff {
                mode: InterdiffMode::FromSelectionToDestination,
            },
        );
    });

    m.menu('m', "Metaedit", "Metaedit", |m| {
        m.cmd(
            'c',
            "Update change-id",
            Command::Metaedit {
                action: MetaeditAction::UpdateChangeId,
            },
        );
        m.cmd(
            't',
            "Update author timestamp to now",
            Command::Metaedit {
                action: MetaeditAction::UpdateAuthorTimestamp,
            },
        );
        m.cmd(
            'a',
            "Update author to configured user",
            Command::Metaedit {
                action: MetaeditAction::UpdateAuthor,
            },
        );
        m.cmd(
            'A',
            "Set author",
            Command::Metaedit {
                action: MetaeditAction::SetAuthor,
            },
        );
        m.cmd(
            'T',
            "Set author timestamp",
            Command::Metaedit {
                action: MetaeditAction::SetAuthorTimestamp,
            },
        );
        m.cmd(
            'r',
            "Force rewrite",
            Command::Metaedit {
                action: MetaeditAction::ForceRewrite,
            },
        );
    });

    m.menu('L', "Log revset", "Log revset", |m| {
        m.cmd(
            'd',
            "Default",
            Command::SetRevset {
                mode: SetRevsetMode::Default,
            },
        );
        m.cmd(
            'D',
            "Jj default",
            Command::SetRevset {
                mode: SetRevsetMode::JjDefault,
            },
        );
        m.cmd(
            'L',
            "Custom",
            Command::SetRevset {
                mode: SetRevsetMode::Custom,
            },
        );
        m.cmd(
            'a',
            "All commits",
            Command::SetRevset {
                mode: SetRevsetMode::All,
            },
        );
        m.cmd(
            'm',
            "Mutable",
            Command::SetRevset {
                mode: SetRevsetMode::Mutable,
            },
        );
        m.cmd(
            's',
            "Current stack",
            Command::SetRevset {
                mode: SetRevsetMode::Stack,
            },
        );
        m.cmd(
            'c',
            "Conflicts",
            Command::SetRevset {
                mode: SetRevsetMode::Conflicts,
            },
        );
        m.cmd(
            'w',
            "@ ancestry",
            Command::SetRevset {
                mode: SetRevsetMode::WorkingCopyAncestry,
            },
        );
        m.cmd(
            'i',
            "Mine",
            Command::SetRevset {
                mode: SetRevsetMode::Mine,
            },
        );
        m.cmd(
            'b',
            "Bookmarks and tags",
            Command::SetRevset {
                mode: SetRevsetMode::Bookmarks,
            },
        );
        m.cmd(
            'r',
            "Recent",
            Command::SetRevset {
                mode: SetRevsetMode::Recent,
            },
        );
    });

    m.menu('n', "New", "New", |m| {
        m.cmd(
            'n',
            "After selection",
            Command::New {
                mode: NewMode::Default,
            },
        );
        m.cmd(
            'a',
            "After selection (rebase children)",
            Command::New {
                mode: NewMode::InsertAfter,
            },
        );
        m.cmd(
            'b',
            "Before selection (rebase children)",
            Command::New {
                mode: NewMode::Before,
            },
        );
        m.cmd(
            'B',
            "Before default workspace (rebase children)",
            Command::New {
                mode: NewMode::BeforeDefaultWorkspace,
            },
        );
        m.cmd(
            'm',
            "After trunk",
            Command::New {
                mode: NewMode::AfterTrunk,
            },
        );
        m.cmd('M', "After trunk (sync)", Command::NewAfterTrunkSync);
        m.cmd('/', "After target", Command::NewAtTarget);
        m.cmd('r', "After revsets", Command::NewRevsets);
    });

    m.menu('N', "Next", "Next", |m| {
        add_next_prev(m, NextPrevDirection::Next);
    });

    m.cmd('o', "Open", Command::Open);
    m.cmd('O', "Resolve", Command::Resolve);

    m.menu('p', "Parallelize", "Parallelize", |m| {
        m.cmd(
            'p',
            "Selection with parent",
            Command::Parallelize {
                source: ParallelizeSource::Selection,
            },
        );
        m.select_dest(
            'P',
            "From selection to destination",
            "Parallelize range",
            "Select destination",
            Command::Parallelize {
                source: ParallelizeSource::Range,
            },
        );
        m.cmd(
            'r',
            "Revset",
            Command::Parallelize {
                source: ParallelizeSource::Revset,
            },
        );
    });

    m.menu('P', "Previous", "Previous", |m| {
        add_next_prev(m, NextPrevDirection::Prev);
    });

    m.menu('s', "Squash", "Squash", |m| {
        m.cmd(
            's',
            "Selection into parent",
            Command::Squash {
                mode: SquashMode::Default,
            },
        );
        m.select_dest(
            'i',
            "Selection into destination",
            "Squash into",
            "Select destination",
            Command::Squash {
                mode: SquashMode::Into,
            },
        );
    });

    m.menu('S', "Split", "Split", |m| {
        m.cmd(
            's',
            "Selection",
            Command::Split {
                destination_type: SplitDestinationType::Default,
                destination: SplitDestination::Default,
                parallel: false,
            },
        );
        m.cmd('c', "Custom", Command::SplitCustom);
        m.cmd(
            'S',
            "Selection (parallel)",
            Command::Split {
                destination_type: SplitDestinationType::Default,
                destination: SplitDestination::Default,
                parallel: true,
            },
        );
        for (key, text, group, dest_text, destination_type, parallel) in [
            (
                'o',
                "Selection onto destination",
                "Split onto",
                "Select destination",
                SplitDestinationType::Onto,
                false,
            ),
            (
                'a',
                "Selection after destination",
                "Split after",
                "Select destination",
                SplitDestinationType::InsertAfter,
                false,
            ),
            (
                'b',
                "Selection before destination",
                "Split before",
                "Select destination",
                SplitDestinationType::InsertBefore,
                false,
            ),
            (
                'O',
                "Selection onto destination (parallel)",
                "Split onto",
                "Select destination (parallel)",
                SplitDestinationType::Onto,
                true,
            ),
            (
                'A',
                "Selection after destination (parallel)",
                "Split after",
                "Select destination (parallel)",
                SplitDestinationType::InsertAfter,
                true,
            ),
            (
                'B',
                "Selection before destination (parallel)",
                "Split before",
                "Select destination (parallel)",
                SplitDestinationType::InsertBefore,
                true,
            ),
        ] {
            m.select_dest(
                key,
                text,
                group,
                dest_text,
                Command::Split {
                    destination_type,
                    destination: SplitDestination::Selection,
                    parallel,
                },
            );
        }
    });

    m.cmd('t', "Status", Command::Status);

    m.menu('G', "Sign", "Sign", |m| {
        m.cmd(
            's',
            "Selection",
            Command::Sign {
                action: SignAction::Sign,
                range: false,
            },
        );
        m.select_dest(
            'G',
            "From selection to destination",
            "Sign range",
            "Select destination",
            Command::Sign {
                action: SignAction::Sign,
                range: true,
            },
        );
        m.cmd(
            'u',
            "Unsign selection",
            Command::Sign {
                action: SignAction::Unsign,
                range: false,
            },
        );
        m.select_dest(
            'U',
            "Unsign from selection to destination",
            "Unsign range",
            "Select destination",
            Command::Sign {
                action: SignAction::Unsign,
                range: true,
            },
        );
    });

    m.menu('y', "Simplify parents", "Simplify parents of", |m| {
        m.cmd(
            'y',
            "Selection",
            Command::SimplifyParents {
                mode: SimplifyParentsMode::Revisions,
            },
        );
        m.cmd(
            'Y',
            "Selection with descendants",
            Command::SimplifyParents {
                mode: SimplifyParentsMode::Source,
            },
        );
    });

    m.menu('r', "Rebase", "Rebase", |m| {
        add_rebase_source(
            m,
            'b',
            "Selected branch",
            RebaseSourceType::Branch,
            "Rebase branch",
            [
                "Rebase branch after",
                "Rebase branch before",
                "Rebase branch onto",
            ],
        );
        m.cmd(
            'm',
            "Selected branch onto trunk",
            Command::RebaseSelectedBranchOntoTrunk,
        );
        m.cmd(
            'M',
            "Selected branch onto trunk (sync)",
            Command::RebaseSelectedBranchOntoTrunkSync,
        );
        add_rebase_source(
            m,
            's',
            "Selected source",
            RebaseSourceType::Source,
            "Rebase source",
            [
                "Rebase source after",
                "Rebase source before",
                "Rebase source onto",
            ],
        );
        add_rebase_source(
            m,
            'r',
            "Selected revision",
            RebaseSourceType::Revisions,
            "Rebase revision",
            [
                "Rebase revision after",
                "Rebase revision before",
                "Rebase revision onto",
            ],
        );
        m.cmd('c', "Custom", Command::RebaseCustom);
    });

    m.menu('R', "Restore", "Restore", |m| {
        m.cmd(
            'r',
            "Changes in selection",
            Command::Restore {
                mode: RestoreMode::ChangesIn,
            },
        );
        m.cmd(
            'd',
            "Changes in selection (restore descendants)",
            Command::Restore {
                mode: RestoreMode::ChangesInRestoreDescendants,
            },
        );
        m.cmd(
            'f',
            "From selection into @",
            Command::Restore {
                mode: RestoreMode::From,
            },
        );
        m.cmd(
            'i',
            "From @ into selection",
            Command::Restore {
                mode: RestoreMode::Into,
            },
        );
        m.select_dest(
            'R',
            "From selection into destination",
            "Restore into",
            "Select destination",
            Command::Restore {
                mode: RestoreMode::FromInto,
            },
        );
    });

    let view_selection = Command::View {
        mode: ViewMode::Default,
    };
    m.children
        .bind(Key::Enter, CommandTreeNode::new_action(view_selection));
    m.menu('v', "View", "View", |m| {
        m.cmd('v', "Selection", view_selection);
        m.cmd(
            'f',
            "From selection to @",
            Command::View {
                mode: ViewMode::FromSelection,
            },
        );
        m.cmd(
            'm',
            "Selection from trunk fork point",
            Command::View {
                mode: ViewMode::FromTrunkToSelection,
            },
        );
        m.cmd(
            't',
            "From @ to selection",
            Command::View {
                mode: ViewMode::ToSelection,
            },
        );
        m.select_dest(
            'V',
            "From selection to destination",
            "View to destination",
            "Select destination",
            Command::View {
                mode: ViewMode::FromSelectionToDestination,
            },
        );
    });

    m.menu('V', "Revert", "Revert", |m| {
        m.cmd(
            'v',
            "Selection onto @",
            Command::Revert {
                revision: RevertRevision::Selection,
                destination_type: RevertDestinationType::Onto,
                destination: RevertDestination::Current,
            },
        );
        for (key, text, group, destination_type) in [
            (
                'o',
                "Selection onto destination",
                "Revert onto",
                RevertDestinationType::Onto,
            ),
            (
                'a',
                "Selection after destination",
                "Revert after",
                RevertDestinationType::InsertAfter,
            ),
            (
                'b',
                "Selection before destination",
                "Revert before",
                RevertDestinationType::InsertBefore,
            ),
        ] {
            m.select_dest(
                key,
                text,
                group,
                "Select destination",
                Command::Revert {
                    revision: RevertRevision::Saved,
                    destination_type,
                    destination: RevertDestination::Selection,
                },
            );
        }
    });

    m.menu('w', "Workspace", "Workspace", |m| {
        m.menu('a', "Add", "Workspace add", |m| {
            m.cmd(
                'a',
                "By path (name from path)",
                Command::WorkspaceAddPathOnly,
            );
            m.cmd('n', "By name and path", Command::WorkspaceAddNamed);
        });
        for (key, label, action) in [
            (
                'e',
                "Edit default workspace @",
                Command::WorkspaceEditDefault,
            ),
            ('E', "Edit workspace @", Command::WorkspaceEdit),
        ] {
            m.menu_with_action(key, label, label, Some(action), |m| {
                m.action(Key::Enter, "Select change", Command::WorkspaceEditConfirm);
                m.cmd('m', "New after trunk", Command::WorkspaceNewAfterTrunk);
            });
        }
        m.menu('f', "Forget", "Workspace forget", |m| {
            m.cmd('c', "Current", Command::WorkspaceForgetCurrent);
            m.cmd('/', "Target", Command::WorkspaceForgetFuzzy);
            m.cmd(
                'f',
                "All at selected change",
                Command::WorkspaceForgetAtSelection,
            );
        });
        m.cmd('L', "List", Command::WorkspaceList);
        m.cmd('r', "Rename current", Command::WorkspaceRename);
        m.cmd('u', "Update stale", Command::WorkspaceUpdateStale);
    });

    m.menu('u', "Undo/Redo", "Undo", |m| {
        m.cmd('u', "Undo last operation", Command::Undo);
        m.cmd('r', "Redo last operation", Command::Redo);
    });

    root
}

#[cfg(test)]
mod tests {
    use super::{
        AbsorbMode, Command, CommandTree, Key, RebaseDestination, RebaseDestinationType,
        RebaseSourceType,
    };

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
            assert!(!tree.is_pending());
        }
    }

    #[test]
    fn nested_rebase_bindings_build_without_duplicates() {
        let mut tree = CommandTree::new();
        assert!(tree.press(Key::Char('r')).unwrap().children.is_some());
        assert_eq!(
            tree.press(Key::Char('b')).unwrap().action,
            Some(Command::SaveSelection)
        );
        assert!(tree.press(Key::Char('o')).unwrap().children.is_some());
        assert_eq!(
            tree.press(Key::Char('m')).unwrap().action,
            Some(Command::Rebase {
                source_type: RebaseSourceType::Branch,
                destination_type: RebaseDestinationType::Onto,
                destination: RebaseDestination::Trunk,
            })
        );
        assert!(!tree.is_pending());
    }
}
