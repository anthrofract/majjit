use anstyle::{AnsiColor, Color, Effects, Style};
use mlua::{Function, Lua, Result, String as LuaString, Table, Value};
use std::{
    collections::{HashMap, hash_map::Entry},
    hash::{DefaultHasher, Hash, Hasher},
};
use styled_str::StyledString;

#[derive(Default)]
pub(super) struct Highlights(HashMap<Style, LuaString>);

impl Highlights {
    pub(super) fn restore(&self, lua: &Lua) -> Result<()> {
        define(lua, "MajjitSelected", Style::new().bold())?;
        for (name, color) in [
            ("MajjitLabel", AnsiColor::Blue),
            ("MajjitValue", AnsiColor::Green),
            ("MajjitWarning", AnsiColor::BrightRed),
        ] {
            define(lua, name, color.on_default())?;
        }
        for (&style, name) in &self.0 {
            define(lua, name, style)?;
        }
        Ok(())
    }

    pub(super) fn text(
        &mut self,
        lua: &Lua,
        lines: impl IntoIterator<Item = StyledString>,
    ) -> Result<Table> {
        let strings = lua.create_table()?;
        let marks = lua.create_table()?;
        for (row, line) in lines.into_iter().enumerate() {
            strings.raw_push(line.text())?;
            let mut start = 0;
            for span in line.as_str().spans() {
                let end = start + span.text.len();
                if start != end && !span.style.is_plain() {
                    let name = match self.0.entry(span.style) {
                        Entry::Occupied(group) => group.into_mut(),
                        Entry::Vacant(group) => {
                            let mut hash = DefaultHasher::new();
                            span.style.hash(&mut hash);
                            let name = lua.create_string(format!("Majjit_{:x}", hash.finish()))?;
                            define(lua, &name, span.style)?;
                            group.insert(name)
                        }
                    };
                    let mark = lua.create_table_with_capacity(4, 0)?;
                    mark.raw_push(row)?;
                    mark.raw_push(start)?;
                    mark.raw_push(end)?;
                    mark.raw_push(&*name)?;
                    marks.raw_push(mark)?;
                }
                start = end;
            }
        }
        let result = lua.create_table()?;
        result.set("lines", strings)?;
        result.set("marks", marks)?;
        Ok(result)
    }
}

fn define(lua: &Lua, name: impl mlua::IntoLua, style: Style) -> Result<()> {
    let vim: Table = lua.globals().get("vim")?;
    let set_hl: Function = vim.get::<Table>("api")?.get("nvim_set_hl")?;
    let globals: Table = vim.get("g")?;
    let opts = lua.create_table()?;
    for (key, color) in [
        ("fg", style.get_fg_color()),
        ("bg", style.get_bg_color()),
        ("sp", style.get_underline_color()),
    ] {
        let index = match color {
            None => continue,
            Some(Color::Rgb(rgb)) => {
                opts.set(key, u32::from_be_bytes([0, rgb.0, rgb.1, rgb.2]))?;
                continue;
            }
            Some(Color::Ansi(color)) => color as usize,
            Some(Color::Ansi256(color)) => color.index() as usize,
        };
        if key != "sp" {
            opts.set(format!("cterm{key}"), index)?;
        }
        let rgb = match index {
            0..16 => {
                if let Some(value) =
                    globals.get::<Option<Value>>(format!("terminal_color_{index}"))?
                {
                    opts.set(key, value)?;
                    continue;
                }
                [
                    0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5,
                    0x7f7f7f, 0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff,
                ][index]
            }
            16..232 => {
                let cube = index - 16;
                let level = |n: usize| [0, 95, 135, 175, 215, 255][n % 6];
                level(cube / 36) << 16 | level(cube / 6) << 8 | level(cube)
            }
            _ => (8 + 10 * (index - 232)) * 0x010101,
        };
        opts.set(key, rgb)?;
    }
    for (effect, key) in [
        (Effects::BOLD, "bold"),
        (Effects::DIMMED, "dim"),
        (Effects::ITALIC, "italic"),
        (Effects::UNDERLINE, "underline"),
        (Effects::INVERT, "reverse"),
        (Effects::STRIKETHROUGH, "strikethrough"),
    ] {
        if style.get_effects().contains(effect) {
            opts.set(key, true)?;
        }
    }
    set_hl.call((0, name, opts))
}
