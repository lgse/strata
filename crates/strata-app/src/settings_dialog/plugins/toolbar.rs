// SPDX-License-Identifier: MIT

//! The search field and filters above the list of plugins.

use std::rc::Rc;

use rune::{El, text};
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};
use strata_plugin_ir::PluginCategory;

use super::super::{
    controls::{PageCtx, SearchField, search_field},
    extras, fonts,
    library::{self as shared, CountChip, Toolbar},
};
use super::library::{Shown, category_label};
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
    let status = shared::status_toggles(
        &app.look,
        STATUS_KEY,
        app.settings_dialog.plugins.library.status,
        |app, status| app.settings_dialog.plugins.library.status = status,
    );
    shared::toolbar(
        ctx,
        Toolbar {
            key: "settings-plugins-toolbar",
            page: extras::Page::Plugins,
            search,
            status,
            filters: filters(app, shown),
            notes: extras::moved_notes(ctx),
        },
    )
}

/// The topic the list is narrowed to, if any, then a chip for every category.
fn filters(app: &App, shown: &Shown<'_>) -> El {
    let look = &app.look;
    let state = &app.settings_dialog.plugins.library;
    let all: usize = shown.per_category.iter().sum();
    let mut chips = Vec::new();
    if let Some(topic) = &state.topic {
        chips.push((topic_filter_key().to_owned(), topic_filter(look, topic)));
    }
    let categories = PluginCategory::ALL.into_iter().map(Some);
    for category in std::iter::once(None).chain(categories) {
        let count = category.map_or(all, |category| shown.per_category[category as usize]);
        chips.push(shared::count_chip(
            look,
            CountChip {
                key: category_key(category),
                label: category.map_or_else(|| tr("All"), category_label),
                count,
                active: state.category == category,
                on_press: Rc::new(move |app, _| {
                    app.settings_dialog.plugins.library.category = category;
                }),
            },
        ));
    }
    shared::filter_bar("settings-plugins-filters", chips)
}

/// The topic the list shows, which a press takes away.
fn topic_filter(look: &Look, topic: &str) -> El {
    let c = &look.kit.c;
    let accessible = rust_i18n::t!("Stop showing only the topic %{topic}", topic = topic);
    let chip = shared::filter_chip(look, accessible.into_owned(), true)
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
