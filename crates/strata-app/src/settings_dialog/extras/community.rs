// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, col, row, text};
use strata_core::i18n::{list, tr};
use strata_desktop::services::{extras::Entry, integration_catalog::RequirementResult};
use strata_kit::{icons::IconName, look::Look};

use super::{
    Review,
    actions::{
        cancel_key, cancel_review, confirm_key, install_integration, install_key,
        review_integration,
    },
};
use crate::{
    App,
    settings_dialog::integrations::{
        ConfirmButtonSpec, IconLabelButton, confirm_button, icon_label_button, note_text,
    },
};

/// Shows what a community integration would run before it is installed.
pub(in crate::settings_dialog) fn install_button(app: &App, entry: &Entry) -> El {
    let state = &app.settings_dialog.extras;
    let id = entry.id.clone();
    let reviewing = state
        .review
        .as_ref()
        .is_some_and(|review| review.entry.id == entry.id);
    let installing = app
        .settings_dialog
        .integrations
        .busy
        .contains_key(&entry.id);
    icon_label_button(
        &app.look,
        IconLabelButton {
            key: install_key(&entry.id),
            icon: IconName::Downloads,
            label: tr("Install"),
            accessible: rust_i18n::t!("Install %{name}", name = entry.shown_name()).into_owned(),
            disabled: !entry.supported || reviewing || installing || state.busy.contains(&entry.id),
            on_press: Rc::new(move |app, tx| review_integration(app, &id, tx)),
        },
    )
}

/// What `id` would run and needs, with the buttons that install it or not, once the user
/// asked to install it.
pub(in crate::settings_dialog) fn review(app: &App, id: &str) -> Option<El> {
    let review = app.settings_dialog.extras.review.as_ref()?;
    (review.entry.id == id).then(|| review_panel(&app.look, review))
}

fn review_panel(look: &Look, review: &Review) -> El {
    let entry = &review.entry;
    let id = &entry.id;
    let command = format!("{} {}", entry.runtime, entry.entry);
    let label = |result: &RequirementResult| result.requirement.label().to_owned();
    let required = list(review.requirements.iter().map(label));
    let missing: Vec<String> = review
        .requirements
        .iter()
        .filter(|result| !result.satisfied)
        .map(label)
        .collect();
    let missing = (!missing.is_empty()).then(|| {
        let missing = rust_i18n::t!("Missing on this computer: %{items}", items = list(missing));
        note_text(look, missing.into_owned(), true)
    });
    let cancel = confirm_button(
        look,
        ConfirmButtonSpec {
            key: cancel_key(id),
            label: tr("Cancel"),
            accessible: tr("Cancel"),
            primary: false,
            on_press: Rc::new(cancel_review),
        },
    );
    let install = confirm_button(
        look,
        ConfirmButtonSpec {
            key: confirm_key(id),
            label: tr("Install"),
            accessible: rust_i18n::t!("Install %{name}", name = entry.shown_name()).into_owned(),
            primary: true,
            on_press: Rc::new(|app, tx| install_integration(app, tx)),
        },
    );
    col()
        .key(format!("extras-review-{id}"))
        .w_full()
        .min_w(0.0)
        .gap(look.space.sm)
        .child(note_text(
            look,
            tr("This integration is not sandboxed. It can read and change everything you can, and it runs this command:"),
            false,
        ))
        .child(
            text(command)
                .font(look.kit.ty.mono)
                .color(look.kit.c.text_base)
                .wrap_anywhere(),
        )
        .child(
            row()
                .gap(6.0)
                .flex_wrap()
                .child(note_text(look, tr("Requires:"), false))
                .child(note_text(look, required, false)),
        )
        .children(missing)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(cancel)
                .child(install),
        )
}
