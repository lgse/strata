// SPDX-License-Identifier: MIT

use std::f32::consts::PI;

use rune::{
    Align as RuneAlign, El, LineCap, Pixels, Shape, SurfaceFit, TextStyle, canvas, el, text,
};
use strata_kit::look::Look;
use strata_plugin_ir::{CanvasOp, NodeProps, TextAlign};

use super::state::{MAX_CANVAS_PIXELS_BYTES, MAX_CANVAS_PIXELS_DIM, validate_rgba_buffer};
use super::style::{resolve_color, resolve_font_family};

/// Painter's-order layer partition produced from a [`strata_plugin_ir::ViewNode::Canvas`] op list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasLayer {
    VectorBatch { start: usize, end: usize },
    Text(usize),
    Pixels(usize),
}

/// Partitions `ops` into contiguous vector batches interleaved with `Text` and `Pixels` overlays
/// so painter's order is preserved.
#[must_use]
pub fn partition_canvas_layers(ops: &[CanvasOp]) -> Vec<CanvasLayer> {
    let mut layers = Vec::new();
    let mut batch_start: Option<usize> = None;

    for (idx, op) in ops.iter().enumerate() {
        match op {
            CanvasOp::Text { .. } => {
                if let Some(start) = batch_start.take() {
                    layers.push(CanvasLayer::VectorBatch { start, end: idx });
                }
                layers.push(CanvasLayer::Text(idx));
            }
            CanvasOp::Pixels { .. } => {
                if let Some(start) = batch_start.take() {
                    layers.push(CanvasLayer::VectorBatch { start, end: idx });
                }
                layers.push(CanvasLayer::Pixels(idx));
            }
            _ => {
                if batch_start.is_none() {
                    batch_start = Some(idx);
                }
            }
        }
    }
    if let Some(start) = batch_start {
        layers.push(CanvasLayer::VectorBatch {
            start,
            end: ops.len(),
        });
    }
    layers
}

/// Lowers a slice of vector [`CanvasOp`]s into a Rune [`Shape`].
#[must_use]
pub fn build_vector_shape(w: f32, h: f32, ops: &[CanvasOp], look: &Look) -> Shape {
    let mut shape = Shape::new().view_box(w.max(1.0), h.max(1.0));
    for op in ops {
        shape = match op {
            CanvasOp::Rect { .. } => append_rect(shape, op, look),
            CanvasOp::Circle { .. } => append_circle(shape, op, look),
            CanvasOp::Arc { .. } => append_arc(shape, op, look),
            CanvasOp::Line { .. } => append_line(shape, op, look),
            CanvasOp::Polyline { .. } => append_polyline(shape, op, look),
            CanvasOp::Polygon { .. } => append_polygon(shape, op, look),
            CanvasOp::Text { .. } | CanvasOp::Pixels { .. } => shape,
        };
    }
    shape
}

/// Lowers a [`strata_plugin_ir::ViewNode::Canvas`] node onto a Rune [`El`].
#[must_use]
pub fn render_canvas(
    props: &NodeProps,
    width: f32,
    height: f32,
    ops: &[CanvasOp],
    node_key: &str,
    look: &Look,
) -> El {
    let w = finite_dim(width);
    let h = finite_dim(height);
    let clip_r = look.round(
        props
            .style
            .radius
            .filter(|r| r.is_finite())
            .unwrap_or(0.0)
            .max(0.0),
    );
    let mut root = el()
        .key(node_key.to_owned())
        .size(w, h)
        .clip_rounded(clip_r);

    for (layer_idx, layer) in partition_canvas_layers(ops).into_iter().enumerate() {
        match layer {
            CanvasLayer::VectorBatch { start, end } => {
                let shape = build_vector_shape(w, h, &ops[start..end], look);
                if !shape.is_empty() {
                    root = root.child(
                        el().key(format!("{node_key}-vec-{layer_idx}"))
                            .absolute(0.0, 0.0)
                            .size(w, h)
                            .child(canvas(shape).size(w, h)),
                    );
                }
            }
            CanvasLayer::Text(idx) => {
                if let Some(overlay) = build_text_overlay(ops.get(idx), node_key, idx, look) {
                    root = root.child(overlay);
                }
            }
            CanvasLayer::Pixels(idx) => {
                if let Some(overlay) = build_pixels_overlay(ops.get(idx), node_key, idx) {
                    root = root.child(overlay);
                }
            }
        }
    }
    root
}

fn append_rect(mut shape: Shape, op: &CanvasOp, look: &Look) -> Shape {
    let CanvasOp::Rect {
        x,
        y,
        width: rw,
        height: rh,
        fill,
        stroke,
        stroke_width,
        radius,
    } = op
    else {
        return shape;
    };
    if !all_finite(&[*x, *y, *rw, *rh]) || *rw <= 0.0 || *rh <= 0.0 {
        return shape;
    }
    let r = radius.filter(|v| v.is_finite()).unwrap_or(0.0).max(0.0);
    if let Some(c) = fill.as_deref().and_then(|t| resolve_color(t, look)) {
        shape = if r > 0.0 {
            shape.rounded_rect([*x, *y, *rw, *rh], r, c)
        } else {
            shape.rect([*x, *y, *rw, *rh], c)
        };
    }
    if let Some(c) = stroke.as_deref().and_then(|t| resolve_color(t, look)) {
        let sw = stroke_width_or_default(*stroke_width);
        let pts = rect_outline_points(*x, *y, *rw, *rh, r);
        shape = shape.stroke_with(pts, true, sw, LineCap::Butt, c);
    }
    shape
}

fn append_circle(mut shape: Shape, op: &CanvasOp, look: &Look) -> Shape {
    let CanvasOp::Circle {
        cx,
        cy,
        radius,
        fill,
        stroke,
        stroke_width,
    } = op
    else {
        return shape;
    };
    let pts = sample_circle_points(*cx, *cy, *radius);
    if pts.is_empty() {
        return shape;
    }
    if let Some(c) = fill.as_deref().and_then(|t| resolve_color(t, look)) {
        shape = shape.fill(pts.clone(), c);
    }
    if let Some(c) = stroke.as_deref().and_then(|t| resolve_color(t, look)) {
        let sw = stroke_width_or_default(*stroke_width);
        shape = shape.stroke_with(pts, true, sw, LineCap::Round, c);
    }
    shape
}

fn append_arc(mut shape: Shape, op: &CanvasOp, look: &Look) -> Shape {
    let CanvasOp::Arc {
        cx,
        cy,
        radius,
        start_angle,
        end_angle,
        fill,
        stroke,
        stroke_width,
    } = op
    else {
        return shape;
    };
    let arc_pts = sample_arc_points(*cx, *cy, *radius, *start_angle, *end_angle);
    if arc_pts.len() < 2 {
        return shape;
    }
    if let Some(c) = fill.as_deref().and_then(|t| resolve_color(t, look)) {
        let mut wedge = Vec::with_capacity(arc_pts.len() + 1);
        wedge.push([*cx, *cy]);
        wedge.extend_from_slice(&arc_pts);
        shape = shape.fill(wedge, c);
    }
    if let Some(c) = stroke.as_deref().and_then(|t| resolve_color(t, look)) {
        let sw = stroke_width_or_default(*stroke_width);
        shape = shape.stroke_with(arc_pts, false, sw, LineCap::Round, c);
    }
    shape
}

fn append_line(shape: Shape, op: &CanvasOp, look: &Look) -> Shape {
    let CanvasOp::Line {
        x1,
        y1,
        x2,
        y2,
        stroke,
        stroke_width,
    } = op
    else {
        return shape;
    };
    if !all_finite(&[*x1, *y1, *x2, *y2]) {
        return shape;
    }
    let c = resolve_color(stroke, look).unwrap_or(look.kit.c.text_strong);
    let sw = stroke_width_or_default(*stroke_width);
    shape.line([*x1, *y1], [*x2, *y2], sw, LineCap::Round, c)
}

fn append_polyline(shape: Shape, op: &CanvasOp, look: &Look) -> Shape {
    let CanvasOp::Polyline {
        points,
        stroke,
        stroke_width,
        closed,
    } = op
    else {
        return shape;
    };
    let pts: Vec<[f32; 2]> = points
        .iter()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .map(|p| [p.x, p.y])
        .collect();
    if pts.len() < 2 {
        return shape;
    }
    let c = resolve_color(stroke, look).unwrap_or(look.kit.c.text_strong);
    let sw = stroke_width_or_default(*stroke_width);
    shape.stroke_with(pts, *closed, sw, LineCap::Round, c)
}

fn append_polygon(mut shape: Shape, op: &CanvasOp, look: &Look) -> Shape {
    let CanvasOp::Polygon {
        points,
        fill,
        stroke,
        stroke_width,
    } = op
    else {
        return shape;
    };
    let pts: Vec<[f32; 2]> = points
        .iter()
        .filter(|p| p.x.is_finite() && p.y.is_finite())
        .map(|p| [p.x, p.y])
        .collect();
    if pts.len() < 3 {
        return shape;
    }
    if let Some(c) = fill.as_deref().and_then(|t| resolve_color(t, look)) {
        shape = shape.fill(pts.clone(), c);
    }
    if let Some(c) = stroke.as_deref().and_then(|t| resolve_color(t, look)) {
        let sw = stroke_width_or_default(*stroke_width);
        shape = shape.stroke_with(pts, true, sw, LineCap::Round, c);
    }
    shape
}

fn build_text_overlay(
    op: Option<&CanvasOp>,
    node_key: &str,
    idx: usize,
    look: &Look,
) -> Option<El> {
    let Some(CanvasOp::Text {
        x,
        y,
        text: content,
        color,
        font_size,
        font_family,
        align,
    }) = op
    else {
        return None;
    };
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let size = font_size
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(look.kit.ty.small.size)
        .clamp(6.0, 128.0);
    let mut ts = TextStyle::new(size, 400.0);
    if let Some(fam) = font_family.as_deref() {
        ts = ts.family(resolve_font_family(fam));
    }
    let ink = color
        .as_deref()
        .and_then(|tok| resolve_color(tok, look))
        .unwrap_or(look.kit.c.text_base);
    let rune_align = match align {
        TextAlign::Left => RuneAlign::Start,
        TextAlign::Center => RuneAlign::Center,
        TextAlign::Right => RuneAlign::End,
    };
    let advance = rune::text::advance(content, ts);
    let adj_x = match align {
        TextAlign::Left => *x,
        TextAlign::Center => *x - advance * 0.5,
        TextAlign::Right => *x - advance,
    };
    Some(
        el().key(format!("{node_key}-txt-{idx}"))
            .absolute(adj_x, *y)
            .child(text(content.clone()).font(ts).color(ink).align(rune_align)),
    )
}

fn build_pixels_overlay(op: Option<&CanvasOp>, node_key: &str, idx: usize) -> Option<El> {
    let Some(CanvasOp::Pixels {
        x,
        y,
        width: pw,
        height: ph,
        draw_width,
        draw_height,
        rgba,
    }) = op
    else {
        return None;
    };
    if !x.is_finite()
        || !y.is_finite()
        || !validate_rgba_buffer(
            *pw,
            *ph,
            rgba,
            MAX_CANVAS_PIXELS_DIM,
            MAX_CANVAS_PIXELS_BYTES,
        )
    {
        return None;
    }
    let pixels = Pixels::new();
    pixels.set(*pw, *ph, rgba.clone());
    let dw = draw_width
        .filter(|v| v.is_finite())
        .unwrap_or(*pw as f32)
        .max(1.0);
    let dh = draw_height
        .filter(|v| v.is_finite())
        .unwrap_or(*ph as f32)
        .max(1.0);
    Some(
        el().key(format!("{node_key}-px-{idx}"))
            .absolute(*x, *y)
            .size(dw, dh)
            .pixels_fit(&pixels, SurfaceFit::Fill),
    )
}

fn sample_circle_points(cx: f32, cy: f32, radius: f32) -> Vec<[f32; 2]> {
    if !all_finite(&[cx, cy, radius]) || radius <= 0.0 {
        return Vec::new();
    }
    let segments = ((radius * 0.8).ceil() as usize).clamp(16, 72);
    (0..segments)
        .map(|i| {
            let theta = 2.0 * PI * (i as f32) / (segments as f32);
            [cx + radius * theta.cos(), cy + radius * theta.sin()]
        })
        .collect()
}

fn sample_arc_points(cx: f32, cy: f32, radius: f32, start: f32, end: f32) -> Vec<[f32; 2]> {
    if !all_finite(&[cx, cy, radius, start, end]) || radius <= 0.0 {
        return Vec::new();
    }
    let sweep = end - start;
    if !sweep.is_finite() || sweep.abs() < f32::EPSILON {
        return Vec::new();
    }
    let clamped_sweep = sweep.clamp(-2.0 * PI, 2.0 * PI);
    let steps = ((clamped_sweep.abs() * radius * 0.25).ceil() as usize).clamp(8, 72);
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let theta = start + clamped_sweep * t;
            [cx + radius * theta.cos(), cy + radius * theta.sin()]
        })
        .collect()
}

fn rect_outline_points(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Vec<[f32; 2]> {
    let r = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.25 {
        return vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
    }
    let corners = [
        (x + w - r, y + r, -PI * 0.5, 0.0),
        (x + w - r, y + h - r, 0.0, PI * 0.5),
        (x + r, y + h - r, PI * 0.5, PI),
        (x + r, y + r, PI, PI * 1.5),
    ];
    let mut pts = Vec::with_capacity(20);
    for (cx, cy, a0, a1) in corners {
        for i in 0..=4 {
            let a = a0 + (a1 - a0) * (i as f32 / 4.0);
            pts.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    }
    pts
}

fn finite_dim(v: f32) -> f32 {
    if v.is_finite() { v.max(1.0) } else { 1.0 }
}

fn stroke_width_or_default(w: Option<f32>) -> f32 {
    w.filter(|v| v.is_finite()).unwrap_or(1.0).max(0.5)
}

fn all_finite(vals: &[f32]) -> bool {
    vals.iter().all(|v| v.is_finite())
}
