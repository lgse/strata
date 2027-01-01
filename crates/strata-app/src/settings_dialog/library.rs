// SPDX-License-Identifier: MIT

//! What the lists of the Plugins and Integrations pages share: the search field and filters
//! above the list, and the header of a row.

use std::rc::Rc;

use rune::{Color, Cursor, El, LiveRegion, col, row, text};
use strata_core::i18n::{integer, tr};
use strata_kit::{icons::IconName, look::Look};

use super::{
    controls::{
        PageCtx, PickHandler, category_chip_colors, category_chip_states, row_pad,
        segmented_height, segmented_toggles,
    },
    extras, fonts,
};
use crate::{App, buttons};

const CHEVRON: f32 = 16.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Status {
    #[default]
    All,
    /// On the disk, wherever it came from.
    Installed,
    Updates,
}

pub(super) fn status_toggles(
    look: &Look,
    key: &str,
    current: Status,
    set: fn(&mut App, Status),
) -> El {
    let choice = |label: &str, status: Status| {
        let pick: PickHandler = Rc::new(move |app, _| set(app, status));
        (tr(label), current == status, pick)
    };
    segmented_toggles(
        look,
        key,
        None,
        vec![
            choice("All", Status::All),
            choice("Installed", Status::Installed),
            choice("Updates", Status::Updates),
        ],
    )
}

pub(super) struct Toolbar {
    pub(super) key: &'static str,
    pub(super) page: extras::Page,
    pub(super) search: El,
    pub(super) status: El,
    pub(super) filters: El,
    /// Under the filters, each in its own card row.
    pub(super) notes: Vec<Option<El>>,
}

/// The search field with the buttons beside it, or under it where the page is narrow, and
/// the filters below.
pub(super) fn toolbar(ctx: PageCtx<'_>, spec: Toolbar) -> El {
    let app = ctx.app;
    let look = &app.look;
    // As tall as the control they stand beside.
    let height = segmented_height(look);
    let buttons = row()
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .child(spec.status)
        .children(extras::update_all(app, spec.page).map(|button| button.min_h(height)))
        .children(extras::load_button(app).map(|button| button.min_h(height)));
    let top = if ctx.layout.compact_content {
        col()
            .gap(10.0)
            .child(spec.search.w_full())
            .child(buttons.w_full().min_w(0.0))
    } else {
        row()
            .gap(10.0)
            .items_center()
            .child(spec.search.grow(1.0))
            .child(buttons)
    };
    let top_pad = if ctx.layout.compact_content {
        24.0
    } else {
        30.0
    };
    col()
        .key(spec.key)
        .w_full()
        .min_w(0.0)
        .pt(top_pad)
        .pb(10.0)
        .gap(10.0)
        .child(top.w_full().min_w(0.0))
        .child(spec.filters)
        .children(extras::list_notice(app))
        .children(super::controls::group_card(look, spec.notes))
}

/// The filter buttons in a row that wraps, which the arrow keys walk.
pub(super) fn filter_bar(key: &'static str, chips: Vec<(String, El)>) -> El {
    let (keys, chips): (Vec<String>, Vec<El>) = chips.into_iter().unzip();
    let bar = row()
        .key(key)
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .flex_wrap()
        .children(chips);
    buttons::horizontal_arrows::<App>(bar, keys)
}

/// A filter button without what it shows or does.
pub(super) fn filter_chip(look: &Look, accessible: String, active: bool) -> El {
    let (fill, border, _) = category_chip_colors(look, active);
    let chip = row()
        .role("button")
        .label(accessible)
        .min_h(28.0)
        .px(11.0)
        .py(4.0)
        .gap(6.0)
        .items_center()
        .radius(look.round(8.0))
        .fill(fill)
        .border(1.0, border);
    let ring = look.kit.alpha(look.kit.c.border_focus, 0.50);
    category_chip_states(look, chip, active)
        .focusable(true)
        .focus_ring(2.0, 1.0, ring)
        .cursor(Cursor::Pointer)
}

pub(super) struct CountChip {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) count: usize,
    pub(super) active: bool,
    pub(super) on_press: PickHandler,
}

/// A filter button that says how many rows it would leave.
pub(super) fn count_chip(look: &Look, spec: CountChip) -> (String, El) {
    let c = &look.kit.c;
    let count = integer(spec.count as u64);
    let accessible =
        rust_i18n::t!("%{label}: %{value}", label = spec.label, value = count).into_owned();
    let (_, _, ink) = category_chip_colors(look, spec.active);
    let on_press = spec.on_press;
    let chip = filter_chip(look, accessible, spec.active)
        .checked(spec.active)
        .child(
            text(spec.label)
                .font(look.kit.ty.ui)
                .color(ink)
                .group_color(c.text_base)
                .a11y_hidden(),
        )
        .child(
            text(count)
                .font(fonts::description(look))
                .color(c.text_muted)
                .a11y_hidden(),
        )
        .on_press(move |app: &mut App, tx: &mut rune::Tx| on_press(app, tx));
    let chip = buttons::on_return(spec.key.clone(), chip);
    (spec.key, chip)
}

/// What the list shows when its filters leave nothing.
pub(super) fn no_match(look: &Look, key: &'static str, message: String) -> El {
    col()
        .key(key)
        .role("status")
        .live_region(LiveRegion::Polite)
        .label(message.clone())
        .w_full()
        .min_w(0.0)
        .px(look.space.lg)
        .py(look.space.xl)
        .items_center()
        .child(
            text(message)
                .font(look.kit.ty.ui)
                .color(look.kit.c.text_muted)
                .a11y_hidden(),
        )
}

/// How a row's header is filled at rest, and how strongly under the pointer.
fn header_fill(kit: &rune_kit::Kit, expanded: bool) -> (Color, f32) {
    if expanded {
        (kit.alpha(kit.c.bg_accent, 0.08), 0.15)
    } else {
        (Color::TRANSPARENT, 0.08)
    }
}

/// A row's disclosure with its controls beside it, or under it where the page is narrow.
pub(super) fn row_header(ctx: PageCtx<'_>, trigger: El, controls: El, expanded: bool) -> El {
    let kit = &ctx.app.look.kit;
    let pad = row_pad(ctx.app);
    let trigger = trigger.padding(pad);
    let header = if ctx.layout.narrow_controls {
        col()
            .child(trigger.w_full())
            .child(row().w_full().pr(pad).pb(pad).justify_end().child(controls))
    } else {
        row()
            .pr(pad)
            .items_center()
            .child(trigger.grow(1.0))
            .child(controls)
    };
    // The header owns the hover so it reaches the row's edges, under the controls too.
    let (rest, hovered) = header_fill(kit, expanded);
    header
        .w_full()
        .min_w(0.0)
        .fill(rest)
        .hover_fill(kit.alpha(kit.c.bg_accent, hovered))
}

/// What belongs to the header but is not part of its disclosure, such as why a button in it
/// cannot be pressed. It shows whether the row is open or not, under the name.
pub(super) fn under_header(
    ctx: PageCtx<'_>,
    (expanded, logo): (bool, bool),
    items: Vec<El>,
) -> Option<El> {
    if items.is_empty() {
        return None;
    }
    let look = &ctx.app.look;
    let pad = row_pad(ctx.app);
    let logo = if logo { LOGO_TILE + look.space.sm } else { 0.0 };
    Some(
        col()
            .w_full()
            .min_w(0.0)
            // Past the chevron, and the logo if the row has one.
            .pl(pad + CHEVRON + look.space.sm + logo)
            .pr(pad)
            .pb(pad)
            .gap(look.space.sm)
            .fill(header_fill(&look.kit, expanded).0)
            .children(items),
    )
}

/// The side of the square a row's logo sits in.
pub(super) const LOGO_TILE: f32 = 36.0;

pub(super) struct Face {
    pub(super) title: El,
    pub(super) logo: Option<El>,
    pub(super) version: Option<String>,
    pub(super) category: String,
    pub(super) badges: Vec<El>,
    pub(super) description: String,
}

/// What a row's disclosure shows: the name with its version, category and badges, and under
/// them, while the row is closed, one line of what it does.
pub(super) fn row_face(look: &Look, face: Face, expanded: bool) -> El {
    let c = &look.kit.c;
    let chevron = if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    let muted = |label: String| {
        text(label)
            .font(fonts::description(look))
            .color(c.text_muted)
    };
    let heading = row()
        .min_w(0.0)
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(face.title)
        .children(face.version.map(|version| muted(format!("v{version}"))))
        .child(muted(face.category))
        .children(face.badges);
    let summary = (!expanded && !face.description.is_empty())
        .then(|| muted(face.description).truncate().a11y_hidden());
    row()
        .min_w(0.0)
        .gap(look.space.sm)
        .items_center()
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, -2.0, c.border_focus)
        .child(fonts::glyph(look, chevron, CHEVRON).color(c.icon_accent))
        .children(face.logo)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(heading)
                .children(summary),
        )
}
