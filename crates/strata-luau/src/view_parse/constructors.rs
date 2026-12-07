// SPDX-License-Identifier: MIT

use mlua::{Lua, MultiValue, Table, Value};

const CONTAINER_NODES: &[&str] = &["row", "col", "stack", "box", "scroll", "grid"];
const TABLE_ONLY_NODES: &[&str] = &[
    "image",
    "image_viewport",
    "canvas",
    "toggle",
    "slider",
    "dropdown",
    "segmented",
    "text_field",
    "number_field",
    "menu_row",
];
const DRAW_OPS: &[&str] = &[
    "rect", "circle", "arc", "line", "polyline", "polygon", "text", "pixels",
];

/// Registers the `ui` and `ui.draw` constructor tables into a Luau VM.
pub fn register_ui_module(lua: &Lua) -> mlua::Result<Table> {
    let ui = lua.create_table()?;

    for &kind in CONTAINER_NODES {
        ui.set(kind, make_container_ctor(lua, kind)?)?;
    }
    for &kind in TABLE_ONLY_NODES {
        ui.set(kind, make_table_ctor(lua, kind)?)?;
    }

    register_shorthand_ctors(lua, &ui)?;
    ui.set("simple_preview", make_simple_preview_ctor(lua)?)?;
    ui.set("draw", build_draw_module(lua)?)?;

    Ok(ui)
}

fn register_shorthand_ctors(lua: &Lua, ui: &Table) -> mlua::Result<()> {
    ui.set("spacer", make_number_or_table_ctor(lua, "spacer", "flex")?)?;
    ui.set("text", make_str_or_table_ctor(lua, "text", "text")?)?;
    ui.set("icon", make_str_or_table_ctor(lua, "icon", "name")?)?;
    ui.set(
        "code_block",
        make_str_or_table_ctor(lua, "code_block", "code")?,
    )?;
    ui.set("badge", make_str_or_table_ctor(lua, "badge", "label")?)?;
    ui.set(
        "section_header",
        make_str_or_table_ctor(lua, "section_header", "title")?,
    )?;
    ui.set("button", make_str_or_table_ctor(lua, "button", "label")?)?;
    ui.set("separator", make_optional_table_ctor(lua, "separator")?)?;
    ui.set(
        "progress",
        make_number_or_table_ctor(lua, "progress", "value")?,
    )?;
    ui.set("info_row", make_info_row_ctor(lua)?)?;
    Ok(())
}

fn build_draw_module(lua: &Lua) -> mlua::Result<Table> {
    let draw = lua.create_table()?;
    for &op in DRAW_OPS {
        draw.set(
            op,
            lua.create_function(move |lua, opts: Option<Table>| {
                let out = copy_table_or_new(lua, opts)?;
                out.raw_set("op", op)?;
                Ok(out)
            })?,
        )?;
    }
    Ok(draw)
}

fn make_container_ctor(lua: &Lua, kind: &'static str) -> mlua::Result<mlua::Function> {
    lua.create_function(move |lua, args: MultiValue| {
        let mut iter = args.into_iter();
        let first = iter.next().filter(|v| !matches!(v, Value::Nil));
        let second = iter.next().filter(|v| !matches!(v, Value::Nil));

        let (out, children) = match (first, second) {
            (None, None) => (lua.create_table()?, None),
            (None, Some(Value::Table(children))) => (lua.create_table()?, Some(children)),
            (None, Some(other)) => {
                return Err(mlua::Error::RuntimeError(format!(
                    "ui.{kind}() children must be a table, got {}",
                    other.type_name()
                )));
            }
            (Some(Value::Table(t)), None) if is_child_array(&t)? => (lua.create_table()?, Some(t)),
            (Some(Value::Table(props)), None) => (copy_table_or_new(lua, Some(props))?, None),
            (Some(Value::Table(props)), Some(Value::Table(children))) => {
                (copy_table_or_new(lua, Some(props))?, Some(children))
            }
            (Some(Value::Table(_)), Some(other)) => {
                return Err(mlua::Error::RuntimeError(format!(
                    "ui.{kind}() children must be a table, got {}",
                    other.type_name()
                )));
            }
            (Some(other), _) => {
                return Err(mlua::Error::RuntimeError(format!(
                    "ui.{kind}() props must be a table, got {}",
                    other.type_name()
                )));
            }
        };

        out.raw_set("node", kind)?;
        if let Some(kids) = children {
            out.raw_set("children", kids)?;
        }
        Ok(out)
    })
}

fn make_table_ctor(lua: &Lua, kind: &'static str) -> mlua::Result<mlua::Function> {
    lua.create_function(move |lua, opts: Table| {
        let out = copy_table_or_new(lua, Some(opts))?;
        out.raw_set("node", kind)?;
        Ok(out)
    })
}

fn make_optional_table_ctor(lua: &Lua, kind: &'static str) -> mlua::Result<mlua::Function> {
    lua.create_function(move |lua, opts: Option<Table>| {
        let out = copy_table_or_new(lua, opts)?;
        out.raw_set("node", kind)?;
        Ok(out)
    })
}

fn make_str_or_table_ctor(
    lua: &Lua,
    kind: &'static str,
    primary_key: &'static str,
) -> mlua::Result<mlua::Function> {
    lua.create_function(move |lua, (first, second): (Value, Option<Table>)| {
        let out = match first {
            Value::String(s) => {
                let t = copy_table_or_new(lua, second)?;
                t.raw_set(primary_key, s)?;
                t
            }
            Value::Table(t) => copy_table_or_new(lua, Some(t))?,
            other => {
                return Err(mlua::Error::RuntimeError(format!(
                    "ui.{kind}() expects a string or table, got {}",
                    other.type_name()
                )));
            }
        };
        out.raw_set("node", kind)?;
        Ok(out)
    })
}

fn make_number_or_table_ctor(
    lua: &Lua,
    kind: &'static str,
    primary_key: &'static str,
) -> mlua::Result<mlua::Function> {
    lua.create_function(
        move |lua, (first, second): (Option<Value>, Option<Table>)| {
            let out = match first {
                None | Some(Value::Nil) => lua.create_table()?,
                Some(Value::Number(n)) => {
                    let t = copy_table_or_new(lua, second)?;
                    t.raw_set(primary_key, n)?;
                    t
                }
                Some(Value::Integer(i)) => {
                    let t = copy_table_or_new(lua, second)?;
                    t.raw_set(primary_key, i as f64)?;
                    t
                }
                Some(Value::Table(t)) => copy_table_or_new(lua, Some(t))?,
                Some(other) => {
                    return Err(mlua::Error::RuntimeError(format!(
                        "ui.{kind}() expects a number or table, got {}",
                        other.type_name()
                    )));
                }
            };
            out.raw_set("node", kind)?;
            Ok(out)
        },
    )
}

fn make_info_row_ctor(lua: &Lua) -> mlua::Result<mlua::Function> {
    lua.create_function(
        |lua, (first, second, third): (Value, Option<String>, Option<Table>)| {
            let out = match first {
                Value::Table(t) => copy_table_or_new(lua, Some(t))?,
                Value::String(label) => {
                    let t = copy_table_or_new(lua, third)?;
                    t.raw_set("label", label)?;
                    if let Some(val) = second {
                        t.raw_set("value", val)?;
                    }
                    t
                }
                other => {
                    return Err(mlua::Error::RuntimeError(format!(
                        "ui.info_row() expects (table) or (label, value, opts?), got {}",
                        other.type_name()
                    )));
                }
            };
            out.raw_set("node", "info_row")?;
            Ok(out)
        },
    )
}

fn make_simple_preview_ctor(lua: &Lua) -> mlua::Result<mlua::Function> {
    lua.create_function(|lua, opts: Option<Table>| {
        let out = copy_table_or_new(lua, opts)?;
        out.raw_set("__strata_kind", "simple_preview")?;
        Ok(out)
    })
}

fn copy_table_or_new(lua: &Lua, src: Option<Table>) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    if let Some(table) = src {
        for pair in table.pairs::<Value, Value>() {
            let (k, v) = pair?;
            out.raw_set(k, v)?;
        }
    }
    Ok(out)
}

fn is_child_array(table: &Table) -> mlua::Result<bool> {
    if table.raw_len() == 0 {
        return Ok(false);
    }
    match table.raw_get::<Value>(1)? {
        Value::Table(first) => Ok(matches!(first.raw_get::<Value>("node")?, Value::String(_))),
        _ => Ok(false),
    }
}
