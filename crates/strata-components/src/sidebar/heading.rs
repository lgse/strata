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

pub(crate) fn heading<S: 'static>(
    ctx: &Ctx<'_, S>,
    section: Section,
    title: &str,
    rows: usize,
    collapsed: bool,
) -> El {
    let look = ctx.look;
    let h = row()
        .key(format!("{}-heading-{}", ctx.key, section.id()))
        .role("button")
        .label(title)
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
        });
    let h = heading_body(ctx, h, title, (rows, collapsed));
    attach_heading_handlers(ctx, h, section)
}

fn attach_heading_handlers<S: 'static>(ctx: &Ctx<'_, S>, h: El, section: Section) -> El {
    let access = ctx.access;
    let toggle = move |s: &mut S, tx: &mut Tx, sec: &Section, emit: &super::Emit<S>| {
        let collapsed = access(s).toggle(sec);
        // A section opens and closes at once: its rows neither fade nor slide.
        tx.instant();
        emit(
            s,
            SidebarIntent::SectionToggled {
                section: sec.clone(),
                collapsed,
            },
            tx,
        );
    };
    let press_emit = ctx.emit.clone();
    let press_section = section.clone();
    let mut h =
        h.on_press_tx(move |s: &mut S, tx: &mut Tx| toggle(s, tx, &press_section, &press_emit));
    if ctx.tenxer {
        let key_emit = ctx.emit.clone();
        let key_section = section.clone();
        h = h.on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let activate = |s: &mut S, tx: &mut Tx| {
                toggle(s, tx, &key_section, &key_emit);
                true
            };
            tenxer_key(s, ev, tx, &key_emit, activate)
        });
    }
    if let Section::Custom(ref id) = section {
        let laid_out = id.clone();
        let menu_emit = ctx.emit.clone();
        let menu_section = section.clone();
        h = h
            .on_layout_tx(move |s: &mut S, rect, tx: &mut Tx| {
                access(s).heading_boxes.insert(laid_out.clone(), rect);
                tx.live_only();
            })
            .on_secondary_press(move |s: &mut S, point: PointerPress, tx: &mut Tx| {
                menu_emit(
                    s,
                    SidebarIntent::SectionContextMenu {
                        section: menu_section.clone(),
                        point,
                    },
                    tx,
                );
            });
    }
    h
}

fn heading_body<S>(ctx: &Ctx<'_, S>, h: El, title: &str, (rows, collapsed): (usize, bool)) -> El {
    let look = ctx.look;
    let c = &look.kit.c;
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
        return h.center().child(chevron).help(title).help_side(Side::Right);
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
                .a11y_hidden(),
        )
        .child(
            el().key("rule")
                .h(1.0)
                .mx(8.0)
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
