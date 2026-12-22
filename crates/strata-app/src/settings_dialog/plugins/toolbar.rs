// SPDX-License-Identifier: MIT

//! The search field and filters above the list of plugins.

use std::rc::Rc;

use rune::{Cursor, El, col, row, text};
use strata_core::i18n::{integer, tr};
use strata_kit::{icons::IconName, look::Look};
use strata_plugin_ir::PluginCategory;

use super::super::{
    controls::{
        PageCtx, PickHandler, SearchField, category_chip_colors, category_chip_states, group_card,
        search_field, segmented_toggles,
    },
    extras, fonts,
};
use super::library::{Shown, Status, category_label};
use crate::{App, buttons};

pub(super) const SEARCH_KEY: &str = "settings-plugins-search";
const STATUS_KEY: &str = "settings-plugins-status";

pub(super) fn category_key(category: Option<PluginCategory>) -> String {
    let id = category.map_or("all", PluginCategory::as_str);
    format!("settings-plugins-category-{id}")
}

pub(super) fn topic_filter_key() -> &'static str {
    "settings-plugins-topic"
}

pub(super) fn build(ctx: PageCtx<'_>, shown: &Shown<'_>) -> El {
    let app = ctx.app;
    let look = &app.look;
    let search = search_field(
        app,
        SearchField {
            key: SEARCH_KEY,
            clear_key: "settings-plugins-search-clear",
            label: tr("Search plugins"),
            edit: |app| &app.settings_dialog.plugins.library.query,
            edit_mut: |app| &mut app.settings_dialog.plugins.library.query,
            width: None,
        },
    );
    let buttons = row()
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .child(status_toggles(app))
        .children(extras::update_all(app, extras::Page::Plugins))
        .child(extras::load_button(app, ("Load list", "Reload list")));
    let top = if ctx.layout.compact_content {
        col()
            .gap(10.0)
            .child(search.w_full())
            .child(buttons.w_full().min_w(0.0))
    } else {
        row()
            .gap(10.0)
            .items_center()
            .child(search.grow(1.0))
            .child(buttons)
    };
    col()
        .key("settings-plugins-toolbar")
        .w_full()
        .min_w(0.0)
        .pt(if ctx.layout.compact_content {
            24.0
        } else {
            30.0
        })
        .pb(10.0)
        .gap(10.0)
        .child(top.w_full().min_w(0.0))
        .child(filters(app, shown))
        .children(extras::list_notice(app))
        .children(group_card(look, extras::moved_notes(ctx)))
}

fn status_toggles(app: &App) -> El {
    let current = app.settings_dialog.plugins.library.status;
    let choice = |label: &str, status: Status| {
        let pick: PickHandler =
            Rc::new(move |app, _| app.settings_dialog.plugins.library.status = status);
        (tr(label), current == status, pick)
    };
    segmented_toggles(
        &app.look,
        STATUS_KEY,
        None,
        vec![
            choice("All", Status::All),
            choice("Installed", Status::Installed),
            choice("Updates", Status::Updates),
        ],
    )
}

/// The topic the list is narrowed to, if any, then a chip for every category.
fn filters(app: &App, shown: &Shown<'_>) -> El {
    let look = &app.look;
    let state = &app.settings_dialog.plugins.library;
    let all: usize = shown.per_category.iter().sum();
    let mut keys = Vec::new();
    let mut chips = Vec::new();
    if let Some(topic) = &state.topic {
        keys.push(topic_filter_key().to_owned());
        chips.push(topic_filter(look, topic));
    }
    let categories = PluginCategory::ALL.into_iter().map(Some);
    for category in std::iter::once(None).chain(categories) {
        let count = category.map_or(all, |category| shown.per_category[category as usize]);
        keys.push(category_key(category));
        chips.push(category_chip(
            look,
            category,
            count,
            state.category == category,
        ));
    }
    let bar = row()
        .key("settings-plugins-filters")
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .flex_wrap()
        .children(chips);
    buttons::horizontal_arrows::<App>(bar, keys)
}

fn chip(look: &Look, accessible: String, active: bool) -> El {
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

fn category_chip(look: &Look, category: Option<PluginCategory>, count: usize, active: bool) -> El {
    let c = &look.kit.c;
    let label = category.map_or_else(|| tr("All"), category_label);
    let count = integer(count as u64);
    let accessible = rust_i18n::t!("%{label}: %{value}", label = label, value = count).into_owned();
    let (_, _, ink) = category_chip_colors(look, active);
    let chip = chip(look, accessible, active)
        .checked(active)
        .child(
            text(label)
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
        .on_press(move |app: &mut App| app.settings_dialog.plugins.library.category = category);
    buttons::on_return(category_key(category), chip)
}

/// The topic the list shows, which a press takes away.
fn topic_filter(look: &Look, topic: &str) -> El {
    let c = &look.kit.c;
    let accessible = rust_i18n::t!("Stop showing only the topic %{topic}", topic = topic);
    let chip = chip(look, accessible.into_owned(), true)
        .child(
            text(topic.to_owned())
                .font(look.kit.ty.ui)
                .color(c.text_base)
                .a11y_hidden(),
        )
        .child(fonts::glyph(look, IconName::Close, 12.0).color(c.text_muted))
        .on_press(|app: &mut App, tx: &mut rune::Tx| {
            app.settings_dialog.plugins.library.topic = None;
            tx.focus_when_shown(category_key(None), tx.by_keys() || tx.focus_visible());
        });
    buttons::on_return(topic_filter_key(), chip)
}
