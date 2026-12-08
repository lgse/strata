// SPDX-License-Identifier: MIT

//! Non-modal popovers and menus over a full-window dismiss scrim.
//!
//! Uses a scrim instead of `El::modal` so the background stays visible to assistive technology,
//! focus moving outside autohides the popover, and an outside wheel scrolls only the listing via
//! `El::wheel_scrolls` (Rune chains wheel scrolling up ancestors only).

use std::borrow::Cow;

use rune::{El, KeyEvent, PointerPress, Tx, WheelEvent, col, el};
use rune_kit::{Placement, popover, scroll_bar};
use strata_desktop::keys::{
    KeyPress,
    bindings::{DOWN, END_KEY, ESCAPE_ANY, FOCUS_NEXT, FOCUS_PREVIOUS, HOME_KEY, UP},
};
use strata_kit::look::Look;

use crate::{
    App,
    commands::{self, Situation},
    slots::Frame,
};

#[cfg(doc)]
use crate::commands::Holds;

/// A plain popover's surface, mounted in the layer while its part says it is open.
pub(crate) struct Plain {
    /// The surface's key; the scrim is keyed after it.
    pub(crate) key: &'static str,
    pub(crate) anchor: String,
    /// A plain popover or a menu, which differ in their keys and their role.
    pub(crate) kind: Kind,
    /// The accessible name of the surface (a dialog).
    pub(crate) label: String,
    /// Minimum surface width in points; `anchored_fit` lowers it when the viewport is narrower.
    pub(crate) min_width: f32,
    /// The keys of its controls, in order: Tab, Shift+Tab, Up and Down move through them.
    pub(crate) stops: Vec<Cow<'static, str>>,
    /// Those of [`Self::stops`] that take Up and Down themselves, such as a slider.
    pub(crate) own_arrows: &'static [&'static str],
    pub(crate) listing: Option<&'static str>,
    pub(crate) viewports: Vec<String>,
    /// Closes the popover: the part's own state.
    pub(crate) close: fn(&mut App),
    /// The popover this one was opened from, if any: an outside press or wheel closes it too.
    pub(crate) parent: Option<Parent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Dialog,
    Menu,
}

#[derive(Clone, Copy)]
pub(crate) struct Parent {
    pub(crate) close: fn(&mut App),
    pub(crate) anchor: &'static str,
}

impl Plain {
    /// Pushes the scrim and the surface around `body` onto the layer.
    pub(crate) fn build(self, look: &Look, body: El, frame: &mut Frame<'_, App>) {
        let kit = &look.kit;
        let listing = self.listing.and_then(|key| frame.cx.window_layout(key));
        let closes = Closes {
            own: self.close,
            parent: self.parent.map(|parent| parent.close),
            anchor: self
                .parent
                .map_or_else(|| self.anchor.clone(), |parent| parent.anchor.to_owned()),
        };
        let viewports = self
            .viewports
            .iter()
            .filter_map(|path| Some((path.clone(), frame.cx.window_layout(path)?)))
            .collect();
        frame
            .layer
            .push(scrim(self.key, listing, viewports, closes));
        let (surface_key, close, stops, own_arrows, kind) =
            (self.key, self.close, self.stops, self.own_arrows, self.kind);
        let role = match kind {
            Kind::Dialog => "dialog",
            Kind::Menu => "menu",
        };
        let scroll = scroll_bar(
            kit,
            &format!("{surface_key}-scroll-area"),
            "scroll",
            popover::fit_scroll(body),
        )
        .w_full()
        .shrink()
        .min_h(0.0)
        .clip_rounded(kit.radius.lg);
        let mut frame_body = col()
            .key(surface_key)
            .role(role)
            .label(self.label)
            .min_h(0.0)
            .items_stretch()
            .focusable(kind == Kind::Menu)
            .focus_return(self.anchor.clone())
            .on_key(
                move |app: &mut App, event: &KeyEvent, tx: &mut Tx| match kind {
                    Kind::Dialog => keyed(
                        app,
                        event,
                        tx,
                        DialogKeys {
                            surface: surface_key,
                            close,
                            stops: &stops,
                            own_arrows,
                        },
                    ),
                    Kind::Menu => menu_keyed(
                        app,
                        event,
                        tx,
                        MenuKeys {
                            surface: surface_key,
                            close,
                            stops: &stops,
                        },
                    ),
                },
            )
            .preserve_focus_on_press(true)
            .on_press(|_: &mut App| {})
            .on_wheel(|_: &mut App, wheel: WheelEvent, _: &mut Tx| wheel.mods.ctrl)
            .child(scroll);
        if self.min_width > 0.0 {
            frame_body = frame_body.min_w(self.min_width);
        }
        let mut surface = strata_kit::transparency::raised_popover(look, frame_body, kit.radius.lg)
            .border(1.0, look.transparency.frosted_border(kit.c.border_base));
        if look.glow.on {
            surface = surface.shadow(
                0.0,
                look.glow.radius,
                look.glow.color.alpha(look.glow.opacity),
            );
        }
        frame.layer.push(popover::anchored(
            kit,
            surface,
            &self.anchor,
            Placement::Bottom,
            look.space.xs,
        ));
    }
}

#[derive(Clone)]
struct Closes {
    own: fn(&mut App),
    parent: Option<fn(&mut App)>,
    anchor: String,
}

impl Closes {
    fn close(&self, app: &mut App, tx: &mut Tx) {
        (self.own)(app);
        if let Some(parent) = self.parent {
            parent(app);
        }
        tx.return_focus(&self.anchor, false);
    }
}

fn scrim(
    key: &str,
    listing: Option<[f32; 4]>,
    viewports: Vec<(String, [f32; 4])>,
    closes: Closes,
) -> El {
    let (on_secondary, on_wheel) = (closes.clone(), closes.clone());
    el().key(format!("{key}-scrim"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .a11y_hidden()
        .on_background_press_tx(move |app: &mut App, tx: &mut Tx| closes.close(app, tx))
        .on_secondary_press(move |app: &mut App, _: PointerPress, tx: &mut Tx| {
            on_secondary.close(app, tx);
        })
        .on_wheel(move |app: &mut App, wheel: WheelEvent, tx: &mut Tx| {
            on_wheel.close(app, tx);
            !listing.is_some_and(|rect| inside(rect, wheel.x, wheel.y))
        })
        .children(
            viewports
                .into_iter()
                .map(|(path, rect)| hand_off(path, rect)),
        )
}

fn hand_off(path: String, [x, y, w, h]: [f32; 4]) -> El {
    el().absolute(x, y)
        .w(w)
        .h(h)
        .wheel_scrolls(path)
        .on_wheel(|_: &mut App, _: WheelEvent, _: &mut Tx| false)
}

fn inside([x, y, w, h]: [f32; 4], px: f32, py: f32) -> bool {
    px >= x && py >= y && px < x + w && py < y + h
}

pub(crate) fn focus_left<S: AsRef<str>>(
    tx: &Tx,
    anchor: &str,
    stops: &[S],
    child: &[&str],
) -> bool {
    tx.focused().is_some_and(|focused| {
        focused != anchor
            && !stops.iter().any(|stop| stop.as_ref() == focused)
            && !child.contains(&focused)
    })
}

struct DialogKeys<'a> {
    surface: &'static str,
    close: fn(&mut App),
    stops: &'a [Cow<'static, str>],
    own_arrows: &'static [&'static str],
}

struct MenuKeys<'a> {
    surface: &'static str,
    close: fn(&mut App),
    stops: &'a [Cow<'static, str>],
}

fn keyed(app: &mut App, event: &KeyEvent, tx: &mut Tx, keys: DialogKeys<'_>) -> bool {
    let at_ctx = Situation::of(app, tx);
    let press = commands::read(app, event, &at_ctx, tx).untyped();
    if press.is(ESCAPE_ANY) {
        (keys.close)(app);
        return true;
    }
    let Some(next) = dialog_next_stop(&press, tx.focused(), keys.stops, keys.own_arrows) else {
        return false;
    };
    let target = keys.stops[next].as_ref();
    tx.focus(target, true);
    tx.scroll_into_view_in(keys.surface, target);
    true
}

fn dialog_next_stop(
    press: &KeyPress,
    focused: Option<&str>,
    stops: &[Cow<'static, str>],
    own_arrows: &[&str],
) -> Option<usize> {
    let last = stops.len().checked_sub(1)?;
    let at = focused.and_then(|f| stops.iter().position(|stop| stop.as_ref() == f));
    if let Some(backward) = focus_tab_direction(press) {
        return Some(wrap_stop(at, last, backward));
    }
    let at = at.filter(|&i| !own_arrows.contains(&stops[i].as_ref()))?;
    clamp_arrow_stop(press, at, last)
}

fn focus_tab_direction(press: &KeyPress) -> Option<bool> {
    if press.is(FOCUS_NEXT) {
        Some(false)
    } else if press.is(FOCUS_PREVIOUS) {
        Some(true)
    } else {
        None
    }
}

fn wrap_stop(at: Option<usize>, last: usize, backward: bool) -> usize {
    match (at, backward) {
        (Some(i), false) if i == last => 0,
        (Some(i), false) => i + 1,
        (Some(0), true) | (None, true) => last,
        (Some(i), true) => i - 1,
        (None, false) => 0,
    }
}

fn clamp_arrow_stop(press: &KeyPress, at: usize, last: usize) -> Option<usize> {
    if press.is(DOWN) {
        Some((at + 1).min(last))
    } else if press.is(UP) {
        Some(at.saturating_sub(1))
    } else {
        None
    }
}

fn menu_keyed(app: &mut App, event: &KeyEvent, tx: &mut Tx, keys: MenuKeys<'_>) -> bool {
    let at_ctx = Situation::of(app, tx);
    let press = commands::read(app, event, &at_ctx, tx).untyped();
    if press.is(ESCAPE_ANY) {
        (keys.close)(app);
        return true;
    }
    let Some(step) = menu_step(&press) else {
        return false;
    };
    let Some(last) = keys.stops.len().checked_sub(1) else {
        return true;
    };
    let at = tx
        .focused()
        .and_then(|focused| keys.stops.iter().position(|stop| stop.as_ref() == focused));
    let next = match step {
        MenuStep::First => 0,
        MenuStep::Last => last,
        MenuStep::Next => wrap_stop(at, last, false),
        MenuStep::Back => wrap_stop(at, last, true),
    };
    let target = keys.stops[next].as_ref();
    tx.focus(target, true);
    tx.scroll_into_view_in(keys.surface, target);
    true
}

#[derive(Clone, Copy)]
enum MenuStep {
    Next,
    Back,
    First,
    Last,
}

fn menu_step(press: &KeyPress) -> Option<MenuStep> {
    if press.is(DOWN) || press.is(FOCUS_NEXT) {
        Some(MenuStep::Next)
    } else if press.is(UP) || press.is(FOCUS_PREVIOUS) {
        Some(MenuStep::Back)
    } else if press.is(HOME_KEY) {
        Some(MenuStep::First)
    } else if press.is(END_KEY) {
        Some(MenuStep::Last)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
