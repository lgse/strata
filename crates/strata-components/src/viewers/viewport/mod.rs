// SPDX-License-Identifier: MIT

mod checker;
mod rotation;
mod state;
pub mod zoom;

#[cfg(test)]
mod tests;

use std::rc::Rc;

use rune::{
    Cursor, Curve, Cx, Drag, El, KeyEvent, MagnifyEvent, Pixels, SurfaceFit, Tx, WheelEvent, el,
};
use strata_kit::look::Look;

use crate::contract::{Dnd, DragSource};
use rotation::PictureMotion;

pub use checker::checkerboard;
pub use state::ViewportState;
pub use zoom::{
    Mode, ZoomKey, ZoomLimits, ZoomReport, ctrl_zero_key, default_steps, no_keys, zoom_key,
};

/// How much input the viewport takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Interaction {
    /// Zoom, pan and the keys; focusable.
    #[default]
    Full,
    /// Shows the content in its mode and takes no input at all.
    Fixed,
}

/// When a primary drag pans (with [`Interaction::Full`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PanDrag {
    #[default]
    WhenOverflowing,
    /// Always: a drag never drags the file.
    Always,
    /// Never: drags are the host's; the wheel and the arrows still pan.
    Never,
}

/// The text the viewport shows assistive technology.
#[derive(Clone, Copy, Debug)]
pub struct Labels {
    /// The accessible value for a level (device pixels per content pixel): "56%".
    pub level: fn(f32) -> String,
}

impl Default for Labels {
    fn default() -> Labels {
        Labels {
            level: |level| format!("{:.0}%", level * 100.0),
        }
    }
}

/// Where content pixels land inside the content element, for [`Viewport::overlay`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContentMap {
    /// Layout points per content pixel at the current level.
    pub points_per_px: f32,
    /// The content's drawn size in points.
    pub size: [f32; 2],
}

impl ContentMap {
    /// The point for content pixel `px`, from the content's top-left corner.
    pub fn point(&self, px: [f32; 2]) -> [f32; 2] {
        [px[0] * self.points_per_px, px[1] * self.points_per_px]
    }

    /// The rect `[x, y, w, h]` for a rect in content pixels.
    pub fn rect(&self, px: [f32; 4]) -> [f32; 4] {
        let k = self.points_per_px;
        [px[0] * k, px[1] * k, px[2] * k, px[3] * k]
    }
}

type ZoomFn<S> = Rc<dyn Fn(&mut S, ZoomReport, &mut Tx)>;
type AccessFn<S> = Rc<dyn Fn(&mut S) -> &mut ViewportState>;
type OverlayFn<'a> = Box<dyn FnOnce(&ContentMap) -> El + 'a>;

pub struct Viewport<'a, S> {
    state: &'a ViewportState,
    access: AccessFn<S>,
    key: String,
    pixels: Option<&'a Pixels>,
    label: Option<String>,
    transparent: bool,
    interaction: Interaction,
    pan_drag: PanDrag,
    overlay: Option<OverlayFn<'a>>,
    on_zoom: Option<ZoomFn<S>>,
    labels: Labels,
    keys: fn(&KeyEvent) -> Option<ZoomKey>,
    drag: Option<(Dnd<S>, DragSource<S>)>,
}

impl<'a, S: 'static> Viewport<'a, S> {
    /// The viewport for `state`, which `access` finds in the app's state.
    pub fn new(state: &'a ViewportState, access: fn(&mut S) -> &mut ViewportState) -> Self {
        Self::new_with(state, access)
    }

    pub(crate) fn new_with(
        state: &'a ViewportState,
        access: impl Fn(&mut S) -> &mut ViewportState + 'static,
    ) -> Self {
        Viewport {
            state,
            access: Rc::new(access),
            key: "viewport".into(),
            pixels: None,
            label: None,
            transparent: false,
            interaction: Interaction::Full,
            pan_drag: PanDrag::WhenOverflowing,
            overlay: None,
            on_zoom: None,
            labels: Labels::default(),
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

    /// The image's accessible name: a file name, "Route preview".
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn transparent(mut self, on: bool) -> Self {
        self.transparent = on;
        self
    }

    pub fn interaction(mut self, interaction: Interaction) -> Self {
        self.interaction = interaction;
        self
    }

    pub fn pan_drag(mut self, pan_drag: PanDrag) -> Self {
        self.pan_drag = pan_drag;
        self
    }

    pub fn overlay(mut self, f: impl FnOnce(&ContentMap) -> El + 'a) -> Self {
        self.overlay = Some(Box::new(f));
        self
    }

    /// Called when the level changes, with where the content now draws.
    pub fn on_zoom(mut self, f: impl Fn(&mut S, ZoomReport, &mut Tx) + 'static) -> Self {
        self.on_zoom = Some(Rc::new(f));
        self
    }

    pub fn labels(mut self, labels: Labels) -> Self {
        self.labels = labels;
        self
    }

    /// Which keys zoom, reset and pan while the viewport has focus ([`zoom_key`] unless set).
    pub fn zoom_keys(mut self, keys: fn(&KeyEvent) -> Option<ZoomKey>) -> Self {
        self.keys = keys;
        self
    }

    pub fn drag_source(mut self, dnd: Dnd<S>, source: DragSource<S>) -> Self {
        self.drag = Some((dnd, source));
        self
    }

    pub fn build(self, look: &Look, cx: &mut Cx<S>) -> El {
        let Viewport {
            state: st,
            access,
            key,
            pixels,
            label,
            transparent,
            interaction,
            pan_drag,
            overlay,
            on_zoom,
            labels,
            keys,
            drag,
        } = self;
        // Handlers are built here, so each one carries the scale this frame draws at.
        let scale = cx.env().scale;
        let motion = if look.animations && !cx.is_reduced_motion() {
            st.picture_motion()
        } else {
            None
        };
        let full = interaction == Interaction::Full;
        let placed = match (st.frame(), st.content(), st.level_at(scale)) {
            (Some(frame), Some(content), Some(level)) => Some((frame, content, level)),
            _ => None,
        };

        let mut frame = el()
            .key(key.clone())
            .w_full()
            .h_full()
            .min_w(0.0)
            .min_h(0.0)
            .clip_soft(0.0)
            .instant_changes()
            // Centres the stand-in drawn before the first layout; the rest is pinned.
            .center()
            .role("image");
        if let Some(label) = label {
            frame = frame.label(label);
        }
        {
            let access = access.clone();
            let on_zoom = on_zoom.clone();
            frame = frame.on_layout_tx(move |s: &mut S, r: [f32; 4], tx: &mut Tx| {
                let st = access(s);
                let size = [r[2], r[3]];
                let scale = tx.scale();
                if st.frame() == Some(size) && st.scale() == scale {
                    // Only moved (a scroll or a sibling around it): nothing the view reads.
                    tx.live_only();
                    return;
                }
                let report = st.set_frame(size, scale);
                emit(&on_zoom, s, report, tx);
            });
        }

        match placed {
            Some((frame_size, content, level)) => {
                let drawn = zoom::drawn_size(content, level, scale);
                let fitted = pixels
                    .map(|px| st.orient(px.size().into()))
                    .filter(|&size| !aspect_matches(content, size))
                    .map(|size| fitted_size(drawn, size, scale));
                let placement = PicturePlacement { drawn, fitted };
                let backdrop_drawn = placement.visible();
                let visible = [
                    backdrop_drawn[0].min(frame_size[0]),
                    backdrop_drawn[1].min(frame_size[1]),
                ];
                if motion.is_none() && transparent && visible[0] > 0.0 && visible[1] > 0.0 {
                    frame = frame.child(checkerboard(format!("{key}-checker"), visible, look).pin(
                        Some((frame_size[0] - visible[0]) / 2.0),
                        Some((frame_size[1] - visible[1]) / 2.0),
                        None,
                        None,
                    ));
                }
                let map = ContentMap {
                    points_per_px: level / scale,
                    size: drawn,
                };
                let mut body = el()
                    .key(format!("{key}-content"))
                    .role("presentation")
                    .pin(
                        Some((frame_size[0] - drawn[0]) / 2.0),
                        Some((frame_size[1] - drawn[1]) / 2.0),
                        None,
                        None,
                    )
                    .size(drawn[0], drawn[1])
                    .live_offset(&st.live_pan);
                if let Some(px) = pixels {
                    body = if let Some(motion) = motion {
                        let upright = st.orient(placement.visible());
                        let checker = transparent
                            .then(|| checkerboard(format!("{key}-turned-checker"), upright, look));
                        body.child(animated_picture(
                            placement.centered(upright),
                            px,
                            motion,
                            checker,
                        ))
                    } else {
                        paint_picture(body, px, st, placement)
                    };
                }
                if let Some(overlay) = overlay {
                    body = body.child(
                        el().key(format!("{key}-overlay"))
                            .role("presentation")
                            .pin(Some(0.0), Some(0.0), None, None)
                            .size(drawn[0], drawn[1])
                            .child(overlay(&map)),
                    );
                }
                frame = frame.child(body);
                if full {
                    frame = frame.a11y_value((labels.level)(level));
                }
            }
            None if st.mode().is_fit() && !st.picture_is_rotated() => {
                if let (Some(px), Some(content)) = (pixels, st.content()) {
                    let mut stand_in = el()
                        .key(format!("{key}-content"))
                        .role("presentation")
                        .w_full()
                        .h_full()
                        .pixels_fit(px, SurfaceFit::Fit);
                    if let Some(cap) = st.mode().fit_cap() {
                        let scale = scale.max(f32::EPSILON);
                        stand_in = stand_in
                            .max_w(content[0] * cap / scale)
                            .max_h(content[1] * cap / scale);
                    }
                    frame = frame.child(stand_in);
                }
            }
            None => {}
        }

        let overflow = st.overflow();
        let pans = full
            && match pan_drag {
                PanDrag::Always => true,
                PanDrag::WhenOverflowing => overflow[0] || overflow[1],
                PanDrag::Never => false,
            };
        if !pans && let Some((dnd, source)) = drag {
            frame = dnd.drag_source_keyed(frame, key.clone(), source);
        }
        if !full {
            return frame;
        }
        frame = frame
            .focusable(true)
            .no_focus_ring()
            .on_key(key_handler(
                access.clone(),
                on_zoom.clone(),
                keys,
                scale,
                look.space.xxl,
            ))
            .on_wheel(wheel_handler(access.clone(), on_zoom.clone(), scale));
        let on_zoom_drag = on_zoom.clone();
        if cfg!(target_os = "macos") {
            frame = frame.on_magnify(magnify_handler(access.clone(), on_zoom, scale));
        }
        if pans {
            let access = access.clone();
            let on_zoom = on_zoom_drag;
            frame =
                frame
                    .cursor(Cursor::Grab)
                    .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
                        let rescaled = access(s).sync_scale(scale);
                        let commits = rescaled.is_some();
                        emit(&on_zoom, s, rescaled, tx);
                        access(s).drag(d);
                        if !commits {
                            tx.live_only();
                        }
                    });
        }
        frame
    }
}

struct PicturePlacement {
    drawn: [f32; 2],
    fitted: Option<[f32; 2]>,
}

impl PicturePlacement {
    fn visible(&self) -> [f32; 2] {
        self.fitted.unwrap_or(self.drawn)
    }

    /// The texture keeps its upright box even when Rune turns it around its centre.
    fn centered(&self, [w, h]: [f32; 2]) -> El {
        el().pin(
            Some((self.drawn[0] - w) / 2.0),
            Some((self.drawn[1] - h) / 2.0),
            None,
            None,
        )
        .size(w, h)
        .a11y_hidden()
    }
}

fn animated_picture(layer: El, pixels: &Pixels, motion: &PictureMotion, checker: Option<El>) -> El {
    let layer = layer.live_rotation(&motion.angle).live_scale(&motion.scale);
    if let Some(checker) = checker {
        layer.child(checker).child(
            el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .pixels(pixels),
        )
    } else {
        layer.pixels(pixels)
    }
}

fn paint_picture(body: El, pixels: &Pixels, state: &ViewportState, place: PicturePlacement) -> El {
    if !state.picture_is_rotated() {
        // Avoid letterboxing due to device-pixel rounding when the aspects already match.
        return if place.fitted.is_none() {
            body.pixels(pixels)
        } else {
            body.pixels_fit(pixels, SurfaceFit::Fit)
        };
    }
    body.child(
        place
            .centered(state.orient(place.visible()))
            .pixels(pixels)
            .rotate(state.rotation())
            .rotate_motion(Curve::Instant),
    )
}

/// Whether the texture dimensions match `content`'s aspect ratio within rounding.
fn aspect_matches(content: [f32; 2], [pw, ph]: [u32; 2]) -> bool {
    if pw == 0 || ph == 0 || content[0] <= 0.0 || content[1] <= 0.0 {
        return false;
    }
    let content_aspect = content[0] / content[1];
    let pixel_aspect = pw as f32 / ph as f32;
    (pixel_aspect - content_aspect).abs() <= content_aspect * 0.02
}

/// Largest device-pixel-floored size inside `bounds` preserving `pixels`'s aspect ratio.
fn fitted_size(bounds: [f32; 2], [pw, ph]: [u32; 2], scale: f32) -> [f32; 2] {
    if pw == 0 || ph == 0 || bounds[0] <= 0.0 || bounds[1] <= 0.0 {
        return bounds;
    }
    let s = scale.max(f32::EPSILON);
    let (bw, bh) = ((bounds[0] * s).floor() / s, (bounds[1] * s).floor() / s);
    if bw <= 0.0 || bh <= 0.0 {
        return [0.0, 0.0];
    }
    let (iw, ih) = (pw as f32, ph as f32);
    let k = (bw / iw).min(bh / ih);
    [((iw * k) * s).floor() / s, ((ih * k) * s).floor() / s]
}

fn emit<S>(f: &Option<ZoomFn<S>>, s: &mut S, report: Option<ZoomReport>, tx: &mut Tx) {
    if let (Some(f), Some(report)) = (f, report) {
        f(s, report, tx);
    }
}

fn key_handler<S: 'static>(
    access: AccessFn<S>,
    on_zoom: Option<ZoomFn<S>>,
    keys: fn(&KeyEvent) -> Option<ZoomKey>,
    scale: f32,
    step: f32,
) -> impl Fn(&mut S, &KeyEvent, &mut Tx) -> bool + 'static {
    move |s: &mut S, e: &KeyEvent, tx: &mut Tx| {
        let Some(k) = keys(e) else { return false };
        let st = access(s);
        let rescaled = st.sync_scale(scale);
        if st.level().is_none() {
            return false;
        }
        let take_anyway = rescaled.is_some();
        // A new scale changed the level: this event commits, whatever it does next.
        let rescaled = rescaled.is_some_and(|r| {
            emit(&on_zoom, s, Some(r), tx);
            true
        });
        let st = access(s);
        let report = match k {
            ZoomKey::In => st.zoom_step(1),
            ZoomKey::Out => st.zoom_step(-1),
            ZoomKey::Reset => st.reset(),
            ZoomKey::Pan(x, y) => {
                let o = st.overflow();
                let along = |on: bool, dir: i8| if on { -f32::from(dir) * step } else { 0.0 };
                let d = [along(o[0], x), along(o[1], y)];
                // At the edge already, the key passes on (to the listing, say).
                if !st.pan_by(d) {
                    return take_anyway;
                }
                if !rescaled {
                    tx.live_only();
                }
                return true;
            }
        };
        emit(&on_zoom, s, report, tx);
        true
    }
}

fn wheel_handler<S: 'static>(
    access: AccessFn<S>,
    on_zoom: Option<ZoomFn<S>>,
    scale: f32,
) -> impl Fn(&mut S, WheelEvent, &mut Tx) -> bool + 'static {
    move |s: &mut S, e: WheelEvent, tx: &mut Tx| {
        let st = access(s);
        let rescaled = st.sync_scale(scale);
        if st.level().is_none() {
            return false;
        }
        // A new scale changed the level: this event commits, whatever it does next.
        let rescaled = rescaled.is_some_and(|r| {
            emit(&on_zoom, s, Some(r), tx);
            true
        });
        let st = access(s);
        if e.mods.ctrl {
            // Ctrl+Shift+wheel is Strata's thumbnail size; Ctrl+Alt is nobody's here.
            if e.mods.shift || e.mods.alt {
                return false;
            }
            let report = st.zoom_by(zoom::wheel_factor(e.dy), Some([e.x, e.y]));
            emit(&on_zoom, s, report, tx);
            return true;
        }
        let o = st.overflow();
        let d = [if o[0] { e.dx } else { 0.0 }, if o[1] { e.dy } else { 0.0 }];
        if d == [0.0, 0.0] {
            // Nothing to pan that way: the scroll view around the viewport scrolls.
            return false;
        }
        st.pan_by(d);
        if !rescaled {
            tx.live_only();
        }
        true
    }
}

fn magnify_handler<S: 'static>(
    access: AccessFn<S>,
    on_zoom: Option<ZoomFn<S>>,
    scale: f32,
) -> impl Fn(&mut S, MagnifyEvent, &mut Tx) -> bool + 'static {
    move |s: &mut S, e: MagnifyEvent, tx: &mut Tx| {
        let st = access(s);
        let rescaled = st.sync_scale(scale);
        if st.level().is_none() {
            return false;
        }
        emit(&on_zoom, s, rescaled, tx);
        let st = access(s);
        let report = st.zoom_by(zoom::magnify_factor(e.delta), Some([e.x, e.y]));
        emit(&on_zoom, s, report, tx);
        true
    }
}
