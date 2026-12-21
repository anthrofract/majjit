mod effects;
mod text;

use majjit_core::{
    DEFAULT_REVSET, DiffLine, DiffTarget, NodeId, NodeKind, OperationMonitor, Request, Worker,
    WorkerEvent,
    command::{Command, ViewMode},
    command_tree::{CommandTree, Key},
    prompt::{Answer, PromptKind},
    render,
};
use mlua::{AnyUserData, Error, Function, Lua, Result, Table, UserData, UserDataMethods};
use nvim_oxi::libuv::AsyncHandle;
use std::collections::HashMap;
use text::Highlights;

struct View {
    worker: Worker,
    operations: OperationMonitor,
    highlights: Highlights,
    rows: Vec<(usize, NodeId)>,
    diffs: HashMap<NodeId, Table>,
    tree: CommandTree,
    help: bool,
}

fn menu(highlights: &mut Highlights, lua: &Lua, tree: &CommandTree) -> Result<Table> {
    let groups = lua.create_table()?;
    let mut add = |heading: &str, entries| -> Result<()> {
        let group = highlights.text(lua, entries)?;
        group.set("heading", heading)?;
        groups.raw_push(group)
    };
    for (heading, entries) in render::help_groups(tree.current_children()) {
        add(heading, entries)?;
    }
    if !tree.is_pending() {
        let entries = |items: &[(&str, &str)]| {
            items
                .iter()
                .map(|(key, label)| render::help_entry(key, label))
                .collect()
        };
        add(
            "Navigation",
            entries(&[
                ("Tab        ", "Toggle folding"),
                ("Enter      ", "View diff"),
                ("Ctrl-d/PgDn", "Move down page"),
                ("Ctrl-u/PgUp", "Move up page"),
                ("↓/j        ", "Move down"),
                ("↑/k        ", "Move up"),
                ("→/l        ", "Move in & unfold"),
                ("←/h        ", "Move out & fold"),
                ("Shift-←/H  ", "Move out"),
                ("@          ", "Select @ change"),
            ]),
        )?;
        add(
            "General",
            entries(&[
                ("Bksp", "Refresh log tree"),
                ("Esc", "Clear app state"),
                ("I", "Toggle --ignore-immutable"),
                ("?", "Show help"),
                ("q", "Quit"),
            ]),
        )?;
    }
    let panel = lua.create_table()?;
    panel.set("groups", groups)?;
    Ok(panel)
}

impl View {
    fn node_index(rows: &[(usize, NodeId)], row: usize) -> Option<usize> {
        rows.partition_point(|(start, _)| *start <= row)
            .checked_sub(1)
    }

    fn node_range(&self, row: usize, delta: isize) -> (Option<usize>, Option<usize>) {
        let Some(index) = Self::node_index(&self.rows, row) else {
            return (None, None);
        };
        let target = index.saturating_add_signed(delta).min(self.rows.len() - 1);
        (
            Some(self.rows[target].0),
            self.rows.get(target + 1).map(|node| node.0),
        )
    }

    fn node_at(rows: &[(usize, NodeId)], row: usize) -> Option<&NodeId> {
        Self::node_index(rows, row).map(|index| &rows[index].1)
    }

    fn refresh(&mut self, row: usize) -> Result<()> {
        if let Some(session) = self.worker.session_mut()
            && session.prompt().is_none()
            && self.operations.take_change().map_err(Error::runtime)?
        {
            if let Some(node) = Self::node_at(&self.rows, row)
                && session.selected() != Some(node)
            {
                session.select(node.clone());
            }
            self.worker
                .submit(Request::Dispatch(Command::Refresh))
                .map_err(Error::runtime)?;
        }
        Ok(())
    }

    fn sync(&mut self, lua: &Lua) -> Result<Table> {
        let session = self.worker.session_mut().unwrap();
        if let Some(prompt) = session.prompt()
            && matches!(&prompt.kind, PromptKind::Select { candidates, .. } if candidates.is_empty())
        {
            let title = prompt.title;
            session.clear();
            session.show_message(format!("No matches for {title}"));
        }
        let changes = session.take_changes();
        let update = lua.create_table()?;
        if changes.header_changed {
            let vim_fn = lua.globals().get::<Table>("vim")?.get::<Table>("fn")?;
            let path = vim_fn
                .get::<Function>("fnamemodify")?
                .call::<mlua::String>((session.repository(), ":~"))?;
            let strtrans: Function = vim_fn.get("strtrans")?;
            let repository = strtrans.call::<mlua::String>(&path)?;
            let revset = strtrans.call::<mlua::String>(session.revset())?;
            let header = render::header(
                repository.to_str()?.as_ref(),
                revset.to_str()?.as_ref(),
                session.ignore_immutable(),
            );
            update.set("repository", path)?;
            update.set("header", self.highlights.text(lua, [header])?)?;
        }
        if changes.log_changed {
            self.rows.clear();
            const FIRST_NODE: usize = 3; // Header and blank line precede the first node
            self.diffs.retain(|id, _| session.contains_commit(id));
            let mut files = Vec::new();
            let mut hunks = Vec::new();
            let mut row = FIRST_NODE;
            let lines = render::log(session.visible_nodes()).flat_map(|(id, lines)| {
                if id.kind() == NodeKind::File {
                    files.push(self.rows.len());
                } else if let Some((file, index)) = id.hunk_start() {
                    hunks.push((row - FIRST_NODE + 1, file, index));
                }
                self.rows.push((row, id));
                row += lines.len();
                lines
            });
            let log = self.highlights.text(lua, lines)?;
            let visible = lua.create_table_with_capacity(files.len(), 0)?;
            for index in files {
                visible.raw_push(effects::diff_file(
                    lua,
                    &mut self.diffs,
                    &self.rows[index].1,
                )?)?;
            }
            let displayed = lua.create_table_with_capacity(0, hunks.len())?;
            for (row, file, index) in hunks {
                let cached = self.diffs[&file].get::<Table>("hunks")?;
                displayed.raw_set(row, cached.raw_get::<Table>(index + 1)?)?;
            }
            log.set("files", visible)?;
            log.set("hunks", displayed)?;
            update.set("log", log)?;
        }
        if changes.selection_changed
            && let Some((row, _)) = self
                .rows
                .iter()
                .find(|(_, id)| Some(id) == session.selected())
        {
            update.set("cursor", *row)?;
        }
        if changes.cleared {
            self.tree.clear();
            self.help = false;
        }
        if let Some(prompt) = session.prompt() {
            let input = lua.create_table()?;
            input.set("title", prompt.title)?;
            match &prompt.kind {
                PromptKind::Text { initial } => input.set("initial", initial.as_str())?,
                PromptKind::Select { candidates, .. } => {
                    input.set(
                        "items",
                        lua.create_sequence_from(candidates.iter().map(|c| c.display.as_str()))?,
                    )?;
                }
            }
            update.set("prompt", input)?;
        } else if let Some(info) = session.info() {
            update.set("panel", self.highlights.text(lua, render::info(info))?)?;
        } else if self.help || self.tree.is_pending() {
            update.set("panel", menu(&mut self.highlights, lua, &self.tree)?)?;
        }
        Ok(update)
    }

    fn key(&mut self, lua: &Lua, (row, key): (usize, String)) -> Result<Option<Table>> {
        let Some(session) = self.worker.session_mut() else {
            return Ok(None);
        };
        let node = Self::node_at(&self.rows, row);
        let command = match key.as_str() {
            "l" | "<Right>" => Command::MoveIn,
            "<Tab>" => Command::ToggleLogListFold,
            "h" | "<Left>" => Command::MoveOut,
            "H" | "<S-Left>" => Command::SelectParentNode,
            "@" => Command::SelectCurrentWorkingCopy,
            "I" => Command::ToggleIgnoreImmutable,
            "<BS>" => Command::Refresh,
            "<Esc>" if self.help || self.tree.is_pending() || session.info().is_some() => {
                session.clear();
                return self.sync(lua).map(Some);
            }
            "<Esc>" => Command::ResetLogView,
            "?" => {
                session.dismiss_info();
                self.help = true;
                return self.sync(lua).map(Some);
            }
            _ => {
                let key = if key == "<CR>" {
                    Key::Enter
                } else {
                    Key::Char(key.chars().next().unwrap())
                };
                let Some(binding) = self.tree.press(key) else {
                    return Ok(None);
                };
                self.help = false;
                session.dismiss_info();
                let Some(command) = binding.action else {
                    return self.sync(lua).map(Some);
                };
                command
            }
        };
        if let Some(node) = node
            && session.selected() != Some(node)
            && !session.select(node.clone())
        {
            return Ok(None);
        }
        match command {
            Command::View { mode } => {
                let view = session.view_target(mode);
                let line = session.selected_diff_line();
                session.clear();
                let Some(view) = view else {
                    session.show_message("Invalid selection");
                    return self.sync(lua).map(Some);
                };
                let diff = lua.create_table()?;
                match view.target {
                    DiffTarget::Revset(revset) => diff.set("target", revset)?,
                    DiffTarget::Range { from, to } => {
                        let range = lua.create_table()?;
                        range.set("from", from)?;
                        range.set("to", to)?;
                        diff.set("target", range)?;
                    }
                }
                diff.set("path", view.file)?;
                if let Some(line) = line {
                    match (mode, line) {
                        (ViewMode::FromSelection, DiffLine::New(n)) => {
                            diff.set("line", n)?;
                            diff.set("side", "old")?;
                        }
                        (_, DiffLine::New(n)) => {
                            diff.set("line", n)?;
                            diff.set("side", "new")?;
                        }
                        (ViewMode::Default, DiffLine::Old(n)) => {
                            diff.set("line", n)?;
                            diff.set("side", "old")?;
                        }
                        (_, DiffLine::Old(_)) => {}
                    }
                }
                let update = self.sync(lua)?;
                update.set("diff", diff)?;
                return Ok(Some(update));
            }
            Command::Interdiff { .. } | Command::Evolog { patch: true } => {
                session.clear();
                session.show_message("This diff mode is not supported");
                return self.sync(lua).map(Some);
            }
            _ => {}
        }
        if session.is_local(&command) {
            session.dispatch_local(command).map_err(Error::runtime)?;
            self.sync(lua).map(Some)
        } else {
            self.worker
                .submit(Request::Dispatch(command))
                .map_err(Error::runtime)?;
            Ok(None)
        }
    }
}

impl UserData for View {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_function("close", |_, view: AnyUserData| {
            view.take::<View>()?;
            Ok(())
        });
        methods.add_method("bindings", |_, view, ()| {
            Ok(view
                .tree
                .current_children()
                .keys()
                .map(|key| match key {
                    Key::Enter => "<CR>".to_owned(),
                    Key::Char(c) => c.to_string(),
                })
                .collect::<Vec<_>>())
        });
        methods.add_method("recolor", |lua, view, ()| view.highlights.restore(lua));
        methods.add_method("node_range", |_, view, (row, delta)| {
            Ok(view.node_range(row, delta))
        });
        methods.add_method_mut("cancel_prompt", |lua, view, ()| {
            view.worker.session_mut().unwrap().clear();
            view.sync(lua)
        });
        methods.add_method_mut("key", |lua, view, args| view.key(lua, args));
        methods.add_method_mut("refresh", |_, view, row| view.refresh(row));
        methods.add_method_mut(
            "answer",
            |_, view, (value, index): (Option<String>, Option<usize>)| {
                let answer = index
                    .map(|i| Answer::Choice(i - 1))
                    .or_else(|| value.map(Answer::Text));
                view.worker
                    .submit(Request::SubmitPrompt(answer))
                    .map_err(Error::runtime)
            },
        );
        methods.add_method_mut("poll", |lua, view, clear: Option<bool>| {
            let mut progress = None;
            let mut ready = false;
            while let Some(event) = view.worker.try_recv().map_err(Error::runtime)? {
                match event {
                    WorkerEvent::Ready => {
                        ready = true;
                        break;
                    }
                    WorkerEvent::Progress {
                        finished,
                        running,
                        output,
                    } => progress = Some((finished, running, output)),
                    WorkerEvent::LoadDiff(file, reply) => {
                        let data = effects::diff_file(lua, &mut view.diffs, &file)?;
                        return effects::load_diff(lua, data, reply).map(Some);
                    }
                    WorkerEvent::OpenFile(file, reply) => {
                        return effects::file(lua, file, reply).map(Some);
                    }
                    WorkerEvent::RunJj(effect, reply) => {
                        return effects::command(lua, &effect, reply).map(Some);
                    }
                }
            }
            if clear == Some(true)
                && let Some(session) = view.worker.session_mut()
            {
                session.clear();
                ready = true;
            }
            if ready {
                return view.sync(lua).map(Some);
            }
            let Some((finished, running, output)) = progress else {
                return Ok(None);
            };
            let update = lua.create_table()?;
            let (lines, running_row) = render::progress(&finished, &running, &output);
            let panel = view.highlights.text(lua, lines)?;
            panel.set("running_row", running_row)?;
            update.set("panel", panel)?;
            Ok(Some(update))
        });
    }
}

#[nvim_oxi::plugin]
fn majjit() -> Result<()> {
    let lua = nvim_oxi::mlua::lua();
    let ui: Table = lua
        .load(include_str!("ui.lua"))
        .set_name("@majjit/ui.lua")
        .eval()?;
    // Share one libuv handle for the lifetime of the module, not one per buffer
    let wake: Function = ui.get("wake")?;
    let handle = AsyncHandle::new(move || wake.call::<()>(())).map_err(Error::runtime)?;
    let start = lua.create_function(move |_, (root, cwd): (String, String)| {
        let handle = handle.clone();
        let wake = move || {
            let _ = handle.send();
        };
        let operations =
            OperationMonitor::start_with_wake(&root, wake.clone()).map_err(Error::runtime)?;
        let worker =
            Worker::start_with_wake(root, cwd.into(), DEFAULT_REVSET.into(), true, true, wake)
                .map_err(Error::runtime)?;
        Ok(View {
            worker,
            operations,
            highlights: Highlights::default(),
            rows: Vec::new(),
            diffs: HashMap::new(),
            tree: CommandTree::new(),
            help: false,
        })
    })?;
    let panel: Function = lua
        .load(include_str!("panel.lua"))
        .set_name("@majjit/panel.lua")
        .eval()?;
    let run: Function = lua
        .load(include_str!("command.lua"))
        .set_name("@majjit/command.lua")
        .eval::<Function>()?
        .call(include_str!("editor_shim.lua"))?;
    let diffs: Function = lua
        .load(include_str!("diffs.lua"))
        .set_name("@majjit/diffs.lua")
        .eval()?;
    let module: Table = ui
        .get::<Function>("init")?
        .call((start, panel, run, diffs))?;
    lua.globals()
        .get::<Table>("package")?
        .get::<Table>("loaded")?
        .set("majjit", module)
}
