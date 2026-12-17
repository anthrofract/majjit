use majjit_core::{CommandResult, FileToOpen, JjEffect, Reply};
use mlua::{Error, Lua, Result, Table};

pub(super) fn file(lua: &Lua, file: FileToOpen, reply: Reply<()>) -> Result<Table> {
    let data = lua.create_table()?;
    let (path, line) = match file {
        FileToOpen::WorkingCopy { path, line } => (path, line),
        FileToOpen::Revision {
            path,
            commit_id,
            contents,
            line,
            ..
        } => {
            data.set("commit", commit_id.as_ref())?;
            data.set("contents", contents)?;
            (path, line)
        }
    };
    data.set("path", path)?;
    data.set("line", line)?;
    let mut reply = Some(reply);
    let update = lua.create_table()?;
    update.set("file", data)?;
    update.set(
        "reply",
        lua.create_function_mut(move |_, (ok, error): (bool, Option<String>)| {
            let result = if ok {
                Ok(())
            } else {
                Err(anyhow::Error::msg(error.unwrap_or_default()))
            };
            reply.take().unwrap().send(result).map_err(Error::runtime)
        })?,
    )?;
    Ok(update)
}

pub(super) fn command(lua: &Lua, effect: &JjEffect, reply: Reply<CommandResult>) -> Result<Table> {
    let spec = effect.spec();
    let data = lua.create_table()?;
    let args = spec.args(&["ui.paginate=never", "ui.diff-editor=:builtin"]);
    data.set(
        "argv",
        lua.create_sequence_from(
            std::iter::once(spec.program()).chain(args.iter().map(String::as_str)),
        )?,
    )?;
    data.set("cwd", spec.cwd())?;
    data.set("interactive", matches!(effect, JjEffect::Interactive(_)))?;
    if let Some(config) = spec.jj_config() {
        let env = lua.create_table()?;
        env.set("JJ_CONFIG", config)?;
        data.set("env", env)?;
    }
    let mut reply = Some(reply);
    let update = lua.create_table()?;
    update.set("command", data)?;
    update.set(
        "reply",
        lua.create_function_mut(
            move |_, (success, output): (Option<bool>, Option<String>)| {
                let reply = reply.take().unwrap();
                if let Some(success) = success {
                    // Frontend effects retain stderr; terminal output combines both streams
                    reply
                        .send(Ok(CommandResult {
                            success,
                            stdout: String::new(),
                            stderr: output.unwrap_or_default(),
                        }))
                        .map_err(Error::runtime)?;
                }
                Ok(())
            },
        )?,
    )?;
    Ok(update)
}
