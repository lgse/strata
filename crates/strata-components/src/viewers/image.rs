// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Cx, El, KeyEvent, Pixels, Tx, col, text};
use strata_kit::look::Look;

use crate::contract::{Dnd, DragSource};
use crate::viewers::viewport::{Labels, Viewport, ViewportState, ZoomKey, ZoomReport, zoom_key};

/// The words the image view reads.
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
type AccessFn<S> = Rc<dyn Fn(&mut S) -> &mut ViewportState>;

/// The image view: `ImageView::new(&s.image, access) … .build(look, cx)`. It fills its parent.
pub struct ImageView<'a, S> {
    state: &'a ViewportState,
    access: AccessFn<S>,
    key: String,
    pixels: Option<&'a Pixels>,
    name: String,
    size_px: Option<[u32; 2]>,
    size_caption: bool,
    transparent: bool,
    labels: ImageLabels,
    on_zoom: Option<ZoomFn<S>>,
    keys: fn(&KeyEvent) -> Option<ZoomKey>,
    drag: Option<(Dnd<S>, DragSource<S>)>,
}

impl<'a, S: 'static> ImageView<'a, S> {
    pub fn new(state: &'a ViewportState, access: fn(&mut S) -> &mut ViewportState) -> Self {
        Self::new_with(state, access)
    }

    pub(crate) fn new_with(
        state: &'a ViewportState,
        access: impl Fn(&mut S) -> &mut ViewportState + 'static,
    ) -> Self {
        ImageView {
            state,
            access: Rc::new(access),
            key: "image".into(),
            pixels: None,
            name: String::new(),
            size_px: None,
            size_caption: true,
            transparent: true,
            labels: ImageLabels::default(),
            on_zoom: None,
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

    /// The file's display name: the picture's accessible name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// The image's size in pixels, as the decoder reported it.
    pub fn size_px(mut self, size: [u32; 2]) -> Self {
        self.size_px = Some(size);
        self
    }

    /// Whether the size also shows under the picture (on unless set). A plugin's picture need not
    /// be the file's own, and the plugin says what it shows.
    pub(crate) fn size_caption(mut self, on: bool) -> Self {
        self.size_caption = on;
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

    pub fn build(self, look: &Look, cx: &mut Cx<S>) -> El {
        let access = self.access;
        let mut viewport = Viewport::new_with(self.state, move |s| access(s))
            .key(format!("{}-picture", self.key))
            .label(self.name)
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
        let dimensions = self.size_px.map(self.labels.dimensions);
        if let Some(d) = &dimensions {
            picture = picture.description(d.clone());
        }
        let mut view = col()
            .key(self.key.clone())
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
            );
        if let Some(d) = dimensions.filter(|_| self.size_caption) {
            view = view.child(
                col()
                    .w_full()
                    .px(look.space.xl)
                    .py(look.space.md)
                    .items_center()
                    .child(
                        text(d)
                            .key(format!("{}-dimensions", self.key))
                            .font(look.kit.ty.small)
                            .color(look.kit.c.text_muted)
                            .a11y_hidden(),
                    ),
            );
        }
        view
    }
}
