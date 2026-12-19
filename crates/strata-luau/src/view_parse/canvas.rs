// SPDX-License-Identifier: MIT

use mlua::{Table, Value};
use strata_plugin_ir::{CanvasOp, CanvasPoint};

use crate::error::LuauError;

use super::budget;
use super::style::parse_text_align;
use super::{
    lower_err, opt_bool, opt_f32, opt_string, opt_u32, raw_get_value, req_string, value_to_bytes,
};

pub(crate) fn parse_canvas_ops(table: &Table, path: &str) -> Result<Vec<CanvasOp>, LuauError> {
    let ops_path = format!("{path}.ops");
    match raw_get_value(table, "ops", path)? {
        Value::Nil => Ok(Vec::new()),
        Value::Table(arr) => {
            let mut ops = Vec::new();
            for i in 1..=arr.raw_len() {
                budget::read(&ops_path)?;
                let op_path = format!("{ops_path}[{i}]");
                match arr
                    .raw_get::<Value>(i)
                    .map_err(|e| lower_err(&op_path, e.to_string()))?
                {
                    Value::Table(t) => ops.push(parse_single_op(&t, &op_path)?),
                    other => {
                        return Err(lower_err(
                            &op_path,
                            format!("expected canvas op table, got {}", other.type_name()),
                        ));
                    }
                }
            }
            Ok(ops)
        }
        other => Err(lower_err(
            &ops_path,
            format!("expected ops array, got {}", other.type_name()),
        )),
    }
}

fn parse_single_op(table: &Table, path: &str) -> Result<CanvasOp, LuauError> {
    let op = req_string(table, "op", path)?;
    match op.as_str() {
        "rect" => parse_rect_op(table, path),
        "circle" => parse_circle_op(table, path),
        "arc" => parse_arc_op(table, path),
        "line" => parse_line_op(table, path),
        "polyline" => parse_polyline_op(table, path),
        "polygon" => parse_polygon_op(table, path),
        "text" => parse_text_op(table, path),
        "pixels" => parse_pixels_op(table, path),
        _ => Err(lower_err(path, format!("unknown canvas op '{op}'"))),
    }
}

fn parse_rect_op(table: &Table, path: &str) -> Result<CanvasOp, LuauError> {
    Ok(CanvasOp::Rect {
        x: opt_f32(table, "x", path)?.unwrap_or(0.0),
        y: opt_f32(table, "y", path)?.unwrap_or(0.0),
        width: req_f32(table, "width", path)?,
        height: req_f32(table, "height", path)?,
        fill: opt_string(table, "fill", path)?,
        stroke: opt_string(table, "stroke", path)?,
        stroke_width: opt_f32(table, "stroke_width", path)?,
        radius: opt_f32(table, "radius", path)?,
    })
}

fn parse_circle_op(table: &Table, path: &str) -> Result<CanvasOp, LuauError> {
    Ok(CanvasOp::Circle {
        cx: opt_f32(table, "cx", path)?
            .or(opt_f32(table, "x", path)?)
            .unwrap_or(0.0),
        cy: opt_f32(table, "cy", path)?
            .or(opt_f32(table, "y", path)?)
            .unwrap_or(0.0),
        radius: req_f32(table, "radius", path)?,
        fill: opt_string(table, "fill", path)?,
        stroke: opt_string(table, "stroke", path)?,
        stroke_width: opt_f32(table, "stroke_width", path)?,
    })
}

fn parse_arc_op(table: &Table, path: &str) -> Result<CanvasOp, LuauError> {
    Ok(CanvasOp::Arc {
        cx: opt_f32(table, "cx", path)?
            .or(opt_f32(table, "x", path)?)
            .unwrap_or(0.0),
        cy: opt_f32(table, "cy", path)?
            .or(opt_f32(table, "y", path)?)
            .unwrap_or(0.0),
        radius: req_f32(table, "radius", path)?,
        start_angle: req_f32(table, "start_angle", path)?,
        end_angle: req_f32(table, "end_angle", path)?,
        fill: opt_string(table, "fill", path)?,
        stroke: opt_string(table, "stroke", path)?,
        stroke_width: opt_f32(table, "stroke_width", path)?,
    })
}

fn parse_line_op(table: &Table, path: &str) -> Result<CanvasOp, LuauError> {
    Ok(CanvasOp::Line {
        x1: req_f32(table, "x1", path)?,
        y1: req_f32(table, "y1", path)?,
        x2: req_f32(table, "x2", path)?,
        y2: req_f32(table, "y2", path)?,
        stroke: req_string(table, "stroke", path)?,
        stroke_width: opt_f32(table, "stroke_width", path)?,
    })
}

fn parse_polyline_op(table: &Table, path: &str) -> Result<CanvasOp, LuauError> {
    Ok(CanvasOp::Polyline {
        points: parse_points(table, path)?,
        stroke: req_string(table, "stroke", path)?,
        stroke_width: opt_f32(table, "stroke_width", path)?,
        closed: opt_bool(table, "closed", path)?.unwrap_or(false),
    })
}

fn parse_polygon_op(table: &Table, path: &str) -> Result<CanvasOp, LuauError> {
    Ok(CanvasOp::Polygon {
        points: parse_points(table, path)?,
        fill: opt_string(table, "fill", path)?,
        stroke: opt_string(table, "stroke", path)?,
        stroke_width: opt_f32(table, "stroke_width", path)?,
    })
}

fn parse_text_op(table: &Table, path: &str) -> Result<CanvasOp, LuauError> {
    Ok(CanvasOp::Text {
        x: opt_f32(table, "x", path)?.unwrap_or(0.0),
        y: opt_f32(table, "y", path)?.unwrap_or(0.0),
        text: req_string(table, "text", path)?,
        color: opt_string(table, "color", path)?,
        font_size: opt_f32(table, "font_size", path)?,
        font_family: opt_string(table, "font_family", path)?,
        align: parse_text_align(table, path)?,
    })
}

fn parse_pixels_op(table: &Table, path: &str) -> Result<CanvasOp, LuauError> {
    let width = opt_u32(table, "width", path)?
        .ok_or_else(|| lower_err(&format!("{path}.width"), "missing required u32 width"))?;
    let height = opt_u32(table, "height", path)?
        .ok_or_else(|| lower_err(&format!("{path}.height"), "missing required u32 height"))?;
    if width == 0 || height == 0 {
        return Err(lower_err(
            path,
            format!("pixel dimensions must be positive, got {width}x{height}"),
        ));
    }
    let raw_val = match raw_get_value(table, "rgba", path)? {
        Value::Nil => raw_get_value(table, "bytes", path)?,
        val => val,
    };
    let rgba = value_to_bytes(raw_val, &format!("{path}.rgba"))?;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| lower_err(path, "pixel dimensions overflow"))?;
    if rgba.len() != expected {
        return Err(lower_err(
            &format!("{path}.rgba"),
            format!(
                "expected {expected} RGBA bytes for {width}x{height}, got {}",
                rgba.len()
            ),
        ));
    }
    Ok(CanvasOp::Pixels {
        x: opt_f32(table, "x", path)?.unwrap_or(0.0),
        y: opt_f32(table, "y", path)?.unwrap_or(0.0),
        width,
        height,
        draw_width: opt_f32(table, "draw_width", path)?,
        draw_height: opt_f32(table, "draw_height", path)?,
        rgba,
    })
}

fn parse_points(table: &Table, path: &str) -> Result<Vec<CanvasPoint>, LuauError> {
    let pts_path = format!("{path}.points");
    let Value::Table(arr) = raw_get_value(table, "points", path)? else {
        return Err(lower_err(&pts_path, "missing required points array"));
    };
    let mut points = Vec::new();
    for i in 1..=arr.raw_len() {
        budget::read(&pts_path)?;
        let pt_path = format!("{pts_path}[{i}]");
        let Value::Table(pt) = arr
            .raw_get::<Value>(i)
            .map_err(|e| lower_err(&pt_path, e.to_string()))?
        else {
            return Err(lower_err(
                &pt_path,
                "point must be a table {x, y} or {x, y}",
            ));
        };
        let x = opt_f32(&pt, "x", &pt_path)?
            .or_else(|| seq_f32(&pt, 1))
            .ok_or_else(|| lower_err(&pt_path, "missing point x coordinate"))?;
        let y = opt_f32(&pt, "y", &pt_path)?
            .or_else(|| seq_f32(&pt, 2))
            .ok_or_else(|| lower_err(&pt_path, "missing point y coordinate"))?;
        points.push(CanvasPoint { x, y });
    }
    Ok(points)
}

fn seq_f32(table: &Table, index: usize) -> Option<f32> {
    match table.raw_get::<Value>(index).ok()? {
        Value::Integer(i) => Some(i as f32),
        Value::Number(n) if n.is_finite() => Some(n as f32),
        _ => None,
    }
}

fn req_f32(table: &Table, key: &str, path: &str) -> Result<f32, LuauError> {
    opt_f32(table, key, path)?
        .ok_or_else(|| lower_err(&format!("{path}.{key}"), "missing required numeric field"))
}
