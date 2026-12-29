// SPDX-License-Identifier: MIT

use rune::{El, KeyEvent, PointerPress, Side, TextStyle, Tx, el, icon, row, text};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_kit::slots::sidebar as slot;

use super::intent::{Section, SidebarIntent};
use super::rows::{Ctx, action_icon_size_for, action_slot_for, tenxer_key};

/// GTK's `0.78em`, less the height its hinting trims at fractional scales.
const HEADING_EM: f32 = 0.74;

/// Whether a heading draws its count: collapsed, with at least one row.
pub(crate) fn shows_count(collapsed: bool, rows: usize) -> bool {
    collapsed && rows > 0
}

#[derive(Clone)]
pub(crate) enum HeadingId {
    Section(Section),
    Contributed(String),
}

impl HeadingId {
    fn key(&self, key: &str) -> String {
        match self {
            Self::Section(section) => section.heading_key(key),
            Self::Contributed(id) => format!("{key}-heading-custom-{id}"),
        }
    }

    pub(super) fn bounds(&self, state: &super::SidebarState) -> Option<[f32; 4]> {
        match self {
            Self::Section(section) => state.heading_box(*section),
            Self::Contributed(id) => state.contributed_heading_box(id),
        }
    }

    fn record(&self, state: &mut super::SidebarState, rect: [f32; 4]) {
        match self {
            Self::Section(section) => {
                state.headings.insert(*section, rect);
            }
            Self::Contributed(id) => {
                state.heading_boxes.insert(id.clone(), rect);
            }
        }
    }

    fn menu(&self, point: PointerPress) -> SidebarIntent {
        match self {
            Self::Section(section) => SidebarIntent::SectionMenu {
                section: *section,
                point,
            },
            Self::Contributed(id) => SidebarIntent::ContributedMenu {
                id: id.clone(),
                point,
            },
        }
    }

    fn toggle(&self, state: &mut super::SidebarState) -> SidebarIntent {
        match self {
            Self::Section(section) => SidebarIntent::SectionToggled {
                section: *section,
                collapsed: state.toggle(*section),
            },
            Self::Contributed(id) => SidebarIntent::ContributedToggled {
                id: id.clone(),
                collapsed: state.toggle_contributed(id),
            },
        }
    }
}

pub(crate) struct Heading<'a> {
    pub section: HeadingId,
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
        ref section,
        name,
        rows,
        collapsed,
        ..
    } = spec;
    let layout = section.clone();
    let menu = section.clone();
    let access = ctx.access;
    let menu_emit = ctx.emit.clone();
    let h = row()
        .key(section.key(ctx.key))
        .role("button")
        .label(name)
        .description((ctx.labels.rows)(rows))
        .expanded(!collapsed)
        .w_full()
        .h(slot::heading_height(look))
        .radius(if ctx.rail {
            slot::rail_row_radius(look)
        } else {
            slot::row_radius(look)
        })
        .center_y()
        .focusable(true)
        .keeps_text_selection()
        .hover(if ctx.state.dragging() {
            rune::Color::TRANSPARENT
        } else {
            slot::hover_fill(look)
        })
        .on_layout_tx(move |s: &mut S, rect, tx: &mut Tx| {
            layout.record(access(s), rect);
            tx.live_only();
        })
        .on_secondary_press(move |s: &mut S, point: PointerPress, tx: &mut Tx| {
            menu_emit(s, menu.menu(point), tx);
        });
    let h = heading_body(ctx, h, &spec);
    let section = spec.section;
    let toggle = move |s: &mut S, tx: &mut Tx, emit: &super::Emit<S>| {
        let intent = section.toggle(access(s));
        // A section opens and closes at once: its rows neither fade nor slide.
        tx.instant();
        emit(s, intent, tx);
    };
    let press_emit = ctx.emit.clone();
    let press = toggle.clone();
    let mut h = h.on_press(move |s: &mut S, tx: &mut Tx| press(s, tx, &press_emit));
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

fn chevron(look: &Look, size: f32, collapsed: bool) -> El {
    let name = if collapsed {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };
    icon(look.icon(name), size)
        .key("chevron")
        .color(look.kit.c.icon_accent)
        .opacity(0.65)
        .a11y_hidden()
}

fn heading_body<S>(ctx: &Ctx<'_, S>, h: El, spec: &Heading<'_>) -> El {
    let look = ctx.look;
    let c = &look.kit.c;
    let Heading {
        name,
        title,
        rows,
        collapsed,
        ..
    } = *spec;
    let chevron_slot_size = action_slot_for(look, slot::heading_height(look));
    let chevron_size = action_icon_size_for(look, chevron_slot_size);
    let chevron = chevron(look, chevron_size, collapsed);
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
        .mr(2.0 + slot::row_padding(look))
        .center()
        .child(chevron)
        .a11y_hidden();
    let mut h = h
        .pl(slot::row_padding(look)
            + ((slot::icon_box(look) - slot::icon_glyph(look)) / 2.0).floor())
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
