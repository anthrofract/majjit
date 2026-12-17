use majjit_core::{CommandResult, FileToOpen, JjEffect, NodeId, Reply, SourceLine};
use mlua::{Error, Lua, Result, Table};
use std::collections::{HashMap, hash_map::Entry};

// Preloads and foreground requests share one Lua table per immutable file
pub(super) fn diff_file<'a>(
    lua: &Lua,
    diffs: &'a mut HashMap<NodeId, Table>,
    file: &NodeId,
) -> Result<&'a Table> {
    Ok(match diffs.entry(file.clone()) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => {
            let data = lua.create_table()?;
            data.set("commit", file.commit_id())?;
            data.set("path", file.file_path())?;
            entry.insert(data)
        }
    })
}

// Keep text and highlights in Lua; only source coordinates belong in the tree
fn source_lines(hunk: Table) -> Result<Vec<SourceLine>> {
    hunk.sequence_values::<Table>()
        .map(|row| {
            let row = row?;
            Ok(SourceLine {
                old_line: row.get("old_line")?,
                new_line: row.get("new_line")?,
            })
        })
        .collect()
}

pub(super) fn load_diff(
    lua: &Lua,
    file: &Table,
    reply: Reply<Vec<Vec<SourceLine>>>,
) -> Result<Table> {
    let mut reply = Some(reply);
    let update = lua.create_table()?;
    update.set("inline", file)?;
    update.set(
        "reply",
        lua.create_function_mut(move |_, (hunks, err): (Option<Table>, Option<String>)| {
            let result = match hunks {
                Some(hunks) => Ok(hunks
                    .sequence_values::<Table>()
                    .map(|hunk| source_lines(hunk?))
                    .collect::<Result<_>>()?),
                None => Err(anyhow::Error::msg(err.unwrap())),
            };
            reply.take().unwrap().send(result).map_err(Error::runtime)
        })?,
    )?;
    Ok(update)
}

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
