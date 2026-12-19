// SPDX-License-Identifier: MIT

//! Pure, accessor-driven renderer lowering [`strata_plugin_ir::ViewNode`] trees to Rune [`El`].
//!
//! Styled exclusively via [`strata_kit::look::Look`] semantic tokens, with zero filesystem or
//! network I/O and localized UI fallback strings supplied through [`LuauViewLabels`].

pub mod canvas;
pub mod controls;
pub mod state;
pub mod style;

#[cfg(test)]
mod tests;

use std::rc::Rc;
use std::sync::Arc;

use rune::{
    Align as RuneAlign, Cursor, Cx, El, GridTrack, ImageCache, Pixels, ScrollSpec, Span, Tx, col,
    el, hairline, icon, row, spacer, text,
};
use rune_kit::syntax::Paint as SyntaxPaint;
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_plugin_ir::{
    BadgeTone, IconSource, ImageFit, ImageSource, NodeProps, ScrollAxis, TextAlign, ViewNode,
};

use crate::code_view::CodeLabels;
use crate::code_view::highlight::Highlighter;
use crate::scroll::{BarLook, overlay};
use crate::viewers::image::{ImageLabels, ImageView};
use crate::viewers::viewport::ViewportState;

pub use controls::{LuauViewIntent, key_event_to_plugin};
pub use state::LuauViewState;
pub use style::{badge_colors, resolve_color, resolve_named_icon};

use controls::{
    ButtonSpec, ControlCtx, DropdownSpec, GetState, GetStateMut, IntentFn, MenuRowSpec,
    NumberFieldSpec, SliderSpec, TextFieldSpec, attach_events, render_button, render_dropdown,
    render_menu_row, render_number_field, render_segmented, render_slider, render_text_field,
    render_toggle,
};
use state::{
    MAX_GRID_COLUMNS, MAX_IMAGE_DIMENSION, MAX_IMAGE_RGBA_BYTES, node_key, plugin_image_limits,
    validate_encoded_image, validate_rgba_buffer,
};
use style::{apply_node_style, surface_fit, text_style_for};

/// Localized UI labels used by [`LuauView`] for chrome controls (never hardcoded in renderers).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct LuauViewLabels {
    /// Accessible name and icon-button tooltip for copyable [`ViewNode::InfoRow`] items.
    pub copy_value: String,
    /// Fallback placeholder when a [`ViewNode::Dropdown`] has no selection or custom placeholder.
    pub dropdown_placeholder: String,
    /// Accessible fallback label when an image has no `alt` text.
    pub image_alt: String,
    /// Dimensions label formatter for embedded [`ViewNode::ImageViewport`] nodes.
    pub image_labels: ImageLabels,
    /// Assistive labels for embedded code views.
    pub code_labels: CodeLabels,
}

impl Default for LuauViewLabels {
    fn default() -> Self {
        Self {
            copy_value: "Copy value".into(),
            dropdown_placeholder: "Select…".into(),
            image_alt: "Plugin preview image".into(),
            image_labels: ImageLabels::default(),
            code_labels: CodeLabels::default(),
        }
    }
}

/// Pure Rune component builder rendering a declarative [`ViewNode`] tree.
pub struct LuauView<'a, S> {
    node: &'a ViewNode,
    get: GetState<S>,
    get_mut: GetStateMut<S>,
    key: String,
    labels: LuauViewLabels,
    image_cache: Option<Arc<ImageCache>>,
    highlighter: Option<Highlighter>,
    intent: Option<IntentFn<S>>,
}

impl<'a, S: 'static> LuauView<'a, S> {
    #[must_use]
    pub fn new(node: &'a ViewNode, get: GetState<S>, get_mut: GetStateMut<S>) -> Self {
        Self {
            node,
            get,
            get_mut,
            key: "luau-view".into(),
            labels: LuauViewLabels::default(),
            image_cache: None,
            highlighter: None,
            intent: None,
        }
    }

    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    #[must_use]
    pub fn labels(mut self, labels: LuauViewLabels) -> Self {
        self.labels = labels;
        self
    }

    #[must_use]
    pub fn image_cache(mut self, cache: Arc<ImageCache>) -> Self {
        self.image_cache = Some(cache);
        self
    }

    #[must_use]
    pub fn highlighter(mut self, highlighter: Highlighter) -> Self {
        self.highlighter = Some(highlighter);
        self
    }

    #[must_use]
    pub fn on_intent(mut self, f: impl Fn(&mut S, LuauViewIntent, &mut Tx) + 'static) -> Self {
        self.intent = Some(Rc::new(f));
        self
    }

    pub fn build(self, s: &S, look: &Look, cx: &mut Cx<S>) -> El {
        let state = (self.get)(s);
        let rctx = RenderCtx {
            ctrl: ControlCtx {
                state,
                get_mut: self.get_mut,
                intent: self.intent,
                look,
                labels: &self.labels,
            },
            image_cache: self.image_cache.as_ref(),
            highlighter: self.highlighter.as_ref(),
        };
        let mut overlays = Vec::new();
        let body = render_node(self.node, &self.key, &rctx, &mut overlays, cx);
        el().key(format!("{}-host", self.key))
            .w_full()
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .child(body.w_full().h_full())
            .children(overlays)
    }
}

struct RenderCtx<'a, S> {
    ctrl: ControlCtx<'a, S>,
    image_cache: Option<&'a Arc<ImageCache>>,
    highlighter: Option<&'a Highlighter>,
}

fn render_node<S: 'static>(
    node: &ViewNode,
    path: &str,
    rctx: &RenderCtx<'_, S>,
    overlays: &mut Vec<El>,
    cx: &mut Cx<S>,
) -> El {
    let key = node_key(node, path);
    match node {
        ViewNode::Row { .. }
        | ViewNode::Col { .. }
        | ViewNode::Stack { .. }
        | ViewNode::Box { .. }
        | ViewNode::Scroll { .. }
        | ViewNode::Grid { .. }
        | ViewNode::Spacer { .. } => render_layout(node, &key, rctx, overlays, cx),

        ViewNode::Text { .. }
        | ViewNode::Icon { .. }
        | ViewNode::Image { .. }
        | ViewNode::ImageViewport { .. }
        | ViewNode::CodeBlock { .. }
        | ViewNode::Canvas { .. }
        | ViewNode::InfoRow { .. }
        | ViewNode::Badge { .. }
        | ViewNode::SectionHeader { .. }
        | ViewNode::Separator { .. }
        | ViewNode::Progress { .. } => render_display(node, &key, rctx, cx),

        ViewNode::Button { .. }
        | ViewNode::Toggle { .. }
        | ViewNode::Slider { .. }
        | ViewNode::Dropdown { .. }
        | ViewNode::Segmented { .. }
        | ViewNode::TextField { .. }
        | ViewNode::NumberField { .. }
        | ViewNode::MenuRow { .. } => render_control(node, &key, &rctx.ctrl, overlays),
    }
}

fn render_layout<S: 'static>(
    node: &ViewNode,
    key: &str,
    rctx: &RenderCtx<'_, S>,
    overlays: &mut Vec<El>,
    cx: &mut Cx<S>,
) -> El {
    let look = rctx.ctrl.look;
    match node {
        ViewNode::Row { props, children } => {
            let mut e = row().key(key.to_owned());
            for (i, child) in children.iter().enumerate() {
                e = e.child(render_node(
                    child,
                    &format!("{key}/{i}"),
                    rctx,
                    overlays,
                    cx,
                ));
            }
            finalize_node(e, key, props, &rctx.ctrl)
        }
        ViewNode::Col { props, children } => {
            let mut e = col().key(key.to_owned());
            for (i, child) in children.iter().enumerate() {
                e = e.child(render_node(
                    child,
                    &format!("{key}/{i}"),
                    rctx,
                    overlays,
                    cx,
                ));
            }
            finalize_node(e, key, props, &rctx.ctrl)
        }
        ViewNode::Stack { props, children } => {
            let mut e = el().key(key.to_owned());
            for (i, child) in children.iter().enumerate() {
                e = e.child(render_node(
                    child,
                    &format!("{key}/{i}"),
                    rctx,
                    overlays,
                    cx,
                ));
            }
            finalize_node(e, key, props, &rctx.ctrl)
        }
        ViewNode::Box { props, children } => {
            let mut e = col().key(key.to_owned());
            for (i, child) in children.iter().enumerate() {
                e = e.child(render_node(
                    child,
                    &format!("{key}/{i}"),
                    rctx,
                    overlays,
                    cx,
                ));
            }
            finalize_node(e, key, props, &rctx.ctrl)
        }
        ViewNode::Scroll {
            props,
            axis,
            children,
        } => render_scroll(props, *axis, children, key, rctx, overlays, cx),
        ViewNode::Grid {
            props,
            columns,
            row_gap,
            col_gap,
            children,
        } => {
            let columns = (*columns).clamp(1, MAX_GRID_COLUMNS) as usize;
            let tracks = vec![GridTrack::new(0.0, 1.0); columns];
            let rg = row_gap
                .filter(|v| v.is_finite())
                .unwrap_or(look.space.sm)
                .max(0.0);
            let cg = col_gap
                .filter(|v| v.is_finite())
                .unwrap_or(look.space.sm)
                .max(0.0);
            let mut e = el().key(key.to_owned()).grid_columns(&tracks).gaps(rg, cg);
            for (i, child) in children.iter().enumerate() {
                e = e.child(render_node(
                    child,
                    &format!("{key}/{i}"),
                    rctx,
                    overlays,
                    cx,
                ));
            }
            finalize_node(e, key, props, &rctx.ctrl)
        }
        ViewNode::Spacer { props, flex } => {
            let f = if flex.is_finite() { flex.max(0.0) } else { 1.0 };
            let e = spacer().key(key.to_owned()).grow(f);
            finalize_node(e, key, props, &rctx.ctrl)
        }
        _ => el(),
    }
}

fn render_scroll<S: 'static>(
    props: &NodeProps,
    axis: ScrollAxis,
    children: &[ViewNode],
    key: &str,
    rctx: &RenderCtx<'_, S>,
    overlays: &mut Vec<El>,
    cx: &mut Cx<S>,
) -> El {
    let look = rctx.ctrl.look;
    let scroll_key = format!("{key}-vp");
    let has_v = matches!(axis, ScrollAxis::Vertical | ScrollAxis::Both);
    let has_h = matches!(axis, ScrollAxis::Horizontal | ScrollAxis::Both);
    let v_bar = has_v.then(|| {
        rctx.ctrl
            .state
            .scroll_bars
            .get(&format!("{key}-v"))
            .cloned()
            .unwrap_or_default()
    });
    let h_bar = has_h.then(|| {
        rctx.ctrl
            .state
            .scroll_bars
            .get(&format!("{key}-h"))
            .cloned()
            .unwrap_or_default()
    });

    let mut content = if has_h { col() } else { col().w_full() };
    for (i, child) in children.iter().enumerate() {
        content = content.child(render_node(
            child,
            &format!("{key}/{i}"),
            rctx,
            overlays,
            cx,
        ));
    }

    let v_watch = v_bar.clone();
    let h_watch = h_bar.clone();
    let mut vp = col()
        .key(scroll_key.clone())
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(move |p| {
            if let Some(vb) = &v_watch {
                vb.follow(p);
            }
            if let Some(hb) = &h_watch {
                hb.follow(p);
            }
        });
    if has_h {
        vp = vp.scroll_xy();
    }
    vp = vp.child(content);

    let mut bars: Vec<El> = Vec::new();
    if let Some(vb) = &v_bar {
        bars.push(vb.build::<S>(&format!("{key}-vbar"), &scroll_key, BarLook::app(look)));
    }
    if let Some(hb) = &h_bar {
        bars.push(hb.build::<S>(
            &format!("{key}-hbar"),
            &scroll_key,
            BarLook::app(look).horizontal(),
        ));
    }
    let mut wrapped = overlay(vp, bars);
    if let Some(hb) = &h_bar {
        wrapped = hb.area(wrapped);
    }
    if let Some(vb) = &v_bar {
        wrapped = vb.area(wrapped);
    }
    finalize_node(wrapped.key(key.to_owned()), key, props, &rctx.ctrl)
}

fn render_display<S: 'static>(
    node: &ViewNode,
    key: &str,
    rctx: &RenderCtx<'_, S>,
    cx: &mut Cx<S>,
) -> El {
    let look = rctx.ctrl.look;
    let kit = &look.kit;
    match node {
        ViewNode::Text {
            props,
            text: content,
            align,
            selectable,
        } => render_text(props, content, *align, *selectable, key, &rctx.ctrl),
        ViewNode::Icon {
            props,
            source,
            size,
            color,
        } => render_icon(props, source, *size, color.as_deref(), key, rctx),
        ViewNode::Image {
            props,
            source,
            fit,
            width,
            height,
            alt,
        } => render_image(
            props,
            source,
            *fit,
            *width,
            *height,
            alt.as_deref(),
            key,
            rctx,
        ),
        ViewNode::ImageViewport {
            props,
            source,
            caption,
            checkerboard,
            ..
        } => render_image_viewport(
            props,
            source,
            caption.as_deref(),
            *checkerboard,
            key,
            rctx,
            cx,
        ),
        ViewNode::CodeBlock {
            props,
            code,
            language,
            line_numbers,
            wrap,
        } => render_code_block(
            props,
            code,
            language.as_deref(),
            *line_numbers,
            *wrap,
            key,
            rctx,
        ),
        ViewNode::Canvas {
            props,
            width,
            height,
            ops,
        } => {
            let e = canvas::render_canvas(props, *width, *height, ops, key, look);
            finalize_node(e, key, props, &rctx.ctrl)
        }
        ViewNode::InfoRow {
            props,
            label,
            value,
            monospace,
            copyable,
        } => render_info_row(props, label, value, *monospace, *copyable, key, &rctx.ctrl),
        ViewNode::Badge {
            props,
            label,
            tone,
            icon: icon_name,
        } => render_badge(props, label, *tone, icon_name.as_deref(), key, &rctx.ctrl),
        ViewNode::SectionHeader {
            props,
            title,
            subtitle,
        } => render_section_header(props, title, subtitle.as_deref(), key, &rctx.ctrl),
        ViewNode::Separator { props, vertical } => {
            let color = props
                .style
                .color
                .as_deref()
                .and_then(|t| resolve_color(t, look))
                .unwrap_or(kit.c.border_muted);
            let e = if *vertical {
                el().key(key.to_owned()).w(1.0).h_full().fill(color)
            } else {
                hairline(color).key(key.to_owned())
            };
            finalize_node(e, key, props, &rctx.ctrl)
        }
        ViewNode::Progress {
            props,
            value,
            indeterminate,
            label,
        } => render_progress(
            props,
            *value,
            *indeterminate,
            label.as_deref(),
            key,
            &rctx.ctrl,
        ),
        _ => el(),
    }
}

fn render_text<S: 'static>(
    props: &NodeProps,
    content: &str,
    align: TextAlign,
    selectable: bool,
    key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let ts = text_style_for(&props.style, look);
    let ink = props
        .style
        .color
        .as_deref()
        .and_then(|t| resolve_color(t, look))
        .unwrap_or(look.kit.c.text_base);
    let rune_align = match align {
        TextAlign::Left => RuneAlign::Start,
        TextAlign::Center => RuneAlign::Center,
        TextAlign::Right => RuneAlign::End,
    };
    let mut t = text(content.to_owned())
        .key(key.to_owned())
        .font(ts)
        .color(ink)
        .align(rune_align);
    if props.style.wrap == Some(true) {
        t = t.wrap();
    }
    if props.style.ellipsize == Some(true) {
        t = t.truncate();
    }
    if selectable {
        t = t.selectable(true).selection_color(look.kit.selection());
    }
    finalize_node(t, key, props, ctx)
}

fn render_icon<S: 'static>(
    props: &NodeProps,
    source: &IconSource,
    size: Option<f32>,
    color: Option<&str>,
    key: &str,
    rctx: &RenderCtx<'_, S>,
) -> El {
    let look = rctx.ctrl.look;
    let sz = size
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(look.icon_size.md);
    let ink = color
        .or(props.style.color.as_deref())
        .and_then(|t| resolve_color(t, look))
        .unwrap_or(look.kit.c.icon_base);
    let node = match source {
        IconSource::Named(name) => {
            let glyph = resolve_named_icon(name, look).unwrap_or_else(|| look.icon(IconName::File));
            icon(glyph, sz).key(key.to_owned()).color(ink)
        }
        IconSource::Glyph(glyph_text) => {
            let mut ts = look.kit.ty.ui;
            ts.size = sz;
            text(glyph_text.clone())
                .key(key.to_owned())
                .font(ts)
                .color(ink)
        }
        IconSource::Svg(_) => {
            if let Some(pixels) = rctx.ctrl.state.svg_icon_pixels(key) {
                el().key(key.to_owned())
                    .size(sz, sz)
                    .pixels_fit(pixels, rune::SurfaceFit::Fit)
            } else {
                icon(look.icon(IconName::File), sz)
                    .key(key.to_owned())
                    .color(ink)
            }
        }
    };
    finalize_node(node, key, props, &rctx.ctrl)
}

#[expect(
    clippy::too_many_arguments,
    reason = "matches ViewNode::Image fields directly"
)]
fn render_image<S: 'static>(
    props: &NodeProps,
    source: &ImageSource,
    fit: ImageFit,
    width: Option<f32>,
    height: Option<f32>,
    alt: Option<&str>,
    key: &str,
    rctx: &RenderCtx<'_, S>,
) -> El {
    let look = rctx.ctrl.look;
    let mut box_el = el()
        .key(key.to_owned())
        .role("image")
        .label(alt.unwrap_or(&rctx.ctrl.labels.image_alt).to_owned());
    if let Some(w) = width.filter(|v| v.is_finite() && *v > 0.0) {
        box_el = box_el.w(w);
    }
    if let Some(h) = height.filter(|v| v.is_finite() && *v > 0.0) {
        box_el = box_el.h(h);
    }

    if let Some((pixels, _, _)) = rctx.ctrl.state.resolve_image_pixels(key, source) {
        box_el = box_el.pixels_fit(pixels, surface_fit(fit));
    } else if let Some((pixels, _)) = transient_pixels(source, rctx.image_cache) {
        box_el = box_el.pixels_fit(&pixels, surface_fit(fit));
    } else {
        box_el = box_el
            .fill(look.fill.muted)
            .border(1.0, look.kit.c.border_muted)
            .center()
            .child(
                icon(look.icon(IconName::FileImage), look.icon_size.lg)
                    .color(look.kit.c.icon_faint)
                    .a11y_hidden(),
            );
    }
    finalize_node(box_el, key, props, &rctx.ctrl)
}

fn render_image_viewport<S: 'static>(
    props: &NodeProps,
    source: &ImageSource,
    caption: Option<&str>,
    checkerboard: bool,
    key: &str,
    rctx: &RenderCtx<'_, S>,
    cx: &mut Cx<S>,
) -> El {
    let look = rctx.ctrl.look;
    let get_mut = rctx.ctrl.get_mut;
    let vp_key = key.to_owned();
    let fallback_vp = ViewportState::default();
    let vp_state = rctx.ctrl.state.viewports.get(key).unwrap_or(&fallback_vp);

    let cached = rctx.ctrl.state.resolve_image_pixels(key, source);
    let transient = cached
        .is_none()
        .then(|| transient_pixels(source, rctx.image_cache))
        .flatten();

    let (pixels_ref, size_px) = match (cached, &transient) {
        (Some((px, sz, _)), _) => (Some(px), sz),
        (None, Some((px, sz))) => (Some(px), *sz),
        (None, None) => (None, None),
    };

    let mut iv = ImageView::new_with(vp_state, move |s: &mut S| get_mut(s).viewport_mut(&vp_key))
        .key(key.to_owned())
        .transparent(checkerboard)
        .labels(rctx.ctrl.labels.image_labels)
        .name(caption.unwrap_or(&rctx.ctrl.labels.image_alt));
    if let Some(px) = pixels_ref {
        iv = iv.pixels(px);
    }
    if let Some(dims) = size_px {
        iv = iv.size_px(dims);
    }
    let built = iv.build(look, cx);
    finalize_node(built, key, props, &rctx.ctrl)
}

fn render_code_block<S: 'static>(
    props: &NodeProps,
    code: &str,
    language: Option<&str>,
    line_numbers: bool,
    wrap: bool,
    key: &str,
    rctx: &RenderCtx<'_, S>,
) -> El {
    let look = rctx.ctrl.look;
    let kit = &look.kit;
    let c = &kit.c;
    let blocks = rctx
        .ctrl
        .state
        .code_blocks
        .clone()
        .or_else(|| rctx.highlighter.map(Highlighter::blocks));

    let spans: Vec<Span> = blocks
        .and_then(|b| b.highlight(language, code))
        .map(|found| {
            found
                .into_iter()
                .filter_map(|(r, paint)| match paint {
                    SyntaxPaint::Color(color) => Some(Span::new(r.start, r.end).color(color)),
                    SyntaxPaint::Kind(_) => None,
                })
                .collect()
        })
        .unwrap_or_default();

    let mut code_el = text(code.to_owned())
        .key(format!("{key}-code"))
        .spans(spans)
        .font(kit.ty.mono)
        .color(c.text_base)
        .selectable(true)
        .selection_color(kit.selection());
    if wrap {
        code_el = code_el.wrap_anywhere().w_full().min_w(0.0);
    }

    let mut container = row()
        .key(key.to_owned())
        .role("document")
        .label(rctx.ctrl.labels.code_labels.document.clone())
        .w_full()
        .padding(look.space.md)
        .gap(look.space.md)
        .radius(look.round(8.0))
        .fill(c.layer_01)
        .border(1.0, c.border_muted);

    if line_numbers {
        let count = code.lines().count().max(1);
        let nums: String = (1..=count)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        container = container.child(
            text(nums)
                .key(format!("{key}-gutter"))
                .font(kit.ty.mono)
                .color(c.text_faint)
                .align(RuneAlign::End)
                .a11y_hidden(),
        );
    }
    container = container.child(col().grow(1.0).min_w(0.0).child(code_el));
    finalize_node(container, key, props, &rctx.ctrl)
}

fn render_info_row<S: 'static>(
    props: &NodeProps,
    label: &str,
    value: &str,
    monospace: bool,
    copyable: bool,
    key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let kit = &look.kit;
    let c = &kit.c;
    let value_font = if monospace { kit.ty.mono } else { kit.ty.ui };

    let mut line = row()
        .key(key.to_owned())
        .w_full()
        .items_center()
        .gap(look.space.md)
        .child(
            text(label.to_owned())
                .font(look.ty.heading)
                .color(c.text_muted)
                .min_w(96.0)
                .shrink(),
        )
        .child(
            text(value.to_owned())
                .font(value_font)
                .color(c.text_base)
                .selectable(true)
                .selection_color(kit.selection())
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );

    if copyable {
        let intent = ctx.intent.clone();
        let val = value.to_owned();
        let copy_label = ctx.labels.copy_value.clone();
        line = line.child(
            el().key(format!("{key}-copy"))
                .role("button")
                .label(copy_label.clone())
                .help(copy_label)
                .size(look.frame.control, look.frame.control)
                .radius(look.round(6.0))
                .center()
                .focusable(true)
                .cursor(Cursor::Pointer)
                .hover(c.hover)
                .press(c.pressed)
                .focus_ring(2.0, 0.0, c.border_focus)
                .press_on_return()
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    if let Some(emit) = &intent {
                        emit(s, LuauViewIntent::CopyText(val.clone()), tx);
                    }
                })
                .child(
                    icon(look.icon(IconName::Copy), look.icon_size.sm)
                        .color(c.icon_muted)
                        .a11y_hidden(),
                ),
        );
    }
    finalize_node(line, key, props, ctx)
}

fn render_badge<S: 'static>(
    props: &NodeProps,
    label: &str,
    tone: BadgeTone,
    icon_name: Option<&str>,
    key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let (fill, border, ink) = badge_colors(tone, look);
    let mut pill = row()
        .key(key.to_owned())
        .items_center()
        .gap(look.space.xs)
        .px(look.space.sm)
        .py(look.space.xxs)
        .radius(look.round(999.0))
        .fill(fill)
        .border(1.0, border);
    if let Some(name) = icon_name
        && let Some(glyph) = resolve_named_icon(name, look)
    {
        pill = pill.child(icon(glyph, look.icon_size.sm).color(ink).a11y_hidden());
    }
    pill = pill.child(
        text(label.to_owned())
            .font(look.kit.ty.small_medium)
            .color(ink),
    );
    finalize_node(pill, key, props, ctx)
}

fn render_section_header<S: 'static>(
    props: &NodeProps,
    title: &str,
    subtitle: Option<&str>,
    key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let mut header = col().key(key.to_owned()).gap(look.space.xxs).child(
        text(title.to_owned())
            .role("heading")
            .level(3)
            .font(look.ty.heading)
            .color(look.kit.c.text_muted),
    );
    if let Some(sub) = subtitle {
        header = header.child(
            text(sub.to_owned())
                .font(look.kit.ty.small)
                .color(look.kit.c.text_faint),
        );
    }
    finalize_node(header, key, props, ctx)
}

fn render_progress<S: 'static>(
    props: &NodeProps,
    value: f32,
    indeterminate: bool,
    label: Option<&str>,
    key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let c = &look.kit.c;
    let clamped = if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let bar_h = 6.0;
    let r = look.round(999.0).min(bar_h * 0.5);
    let fill_pct = if indeterminate { 0.35 } else { clamped };

    let mut track = row()
        .key(format!("{key}-track"))
        .w_full()
        .h(bar_h)
        .radius(r)
        .clip_rounded(r)
        .fill(look.fill.muted)
        .child(el().h_full().grow(fill_pct.max(0.0)).fill(c.bg_accent))
        .child(el().h_full().grow((1.0 - fill_pct).max(0.0)));
    if indeterminate {
        track = track.justify_center();
    }

    let mut root = col()
        .key(key.to_owned())
        .role("progressbar")
        .w_full()
        .gap(look.space.xs);
    if let Some(lbl) = label {
        root = root.label(lbl.to_owned()).child(
            text(lbl.to_owned())
                .font(look.kit.ty.small)
                .color(c.text_muted)
                .a11y_hidden(),
        );
    }
    if !indeterminate {
        root = root.range_value(f64::from(clamped), 0.0, 1.0);
    }
    root = root.child(track);
    finalize_node(root, key, props, ctx)
}

fn render_control<S: 'static>(
    node: &ViewNode,
    key: &str,
    ctx: &ControlCtx<'_, S>,
    overlays: &mut Vec<El>,
) -> El {
    match node {
        ViewNode::Button {
            props,
            label,
            icon,
            variant,
            disabled,
            active,
        } => render_button(
            &ButtonSpec {
                props,
                label: label.as_deref(),
                icon: icon.as_deref(),
                variant: *variant,
                disabled: *disabled,
                active: *active,
            },
            key,
            ctx,
        ),
        ViewNode::Toggle {
            props,
            checked,
            label,
            disabled,
            on_change,
        } => render_toggle(
            props,
            *checked,
            label.as_deref(),
            *disabled,
            on_change.as_ref(),
            key,
            ctx,
        ),
        ViewNode::Slider {
            props,
            value,
            min,
            max,
            step,
            unit,
            ticks,
            disabled,
            on_change,
        } => render_slider(
            &SliderSpec {
                props,
                value: *value,
                min: *min,
                max: *max,
                step: *step,
                unit: unit.as_deref(),
                ticks,
                disabled: *disabled,
                on_change: on_change.as_ref(),
            },
            key,
            ctx,
        ),
        ViewNode::Dropdown {
            props,
            value,
            options,
            placeholder,
            disabled,
            on_change,
        } => render_dropdown(
            &DropdownSpec {
                props,
                value,
                options,
                placeholder: placeholder.as_deref(),
                disabled: *disabled,
                on_change: on_change.as_ref(),
            },
            key,
            ctx,
            overlays,
        ),
        ViewNode::Segmented {
            props,
            value,
            options,
            disabled,
            on_change,
        } => render_segmented(
            props,
            value,
            options,
            *disabled,
            on_change.as_ref(),
            key,
            ctx,
        ),
        ViewNode::TextField {
            props,
            value,
            placeholder,
            multiline,
            secret,
            disabled,
            on_change,
            on_submit,
        } => render_text_field(
            &TextFieldSpec {
                props,
                value,
                placeholder: placeholder.as_deref(),
                multiline: *multiline,
                secret: *secret,
                disabled: *disabled,
                on_change: on_change.as_ref(),
                on_submit: on_submit.as_ref(),
            },
            key,
            ctx,
        ),
        ViewNode::NumberField {
            props,
            value,
            min,
            max,
            step,
            unit,
            disabled,
            on_change,
        } => render_number_field(
            &NumberFieldSpec {
                props,
                value: *value,
                min: *min,
                max: *max,
                step: *step,
                unit: unit.as_deref(),
                disabled: *disabled,
                on_change: on_change.as_ref(),
            },
            key,
            ctx,
        ),
        ViewNode::MenuRow {
            props,
            label,
            description,
            icon,
            shortcut,
            active,
            disabled,
        } => render_menu_row(
            &MenuRowSpec {
                props,
                label,
                description: description.as_deref(),
                icon: icon.as_deref(),
                shortcut: shortcut.as_deref(),
                active: *active,
                disabled: *disabled,
            },
            key,
            ctx,
        ),
        _ => el(),
    }
}

fn finalize_node<S: 'static>(el: El, key: &str, props: &NodeProps, ctx: &ControlCtx<'_, S>) -> El {
    let styled = apply_node_style(el, &props.style, ctx.look);
    attach_events(styled, key, &props.events, false, ctx)
}

fn transient_pixels(
    source: &ImageSource,
    cache: Option<&Arc<ImageCache>>,
) -> Option<(Pixels, Option<[u32; 2]>)> {
    match source {
        ImageSource::Rgba {
            width,
            height,
            bytes,
        } => {
            if !validate_rgba_buffer(
                *width,
                *height,
                bytes,
                MAX_IMAGE_DIMENSION,
                MAX_IMAGE_RGBA_BYTES,
            ) {
                return None;
            }
            let px = Pixels::new();
            px.set(*width, *height, bytes.clone());
            Some((px, Some([*width, *height])))
        }
        ImageSource::PngBytes(bytes) => {
            if !validate_encoded_image(bytes) {
                return None;
            }
            let cache = cache?;
            let img = cache.load_with_limits(bytes.to_vec(), plugin_image_limits());
            if img.error().is_some() {
                return None;
            }
            Some((img.pixels().clone(), img.size()))
        }
        ImageSource::Path(_) => None,
    }
}
