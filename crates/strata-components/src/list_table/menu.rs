// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{
    El, HasPopup, Key, KeyEvent, Mods, PointerPress, Tx, WheelEvent, col, el, icon, row, spacer,
    text,
};
use rune_kit::{
    IconButton, IconButtonVariant, MenuMetrics, Placement, PopupRowMetrics, popover, scroll_bar,
};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::Shared;
use super::column::Column;
use super::layout::{ColumnLayout, LayoutChange, LayoutWhy};
use super::state::MenuAt;

/// The heading strip's menu's key, under the table's key.
pub(super) fn headings_menu_key(key: &str) -> String {
    format!("{key}-headings-menu")
}

/// The Columns button's menu's key.
pub(super) fn button_menu_key(key: &str) -> String {
    format!("{key}-columns-menu")
}

/// The Columns button's key.
pub(super) fn button_key(key: &str) -> String {
    format!("{key}-columns-button")
}

/// Wide enough for the primary column's description to show whole.
const MENU_WIDTH: f32 = 260.0;
const MENU_GUTTER: f32 = 6.0;

fn first_item_key<S>(menu_key: &str, columns: &[Column<S>]) -> String {
    let index = columns
        .iter()
        .position(|c| !c.is_primary())
        .map_or(columns.len() + 2, |i| i + 1);
    format!("{menu_key}-item{index}")
}

/// Opens the columns menu at `at`, focusing its first enabled item and storing `return_focus`.
pub(super) fn open<S: 'static>(
    shared: &Shared<S>,
    s: &mut S,
    at: MenuAt,
    return_focus: Option<(String, bool)>,
    tx: &mut Tx,
) {
    let menu_key = match at {
        MenuAt::Button => button_menu_key(&shared.key),
        MenuAt::Headings(_) => headings_menu_key(&shared.key),
    };
    let by_keys = return_focus.as_ref().is_some_and(|(_, ring)| *ring);
    let st = (shared.table_mut)(s);
    st.menu = Some(at);
    st.menu_return = return_focus;
    tx.focus(first_item_key(&menu_key, &shared.columns), by_keys);
}

fn close<S: 'static>(shared: &Shared<S>, s: &mut S, tx: &mut Tx) {
    let st = (shared.table_mut)(s);
    st.menu = None;
    if let Some((key, by_keys)) = st.menu_return.take() {
        tx.focus(key, by_keys);
    }
}

fn menu_key_event<S: 'static>(shared: &Shared<S>, s: &mut S, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('a') {
        return true;
    }
    let m = ev.mods;
    if ev.key == Key::Tab && !(m.ctrl || m.cmd || m.alt || m.logo) {
        let key = if m.shift { Key::Up } else { Key::Down };
        tx.send_key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        return true;
    }
    if m.ctrl || m.cmd || m.alt || m.logo {
        return false;
    }
    match ev.key {
        Key::Escape => {
            if !tx.key_repeat() {
                close(shared, s, tx);
            }
            true
        }
        Key::Function(6) => true,
        _ => false,
    }
}

struct ColumnRowSpec<'a, S> {
    look: &'a Look,
    row_m: PopupRowMetrics,
    column: &'a Column<S>,
    visible: bool,
    key: String,
}

fn column_content(look: &Look, title: String, fixed: Option<&str>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let label = text(title)
        .key("label")
        .font(kit.ty.ui_compact)
        .color(c.text_base)
        .truncate();
    let body = match fixed {
        Some(desc) => col()
            .key("text")
            .shrink()
            .min_w(0.0)
            .gap(2.0)
            .child(label)
            .child(
                text(desc.to_owned())
                    .key("description")
                    .font(kit.ty.small)
                    .color(c.text_faint)
                    .truncate(),
            ),
        None => label,
    };
    row()
        .key("content")
        .shrink()
        .min_w(0.0)
        .gap(8.0)
        .center_y()
        .a11y_hidden()
        .child(body)
}

fn column_row<S: 'static>(shared: &Rc<Shared<S>>, spec: ColumnRowSpec<'_, S>) -> El {
    let kit = &spec.look.kit;
    let c = &kit.c;
    let fixed = spec.column.is_primary().then(|| {
        shared
            .labels
            .fixed
            .clone()
            .unwrap_or_else(|| format!("The {} column cannot be hidden", spec.column.title))
    });
    let content = column_content(spec.look, spec.column.title.clone(), fixed.as_deref());
    let mark = icon(kit.glyph.check_small, 14.0)
        .color(c.icon_base)
        .opacity(if spec.visible { 1.0 } else { 0.0 });
    let indicator = el()
        .key("indicator")
        .size(16.0, 16.0)
        .center()
        .child(mark)
        .a11y_hidden();
    let e = row()
        .key(spec.key)
        .role("menuitemcheckbox")
        .label(spec.column.title.clone())
        .checked(spec.visible)
        .radius(spec.row_m.radius)
        .gap(8.0)
        .center_y()
        .child(content)
        .child(spacer().a11y_hidden())
        .child(indicator);
    if let Some(desc) = fixed {
        return e
            .description(desc)
            .min_h(spec.row_m.height)
            .py(6.0)
            .pl(12.0)
            .pr(6.0)
            .layer_opacity(0.5)
            .focusable(false)
            .disabled(true);
    }
    let toggle = shared.clone();
    let id = spec.column.id.clone();
    e.h(spec.row_m.height)
        .pl(12.0)
        .pr(6.0)
        .focusable(true)
        .focus_highlight(c.hover)
        .on_press_tx(move |s: &mut S, tx: &mut Tx| {
            let layout = (toggle.parts)(s).layout;
            let next = layout.with_visible(&id, !layout.is_visible(&id));
            if let Some(f) = &toggle.on_layout {
                f(
                    s,
                    LayoutChange {
                        layout: next,
                        why: LayoutWhy::Visibility,
                    },
                    tx,
                );
            }
        })
}

fn reset_row<S: 'static>(
    shared: &Rc<Shared<S>>,
    look: &Look,
    row_m: PopupRowMetrics,
    key: String,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let label = shared.labels.reset.clone();
    let reset = shared.clone();
    row()
        .key(key)
        .role("menuitem")
        .label(label.clone())
        .h(row_m.height)
        .pl(12.0)
        .pr(6.0)
        .radius(row_m.radius)
        .gap(8.0)
        .center_y()
        .focusable(true)
        .focus_highlight(c.hover)
        .on_press_tx(move |s: &mut S, tx: &mut Tx| {
            let layout = ColumnLayout::new(reset.columns.iter().map(|col| col.id.clone()));
            if let Some(f) = &reset.on_layout {
                f(
                    s,
                    LayoutChange {
                        layout,
                        why: LayoutWhy::Reset,
                    },
                    tx,
                );
            }
        })
        .child(
            row()
                .key("content")
                .shrink()
                .min_w(0.0)
                .gap(8.0)
                .center_y()
                .a11y_hidden()
                .child(
                    text(label)
                        .key("label")
                        .font(kit.ty.ui_compact)
                        .color(c.text_base)
                        .truncate(),
                ),
        )
}

fn build_rows<S: 'static>(shared: &Rc<Shared<S>>, s: &S, key: &str) -> El {
    let parts = (shared.parts)(s);
    let look = parts.look;
    let kit = &look.kit;
    let c = &kit.c;
    let menu_m = kit.metrics.menu.unwrap_or_else(|| MenuMetrics::kit(kit));
    let row_m = kit
        .metrics
        .popup_row
        .unwrap_or_else(|| PopupRowMetrics::kit(kit));
    let pad = menu_m.padding;
    let mut list = col().key("rows").items_stretch().padding(pad).child(
        row()
            .key("label0")
            .h(row_m.height)
            .px(12.0)
            .center_y()
            .child(
                text(shared.labels.heading.clone())
                    .font(kit.ty.small_medium)
                    .color(c.text_faint)
                    .shrink()
                    .min_w(0.0)
                    .truncate(),
            ),
    );
    for (idx, column) in shared.columns.iter().enumerate() {
        let visible = parts.layout.is_visible(&column.id);
        let key = format!("{key}-item{}", idx + 1);
        list = list.child(column_row(
            shared,
            ColumnRowSpec {
                look,
                row_m,
                column,
                visible,
                key,
            },
        ));
    }
    let sep_idx = shared.columns.len() + 1;
    let reset_idx = shared.columns.len() + 2;
    list.child(
        el().key(format!("sep{sep_idx}"))
            .h(1.0)
            .mt(menu_m.separator_above)
            .mb(menu_m.separator_below)
            .ml(-pad)
            .mr(-pad)
            .fill(c.border_muted)
            .a11y_hidden(),
    )
    .child(reset_row(
        shared,
        look,
        row_m,
        format!("{key}-item{reset_idx}"),
    ))
}

fn build_surface<S: 'static>(shared: &Rc<Shared<S>>, s: &S, key: &str) -> El {
    let look = (shared.parts)(s).look;
    let kit = &look.kit;
    let c = &kit.c;
    let list = build_rows(shared, s, key);
    let scroll = scroll_bar(
        kit,
        &format!("{key}-scroll-area"),
        "scroll",
        popover::fit_scroll(list),
    )
    .w_full()
    .shrink()
    .min_h(0.0);
    let keys_shared = shared.clone();
    let frame = col()
        .key(format!("{key}-menu"))
        .role("menu")
        .label(shared.labels.button.clone())
        .focus_group()
        .min_w(MENU_WIDTH)
        .min_h(0.0)
        .items_stretch()
        .radius(kit.radius.md)
        .fill(c.layer_01);
    let mut surface = kit
        .elevate(frame, &kit.elevation.floating)
        .border(1.0, look.transparency.frosted_border(c.border_base))
        .preserve_focus_on_press(true)
        .on_press(|_: &mut S| {})
        .on_wheel(|_: &mut S, wheel: WheelEvent, _: &mut Tx| wheel.mods.ctrl)
        .child(scroll);
    if look.transparency.frosted_glass {
        surface = surface.backdrop_blur(look.transparency.backdrop_blur);
    }
    if look.glow.on {
        surface = surface.shadow(
            0.0,
            look.glow.radius,
            look.glow.color.alpha(look.glow.opacity),
        );
    }
    crate::key_preview::attach_modal_key_preview(surface.on_key(
        move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| menu_key_event(&keys_shared, s, ev, tx),
    ))
}

struct OverlaySpec<'a> {
    key: &'a str,
    trigger_key: &'a str,
    point: Option<(f32, f32)>,
}

fn mount_overlay<S: 'static>(
    shared: &Rc<Shared<S>>,
    s: &S,
    spec: OverlaySpec<'_>,
    layer: &mut Vec<El>,
) {
    let kit = &(shared.parts)(s).look.kit;
    let (close_primary, close_secondary, close_wheel) =
        (shared.clone(), shared.clone(), shared.clone());
    let handoff = shared.wheel_handoff.clone().unwrap_or_default();
    let scrim = el()
        .key(format!("{}-scrim", spec.key))
        .role("none")
        .a11y_hidden()
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .on_background_press_tx(move |s: &mut S, tx: &mut Tx| close(&close_primary, s, tx))
        .on_secondary_press(move |s: &mut S, _: PointerPress, tx: &mut Tx| {
            close(&close_secondary, s, tx);
        });
    layer.push(handoff.attach(scrim, move |s: &mut S, tx: &mut Tx| {
        close(&close_wheel, s, tx);
    }));
    let (anchor_key, placement, gutter) = match spec.point {
        Some((x, y)) => {
            let point_key = format!("{}-point", spec.key);
            layer.push(
                el().key(point_key.clone())
                    .absolute(x, y)
                    .size(0.0, 0.0)
                    .unmirrored()
                    .a11y_hidden(),
            );
            (point_key, Placement::BottomStart, 0.0)
        }
        None => (
            spec.trigger_key.to_owned(),
            Placement::BottomEnd,
            MENU_GUTTER,
        ),
    };
    let surface = build_surface(shared, s, spec.key);
    layer.push(popover::anchored(
        kit,
        surface,
        &anchor_key,
        placement,
        gutter,
    ));
}

pub(super) fn headings<S: 'static>(
    shared: &Rc<Shared<S>>,
    s: &S,
    strip: El,
    layer: &mut Vec<El>,
) -> El {
    let parts = (shared.parts)(s);
    let key = headings_menu_key(&shared.key);
    let trigger_key = format!("{key}-trigger");
    if let Some(MenuAt::Headings(point)) = parts.table.menu {
        mount_overlay(
            shared,
            s,
            OverlaySpec {
                key: &key,
                trigger_key: &trigger_key,
                point,
            },
            layer,
        );
    }
    row().key(trigger_key).w_full().child(strip)
}

/// The Columns button for the pane header (Strata's "Columns" menu button), and its menu.
pub(super) fn button<S: 'static>(shared: &Rc<Shared<S>>, s: &S, layer: &mut Vec<El>) -> El {
    let parts = (shared.parts)(s);
    let look = parts.look;
    let key = button_menu_key(&shared.key);
    let trigger_key = format!("{key}-trigger");
    let btn_key = button_key(&shared.key);
    let is_open = parts.table.menu == Some(MenuAt::Button);
    let open_shared = shared.clone();
    let return_key = btn_key.clone();
    let trigger = IconButton::new(look.icon(IconName::ViewColumns))
        .variant(IconButtonVariant::Ghost)
        .label(shared.labels.button.clone())
        .help(shared.labels.button.clone())
        .on_press_tx(move |s: &mut S, tx: &mut Tx| {
            if (open_shared.parts)(s).table.menu == Some(MenuAt::Button) {
                close(&open_shared, s, tx);
            } else {
                open(
                    &open_shared,
                    s,
                    MenuAt::Button,
                    Some((return_key.clone(), tx.by_keys())),
                    tx,
                );
            }
        })
        .build(&look.accent_icon_kit())
        .key(btn_key)
        .press_on_return()
        .expanded(is_open)
        .has_popup(HasPopup::Menu)
        .controls(format!("{key}-menu"));
    if is_open {
        mount_overlay(
            shared,
            s,
            OverlaySpec {
                key: &key,
                trigger_key: &trigger_key,
                point: None,
            },
            layer,
        );
    }
    row().key(trigger_key).child(trigger)
}
