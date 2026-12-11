// SPDX-License-Identifier: MIT

use rune::{Cx, El, KeyEvent, Pixels, Tx, col, row, text};
use rune_kit::{IconButton, IconButtonVariant};
use strata_kit::{icons::IconName, look::Look};

use crate::contract::{Dnd, DragSource};
use crate::viewers::viewport::{
    Labels, Turn, Viewport, ViewportState, ZoomKey, ZoomReport, zoom_key,
};

/// The words the image view shows and reads.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ImageLabels {
    /// "1200 × 800".
    pub dimensions: fn([u32; 2]) -> String,
    /// The zoom level read to assistive technology, as [`Labels::level`].
    pub level: fn(f32) -> String,
}

impl Default for ImageLabels {
    fn default() -> Self {
        ImageLabels {
            dimensions: |[w, h]| format!("{w} × {h}"),
            level: Labels::default().level,
        }
    }
}

type ZoomFn<S> = Box<dyn Fn(&mut S, ZoomReport, &mut Tx)>;

/// Optional controls for images whose pixels can be turned in the viewport.
pub struct RotationLabels {
    pub left: String,
    pub right: String,
    pub reset: String,
}

/// The image view: `ImageView::new(&s.image, access) … .build(look, cx)`. It fills its parent.
pub struct ImageView<'a, S> {
    state: &'a ViewportState,
    access: fn(&mut S) -> &mut ViewportState,
    key: String,
    pixels: Option<&'a Pixels>,
    name: String,
    size_px: Option<[u32; 2]>,
    transparent: bool,
    labels: ImageLabels,
    on_zoom: Option<ZoomFn<S>>,
    rotation: Option<RotationLabels>,
    keys: fn(&KeyEvent) -> Option<ZoomKey>,
    drag: Option<(Dnd<S>, DragSource<S>)>,
}

impl<'a, S: 'static> ImageView<'a, S> {
    pub fn new(state: &'a ViewportState, access: fn(&mut S) -> &mut ViewportState) -> Self {
        ImageView {
            state,
            access,
            key: "image".into(),
            pixels: None,
            name: String::new(),
            size_px: None,
            transparent: true,
            labels: ImageLabels::default(),
            on_zoom: None,
            rotation: None,
            keys: zoom_key,
            drag: None,
        }
    }

    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    pub fn pixels(mut self, pixels: &'a Pixels) -> Self {
        self.pixels = Some(pixels);
        self
    }

    /// The file's display name: the caption, and the picture's accessible name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// The image's size in pixels, as the decoder reported it.
    pub fn size_px(mut self, size: [u32; 2]) -> Self {
        self.size_px = Some(size);
        self
    }

    /// Whether a checkerboard shows behind the image (on unless set).
    pub fn transparent(mut self, on: bool) -> Self {
        self.transparent = on;
        self
    }

    pub fn labels(mut self, labels: ImageLabels) -> Self {
        self.labels = labels;
        self
    }

    pub fn rotation(mut self, labels: RotationLabels) -> Self {
        self.rotation = Some(labels);
        self
    }

    /// As [`Viewport::on_zoom`]: a sharper render for the new level, say.
    pub fn on_zoom(mut self, f: impl Fn(&mut S, ZoomReport, &mut Tx) + 'static) -> Self {
        self.on_zoom = Some(Box::new(f));
        self
    }

    /// As [`Viewport::zoom_keys`].
    pub fn zoom_keys(mut self, keys: fn(&KeyEvent) -> Option<ZoomKey>) -> Self {
        self.keys = keys;
        self
    }

    /// As [`Viewport::drag_source`].
    pub fn drag_source(mut self, dnd: Dnd<S>, source: DragSource<S>) -> Self {
        self.drag = Some((dnd, source));
        self
    }

    pub fn build(mut self, look: &Look, cx: &mut Cx<S>) -> El {
        let rotation = self.rotation_controls(look, look.animations && !cx.is_reduced_motion());
        let dimensions = self.size_px.map(self.labels.dimensions);
        let mut viewport = Viewport::new(self.state, self.access)
            .key(format!("{}-picture", self.key))
            .label(self.name.clone())
            .transparent(self.transparent)
            .labels(Labels {
                level: self.labels.level,
            })
            .zoom_keys(self.keys);
        if let Some(px) = self.pixels {
            viewport = viewport.pixels(px);
        }
        if let Some(f) = self.on_zoom {
            viewport = viewport.on_zoom(f);
        }
        if let Some((dnd, source)) = self.drag {
            viewport = viewport.drag_source(dnd, source);
        }
        let mut picture = viewport.build(look, cx);
        if let Some(d) = &dimensions {
            picture = picture.description(d.clone());
        }
        let caption = image_caption(&self.key, self.name, dimensions, look);
        let footer = row()
            .w_full()
            .px(look.space.xl)
            .py(look.space.md)
            .gap(look.space.sm)
            .center_y();
        let footer = if let Some(controls) = rotation {
            footer
                .child(caption.grow(1.0).min_w(0.0).items_start())
                .child(controls)
        } else {
            footer.child(caption.w_full())
        };
        col()
            .key(self.key)
            .w_full()
            .h_full()
            .min_h(0.0)
            .child(
                col()
                    .w_full()
                    .grow(1.0)
                    .min_h(0.0)
                    .padding(look.space.lg)
                    .child(picture),
            )
            .child(footer)
    }

    fn rotation_controls(&mut self, look: &Look, animate: bool) -> Option<El> {
        let labels = self.rotation.take()?;
        let access = self.access;
        let button = |suffix: &str, name: String, icon: IconName, turn: Turn| {
            IconButton::new(look.icon(icon))
                .variant(IconButtonVariant::Ghost)
                .help(name)
                .disabled(matches!(turn, Turn::Reset) && !self.state.picture_is_rotated())
                .on_press_tx(move |state: &mut S, tx| {
                    access(state).turn_picture(turn, animate, tx);
                })
                .build(&look.kit)
                .key(format!("{}-{suffix}", self.key))
        };
        let pair = row()
            .gap(look.space.xxs)
            .child(button(
                "rotate-left",
                labels.left,
                IconName::RotateLeft,
                Turn::Left,
            ))
            .child(button(
                "rotate-right",
                labels.right,
                IconName::Rotate,
                Turn::Right,
            ));
        let reset = button(
            "reset-orientation",
            labels.reset,
            IconName::Undo,
            Turn::Reset,
        );
        Some(row().gap(look.space.sm).child(pair).child(reset))
    }
}

fn image_caption(key: &str, name: String, dimensions: Option<String>, look: &Look) -> El {
    let k = &look.kit;
    let caption = col()
        .key(format!("{key}-caption"))
        .gap(look.space.xxs)
        .items_center()
        .child(
            text(name)
                .key(format!("{key}-name"))
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .truncate_middle()
                .a11y_hidden(),
        );
    if let Some(d) = dimensions {
        caption.child(
            text(d)
                .key(format!("{key}-dimensions"))
                .font(k.ty.small)
                .color(k.c.text_muted)
                .a11y_hidden(),
        )
    } else {
        caption
    }
}
