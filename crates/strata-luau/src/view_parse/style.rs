// SPDX-License-Identifier: MIT

use mlua::{Table, Value};
use strata_plugin_ir::{
    ActionBinding, ActionRef, Align, BadgeTone, ButtonVariant, EdgeInsets, FontWeight, ImageFit,
    Justify, NodeProps, NodeStyle, ScrollAxis, TextAlign,
};

use crate::error::LuauError;

use super::{
    lower_err, lua_value_to_json, opt_bool, opt_f32, opt_i32, opt_string, raw_get_value, req_string,
};

pub(crate) fn parse_node_props(table: &Table, path: &str) -> Result<NodeProps, LuauError> {
    let mut style = parse_style_fields(table, path)?;
    if let Value::Table(nested) = raw_get_value(table, "style", path)? {
        let nested_style = parse_style_fields(&nested, &format!("{path}.style"))?;
        merge_style(&mut style, nested_style);
    }
    let events = parse_action_binding(table, path)?;
    Ok(NodeProps { style, events })
}

pub(crate) fn parse_action_ref_opt(
    table: &Table,
    key: &str,
    path: &str,
) -> Result<Option<ActionRef>, LuauError> {
    let field_path = format!("{path}.{key}");
    match raw_get_value(table, key, path)? {
        Value::Nil => Ok(None),
        Value::String(s) => Ok(Some(ActionRef::new(
            s.to_str()
                .map_err(|e| lower_err(&field_path, e.to_string()))?
                .to_owned(),
        ))),
        Value::Table(t) => parse_action_ref_table(&t, &field_path).map(Some),
        other => Err(lower_err(
            &field_path,
            format!("expected action string or table, got {}", other.type_name()),
        )),
    }
}

pub(crate) fn parse_action_ref_table(table: &Table, path: &str) -> Result<ActionRef, LuauError> {
    let handler = req_string(table, "handler", path)?;
    let payload_val = raw_get_value(table, "payload", path)?;
    let payload = if matches!(payload_val, Value::Nil) {
        None
    } else {
        Some(lua_value_to_json(
            payload_val,
            &format!("{path}.payload"),
            0,
        )?)
    };
    Ok(ActionRef { handler, payload })
}

fn parse_action_binding(table: &Table, path: &str) -> Result<ActionBinding, LuauError> {
    Ok(ActionBinding {
        key: opt_string(table, "key", path)?,
        tooltip: opt_string(table, "tooltip", path)?,
        on_press: parse_action_ref_opt(table, "on_press", path)?,
        on_secondary_press: parse_action_ref_opt(table, "on_secondary_press", path)?,
        on_double_press: parse_action_ref_opt(table, "on_double_press", path)?,
        on_wheel: parse_action_ref_opt(table, "on_wheel", path)?,
        on_hover_change: parse_action_ref_opt(table, "on_hover_change", path)?,
        on_drag: parse_action_ref_opt(table, "on_drag", path)?,
        on_key: parse_action_ref_opt(table, "on_key", path)?,
    })
}

fn parse_style_fields(table: &Table, path: &str) -> Result<NodeStyle, LuauError> {
    let mut style = NodeStyle {
        width: opt_f32(table, "width", path)?,
        height: opt_f32(table, "height", path)?,
        min_width: opt_f32(table, "min_width", path)?,
        max_width: opt_f32(table, "max_width", path)?,
        min_height: opt_f32(table, "min_height", path)?,
        max_height: opt_f32(table, "max_height", path)?,
        flex: opt_f32(table, "flex", path)?,
        padding: parse_insets_opt(table, "padding", path)?,
        margin: parse_insets_opt(table, "margin", path)?,
        gap: opt_f32(table, "gap", path)?,
        align: parse_align_opt(table, "align", path)?,
        justify: parse_justify_opt(table, "justify", path)?,
        clip: opt_bool(table, "clip", path)?,
        ..NodeStyle::default()
    };
    parse_visual_style_fields(table, path, &mut style)?;
    parse_text_and_transform_fields(table, path, &mut style)?;
    Ok(style)
}

fn parse_visual_style_fields(
    table: &Table,
    path: &str,
    style: &mut NodeStyle,
) -> Result<(), LuauError> {
    style.opacity = opt_f32(table, "opacity", path)?;
    style.bg = opt_string(table, "bg", path)?;
    style.border_color = opt_string(table, "border_color", path)?;
    style.border_width = opt_f32(table, "border_width", path)?;
    style.radius = opt_f32(table, "radius", path)?;
    style.hover_bg = opt_string(table, "hover_bg", path)?;
    style.hover_border = opt_string(table, "hover_border", path)?;
    Ok(())
}

fn parse_text_and_transform_fields(
    table: &Table,
    path: &str,
    style: &mut NodeStyle,
) -> Result<(), LuauError> {
    style.color = opt_string(table, "color", path)?;
    style.font_family = opt_string(table, "font_family", path)?;
    style.font_size = opt_f32(table, "font_size", path)?;
    style.font_weight = parse_font_weight_opt(table, "font_weight", path)?;
    style.italic = opt_bool(table, "italic", path)?;
    style.monospace = opt_bool(table, "monospace", path)?;
    style.wrap = opt_bool(table, "wrap", path)?;
    style.ellipsize = opt_bool(table, "ellipsize", path)?;
    style.z_index = opt_i32(table, "z_index", path)?;
    style.x = opt_f32(table, "x", path)?;
    style.y = opt_f32(table, "y", path)?;
    style.translate_x = opt_f32(table, "translate_x", path)?;
    style.translate_y = opt_f32(table, "translate_y", path)?;
    style.scale = opt_f32(table, "scale", path)?;
    style.rotate_deg = opt_f32(table, "rotate_deg", path)?;
    style.press_scale = opt_f32(table, "press_scale", path)?;
    Ok(())
}

fn merge_style(base: &mut NodeStyle, overlay: NodeStyle) {
    macro_rules! take_some {
        ($($field:ident),+ $(,)?) => {
            $(if overlay.$field.is_some() { base.$field = overlay.$field; })+
        };
    }
    take_some!(
        width,
        height,
        min_width,
        max_width,
        min_height,
        max_height,
        flex,
        padding,
        margin,
        gap,
        align,
        justify,
        clip,
        opacity,
        bg,
        border_color,
        border_width,
        radius,
        hover_bg,
        hover_border,
        color,
        font_family,
        font_size,
        font_weight,
        italic,
        monospace,
        wrap,
        ellipsize,
        z_index,
        x,
        y,
        translate_x,
        translate_y,
        scale,
        rotate_deg,
        press_scale,
    );
}

fn parse_insets_opt(table: &Table, key: &str, path: &str) -> Result<Option<EdgeInsets>, LuauError> {
    let field_path = format!("{path}.{key}");
    match raw_get_value(table, key, path)? {
        Value::Nil => Ok(None),
        Value::Integer(i) => Ok(Some(EdgeInsets::all(i as f32))),
        Value::Number(n) if n.is_finite() => Ok(Some(EdgeInsets::all(n as f32))),
        Value::Table(t) => {
            let v = opt_f32(&t, "v", &field_path)?
                .or(opt_f32(&t, "vertical", &field_path)?)
                .unwrap_or(0.0);
            let h = opt_f32(&t, "h", &field_path)?
                .or(opt_f32(&t, "horizontal", &field_path)?)
                .unwrap_or(0.0);
            Ok(Some(EdgeInsets {
                top: opt_f32(&t, "top", &field_path)?.unwrap_or(v),
                right: opt_f32(&t, "right", &field_path)?.unwrap_or(h),
                bottom: opt_f32(&t, "bottom", &field_path)?.unwrap_or(v),
                left: opt_f32(&t, "left", &field_path)?.unwrap_or(h),
            }))
        }
        other => Err(lower_err(
            &field_path,
            format!("expected number or insets table, got {}", other.type_name()),
        )),
    }
}

fn parse_align_opt(table: &Table, key: &str, path: &str) -> Result<Option<Align>, LuauError> {
    let Some(s) = opt_string(table, key, path)? else {
        return Ok(None);
    };
    match s.as_str() {
        "start" => Ok(Some(Align::Start)),
        "center" => Ok(Some(Align::Center)),
        "end" => Ok(Some(Align::End)),
        "stretch" => Ok(Some(Align::Stretch)),
        // Ignore TextAlign values if `align` is set directly on `ui.text`
        "left" | "right" => Ok(None),
        _ => Err(lower_err(
            &format!("{path}.{key}"),
            format!("unknown align '{s}'"),
        )),
    }
}

fn parse_justify_opt(table: &Table, key: &str, path: &str) -> Result<Option<Justify>, LuauError> {
    let Some(s) = opt_string(table, key, path)? else {
        return Ok(None);
    };
    match s.as_str() {
        "start" => Ok(Some(Justify::Start)),
        "center" => Ok(Some(Justify::Center)),
        "end" => Ok(Some(Justify::End)),
        "space-between" | "space_between" => Ok(Some(Justify::SpaceBetween)),
        "space-around" | "space_around" => Ok(Some(Justify::SpaceAround)),
        "space-evenly" | "space_evenly" => Ok(Some(Justify::SpaceEvenly)),
        _ => Err(lower_err(
            &format!("{path}.{key}"),
            format!("unknown justify '{s}'"),
        )),
    }
}

fn parse_font_weight_opt(
    table: &Table,
    key: &str,
    path: &str,
) -> Result<Option<FontWeight>, LuauError> {
    let Some(s) = opt_string(table, key, path)? else {
        return Ok(None);
    };
    match s.as_str() {
        "thin" => Ok(Some(FontWeight::Thin)),
        "light" => Ok(Some(FontWeight::Light)),
        "normal" | "regular" => Ok(Some(FontWeight::Normal)),
        "medium" => Ok(Some(FontWeight::Medium)),
        "semibold" | "semi-bold" | "semi_bold" => Ok(Some(FontWeight::SemiBold)),
        "bold" => Ok(Some(FontWeight::Bold)),
        "extrabold" | "extra-bold" | "extra_bold" => Ok(Some(FontWeight::ExtraBold)),
        _ => Err(lower_err(
            &format!("{path}.{key}"),
            format!("unknown font_weight '{s}'"),
        )),
    }
}

pub(crate) fn parse_scroll_axis(table: &Table, path: &str) -> Result<ScrollAxis, LuauError> {
    match opt_string(table, "axis", path)?.as_deref() {
        None | Some("vertical") => Ok(ScrollAxis::Vertical),
        Some("horizontal") => Ok(ScrollAxis::Horizontal),
        Some("both") => Ok(ScrollAxis::Both),
        Some(other) => Err(lower_err(
            &format!("{path}.axis"),
            format!("unknown scroll axis '{other}'"),
        )),
    }
}

pub(crate) fn parse_text_align(table: &Table, path: &str) -> Result<TextAlign, LuauError> {
    match opt_string(table, "align", path)?.as_deref() {
        None | Some("left") | Some("start") => Ok(TextAlign::Left),
        Some("center") => Ok(TextAlign::Center),
        Some("right") | Some("end") => Ok(TextAlign::Right),
        Some(other) => Err(lower_err(
            &format!("{path}.align"),
            format!("unknown text align '{other}'"),
        )),
    }
}

pub(crate) fn parse_image_fit(table: &Table, path: &str) -> Result<ImageFit, LuauError> {
    match opt_string(table, "fit", path)?.as_deref() {
        None | Some("contain") => Ok(ImageFit::Contain),
        Some("scale-down") | Some("scale_down") => Ok(ImageFit::ScaleDown),
        Some("cover") => Ok(ImageFit::Cover),
        Some("fill") => Ok(ImageFit::Fill),
        Some("none") => Ok(ImageFit::None),
        Some(other) => Err(lower_err(
            &format!("{path}.fit"),
            format!("unknown image fit '{other}'"),
        )),
    }
}

pub(crate) fn parse_button_variant(table: &Table, path: &str) -> Result<ButtonVariant, LuauError> {
    match opt_string(table, "variant", path)?.as_deref() {
        None | Some("default") => Ok(ButtonVariant::Default),
        Some("primary") => Ok(ButtonVariant::Primary),
        Some("ghost") => Ok(ButtonVariant::Ghost),
        Some("danger") => Ok(ButtonVariant::Danger),
        Some("pill") => Ok(ButtonVariant::Pill),
        Some(other) => Err(lower_err(
            &format!("{path}.variant"),
            format!("unknown button variant '{other}'"),
        )),
    }
}

pub(crate) fn parse_badge_tone(table: &Table, path: &str) -> Result<BadgeTone, LuauError> {
    match opt_string(table, "tone", path)?.as_deref() {
        None | Some("default") => Ok(BadgeTone::Default),
        Some("muted") => Ok(BadgeTone::Muted),
        Some("accent") => Ok(BadgeTone::Accent),
        Some("success") => Ok(BadgeTone::Success),
        Some("warning") => Ok(BadgeTone::Warning),
        Some("danger") => Ok(BadgeTone::Danger),
        Some(other) => Err(lower_err(
            &format!("{path}.tone"),
            format!("unknown badge tone '{other}'"),
        )),
    }
}
