// SPDX-License-Identifier: MIT

use rune::{Cursor, ElementInfo, Runtime};
use serde_json::{Map, Value, json};

use crate::App;

const CURSOR_NAMES: &[(Cursor, &str)] = &[
    (Cursor::Default, "default"),
    (Cursor::Pointer, "pointer"),
    (Cursor::Text, "text"),
    (Cursor::Grab, "grab"),
    (Cursor::Grabbing, "grabbing"),
    (Cursor::NotAllowed, "not-allowed"),
    (Cursor::Move, "move"),
    (Cursor::AllScroll, "all-scroll"),
    (Cursor::ResizeColumn, "col-resize"),
    (Cursor::ResizeRow, "row-resize"),
    (Cursor::ResizeEw, "ew-resize"),
    (Cursor::ResizeNs, "ns-resize"),
    (Cursor::ResizeNwse, "nwse-resize"),
    (Cursor::ResizeNesw, "nesw-resize"),
    (Cursor::ResizeN, "n-resize"),
    (Cursor::ResizeE, "e-resize"),
    (Cursor::ResizeS, "s-resize"),
    (Cursor::ResizeW, "w-resize"),
    (Cursor::Alias, "alias"),
    (Cursor::Copy, "copy"),
    (Cursor::Crosshair, "crosshair"),
    (Cursor::Cell, "cell"),
    (Cursor::ZoomIn, "zoom-in"),
    (Cursor::ZoomOut, "zoom-out"),
    (Cursor::Help, "help"),
    (Cursor::Progress, "progress"),
    (Cursor::Wait, "wait"),
    (Cursor::Hidden, "none"),
];

/// Serializes `rt`'s current frame metadata and drawn [`ElementInfo`] list to compact
/// Rune-compatible JSON, omitting absent and default optional fields.
pub(super) fn from_runtime(rt: &Runtime<App>) -> Value {
    let elements: Vec<Value> = rt.elements().iter().map(element_json).collect();
    let mut out = json!({
        "t": round3(rt.t),
        "viewport": [round2(rt.viewport.0), round2(rt.viewport.1)],
        "scale": rt.env.scale,
        "dark_system": rt.env.system_dark,
        "reduced_motion": rt.reduced_motion,
        "animating": rt.animating,
        "elements": elements,
    });
    if let Some((x, y)) = rt.pointer() {
        out["pointer"] = json!({
            "at": [round2(x), round2(y)],
            "cursor": cursor_name(rt.cursor()),
        });
    }
    out
}

fn element_json(e: &ElementInfo) -> Value {
    let mut map = Map::new();
    map.insert("path".to_owned(), json!(e.path));
    map.insert("role".to_owned(), json!(e.role));
    map.insert("rect".to_owned(), json!(rect2(e.rect)));
    insert_identity(&mut map, e);
    insert_bounds(&mut map, e);
    insert_scroll(&mut map, e);
    insert_visuals(&mut map, e);
    insert_colors(&mut map, e);
    insert_typography(&mut map, e);
    insert_focus_flags(&mut map, e);
    insert_pointer_edit(&mut map, e);
    insert_accessibility(&mut map, e);
    Value::Object(map)
}

fn insert_identity(map: &mut Map<String, Value>, e: &ElementInfo) {
    insert_opt_str(map, "key", e.key.as_deref());
    if let Some(parent) = e.parent {
        map.insert("parent".to_owned(), json!(parent));
    }
    insert_opt_str(map, "label", e.label.as_deref());
    insert_opt_str(map, "text", e.text.as_deref());
}

fn insert_bounds(map: &mut Map<String, Value>, e: &ElementInfo) {
    if rects_differ(e.rect, e.visible) {
        map.insert("visible".to_owned(), json!(rect2(e.visible)));
    }
    if rects_differ(e.rect, e.target) {
        map.insert("target".to_owned(), json!(rect2(e.target)));
    }
    if e.inset.iter().any(|&v| v.abs() > 0.01) {
        map.insert("inset".to_owned(), json!(rect2(e.inset)));
    }
    insert_true(map, "clips", e.clips);
    insert_true(map, "raised", e.raised);
}

fn insert_scroll(map: &mut Map<String, Value>, e: &ElementInfo) {
    if e.scroll_axes[0] || e.scroll_axes[1] {
        map.insert("scrollAxes".to_owned(), json!(e.scroll_axes));
    }
    if e.scrolled[0].abs() > 0.01 || e.scrolled[1].abs() > 0.01 {
        map.insert(
            "scrolled".to_owned(),
            json!([round2(e.scrolled[0]), round2(e.scrolled[1])]),
        );
    }
    if e.stuck.abs() > 0.01 {
        map.insert("stuck".to_owned(), json!(round2(e.stuck)));
    }
}

fn insert_visuals(map: &mut Map<String, Value>, e: &ElementInfo) {
    if (e.opacity - 1.0).abs() > 0.001 {
        map.insert("opacity".to_owned(), json!(round3_f32(e.opacity)));
    }
    if (e.scale - 1.0).abs() > 0.0001 {
        map.insert("scale".to_owned(), json!(round4_f32(e.scale)));
    }
    if e.blur > 0.01 {
        map.insert("blur".to_owned(), json!(round2(e.blur)));
    }
    if e.radius > 0.01 {
        map.insert("radius".to_owned(), json!(round2(e.radius)));
    }
    insert_true(map, "moving", e.moving);
    insert_true(map, "exiting", e.exiting);
    if let Some(phase) = e.loop_phase {
        map.insert("loopPhase".to_owned(), json!(round3(phase)));
    }
}

fn insert_colors(map: &mut Map<String, Value>, e: &ElementInfo) {
    if e.fill.a > 0.0 {
        map.insert("fill".to_owned(), json!(e.fill.hex()));
    }
    if let Some(border) = e.border_color {
        map.insert("borderColor".to_owned(), json!(border.hex()));
    }
    if let Some(color) = e.text_color {
        map.insert("color".to_owned(), json!(color.hex()));
    }
}

fn insert_typography(map: &mut Map<String, Value>, e: &ElementInfo) {
    if let Some(style) = &e.text_style {
        let mut entry = json!({
            "size": round2(style.size),
            "weight": round2(style.weight),
            "lineHeight": round2(style.line_height),
            "tracking": round2(style.tracking),
            "italic": style.italic,
        });
        if let Some(family) = &style.family {
            entry["family"] = json!(family);
        }
        map.insert("textStyle".to_owned(), entry);
    }
    if let Some([w, h]) = e.text_size {
        map.insert("textSize".to_owned(), json!([round2(w), round2(h)]));
    }
    insert_true(map, "wrap", e.wrap);
    insert_true(map, "truncate", e.truncate);
    insert_true(map, "textCut", e.text_cut);
}

fn insert_focus_flags(map: &mut Map<String, Value>, e: &ElementInfo) {
    insert_true(map, "focusable", e.focusable);
    insert_true(map, "focused", e.focused);
    insert_true(map, "focusVisible", e.focus_visible);
    insert_true(map, "inert", e.inert);
    insert_true(map, "itemSelected", e.item_selected);
    insert_true(map, "dragOut", e.drag_out);
}

fn insert_pointer_edit(map: &mut Map<String, Value>, e: &ElementInfo) {
    if e.hover > 0.001 {
        map.insert("hover".to_owned(), json!(round2(e.hover)));
    }
    if e.press > 0.001 {
        map.insert("press".to_owned(), json!(round2(e.press)));
    }
    if let Some(caret) = e.caret {
        map.insert("caret".to_owned(), json!(rect2(caret)));
    }
    if let Some(range) = e.edit_range {
        map.insert("selection".to_owned(), json!(range));
    }
}

fn insert_accessibility(map: &mut Map<String, Value>, e: &ElementInfo) {
    insert_opt_str(map, "help", e.help.as_deref());
    insert_opt_str(map, "description", e.description.as_deref());
    if let Some(expanded) = e.expanded {
        map.insert("expanded".to_owned(), json!(expanded));
    }
    if let Some(level) = e.level {
        map.insert("level".to_owned(), json!(level));
    }
}

fn insert_opt_str(map: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(value) = value {
        map.insert(key.to_owned(), json!(value));
    }
}

fn insert_true(map: &mut Map<String, Value>, key: &str, flag: bool) {
    if flag {
        map.insert(key.to_owned(), Value::Bool(true));
    }
}

fn rects_differ(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).any(|(x, y)| (x - y).abs() > 0.01)
}

fn rect2(rect: [f32; 4]) -> [f64; 4] {
    rect.map(round2)
}

fn round2(v: f32) -> f64 {
    (f64::from(v) * 100.0).round() / 100.0
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn round3_f32(v: f32) -> f64 {
    (f64::from(v) * 1000.0).round() / 1000.0
}

fn round4_f32(v: f32) -> f64 {
    (f64::from(v) * 10_000.0).round() / 10_000.0
}

fn cursor_name(cursor: Cursor) -> &'static str {
    if matches!(cursor, Cursor::Image(_)) {
        return "image";
    }
    CURSOR_NAMES
        .iter()
        .find(|(candidate, _)| *candidate == cursor)
        .map_or("default", |(_, name)| *name)
}
