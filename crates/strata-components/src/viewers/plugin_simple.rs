// SPDX-License-Identifier: MIT

//! Tier 1 native-layout viewer for [`strata_plugin_ir::SimplePreview`].
//!
//! Combines Strata's pan/zoom [`ImageView`] with a structured metadata footer (or full-body
//! metadata card when no image is supplied): semantic pill badges, key-value info rows with
//! optional copy buttons, notices, and quick action buttons.

#[cfg(test)]
mod tests;

use std::rc::Rc;

use rune::{Color, Cursor, Cx, El, Pixels, ScrollSpec, Tx, col, el, hairline, icon, row, text};
use serde_json::Value;
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_plugin_ir::{
    ButtonVariant, InfoEntry, PreviewBadge, SimpleAction, SimpleImage, SimplePreview,
};

use crate::contract::{Dnd, DragSource};
use crate::dialog::keep_words_whole;
use crate::luau_view::style::{badge_colors, resolve_named_icon, surface_fit};
use crate::scroll::{Bar, BarLook, overlay};
use crate::viewers::image::{ImageLabels, ImageView};
use crate::viewers::viewport::ViewportState;

/// Default width reserved for metadata labels in [`PluginSimpleView`] rows.
const LABEL_WIDTH: f32 = 112.0;
/// Maximum height of the scrollable metadata footer when paired with an image.
const FOOTER_MAX_HEIGHT: f32 = 260.0;

/// Persistent UI state for a [`PluginSimpleView`].
pub struct PluginSimpleState {
    pub viewport: ViewportState,
    pub pixels: Option<Pixels>,
    pub size_px: Option<[u32; 2]>,
    pub has_alpha: bool,
    pub footer_scroll: Bar,
}

impl std::fmt::Debug for PluginSimpleState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginSimpleState")
            .field("viewport", &self.viewport)
            .field("has_pixels", &self.pixels.is_some())
            .field("size_px", &self.size_px)
            .field("has_alpha", &self.has_alpha)
            .finish_non_exhaustive()
    }
}

impl Default for PluginSimpleState {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginSimpleState {
    #[must_use]
    pub fn new() -> Self {
        Self {
            viewport: ViewportState::default(),
            pixels: None,
            size_px: None,
            has_alpha: true,
            footer_scroll: Bar::new(),
        }
    }

    /// Sets the decoded image buffer and informs the pan/zoom [`ViewportState`] of its size.
    pub fn set_image(&mut self, pixels: Pixels, size: [u32; 2], has_alpha: bool) {
        self.pixels = Some(pixels);
        self.size_px = Some(size);
        self.has_alpha = has_alpha;
        self.viewport
            .set_content(Some([size[0] as f32, size[1] as f32]));
    }

    /// Clears any loaded image buffer and resets the viewport content size.
    pub fn clear_image(&mut self) {
        self.pixels = None;
        self.size_px = None;
        self.has_alpha = false;
        self.viewport.set_content(None);
    }

    /// Resets all viewport, pixel, and scrollbar state for a new file.
    pub fn reset(&mut self) {
        self.clear_image();
        self.viewport = ViewportState::default();
        self.footer_scroll.release();
    }
}

/// Localized labels supplied by the host for [`PluginSimpleView`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PluginSimpleLabels {
    /// Accessible name and icon-button tooltip for copyable metadata rows.
    pub copy_value: String,
    /// Accessible fallback name when a [`SimpleImage`] has no caption.
    pub image_alt: String,
    /// Dimensions formatter passed to [`ImageView`].
    pub image_labels: ImageLabels,
}

impl Default for PluginSimpleLabels {
    fn default() -> Self {
        Self {
            copy_value: "Copy value".into(),
            image_alt: "Plugin preview".into(),
            image_labels: ImageLabels::default(),
        }
    }
}

/// Interactive intents emitted by [`PluginSimpleView`].
#[derive(Clone, Debug, PartialEq)]
pub enum PluginSimpleIntent {
    /// Quick action button pressed in the metadata footer.
    Action { handler: String, payload: Value },
    /// Copy button pressed on a copyable [`InfoEntry`].
    CopyValue(String),
}

type GetState<S> = fn(&S) -> &PluginSimpleState;
type GetStateMut<S> = fn(&mut S) -> &mut PluginSimpleState;
type IntentFn<S> = Rc<dyn Fn(&mut S, PluginSimpleIntent, &mut Tx)>;

/// Accessor-driven viewer for a Tier 1 [`SimplePreview`].
pub struct PluginSimpleView<'a, S> {
    preview: &'a SimplePreview,
    get: GetState<S>,
    get_mut: GetStateMut<S>,
    key: String,
    labels: PluginSimpleLabels,
    drag: Option<(Dnd<S>, DragSource<S>)>,
    intent: Option<IntentFn<S>>,
}

impl<'a, S: 'static> PluginSimpleView<'a, S> {
    #[must_use]
    pub fn new(preview: &'a SimplePreview, get: GetState<S>, get_mut: GetStateMut<S>) -> Self {
        Self {
            preview,
            get,
            get_mut,
            key: "plugin-simple".into(),
            labels: PluginSimpleLabels::default(),
            drag: None,
            intent: None,
        }
    }

    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    #[must_use]
    pub fn labels(mut self, labels: PluginSimpleLabels) -> Self {
        self.labels = labels;
        self
    }

    #[must_use]
    pub fn drag_source(mut self, dnd: Dnd<S>, source: DragSource<S>) -> Self {
        self.drag = Some((dnd, source));
        self
    }

    #[must_use]
    pub fn on_intent(mut self, f: impl Fn(&mut S, PluginSimpleIntent, &mut Tx) + 'static) -> Self {
        self.intent = Some(Rc::new(f));
        self
    }

    pub fn build(self, s: &S, look: &Look, cx: &mut Cx<S>) -> El {
        let st = (self.get)(s);
        let has_metadata = !self.preview.badges.is_empty()
            || !self.preview.info.is_empty()
            || !self.preview.notices.is_empty()
            || !self.preview.actions.is_empty();

        let mut root = col()
            .key(self.key.clone())
            .w_full()
            .h_full()
            .min_w(0.0)
            .min_h(0.0);

        if let Some(img_spec) = &self.preview.image {
            let top = build_image_area(
                &self.key,
                img_spec,
                st,
                self.get_mut,
                &self.labels,
                self.drag,
                look,
                cx,
            );
            root = root.child(
                col()
                    .key(format!("{}-image-area", self.key))
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .child(top),
            );
            if has_metadata {
                root = root
                    .child(hairline(look.kit.c.border_muted))
                    .child(build_metadata_section(
                        &self.key,
                        self.preview,
                        st,
                        &self.labels,
                        &self.intent,
                        look,
                        false,
                    ));
            }
        } else if has_metadata {
            root = root.child(build_metadata_section(
                &self.key,
                self.preview,
                st,
                &self.labels,
                &self.intent,
                look,
                true,
            ));
        }
        root
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "bridges PluginSimpleView fields into native ImageView"
)]
fn build_image_area<S: 'static>(
    key: &str,
    img_spec: &SimpleImage,
    st: &PluginSimpleState,
    get_mut: GetStateMut<S>,
    labels: &PluginSimpleLabels,
    drag: Option<(Dnd<S>, DragSource<S>)>,
    look: &Look,
    cx: &mut Cx<S>,
) -> El {
    let caption = img_spec
        .caption
        .as_deref()
        .unwrap_or(labels.image_alt.as_str());

    if img_spec.zoomable {
        let mut iv = ImageView::new_with(&st.viewport, move |s: &mut S| &mut get_mut(s).viewport)
            .key(format!("{key}-img"))
            .name(caption)
            .transparent(st.has_alpha)
            .labels(labels.image_labels);
        if let Some(px) = &st.pixels {
            iv = iv.pixels(px);
        }
        if let Some(size) = st.size_px {
            iv = iv.size_px(size);
        }
        if let Some((dnd, source)) = drag {
            iv = iv.drag_source(dnd, source);
        }
        return iv.build(look, cx);
    }

    let mut frame = el()
        .key(format!("{key}-img-static"))
        .role("image")
        .label(caption.to_owned())
        .w_full()
        .grow(1.0)
        .min_h(0.0);
    if let Some(px) = &st.pixels {
        frame = frame.pixels_fit(px, surface_fit(img_spec.fit));
    }
    let mut box_col = col()
        .w_full()
        .h_full()
        .min_h(0.0)
        .padding(look.space.lg)
        .gap(look.space.sm)
        .child(frame);
    if let Some(cap) = img_spec.caption.as_deref() {
        box_col = box_col.child(
            text(cap.to_owned())
                .key(format!("{key}-caption"))
                .font(look.kit.ty.small)
                .color(look.kit.c.text_muted)
                .truncate_middle()
                .a11y_hidden(),
        );
    }
    box_col
}

fn build_metadata_section<S: 'static>(
    key: &str,
    preview: &SimplePreview,
    st: &PluginSimpleState,
    labels: &PluginSimpleLabels,
    intent: &Option<IntentFn<S>>,
    look: &Look,
    full_body: bool,
) -> El {
    let mut body = col()
        .key(format!("{key}-meta-content"))
        .w_full()
        .px(look.space.xl)
        .py(look.space.lg)
        .gap(look.space.md);

    if !preview.badges.is_empty() {
        body = body.child(build_badges(key, &preview.badges, look));
    }
    if !preview.notices.is_empty() {
        body = body.child(build_notices(key, &preview.notices, look));
    }
    if !preview.info.is_empty() {
        body = body.child(build_info_rows(key, &preview.info, labels, intent, look));
    }
    if !preview.actions.is_empty() {
        body = body.child(build_actions(key, &preview.actions, intent, look));
    }

    let scroll_key = format!("{key}-meta-scroll");
    let watch = st.footer_scroll.watch();
    let viewport = col()
        .key(scroll_key.clone())
        .w_full()
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(watch)
        .child(body);
    let bar =
        st.footer_scroll
            .build::<S>(&format!("{key}-meta-bar"), &scroll_key, BarLook::app(look));
    let scrollable = st.footer_scroll.area(overlay(viewport, [bar]));

    let mut shell = col()
        .key(format!("{key}-meta"))
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(look.kit.c.layer_01)
        .child(scrollable);
    if full_body {
        shell = shell.grow(1.0).h_full();
    } else {
        shell = shell.max_h(FOOTER_MAX_HEIGHT);
    }
    shell
}

fn build_badges(key: &str, badges: &[PreviewBadge], look: &Look) -> El {
    let mut strip = row()
        .key(format!("{key}-badges"))
        .w_full()
        .flex_wrap()
        .gap(look.space.xs);
    for (idx, badge) in badges.iter().enumerate() {
        let (fill, border, ink) = badge_colors(badge.tone, look);
        let mut pill = row()
            .key(format!("{key}-badge-{idx}"))
            .items_center()
            .gap(look.space.xs)
            .px(look.space.sm)
            .py(look.space.xxs)
            .radius(look.round(999.0))
            .fill(fill)
            .border(1.0, border);
        if let Some(icon_name) = badge.icon.as_deref()
            && let Some(glyph) = resolve_named_icon(icon_name, look)
        {
            pill = pill.child(icon(glyph, look.icon_size.sm).color(ink).a11y_hidden());
        }
        pill = pill.child(
            text(badge.label.clone())
                .font(look.kit.ty.small_medium)
                .color(ink),
        );
        strip = strip.child(pill);
    }
    strip
}

fn build_notices(key: &str, notices: &[String], look: &Look) -> El {
    let c = &look.kit.c;
    let mut stack = col()
        .key(format!("{key}-notices"))
        .w_full()
        .gap(look.space.xs);
    for (idx, notice) in notices.iter().enumerate() {
        stack = stack.child(
            row()
                .key(format!("{key}-notice-{idx}"))
                .w_full()
                .items_center()
                .gap(look.space.sm)
                .px(look.space.md)
                .py(look.space.sm)
                .radius(look.round(6.0))
                .fill(c.info.bg)
                .border(1.0, c.info.border)
                .child(
                    icon(look.icon(IconName::Info), look.icon_size.sm)
                        .color(c.info.icon)
                        .a11y_hidden(),
                )
                .child(
                    text(notice.clone())
                        .font(look.kit.ty.small)
                        .color(c.text_base)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        );
    }
    stack
}

fn build_info_rows<S: 'static>(
    key: &str,
    rows: &[InfoEntry],
    labels: &PluginSimpleLabels,
    intent: &Option<IntentFn<S>>,
    look: &Look,
) -> El {
    let heading_offset = ((strata_kit::typography::line_of(look.kit.ty.ui)
        - strata_kit::typography::line_of(look.ty.heading))
        * 0.5)
        .max(0.0);
    let children = rows
        .iter()
        .enumerate()
        .map(|(idx, entry)| build_info_row(key, idx, entry, heading_offset, labels, intent, look));
    col()
        .key(format!("{key}-info"))
        .w_full()
        .gap(look.space.xs)
        .children(children)
}

fn build_info_row<S: 'static>(
    key: &str,
    idx: usize,
    entry: &InfoEntry,
    heading_offset: f32,
    labels: &PluginSimpleLabels,
    intent: &Option<IntentFn<S>>,
    look: &Look,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let font = if entry.monospace {
        kit.ty.mono
    } else {
        kit.ty.ui
    };
    let mut line = row()
        .key(format!("{key}-info-{idx}"))
        .w_full()
        .gap(look.space.md)
        .items_start()
        .child(
            text(entry.label.clone())
                .label(entry.label.clone())
                .font(look.ty.heading)
                .color(c.text_muted)
                .w(LABEL_WIDTH)
                .mt(heading_offset),
        )
        .child(
            text(keep_words_whole(&entry.value))
                .label(entry.value.clone())
                .description(entry.label.clone())
                .font(font)
                .color(c.text_base)
                .selectable(true)
                .selection_color(kit.selection())
                .grow(1.0)
                .min_w(0.0)
                .wrap(),
        );
    if entry.copyable {
        line = line.child(build_copy_button(
            format!("{key}-info-{idx}-copy"),
            entry.value.clone(),
            labels.copy_value.clone(),
            intent,
            look,
        ));
    }
    line
}

fn build_copy_button<S: 'static>(
    button_key: String,
    value: String,
    copy_tip: String,
    intent: &Option<IntentFn<S>>,
    look: &Look,
) -> El {
    let c = &look.kit.c;
    let emit_fn = intent.clone();
    el().key(button_key)
        .role("button")
        .label(copy_tip.clone())
        .help(copy_tip)
        .size(look.frame.control, look.frame.control)
        .radius(look.round(6.0))
        .center()
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover(c.hover)
        .press(c.pressed)
        .focus_ring(2.0, 0.0, c.border_focus)
        .press_on_return()
        .on_press_tx(move |s: &mut S, tx: &mut Tx| {
            if let Some(emit) = &emit_fn {
                emit(s, PluginSimpleIntent::CopyValue(value.clone()), tx);
            }
        })
        .child(
            icon(look.icon(IconName::Copy), look.icon_size.sm)
                .color(c.icon_muted)
                .a11y_hidden(),
        )
}

fn build_actions<S: 'static>(
    key: &str,
    actions: &[SimpleAction],
    intent: &Option<IntentFn<S>>,
    look: &Look,
) -> El {
    let buttons = actions
        .iter()
        .enumerate()
        .map(|(idx, act)| build_action_button(key, idx, act, intent, look));
    row()
        .key(format!("{key}-actions"))
        .w_full()
        .flex_wrap()
        .gap(look.space.sm)
        .children(buttons)
}

fn build_action_button<S: 'static>(
    key: &str,
    idx: usize,
    act: &SimpleAction,
    intent: &Option<IntentFn<S>>,
    look: &Look,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (fill, hover, border, ink) = action_palette(act.variant, look);
    let radius = match act.variant {
        ButtonVariant::Pill => look.round(999.0),
        _ => look.round(6.0),
    };
    let mut btn = row()
        .key(format!("{key}-action-{idx}"))
        .role("button")
        .label(act.label.clone())
        .items_center()
        .justify_center()
        .gap(look.space.xs)
        .px(look.space.md)
        .py(look.space.xs)
        .min_h(look.frame.control + look.space.xs)
        .radius(radius)
        .fill(fill)
        .border(1.0, border)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover(hover)
        .press(c.pressed)
        .focus_ring(2.0, 1.0, c.border_focus)
        .press_on_return();
    if let Some(icon_name) = act.icon.as_deref()
        && let Some(glyph) = resolve_named_icon(icon_name, look)
    {
        btn = btn.child(icon(glyph, look.icon_size.sm).color(ink).a11y_hidden());
    }
    btn = btn.child(
        text(act.label.clone())
            .font(kit.ty.ui_compact)
            .color(ink)
            .a11y_hidden(),
    );
    let emit_fn = intent.clone();
    let handler = act.action.handler.clone();
    let payload = act.action.payload.clone().unwrap_or(Value::Null);
    btn.on_press_tx(move |s: &mut S, tx: &mut Tx| {
        if let Some(emit) = &emit_fn {
            emit(
                s,
                PluginSimpleIntent::Action {
                    handler: handler.clone(),
                    payload: payload.clone(),
                },
                tx,
            );
        }
    })
}

fn action_palette(variant: ButtonVariant, look: &Look) -> (Color, Color, Color, Color) {
    let kit = &look.kit;
    let c = &kit.c;
    match variant {
        ButtonVariant::Default | ButtonVariant::Pill => {
            (look.fill.muted, c.hover, c.border_base, c.text_base)
        }
        ButtonVariant::Primary => (
            c.bg_accent,
            kit.alpha(c.bg_accent, 0.85),
            c.bg_accent,
            look.ink_on(c.bg_accent),
        ),
        ButtonVariant::Ghost => (Color::TRANSPARENT, c.hover, Color::TRANSPARENT, c.text_base),
        ButtonVariant::Danger => (c.danger.bg, c.hover, c.danger.border, c.danger.fg),
    }
}
