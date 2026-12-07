// SPDX-License-Identifier: MIT

use mlua::{Table, Value};
use strata_plugin_ir::{ChoiceOption, IconSource, ImageSource, NodeProps, SliderTick, ViewNode};

use crate::error::LuauError;

use super::canvas::parse_canvas_ops;
use super::style::{
    parse_action_ref_opt, parse_badge_tone, parse_button_variant, parse_image_fit,
    parse_node_props, parse_scroll_axis, parse_text_align,
};
use super::{
    lower_err, opt_bool, opt_f32, opt_f64, opt_string, opt_u32, raw_get_value, req_string,
    value_to_bytes,
};

const MAX_NODE_DEPTH: usize = 64;

pub(crate) fn parse_node_at(table: &Table, path: &str) -> Result<ViewNode, LuauError> {
    parse_node_depth(table, path, 0)
}

fn parse_node_depth(table: &Table, path: &str, depth: usize) -> Result<ViewNode, LuauError> {
    if depth > MAX_NODE_DEPTH {
        return Err(lower_err(
            path,
            "ViewNode tree exceeds maximum nesting depth",
        ));
    }
    let kind = req_string(table, "node", path)?;
    let props = parse_node_props(table, path)?;
    match kind.as_str() {
        "row" | "col" | "stack" | "box" | "scroll" | "grid" | "spacer" => {
            parse_layout_node(&kind, table, props, path, depth)
        }
        "text" | "icon" | "image" | "image_viewport" | "code_block" | "canvas" | "info_row"
        | "badge" | "section_header" | "separator" | "progress" => {
            parse_display_node(&kind, table, props, path)
        }
        "button" | "toggle" | "slider" | "dropdown" | "segmented" | "text_field"
        | "number_field" | "menu_row" => parse_control_node(&kind, table, props, path),
        _ => Err(lower_err(path, format!("unknown ViewNode kind '{kind}'"))),
    }
}

fn parse_layout_node(
    kind: &str,
    table: &Table,
    props: NodeProps,
    path: &str,
    depth: usize,
) -> Result<ViewNode, LuauError> {
    match kind {
        "row" => Ok(ViewNode::Row {
            props,
            children: parse_children(table, path, depth)?,
        }),
        "col" => Ok(ViewNode::Col {
            props,
            children: parse_children(table, path, depth)?,
        }),
        "stack" => Ok(ViewNode::Stack {
            props,
            children: parse_children(table, path, depth)?,
        }),
        "box" => Ok(ViewNode::Box {
            props,
            children: parse_children(table, path, depth)?,
        }),
        "scroll" => Ok(ViewNode::Scroll {
            props,
            axis: parse_scroll_axis(table, path)?,
            children: parse_children(table, path, depth)?,
        }),
        "grid" => Ok(ViewNode::Grid {
            props,
            columns: opt_u32(table, "columns", path)?.unwrap_or(2).max(1),
            row_gap: opt_f32(table, "row_gap", path)?,
            col_gap: opt_f32(table, "col_gap", path)?,
            children: parse_children(table, path, depth)?,
        }),
        "spacer" => Ok(ViewNode::Spacer {
            props,
            flex: opt_f32(table, "flex", path)?.unwrap_or(1.0),
        }),
        _ => Err(lower_err(path, format!("unknown layout node '{kind}'"))),
    }
}

fn parse_display_node(
    kind: &str,
    table: &Table,
    props: NodeProps,
    path: &str,
) -> Result<ViewNode, LuauError> {
    match kind {
        "text" => Ok(ViewNode::Text {
            props,
            text: req_string(table, "text", path)?,
            align: parse_text_align(table, path)?,
            selectable: opt_bool(table, "selectable", path)?.unwrap_or(false),
        }),
        "icon" => Ok(ViewNode::Icon {
            props,
            source: parse_icon_source(table, path)?,
            size: opt_f32(table, "size", path)?,
            color: opt_string(table, "color", path)?,
        }),
        "image" => Ok(ViewNode::Image {
            props,
            source: parse_image_source(table, path)?,
            fit: parse_image_fit(table, path)?,
            width: opt_f32(table, "width", path)?,
            height: opt_f32(table, "height", path)?,
            alt: opt_string(table, "alt", path)?,
        }),
        "image_viewport" => Ok(ViewNode::ImageViewport {
            props,
            source: parse_image_source(table, path)?,
            fit: parse_image_fit(table, path)?,
            caption: opt_string(table, "caption", path)?,
            checkerboard: opt_bool(table, "checkerboard", path)?.unwrap_or(false),
        }),
        "code_block" => Ok(ViewNode::CodeBlock {
            props,
            code: req_string(table, "code", path)?,
            language: opt_string(table, "language", path)?,
            line_numbers: opt_bool(table, "line_numbers", path)?.unwrap_or(false),
            wrap: opt_bool(table, "wrap", path)?.unwrap_or(false),
        }),
        "canvas" => Ok(ViewNode::Canvas {
            props,
            width: opt_f32(table, "width", path)?.unwrap_or(200.0),
            height: opt_f32(table, "height", path)?.unwrap_or(100.0),
            ops: parse_canvas_ops(table, path)?,
        }),
        "info_row" => Ok(ViewNode::InfoRow {
            props,
            label: req_string(table, "label", path)?,
            value: req_string(table, "value", path)?,
            monospace: opt_bool(table, "monospace", path)?.unwrap_or(false),
            copyable: opt_bool(table, "copyable", path)?.unwrap_or(false),
        }),
        "badge" => Ok(ViewNode::Badge {
            props,
            label: req_string(table, "label", path)?,
            tone: parse_badge_tone(table, path)?,
            icon: opt_string(table, "icon", path)?,
        }),
        "section_header" => Ok(ViewNode::SectionHeader {
            props,
            title: req_string(table, "title", path)?,
            subtitle: opt_string(table, "subtitle", path)?,
        }),
        "separator" => Ok(ViewNode::Separator {
            props,
            vertical: opt_bool(table, "vertical", path)?.unwrap_or(false),
        }),
        "progress" => Ok(ViewNode::Progress {
            props,
            value: opt_f32(table, "value", path)?.unwrap_or(0.0),
            indeterminate: opt_bool(table, "indeterminate", path)?.unwrap_or(false),
            label: opt_string(table, "label", path)?,
        }),
        _ => Err(lower_err(path, format!("unknown display node '{kind}'"))),
    }
}

fn parse_control_node(
    kind: &str,
    table: &Table,
    props: NodeProps,
    path: &str,
) -> Result<ViewNode, LuauError> {
    match kind {
        "button" => Ok(ViewNode::Button {
            props,
            label: opt_string(table, "label", path)?,
            icon: opt_string(table, "icon", path)?,
            variant: parse_button_variant(table, path)?,
            disabled: opt_bool(table, "disabled", path)?.unwrap_or(false),
            active: opt_bool(table, "active", path)?.unwrap_or(false),
        }),
        "toggle" => Ok(ViewNode::Toggle {
            props,
            checked: opt_bool(table, "checked", path)?.unwrap_or(false),
            label: opt_string(table, "label", path)?,
            disabled: opt_bool(table, "disabled", path)?.unwrap_or(false),
            on_change: parse_action_ref_opt(table, "on_change", path)?,
        }),
        "slider" => parse_slider_node(table, props, path),
        "dropdown" => Ok(ViewNode::Dropdown {
            props,
            value: opt_string(table, "value", path)?.unwrap_or_default(),
            options: parse_choice_options(table, path)?,
            placeholder: opt_string(table, "placeholder", path)?,
            disabled: opt_bool(table, "disabled", path)?.unwrap_or(false),
            on_change: parse_action_ref_opt(table, "on_change", path)?,
        }),
        "segmented" => Ok(ViewNode::Segmented {
            props,
            value: opt_string(table, "value", path)?.unwrap_or_default(),
            options: parse_choice_options(table, path)?,
            disabled: opt_bool(table, "disabled", path)?.unwrap_or(false),
            on_change: parse_action_ref_opt(table, "on_change", path)?,
        }),
        "text_field" => Ok(ViewNode::TextField {
            props,
            value: opt_string(table, "value", path)?.unwrap_or_default(),
            placeholder: opt_string(table, "placeholder", path)?,
            multiline: opt_bool(table, "multiline", path)?.unwrap_or(false),
            secret: opt_bool(table, "secret", path)?.unwrap_or(false),
            disabled: opt_bool(table, "disabled", path)?.unwrap_or(false),
            on_change: parse_action_ref_opt(table, "on_change", path)?,
            on_submit: parse_action_ref_opt(table, "on_submit", path)?,
        }),
        "number_field" => Ok(ViewNode::NumberField {
            props,
            value: opt_f64(table, "value", path)?.unwrap_or(0.0),
            min: opt_f64(table, "min", path)?,
            max: opt_f64(table, "max", path)?,
            step: opt_f64(table, "step", path)?,
            unit: opt_string(table, "unit", path)?,
            disabled: opt_bool(table, "disabled", path)?.unwrap_or(false),
            on_change: parse_action_ref_opt(table, "on_change", path)?,
        }),
        "menu_row" => Ok(ViewNode::MenuRow {
            props,
            label: req_string(table, "label", path)?,
            description: opt_string(table, "description", path)?,
            icon: opt_string(table, "icon", path)?,
            shortcut: opt_string(table, "shortcut", path)?,
            active: opt_bool(table, "active", path)?.unwrap_or(false),
            disabled: opt_bool(table, "disabled", path)?.unwrap_or(false),
        }),
        _ => Err(lower_err(path, format!("unknown control node '{kind}'"))),
    }
}

fn parse_slider_node(table: &Table, props: NodeProps, path: &str) -> Result<ViewNode, LuauError> {
    let min = opt_f64(table, "min", path)?.unwrap_or(0.0);
    let max = opt_f64(table, "max", path)?.unwrap_or(100.0);
    if min > max {
        return Err(lower_err(
            path,
            format!("slider min ({min}) must be <= max ({max})"),
        ));
    }
    Ok(ViewNode::Slider {
        props,
        value: opt_f64(table, "value", path)?.unwrap_or(min),
        min,
        max,
        step: opt_f64(table, "step", path)?,
        unit: opt_string(table, "unit", path)?,
        ticks: parse_slider_ticks(table, path)?,
        disabled: opt_bool(table, "disabled", path)?.unwrap_or(false),
        on_change: parse_action_ref_opt(table, "on_change", path)?,
    })
}

fn parse_children(table: &Table, path: &str, depth: usize) -> Result<Vec<ViewNode>, LuauError> {
    let children_path = format!("{path}.children");
    match raw_get_value(table, "children", path)? {
        Value::Nil => Ok(Vec::new()),
        Value::Table(arr) => {
            let mut out = Vec::with_capacity(arr.raw_len());
            for i in 1..=arr.raw_len() {
                let child_path = format!("{children_path}[{i}]");
                match arr
                    .raw_get::<Value>(i)
                    .map_err(|e| lower_err(&child_path, e.to_string()))?
                {
                    Value::Nil => {}
                    Value::Table(child) => {
                        out.push(parse_node_depth(&child, &child_path, depth + 1)?)
                    }
                    other => {
                        return Err(lower_err(
                            &child_path,
                            format!("expected child ViewNode table, got {}", other.type_name()),
                        ));
                    }
                }
            }
            Ok(out)
        }
        other => Err(lower_err(
            &children_path,
            format!("expected children array, got {}", other.type_name()),
        )),
    }
}

fn parse_icon_source(table: &Table, path: &str) -> Result<IconSource, LuauError> {
    if let Some(name) = opt_string(table, "name", path)? {
        return Ok(IconSource::Named(name));
    }
    if let Some(glyph) = opt_string(table, "glyph", path)? {
        return Ok(IconSource::Glyph(glyph));
    }
    if let Some(svg) = opt_string(table, "svg", path)? {
        return Ok(IconSource::Svg(svg));
    }
    Err(lower_err(
        path,
        "icon requires one of 'name', 'glyph', or 'svg'",
    ))
}

pub(crate) fn parse_image_source(table: &Table, path: &str) -> Result<ImageSource, LuauError> {
    if let Some(img) = parse_image_source_flat(table, path)? {
        return Ok(img);
    }
    if let Value::Table(src) = raw_get_value(table, "source", path)?
        && let Some(img) = parse_image_source_flat(&src, &format!("{path}.source"))?
    {
        return Ok(img);
    }
    Err(lower_err(
        path,
        "image requires one of 'path', 'png_bytes', or 'rgba'",
    ))
}

fn parse_image_source_flat(table: &Table, path: &str) -> Result<Option<ImageSource>, LuauError> {
    if let Some(src_path) = opt_string(table, "path", path)? {
        return Ok(Some(ImageSource::Path(src_path)));
    }
    let png_val = raw_get_value(table, "png_bytes", path)?;
    if !matches!(png_val, Value::Nil) {
        let bytes = value_to_bytes(png_val, &format!("{path}.png_bytes"))?;
        return Ok(Some(ImageSource::PngBytes(bytes)));
    }
    if let Value::Table(rgba) = raw_get_value(table, "rgba", path)? {
        return parse_rgba_table(&rgba, &format!("{path}.rgba")).map(Some);
    }
    Ok(None)
}

fn parse_rgba_table(table: &Table, path: &str) -> Result<ImageSource, LuauError> {
    let width = opt_u32(table, "width", path)?
        .ok_or_else(|| lower_err(&format!("{path}.width"), "missing required u32 width"))?;
    let height = opt_u32(table, "height", path)?
        .ok_or_else(|| lower_err(&format!("{path}.height"), "missing required u32 height"))?;
    if width == 0 || height == 0 {
        return Err(lower_err(
            path,
            format!("RGBA image dimensions must be positive, got {width}x{height}"),
        ));
    }
    let bytes_val = raw_get_value(table, "bytes", path)?;
    let bytes = value_to_bytes(bytes_val, &format!("{path}.bytes"))?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| lower_err(path, "RGBA dimensions overflow"))?;
    if bytes.len() != expected {
        return Err(lower_err(
            &format!("{path}.bytes"),
            format!(
                "expected {expected} RGBA bytes for {width}x{height}, got {}",
                bytes.len()
            ),
        ));
    }
    Ok(ImageSource::Rgba {
        width,
        height,
        bytes,
    })
}

fn parse_choice_options(table: &Table, path: &str) -> Result<Vec<ChoiceOption>, LuauError> {
    let opts_path = format!("{path}.options");
    match raw_get_value(table, "options", path)? {
        Value::Nil => Ok(Vec::new()),
        Value::Table(arr) => {
            let mut out = Vec::with_capacity(arr.raw_len());
            for i in 1..=arr.raw_len() {
                let item_path = format!("{opts_path}[{i}]");
                let Value::Table(item) = arr
                    .raw_get::<Value>(i)
                    .map_err(|e| lower_err(&item_path, e.to_string()))?
                else {
                    return Err(lower_err(&item_path, "choice option must be a table"));
                };
                out.push(ChoiceOption {
                    value: req_string(&item, "value", &item_path)?,
                    label: req_string(&item, "label", &item_path)?,
                    icon: opt_string(&item, "icon", &item_path)?,
                    disabled: opt_bool(&item, "disabled", &item_path)?.unwrap_or(false),
                });
            }
            Ok(out)
        }
        other => Err(lower_err(
            &opts_path,
            format!("expected options array, got {}", other.type_name()),
        )),
    }
}

fn parse_slider_ticks(table: &Table, path: &str) -> Result<Vec<SliderTick>, LuauError> {
    let ticks_path = format!("{path}.ticks");
    match raw_get_value(table, "ticks", path)? {
        Value::Nil => Ok(Vec::new()),
        Value::Table(arr) => {
            let mut out = Vec::with_capacity(arr.raw_len());
            for i in 1..=arr.raw_len() {
                let item_path = format!("{ticks_path}[{i}]");
                match arr
                    .raw_get::<Value>(i)
                    .map_err(|e| lower_err(&item_path, e.to_string()))?
                {
                    Value::Integer(n) => out.push(SliderTick {
                        value: n as f64,
                        label: None,
                    }),
                    Value::Number(n) if n.is_finite() => out.push(SliderTick {
                        value: n,
                        label: None,
                    }),
                    Value::Table(item) => {
                        let value = opt_f64(&item, "value", &item_path)?.ok_or_else(|| {
                            lower_err(&format!("{item_path}.value"), "missing numeric tick value")
                        })?;
                        out.push(SliderTick {
                            value,
                            label: opt_string(&item, "label", &item_path)?,
                        });
                    }
                    other => {
                        return Err(lower_err(
                            &item_path,
                            format!("expected tick number or table, got {}", other.type_name()),
                        ));
                    }
                }
            }
            Ok(out)
        }
        other => Err(lower_err(
            &ticks_path,
            format!("expected ticks array, got {}", other.type_name()),
        )),
    }
}
