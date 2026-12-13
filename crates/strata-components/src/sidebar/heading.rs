// SPDX-License-Identifier: MIT

use rune::{El, KeyEvent, PointerPress, Side, TextStyle, Tx, el, icon, row, text};
use strata_kit::icons::IconName;
use strata_kit::slots::sidebar as slot;

use super::intent::{Section, SidebarIntent};
use super::rows::{Ctx, action_icon_size_for, action_slot_for, tenxer_key};

/// GTK's `0.78em`, less the height its hinting trims at fractional scales.
const HEADING_EM: f32 = 0.74;

/// Whether a heading draws its count: collapsed, with at least one row.
pub(crate) fn shows_count(collapsed: bool, rows: usize) -> bool {
    collapsed && rows > 0
}

/// What one heading shows.
#[derive(Clone, Copy)]
pub(crate) struct Heading<'a> {
    pub section: Section,
    /// The heading's accessible name, and its tooltip on the rail.
    pub name: &'a str,
    /// What the heading shows: PINNED or DEVICES in the host's language, or the user's name.
    pub title: &'a str,
    pub rows: usize,
    pub collapsed: bool,
}

pub(crate) fn heading<S: 'static>(ctx: &Ctx<'_, S>, spec: Heading<'_>) -> El {
    let look = ctx.look;
    let Heading {
        section,
        name,
        rows,
        collapsed,
        ..
    } = spec;
    let access = ctx.access;
    let menu_emit = ctx.emit.clone();
    let h = row()
        .key(section.heading_key(ctx.key))
        .role("button")
        .label(name)
        .description((ctx.labels.rows)(rows))
        .expanded(!collapsed)
        .w_full()
        .h(slot::heading_height(look))
        .radius(look.kit.radius.md)
        .center_y()
        .focusable(true)
        .keeps_text_selection()
        .hover(if ctx.state.dragging() {
            rune::Color::TRANSPARENT
        } else {
            slot::hover_fill(look)
        })
        .on_layout_tx(move |s: &mut S, rect, tx: &mut Tx| {
            access(s).headings.insert(section, rect);
            tx.live_only();
        })
        .on_secondary_press(move |s: &mut S, point: PointerPress, tx: &mut Tx| {
            menu_emit(s, SidebarIntent::SectionMenu { section, point }, tx);
        });
    let h = heading_body(ctx, h, spec);
    let toggle = move |s: &mut S, tx: &mut Tx, emit: &super::Emit<S>| {
        let collapsed = access(s).toggle(section);
        // A section opens and closes at once: its rows neither fade nor slide.
        tx.instant();
        emit(s, SidebarIntent::SectionToggled { section, collapsed }, tx);
    };
    let press_emit = ctx.emit.clone();
    let mut h = h.on_press_tx(move |s: &mut S, tx: &mut Tx| toggle(s, tx, &press_emit));
    if ctx.tenxer {
        let key_emit = ctx.emit.clone();
        h = h.on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let activate = |s: &mut S, tx: &mut Tx| {
                toggle(s, tx, &key_emit);
                true
            };
            tenxer_key(s, ev, tx, &key_emit, activate)
        });
    }
    h
}

fn heading_body<S>(ctx: &Ctx<'_, S>, h: El, spec: Heading<'_>) -> El {
    let look = ctx.look;
    let c = &look.kit.c;
    let Heading {
        name,
        title,
        rows,
        collapsed,
        ..
    } = spec;
    let chevron_name = if collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };
    let chevron_slot_size = action_slot_for(look, slot::heading_height(look));
    let chevron_size = action_icon_size_for(look, chevron_slot_size);
    let chevron = icon(look.icon(chevron_name), chevron_size)
        .key("chevron")
        .color(c.icon_accent)
        .opacity(0.65)
        .a11y_hidden();
    if ctx.rail {
        return h.center().child(chevron).help(name).help_side(Side::Right);
    }
    // GTK set the title over the row icons and ended the chevron 2 px inside the row.
    let font = TextStyle {
        size: look.kit.ty.ui.size * HEADING_EM,
        weight: 700.0,
        ..look.ty.heading
    };
    let chevron_slot = row()
        .key("chevron-slot")
        .w(chevron_size)
        .h(chevron_slot_size)
        .mr(2.0)
        .center()
        .child(chevron)
        .a11y_hidden();
    let mut h = h
        .pl(((slot::icon_box(look) - slot::icon_glyph(look)) / 2.0).floor())
        .child(
            text(title)
                .key("title")
                .font(font)
                .color(c.text_muted)
                .truncate()
                .shrink()
                .a11y_hidden(),
        )
        .child(
            el().key("rule")
                .h(1.0)
                .mx(8.0)
                .min_w(look.space.md)
                .grow(1.0)
                .fill(slot::divider_color(look))
                .a11y_hidden(),
        );
    if shows_count(collapsed, rows) {
        h = h.child(
            text(rows.to_string())
                .key("count")
                .font(font)
                .color(c.text_muted)
                .a11y_hidden(),
        );
    }
    h.child(chevron_slot)
}
