// SPDX-License-Identifier: MIT

use rune::{
    Anim, Cursor, Curve, Easing, El, PointerButton, PointerEvent, ScrollSource, TextStyle, Tx,
    WheelEvent, col, el, icon, row, text,
};
use strata_kit::icons::IconName;

use super::build::{Ctx, crumb_key, route};
use super::data::{CRUMB_CHARS, Crumb, elide_middle};
use super::drops;
use super::intent::{LocationIntent, Via};
use super::state::COPIED_FOR;
use crate::contract::dnd::DropHover;
use crate::suggestions::pressed_inside;

const RING: f32 = 1.0;
/// GTK's `.breadcrumb` button: 5 px padding inside its 1 px border.
const CRUMB_PAD_X: f32 = 6.0;
/// GTK's buttons kept at least 16 px of content, centred.
const CRUMB_MIN_CONTENT: f32 = 16.0;
/// The current crumb is a label, without a button's border.
const CURRENT_PAD_X: f32 = 5.0;
/// The trail box's spacing between its children.
const TRAIL_GAP: f32 = 2.0;
/// `.breadcrumb-separator`'s side margins.
const SEP_MARGIN: f32 = 2.0;

/// GTK's crumbs: the interface font, hinted, in the edit entry's line box so the
/// glyphs keep their baseline when the trail turns into the entry.
fn crumb_font(look: &strata_kit::look::Look, em: f32, weight: f32) -> TextStyle {
    TextStyle {
        line_height: look.kit.ty.ui_compact.line_height,
        ..strata_kit::typography::gtk_ui(look.kit.ty.ui, em, weight)
    }
}

/// The Copy path button's reveal and hide fade: Strata's `transition: opacity 160ms ease-out`.
const COPY_FADE: Anim = Anim::new(Curve::tween(0.16, Easing::EASE_OUT));

/// The Copy path button's hover fill alpha: Strata's `background: alpha(@strata_accent, 0.15)`.
const COPY_HOVER_ALPHA: f32 = 0.15;

/// The strip's viewport key under the bar keyed `key`.
pub(crate) fn viewport_key(key: &str) -> String {
    format!("{key}-crumbs")
}

pub(super) fn view<S: 'static>(cx: &Ctx<'_, S>) -> El {
    let viewport = viewport_key(cx.key);
    let content = trail_content(cx, &viewport);
    let strip = scroll_strip(cx, &viewport, content);
    let bar_el =
        cx.state
            .bar
            .build::<S>(&format!("{}-crumbs-bar", cx.key), &viewport, cx.bar_look());
    let bar_row = crate::scroll::anchor(0.0, 0.0, bar_el);
    let column = col()
        .w_full()
        .h(cx.row())
        .min_w(0.0)
        .child(strip)
        .child(bar_row);
    cx.state.bar.area(column)
}

fn trail_content<S: 'static>(cx: &Ctx<'_, S>, viewport: &str) -> El {
    let look = cx.look;
    let crumbs = &cx.trail.crumbs;
    let n = crumbs.len();
    let mut content = row()
        .key(format!("{}-trail-{}", cx.key, cx.state.trail_generation()))
        .role("group")
        .label(cx.labels.crumbs.clone())
        .h(cx.row())
        .items_center();
    for (i, crumb) in crumbs.iter().enumerate() {
        content = content.child(if i + 1 == n {
            current(cx, crumb, n)
        } else {
            ancestor(cx, i, crumb)
        });
        if i + 1 < n && !crumb.joins_next {
            content = content.child(gap(cx, format!("sep-gap-{i}"))).child(
                row()
                    .key(format!("{}-sep-{i}", cx.key))
                    .h(cx.row())
                    .px(SEP_MARGIN)
                    .items_center()
                    .a11y_hidden()
                    .child(
                        text("/")
                            .font(crumb_font(look, 1.15, look.kit.ty.ui.weight))
                            .color(look.kit.c.text_weak),
                    ),
            );
        }
        if i + 1 < n {
            content = content.child(gap(cx, format!("gap-{i}")));
        }
    }
    // An observer leaves the space bare, so a drag from it still moves the window.
    let (space_access, space_emit, space_text) =
        (cx.access, cx.emit.clone(), cx.trail.text.clone());
    content = content.child(
        el().key(format!("{}-crumbs-space", cx.key))
            .grow(1.0)
            .min_w(look.space.xl)
            .h(cx.row())
            .a11y_hidden()
            .on_any_press(move |s: &mut S, button, p, tx: &mut Tx| {
                if button != PointerButton::Primary || !pressed_inside(&p) {
                    return;
                }
                let polled = space_access(s).begin_space_edit(&space_text, p.window_x, p.window_y);
                route(&space_emit, s, polled, tx);
            }),
    );
    let access = cx.access;
    let reveal_key = viewport.to_owned();
    content.on_layout_tx(move |s: &mut S, _, tx: &mut Tx| {
        let bar = access(s);
        if bar.take_reveal() || bar.should_follow_end() {
            bar.quiet_scroll.set(true);
            tx.scroll_to_x(reveal_key.clone(), f32::MAX);
        }
        tx.live_only();
    })
}

fn scroll_strip<S: 'static>(cx: &Ctx<'_, S>, viewport: &str, content: El) -> El {
    let access = cx.access;
    let (feed, pin, bar, quiet) = (
        cx.state.feed.clone(),
        cx.state.pin.clone(),
        cx.state.bar.clone(),
        cx.state.quiet_scroll.clone(),
    );
    let wheel_feed = cx.state.feed.clone();
    let wheel_quiet = cx.state.quiet_scroll.clone();
    let wheel_key = viewport.to_owned();
    let resize_key = viewport.to_owned();
    let menu_bottom = cx.menu_bottom();
    row()
        .key(viewport.to_owned())
        .w_full()
        .h(cx.row())
        .scroll_x()
        .scroll_edge_fade(cx.look.space.xl)
        .on_layout_tx(move |s: &mut S, rect, tx: &mut Tx| {
            let state = access(s);
            let width_changed = state.set_strip_width(rect[2]);
            if state.should_follow_end() || (width_changed && state.pin.is_pinned()) {
                state.quiet_scroll.set(true);
                tx.scroll_to_x(resize_key.clone(), f32::MAX);
            }
            if width_changed {
                tx.instant();
            } else {
                tx.live_only();
            }
        })
        .on_scroll_offset(move |p| {
            feed.set(p);
            pin.observe(p);
            let suppress = match p.source {
                ScrollSource::None => true,
                ScrollSource::Programmatic => quiet.replace(false),
                _ => {
                    quiet.set(false);
                    false
                }
            };
            if suppress {
                bar.follow_quiet(p);
            } else {
                bar.follow(p);
            }
        })
        .on_wheel(move |_: &mut S, ev: WheelEvent, tx: &mut Tx| {
            let p = wheel_feed.get();
            if ev.dy.abs() <= ev.dx.abs() || p.max[0] <= 0.0 {
                return false;
            }
            wheel_quiet.set(false);
            tx.scroll_to_x(
                wheel_key.clone(),
                (p.offset[0] - ev.dy).clamp(0.0, p.max[0]),
            );
            tx.live_only();
            true
        })
        .on_secondary_press_local(move |s: &mut S, p: PointerEvent, _: &mut Tx| {
            access(s).open_menu(p.window_x, p.window_y - p.y + menu_bottom);
        })
        .child(content)
}

fn gap<S: 'static>(cx: &Ctx<'_, S>, name: String) -> El {
    el().key(format!("{}-{name}", cx.key))
        .w(TRAIL_GAP)
        .h(cx.row())
        .a11y_hidden()
}

fn opens_the_entry<S: 'static>(cx: &Ctx<'_, S>) -> impl Fn(&mut S, &mut Tx) + 'static {
    let (access, emit, text) = (cx.access, cx.emit.clone(), cx.trail.text.clone());
    move |s: &mut S, tx: &mut Tx| {
        let polled = access(s).begin_edit(&text);
        route(&emit, s, polled, tx);
    }
}

fn ancestor<S: 'static>(cx: &Ctx<'_, S>, i: usize, crumb: &Crumb) -> El {
    let look = cx.look;
    let k = &look.kit;
    let hovered = matches!(cx.state.drop_hover(), Some((j, DropHover::Accepting)) if j == i);
    let mut button = row()
        .key(crumb_key(cx.key, i))
        .role("button")
        .label(crumb.label.clone())
        .description(crumb.description.clone())
        .focusable(true)
        .h(cx.row())
        .min_w(CRUMB_MIN_CONTENT + 2.0 * CRUMB_PAD_X)
        .px(CRUMB_PAD_X)
        .gap(look.space.xxs)
        .items_center()
        .justify_center()
        .radius(k.radius.sm)
        .cursor(Cursor::Pointer)
        .hover(look.fill.highlight)
        .press_scale(0.97)
        .focus_ring(RING, 0.0, k.c.border_focus);
    if let Some(badge) = crumb.badge {
        button = button.child(
            icon(look.icon(badge), look.icon_size.sm)
                .color(k.c.icon_accent)
                .a11y_hidden(),
        );
    }
    // Strata's crumbs are dim until the pointer or a drag is over them.
    let lit = hovered || cx.state.hovered_crumb() == Some(i);
    button = button.child(
        text(elide_middle(&crumb.label, CRUMB_CHARS).into_owned())
            .font(crumb_font(look, 1.0, k.ty.ui.weight))
            .color(if lit { k.c.text_base } else { k.c.text_weak })
            .a11y_hidden(),
    );
    if hovered {
        // Strata's drop look: the accent tint and an accent ring inside the edge.
        button = button
            .fill(look.fill.highlight)
            .outline(RING, -RING, k.c.border_focus);
    }
    ancestor_handlers(cx, button, i, &crumb.id)
}

fn ancestor_handlers<S: 'static>(cx: &Ctx<'_, S>, button: El, i: usize, id: &str) -> El {
    let press_id = id.to_owned();
    let emit = cx.emit.clone();
    let access = cx.access;
    let mut button = with_menu(cx, button, i)
        .press_on_return()
        .on_hover_change(move |s: &mut S, over: bool, _: &mut Tx| access(s).hover_crumb(i, over))
        .on_press(move |s: &mut S, tx: &mut Tx| {
            emit(
                s,
                LocationIntent::Open {
                    id: press_id.clone(),
                    via: Via::Click,
                },
                tx,
            );
        });
    if cx.open_in_new {
        let middle_id = id.to_owned();
        let middle_emit = cx.emit.clone();
        button = button.on_middle_press(move |s: &mut S, tx: &mut Tx| {
            let m = tx.mods();
            let id = middle_id.clone();
            let intent = if m.ctrl || m.shift {
                LocationIntent::OpenInNewWindow { id }
            } else {
                LocationIntent::OpenInNewTab { id }
            };
            middle_emit(s, intent, tx);
        });
    }
    cx.dnd
        .drop_zone_keyed(button, crumb_key(cx.key, i), drops::zone(cx, i, id))
}

fn with_menu<S: 'static>(cx: &Ctx<'_, S>, item: El, index: usize) -> El {
    let access = cx.access;
    let bottom = cx.menu_bottom();
    item.on_secondary_press_local(move |s: &mut S, p: PointerEvent, _: &mut Tx| {
        access(s).open_crumb_menu(p.window_x, p.window_y - p.y + bottom, index);
    })
}

fn copy_path_button<S: 'static>(cx: &Ctx<'_, S>, fade: Anim) -> El {
    let look = cx.look;
    let k = &look.kit;
    let copied = cx.state.copied();
    let label = if copied {
        cx.labels.copied.clone()
    } else {
        cx.labels.copy.clone()
    };
    let (access, emit) = (cx.access, cx.emit.clone());
    let icon_name = if copied {
        IconName::Check
    } else {
        IconName::Copy
    };
    let rest = if copied { 1.0 } else { 0.0 };
    row()
        .key(format!("{}-copy", cx.key))
        .role("button")
        .label(label.clone())
        .help(label)
        .focusable(true)
        .size(cx.row(), cx.row())
        .center()
        .radius(k.radius.sm)
        .cursor(Cursor::Pointer)
        .hover(k.alpha(k.c.bg_accent, COPY_HOVER_ALPHA))
        .hover_motion(fade, fade)
        .press(k.c.pressed)
        .focus_ring(RING, 0.0, k.c.border_focus)
        .group_opacity(rest, 1.0)
        .opacity_motion(fade)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            access(s).show_copied(tx.clock());
            // A window at rest polls only at the wakes it asked for.
            tx.wake_at(tx.clock() + COPIED_FOR);
            emit(s, LocationIntent::CopyPath, tx);
        })
        .press_on_return()
        .child(
            icon(look.icon(icon_name), look.icon_size.md)
                .key("icon")
                .color(k.c.icon_accent)
                .a11y_hidden(),
        )
}

/// Max width for the current crumb so it stays clear of the left edge fade and viewport
/// boundary while leaving room for the trailing Copy path button and end click target.
fn current_max_width<S>(cx: &Ctx<'_, S>, n: usize) -> Option<f32> {
    let strip_w = cx.state.strip_width();
    if strip_w <= 0.0 {
        return None;
    }
    let fade = if n > 1 { cx.look.space.xl } else { 0.0 };
    let reserved = cx.row() + cx.look.space.xl + fade;
    Some((strip_w - reserved).max(cx.row()))
}

/// The current folder: a label in the accent, and the Copy path button.
fn current<S: 'static>(cx: &Ctx<'_, S>, crumb: &Crumb, n: usize) -> El {
    let look = cx.look;
    let k = &look.kit;
    let fade = if look.animations {
        COPY_FADE
    } else {
        Anim::INSTANT
    };
    let copy = copy_path_button(cx, fade);
    let mut name = row()
        .key(format!("{}-current", cx.key))
        .role("none")
        .h(cx.row())
        .px(CURRENT_PAD_X)
        .gap(look.space.xxs)
        .items_center()
        .cursor(Cursor::Pointer)
        .on_press(opens_the_entry(cx));
    let max_w = current_max_width(cx, n);
    if let Some(max_w) = max_w {
        name = name.max_w(max_w).min_w(0.0);
    }
    let badge_w = if let Some(badge) = crumb.badge {
        name = name.child(
            icon(look.icon(badge), look.icon_size.sm)
                .color(k.c.icon_accent)
                .a11y_hidden(),
        );
        look.icon_size.sm + look.space.xxs
    } else {
        0.0
    };
    let current_font = crumb_font(look, 1.0, 700.0);
    let mut label = text(elide_middle(&crumb.label, CRUMB_CHARS).into_owned())
        .font(current_font)
        .color(k.c.text_accent)
        .truncate_middle()
        .shrink()
        .min_w(0.0)
        .label(crumb.label.clone())
        .description(crumb.description.clone());
    if let Some(max_w) = max_w {
        let text_max = (max_w - 2.0 * CURRENT_PAD_X - badge_w).max(0.0);
        label = label.max_w(text_max);
    }
    name = name.child(label);
    row()
        .key(format!("{}-item-{}", cx.key, n - 1))
        .role("none")
        .h(cx.row())
        .items_center()
        .gap(TRAIL_GAP)
        .hover_group()
        .hover_motion(fade, fade)
        .child(with_menu(cx, name, n - 1))
        .child(copy)
}
