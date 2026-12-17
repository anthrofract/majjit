mod text;

use majjit_core::{DEFAULT_REVSET, Session, Worker, WorkerEvent, render};
use mlua::{AnyUserData, Error, Function, Lua, Result, Table, UserData, UserDataMethods};
use nvim_oxi::libuv::AsyncHandle;
use text::text;

struct View {
    worker: Worker,
}

fn log(lua: &Lua, session: &Session) -> Result<Table> {
    let mut row = 1;
    let mut cursor = None;
    let lines = render::log(session.visible_nodes()).flat_map(|(id, lines)| {
        if session.selected() == Some(&id) {
            cursor = Some(row);
        }
        row += lines.len();
        lines
    });
    let log = text(lua, lines)?;
    log.set("cursor", cursor)?;
    Ok(log)
}

impl UserData for View {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_function("close", |_, view: AnyUserData| {
            view.take::<View>()?;
            Ok(())
        });
        methods.add_method_mut("poll", |lua, view, ()| {
            while let Some(event) = view.worker.try_recv().map_err(Error::runtime)? {
                if let WorkerEvent::Ready = event {
                    let session = view.worker.session().unwrap();
                    return log(lua, session).map(Some);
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
        Ok(View { worker })
    })?;
    let module: Table = ui.get::<Function>("init")?.call(start)?;
    lua.globals()
        .get::<Table>("package")?
        .get::<Table>("loaded")?
        .set("majjit", module)
}
