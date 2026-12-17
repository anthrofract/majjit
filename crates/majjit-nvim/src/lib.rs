mod text;

use majjit_core::{
    DEFAULT_REVSET, NodeId, NodeKind, Request, Worker, WorkerEvent, command::Command, render,
};
use mlua::{AnyUserData, Error, Function, Lua, Result, Table, UserData, UserDataMethods};
use nvim_oxi::libuv::AsyncHandle;
use text::text;

struct View {
    worker: Worker,
    rows: Vec<(usize, NodeId)>,
}

impl View {
    fn sync(&mut self, lua: &Lua) -> Result<Table> {
        let session = self.worker.session_mut().unwrap();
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
            update.set("log", text(lua, lines)?)?;
        }
        if changes.selection_changed
            && let Some((row, _)) = self
                .rows
                .iter()
                .find(|(_, id)| Some(id) == session.selected())
        {
            update.set("cursor", *row)?;
        }
        Ok(update)
    }

    fn key(&mut self, lua: &Lua, (row, key): (usize, String)) -> Result<Option<Table>> {
        let Some(session) = self.worker.session_mut() else {
            return Ok(None);
        };
        let end = self.rows.partition_point(|(start, _)| *start <= row);
        let Some((_, node)) = self.rows[..end].last() else {
            return Ok(None);
        };
        let command = match key.as_str() {
            "l" if node.kind() == NodeKind::Commit => Command::MoveIn,
            "<Tab>" if node.kind() == NodeKind::Commit => Command::ToggleLogListFold,
            "h" => Command::MoveOut,
            "H" | "<S-Left>" => Command::SelectParentNode,
            "@" => Command::SelectCurrentWorkingCopy,
            _ => return Ok(None),
        };
        if !session.select(node.clone()) {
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
        methods.add_method_mut("key", |lua, view, args| view.key(lua, args));
        methods.add_method_mut("poll", |lua, view, ()| {
            while let Some(event) = view.worker.try_recv().map_err(Error::runtime)? {
                if let WorkerEvent::Ready = event {
                    return view.sync(lua).map(Some);
                }
            }
            Ok(None)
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
        let worker =
            Worker::start_with_wake(".".into(), cwd.into(), DEFAULT_REVSET.into(), move || {
                let _ = handle.send();
            })
            .map_err(Error::runtime)?;
        Ok(View {
            worker,
            rows: Vec::new(),
        })
    })?;
    let module: Table = ui.get::<Function>("init")?.call(start)?;
    lua.globals()
        .get::<Table>("package")?
        .get::<Table>("loaded")?
        .set("majjit", module)
}
