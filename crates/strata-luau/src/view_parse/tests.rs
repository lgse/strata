// SPDX-License-Identifier: MIT

use mlua::{Lua, LuaOptions, StdLib, Table, Value};
use strata_plugin_ir::{BadgeTone, ButtonVariant, CanvasOp, ImageFit, ImageSource, ViewNode};

use super::{parse_panel_output, parse_simple_preview, parse_view_node, register_ui_module};

fn lua_with_ui() -> Lua {
    let lua = Lua::new_with(StdLib::ALL_SAFE, LuaOptions::default()).expect("lua vm");
    let ui = register_ui_module(&lua).expect("register ui");
    lua.globals().set("ui", ui).expect("set ui");
    lua.sandbox(true).expect("sandbox");
    lua
}

#[test]
fn parses_simple_preview_with_luau_buffer_and_actions() {
    let lua = lua_with_ui();
    let table: Table = lua
        .load(
            r#"
            local b = buffer.create(4)
            buffer.writeu8(b, 0, 137)
            buffer.writeu8(b, 1, 80)
            buffer.writeu8(b, 2, 78)
            buffer.writeu8(b, 3, 71)
            return ui.simple_preview({
                image = {
                    png_bytes = b,
                    fit = "scale-down",
                    zoomable = true,
                    caption = "PNG header",
                },
                header_details = { "4 bytes", "PNG" },
                badges = { { label = "Valid", tone = "success", icon = "check" } },
                info = { { label = "MAGIC", value = "89504E47", monospace = true, copyable = true } },
                notices = { "Synthetic sample" },
                actions = { { label = "Copy", icon = "copy", handler = "copy_magic", payload = { fmt = "hex" } } },
            })
            "#,
        )
        .eval()
        .expect("eval simple preview");

    let parsed = parse_simple_preview(&table).expect("parse simple preview");
    let img = parsed.image.expect("image");
    assert_eq!(img.source, ImageSource::PngBytes(vec![137, 80, 78, 71]));
    assert_eq!(img.fit, ImageFit::ScaleDown);
    assert!(img.zoomable);
    assert_eq!(img.caption.as_deref(), Some("PNG header"));
    assert_eq!(parsed.badges.len(), 1);
    assert_eq!(parsed.badges[0].tone, BadgeTone::Success);
    assert_eq!(parsed.info.len(), 1);
    assert!(parsed.info[0].monospace && parsed.info[0].copyable);
    assert_eq!(parsed.actions[0].action.handler, "copy_magic");
    assert_eq!(
        parsed.actions[0].action.payload,
        Some(serde_json::json!({ "fmt": "hex" }))
    );
}

#[test]
fn parses_panel_output_controls_and_canvas_primitives() {
    let lua = lua_with_ui();
    let val: Value = lua
        .load(
            r#"
            local px = buffer.create(4)
            buffer.writeu8(px, 0, 255)
            buffer.writeu8(px, 3, 255)
            return {
                node = ui.col({ gap = 6, style = { flex = 1, padding = { v = 4, h = 8 } } }, {
                    ui.section_header("Hex Inspector", { subtitle = "Binary view" }),
                    ui.row({ gap = 4 }, {
                        ui.button({ label = "Prev", variant = "ghost", on_press = "prev" }),
                        ui.text("Page 1", { color = "text_muted", selectable = true }),
                        ui.spacer(1),
                        ui.slider({ value = 16, min = 8, max = 32, step = 8, on_change = "set_width" }),
                    }),
                    ui.code_block("0000: 7f 45 4c 46", { language = "text", line_numbers = true }),
                    ui.canvas({
                        width = 64,
                        height = 32,
                        ops = {
                            ui.draw.rect({ x = 0, y = 0, width = 64, height = 32, fill = "surface" }),
                            ui.draw.line({ x1 = 0, y1 = 16, x2 = 64, y2 = 16, stroke = "accent" }),
                            ui.draw.pixels({ x = 2, y = 2, width = 1, height = 1, rgba = px }),
                        },
                    }),
                }),
                header_details = { "ELF64" },
                searchable = true,
                wrap = false,
                captures_left_key = true,
            }
            "#,
        )
        .eval()
        .expect("eval panel");

    let panel = parse_panel_output(&val).expect("parse panel");
    assert!(panel.searchable);
    assert_eq!(panel.wrap, Some(false));
    assert!(panel.captures_left_key);
    assert_eq!(panel.header_details, vec!["ELF64"]);

    let ViewNode::Col { props, children } = panel.node else {
        panic!("expected Col root");
    };
    assert_eq!(props.style.gap, Some(6.0));
    assert_eq!(props.style.flex, Some(1.0));
    assert_eq!(children.len(), 4);

    let ViewNode::Row {
        children: row_kids, ..
    } = &children[1]
    else {
        panic!("expected Row");
    };
    assert!(matches!(
        &row_kids[0],
        ViewNode::Button {
            variant: ButtonVariant::Ghost,
            ..
        }
    ));

    let ViewNode::Canvas { ops, .. } = &children[3] else {
        panic!("expected Canvas");
    };
    assert_eq!(ops.len(), 3);
    assert!(matches!(
        &ops[2],
        CanvasOp::Pixels { width: 1, height: 1, rgba, .. } if rgba == &[255, 0, 0, 255]
    ));
}

#[test]
fn rejects_mismatched_rgba_byte_length() {
    let lua = lua_with_ui();
    let table: Table = lua
        .load(
            r#"
            return ui.image({
                rgba = { width = 2, height = 2, bytes = "short" }
            })
            "#,
        )
        .eval()
        .expect("eval image");

    let err = parse_view_node(&table).expect_err("bad rgba length must error");
    assert!(err.to_string().contains("expected 16 RGBA bytes"));
}
