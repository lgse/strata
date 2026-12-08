// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use mlua::{Lua, Value};
use strata_plugin_ir::{
    AnnotationTone, ItemBadgeStyle, MAX_A11Y_LABEL_BYTES, MAX_ANNOTATED_ITEMS,
    MAX_ANNOTATION_TTL_MS, MAX_CELL_TEXT_BYTES, MAX_COPY_TEXT_BYTES, MAX_HEADER_BADGES_PER_PLUGIN,
    MAX_HEADER_TEXT_BYTES, MAX_SORT_TEXT_BYTES, MIN_ANNOTATION_TTL_MS,
};

use super::parse_directory_annotation;

fn eval_lua(script: &str) -> (Lua, Value) {
    let lua = Lua::new();
    let val = lua.load(script).eval::<Value>().expect("eval lua");
    (lua, val)
}

#[test]
fn lowers_valid_directory_annotation_and_drops_undeclared_columns() {
    let (_lua, val) = eval_lua(
        r##"
        return {
            header_badges = {
                { id = "branch", text = "strata-next", icon = "strata-git-branch", color = "#7AA2F7", copy_text = "strata-next" },
                { text = "dirty", tone = "warning", color = "not-a-color" },
                { text = "third-truncated", tone = "info" },
            },
            items = {
                ["README.md"] = {
                    badge = { tone = "warning", color = "#E0AF68", style = "icon", icon = "strata-pencil", label = "M" },
                    dimmed = false,
                    name_tone = "warning",
                    name_color = "#E0AF68",
                    cells = {
                        status = { text = "Modified", tone = "warning", color = "#E0AF6880", sort_rank = 60, sort_text = "Modified" },
                        undeclared = { text = "Should be dropped" },
                    },
                    a11y_label = "Git: Modified",
                },
                ["target"] = {
                    dimmed = true,
                    cells = {
                        status = { text = "Ignored", tone = "muted", muted = true, sort_rank = 10 },
                    },
                },
            },
            ttl_ms = 5000,
        }
        "##,
    );

    let declared = HashSet::from(["status"]);
    let ann = parse_directory_annotation(&val, &declared)
        .expect("parse ok")
        .expect("some annotation");

    assert!(ann.active, "omitted active defaults to true");
    assert_eq!(ann.ttl_ms, Some(5000));
    assert_eq!(ann.header_badges.len(), MAX_HEADER_BADGES_PER_PLUGIN);
    assert_eq!(ann.header_badges[0].text, "strata-next");
    assert_eq!(ann.header_badges[0].tone, AnnotationTone::Neutral);
    assert_eq!(ann.header_badges[0].color.as_deref(), Some("#7aa2f7"));
    assert_eq!(
        ann.header_badges[0].copy_text.as_deref(),
        Some("strata-next")
    );
    assert_eq!(ann.header_badges[1].tone, AnnotationTone::Warning);
    assert_eq!(ann.header_badges[1].color, None);

    let readme = &ann.items["README.md"];
    assert_eq!(
        readme.badge.as_ref().expect("badge").style,
        ItemBadgeStyle::Icon
    );
    assert_eq!(
        readme.badge.as_ref().expect("badge").color.as_deref(),
        Some("#e0af68")
    );
    assert_eq!(readme.name_tone, Some(AnnotationTone::Warning));
    assert_eq!(readme.name_color.as_deref(), Some("#e0af68"));
    assert_eq!(readme.cells.len(), 1);
    assert!(readme.cells.contains_key("status"));
    assert!(!readme.cells.contains_key("undeclared"));
    assert_eq!(readme.cells["status"].color.as_deref(), Some("#e0af6880"));
    assert_eq!(readme.cells["status"].sort_rank, Some(60.0));
    assert_eq!(readme.a11y_label.as_deref(), Some("Git: Modified"));

    let target = &ann.items["target"];
    assert!(target.dimmed);
    assert!(target.cells["status"].muted);
}

#[test]
fn sanitizes_control_chars_truncates_utf8_clamps_ttl_and_rejects_non_finite_rank_and_nul_copy() {
    let (_lua, val) = eval_lua(
        r#"
        local multibyte = string.rep("é", 100)
        return {
            active = false,
            header_badges = {
                {
                    text = "line1\nline2\t\x07" .. multibyte,
                    copy_text = "has\0nul",
                },
                {
                    text = "ok",
                    copy_text = string.rep("é", 200),
                },
            },
            items = {
                ["a.txt"] = {
                    cells = {
                        s = {
                            text = "a\rb\nc\td\x01" .. multibyte,
                            sort_text = "x\ny" .. string.rep("é", 100),
                            sort_rank = 0/0,
                        },
                        inf_col = {
                            text = "inf",
                            sort_rank = math.huge,
                        },
                    },
                    a11y_label = "lbl\t\n\x02" .. string.rep("é", 100),
                },
            },
            ttl_ms = 10,
        }
        "#,
    );

    let declared = HashSet::from(["s", "inf_col"]);
    let ann = parse_directory_annotation(&val, &declared)
        .expect("parse ok")
        .expect("some annotation");

    assert!(!ann.active);
    assert_eq!(ann.ttl_ms, Some(MIN_ANNOTATION_TTL_MS));

    let b0 = &ann.header_badges[0];
    assert!(b0.text.starts_with("line1 line2 "));
    assert!(!b0.text.chars().any(char::is_control));
    assert!(b0.text.len() <= MAX_HEADER_TEXT_BYTES);
    assert_eq!(b0.copy_text, None, "NUL byte copy_text rejected");

    let b1 = &ann.header_badges[1];
    assert!(b1.copy_text.as_ref().expect("copy_text").len() <= MAX_COPY_TEXT_BYTES);

    let item = &ann.items["a.txt"];
    let cell = &item.cells["s"];
    assert!(cell.text.starts_with("a b c d"));
    assert!(!cell.text.chars().any(char::is_control));
    assert!(cell.text.len() <= MAX_CELL_TEXT_BYTES);
    assert!(cell.sort_text.as_ref().expect("sort_text").len() <= MAX_SORT_TEXT_BYTES);
    assert_eq!(cell.sort_rank, None, "NaN sort_rank rejected as None");
    assert_eq!(
        item.cells["inf_col"].sort_rank, None,
        "Inf sort_rank rejected as None"
    );
    assert!(item.a11y_label.as_ref().expect("a11y_label").len() <= MAX_A11Y_LABEL_BYTES);

    // Upper ttl_ms clamp
    let (_lua2, val2) = eval_lua("return { ttl_ms = 9999999 }");
    let ann2 = parse_directory_annotation(&val2, &declared)
        .expect("ok")
        .expect("some");
    assert_eq!(ann2.ttl_ms, Some(MAX_ANNOTATION_TTL_MS));
}

#[test]
fn caps_items_at_max_annotated_items_and_handles_nil() {
    let lua = Lua::new();
    let declared = HashSet::new();
    assert_eq!(
        parse_directory_annotation(&Value::Nil, &declared).expect("nil ok"),
        None
    );

    let script = format!(
        r#"
        local items = {{}}
        for i = 1, {} do
            items["f_" .. tostring(i)] = {{ dimmed = true }}
        end
        return {{ items = items }}
        "#,
        MAX_ANNOTATED_ITEMS + 25
    );
    let val = lua.load(&script).eval::<Value>().expect("eval");
    let ann = parse_directory_annotation(&val, &declared)
        .expect("ok")
        .expect("some");
    assert_eq!(ann.items.len(), MAX_ANNOTATED_ITEMS);
}

#[test]
fn rejects_unknown_tones_styles_and_wrong_root_types() {
    let declared = HashSet::from(["status"]);
    let bad_cases = [
        "return 42",
        r#"return { items = { a = { badge = { tone = "purple" } } } }"#,
        r#"return { items = { a = { badge = { tone = "info", style = "pill" } } } }"#,
        r#"return { items = { a = { cells = { status = { text = 123 } } } } }"#,
        r#"return { header_badges = { { text = "x", tone = "neon" } } }"#,
    ];
    for script in bad_cases {
        let (_lua, val) = eval_lua(script);
        assert!(
            parse_directory_annotation(&val, &declared).is_err(),
            "expected error for script: {script}"
        );
    }
}
