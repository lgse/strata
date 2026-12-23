// SPDX-License-Identifier: MIT

//! The search field and filters above the list of integrations.

use std::rc::Rc;

use rune::El;
use strata_core::i18n::tr;
use strata_desktop::services::integration_catalog::Category;

use super::{
    library::{Shown, category_label},
    select_category,
};
use crate::{
    App,
    settings_dialog::{
        controls::{PageCtx, SearchField, search_field},
        extras,
        library::{self as shared, CountChip, Toolbar},
    },
};

pub(super) const SEARCH_KEY: &str = "integrations-search";
const STATUS_KEY: &str = "integrations-status";

pub(super) fn category_key(category: Option<Category>) -> String {
    format!(
        "integration-filter-{}",
        category.map_or("all", Category::id)
    )
}

pub(super) fn build(ctx: PageCtx<'_>, shown: &Shown<'_>) -> El {
    let app = ctx.app;
    let search = search_field(
        app,
        SearchField {
            key: SEARCH_KEY,
            clear_key: "integrations-search-clear",
            label: tr("Search integrations"),
            edit: |app| &app.settings_dialog.integrations.library.query,
            edit_mut: |app| &mut app.settings_dialog.integrations.library.query,
            width: None,
        },
    );
    let status = shared::status_toggles(
        &app.look,
        STATUS_KEY,
        app.settings_dialog.integrations.library.status,
        |app, status| app.settings_dialog.integrations.library.status = status,
    );
    shared::toolbar(
        ctx,
        Toolbar {
            key: "integrations-toolbar",
            page: extras::Page::Integrations,
            search,
            status,
            filters: filters(app, shown),
            notes: Vec::new(),
        },
    )
}

/// A chip for every category.
fn filters(app: &App, shown: &Shown<'_>) -> El {
    let selected = app.settings_dialog.integrations.library.category;
    let all: usize = shown.per_category.iter().sum();
    let categories = Category::ALL.into_iter().map(Some);
    let chips = std::iter::once(None).chain(categories).map(|category| {
        shared::count_chip(
            &app.look,
            CountChip {
                key: category_key(category),
                label: category.map_or_else(|| tr("All"), category_label),
                count: category.map_or(all, |category| shown.per_category[category as usize]),
                active: selected == category,
                on_press: Rc::new(move |app, _| select_category(app, category)),
            },
        )
    });
    shared::filter_bar("integrations-filters", chips.collect())
}
