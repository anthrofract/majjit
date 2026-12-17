mod effects;
mod text;

use majjit_core::{
    DEFAULT_REVSET, NodeId, NodeKind, OperationMonitor, Request, Worker, WorkerEvent,
    command::Command,
    command_tree::{CommandTree, CommandTreeNodeChildren, Key},
    prompt::{Answer, PromptKind},
    render,
};
use mlua::{AnyUserData, Error, Function, Lua, Result, Table, UserData, UserDataMethods};
use nvim_oxi::libuv::AsyncHandle;
use text::Highlights;

struct View {
    worker: Worker,
    operations: OperationMonitor,
    highlights: Highlights,
    rows: Vec<(usize, NodeId)>,
    tree: CommandTree,
    help: bool,
}

fn menu(
    highlights: &mut Highlights,
    lua: &Lua,
    children: &CommandTreeNodeChildren,
    root: bool,
) -> Result<Table> {
    let mut lines = Vec::new();
    for (heading, entries) in render::help_groups(children) {
        lines.push(render::help_entry(heading, ""));
        lines.extend(entries);
    }
    if root {
        for (key, label) in [
            ("Tab", "Toggle files"),
            ("l", "Move in"),
            ("h", "Fold parent"),
            ("H", "Select parent"),
            ("@", "Working copy"),
            ("BS", "Refresh"),
            ("I", "Toggle --ignore-immutable"),
            ("Esc", "Clear or reset"),
            ("Ctrl-b/f", "Scroll output"),
            ("?", "Help"),
            ("q", "Quit"),
        ] {
            lines.push(render::help_entry(key, label));
        }
    }
    let panel = highlights.text(lua, lines)?;
    panel.set("menu", true)?;
    Ok(panel)
}

impl View {
    fn node_at(rows: &[(usize, NodeId)], row: usize) -> Option<&NodeId> {
        let end = rows.partition_point(|(start, _)| *start <= row);
        rows[..end].last().map(|(_, node)| node)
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
        if changes.log_changed {
            self.rows.clear();
            let nodes = session.visible_nodes().map(|mut node| {
                if node.id.kind() == NodeKind::File {
                    node.folded = None;
                }
                node
            });
            let mut row = 1;
            let lines = render::log(nodes).flat_map(|(id, lines)| {
                self.rows.push((row, id));
                row += lines.len();
                lines
            });
            update.set("log", self.highlights.text(lua, lines)?)?;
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
            update.set(
                "panel",
                menu(
                    &mut self.highlights,
                    lua,
                    self.tree.current_children(),
                    !self.tree.is_pending(),
                )?,
            )?;
        }
        update.set("ignore_immutable", session.ignore_immutable())?;
        Ok(update)
    }

    fn key(&mut self, lua: &Lua, (row, key): (usize, String)) -> Result<Option<Table>> {
        let Some(session) = self.worker.session_mut() else {
            return Ok(None);
        };
        if session.prompt().is_some() {
            return Ok(None);
        }
        let node = Self::node_at(&self.rows, row);
        let command = match key.as_str() {
            "l" | "<Right>" | "<Tab>" if node.is_none_or(|id| id.kind() != NodeKind::Commit) => {
                return Ok(None);
            }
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
        if matches!(
            command,
            Command::View { .. } | Command::Interdiff { .. } | Command::Evolog { patch: true }
        ) {
            session.clear();
            session.show_message("Diff viewing is not supported");
            return self.sync(lua).map(Some);
        }
        if let Some(node) = node
            && session.selected() != Some(node)
            && !session.select(node.clone())
        {
            return Ok(None);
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
            let children = view.tree.current_children();
            Ok(children
                .help_groups()
                .flat_map(|(_, entries)| {
                    entries.iter().map(|entry| match entry.key {
                        Key::Enter => "<CR>".to_owned(),
                        Key::Char(c) => c.to_string(),
                    })
                })
                .collect::<Vec<_>>())
        });
        methods.add_method("recolor", |lua, view, ()| view.highlights.restore(lua));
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
        methods.add_method_mut("poll", |lua, view, ()| {
            let mut progress = None;
            while let Some(event) = view.worker.try_recv().map_err(Error::runtime)? {
                match event {
                    WorkerEvent::Ready => return view.sync(lua).map(Some),
                    WorkerEvent::Progress { finished, running } => {
                        progress = Some((finished, running))
                    }
                    WorkerEvent::OpenFile(file, reply) => {
                        return effects::file(lua, file, reply).map(Some);
                    }
                    WorkerEvent::RunJj(effect, reply) => {
                        return effects::command(lua, &effect, reply).map(Some);
                    }
                }
            }
            let Some((finished, running)) = progress else {
                return Ok(None);
            };
            let update = lua.create_table()?;
            update.set(
                "panel",
                view.highlights
                    .text(lua, render::progress(&finished, &running))?,
            )?;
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
    let start = lua.create_function(move |_, cwd: String| {
        let handle = handle.clone();
        let wake = move || {
            let _ = handle.send();
        };
        let operations =
            OperationMonitor::start_with_wake(&cwd, wake.clone()).map_err(Error::runtime)?;
        let worker = Worker::start_with_wake(".".into(), cwd.into(), DEFAULT_REVSET.into(), wake)
            .map_err(Error::runtime)?;
        Ok(View {
            worker,
            operations,
            highlights: Highlights::default(),
            rows: Vec::new(),
            tree: CommandTree::new(),
            help: false,
        })
    })?;
    let panel: Function = lua
        .load(include_str!("panel.lua"))
        .set_name("@majjit/panel.lua")
        .eval()?;
    let run: Function = lua
        .load(include_str!("terminal.lua"))
        .set_name("@majjit/terminal.lua")
        .eval()?;
    let module: Table = ui.get::<Function>("init")?.call((start, panel, run))?;
    lua.globals()
        .get::<Table>("package")?
        .get::<Table>("loaded")?
        .set("majjit", module)
}
