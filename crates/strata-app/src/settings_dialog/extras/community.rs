// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, col, row, text};
use strata_core::i18n::{join_sentences, list, tr};
use strata_desktop::services::{extras::Entry, integration_catalog::RequirementResult};
use strata_kit::{icons::IconName, look::Look};

use super::{
    Browse, Page, Review,
    actions::{
        cancel_key, cancel_review, confirm_key, install_integration, install_key,
        review_integration,
    },
    plugin_list::{load_button, update_all},
};
use crate::{
    App,
    settings_dialog::{
        controls::{PageCtx, RowSpec, group_card, option_row, row_pad, section_heading},
        fonts,
        integrations::{
            ConfirmButtonSpec, IconLabelButton, confirm_button, icon_label_button, installed_label,
            note_text,
        },
        plugins::{BadgeTone, badge_pill},
    },
};

/// The card that opens the community integrations, and the list once it is open.
pub(in crate::settings_dialog) fn section(ctx: PageCtx<'_>) -> Vec<El> {
    let state = &ctx.app.settings_dialog.extras;
    let spec = RowSpec::new(
        "integrations-community",
        "Community integrations",
        "Integrations made by other people. The list is downloaded from GitHub when you open it. They run with your permissions, like any program you install.",
    );
    let look = &ctx.app.look;
    let buttons = row()
        .gap(8.0)
        .flex_wrap()
        .children(update_all(ctx.app, Page::Integrations))
        .child(load_button(ctx.app, ("Browse", "Reload")));
    let Some(browse) = option_row(ctx, spec, buttons) else {
        return Vec::new();
    };
    let mut rows = vec![Some(browse)];
    match &state.browse {
        Browse::Failed(message) => rows.push(Some(message_row(ctx, message.clone(), true))),
        Browse::Open => rows.extend(listed_rows(ctx)),
        Browse::Closed | Browse::Loading => {}
    }
    section_heading(ctx, "integrations-community", "COMMUNITY")
        .into_iter()
        .chain(group_card(look, rows))
        .collect()
}

fn message_row(ctx: PageCtx<'_>, message: String, error: bool) -> El {
    col()
        .key("extras-message")
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .child(note_text(&ctx.app.look, message, error))
}

fn listed_rows(ctx: PageCtx<'_>) -> Vec<Option<El>> {
    let state = &ctx.app.settings_dialog.extras;
    let mut entries: Vec<&Entry> = state
        .index
        .iter()
        .flat_map(|index| &index.entries)
        .filter(|entry| Page::Integrations.lists(entry))
        .collect();
    if entries.is_empty() {
        let message = tr("There are no community integrations yet.");
        return vec![Some(message_row(ctx, message, false))];
    }
    entries.sort_by_key(|entry| entry.shown_name().to_lowercase());
    entries
        .into_iter()
        .map(|entry| Some(entry_row(ctx, entry)))
        .collect()
}

fn entry_row(ctx: PageCtx<'_>, entry: &Entry) -> El {
    let look = &ctx.app.look;
    let state = &ctx.app.settings_dialog.extras;
    let added = ctx.app.settings_dialog.integrations.has(&entry.id);
    let action = if added {
        installed_label(look, format!("extras-installed-{}", entry.id))
    } else {
        install_button(ctx.app, entry)
    };
    let copy = entry_copy(ctx, entry, added);
    let heading = if ctx.layout.narrow_controls {
        col()
            .child(copy.w_full())
            .child(row().w_full().justify_end().child(action))
    } else {
        row().items_center().child(copy.grow(1.0)).child(action)
    };
    let review = state
        .review
        .as_ref()
        .filter(|review| review.entry.id == entry.id);
    col()
        .key(format!("extras-entry-{}", entry.id))
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(look.space.sm)
        .child(heading.w_full().min_w(0.0).gap(16.0))
        .children(review.map(|review| review_panel(look, review)))
}

fn entry_copy(ctx: PageCtx<'_>, entry: &Entry, added: bool) -> El {
    let look = &ctx.app.look;
    let c = &look.kit.c;
    let state = &ctx.app.settings_dialog.extras;
    let version = entry.version.as_ref().map(|version| {
        text(format!("v{version}"))
            .font(fonts::description(look))
            .color(c.text_muted)
    });
    let unmaintained = entry
        .unmaintained
        .then(|| badge_pill(look, tr("Unmaintained"), BadgeTone::Warning));
    let title = row()
        .min_w(0.0)
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(
            text(entry.shown_name().to_owned())
                .font(fonts::title(look))
                .color(c.text_base)
                .wrap(),
        )
        .children(version)
        .children(unmaintained);
    let maintainer = entry
        .maintainer
        .as_ref()
        .map(|login| rust_i18n::t!("Maintained by %{name} on GitHub.", name = login).into_owned());
    let mut notes = Vec::new();
    if !entry.supported && !added {
        let newer = tr("Update Strata to install this integration.");
        notes.push((newer, false));
    }
    if let Some(message) = state.messages.get(&entry.id) {
        notes.push((message.clone(), true));
    }
    // Until it is installed it has no row on the page to say why it was not.
    let page = &ctx.app.settings_dialog.integrations;
    if let (false, Some(message)) = (added, page.row_messages.get(&entry.id)) {
        notes.push((message.clone(), true));
    }
    let description = match (entry.shown_description(), maintainer) {
        ("", maintainer) => maintainer.unwrap_or_default(),
        (description, None) => description.to_owned(),
        (description, Some(maintainer)) => join_sentences(description, &maintainer),
    };
    col()
        .min_w(0.0)
        .gap(4.0)
        .child(title)
        .child(note_text(look, description, false))
        .children(notes.into_iter().enumerate().map(|(at, (message, error))| {
            note_text(look, message, error).key(format!("extras-entry-{}-note-{at}", entry.id))
        }))
}

fn install_button(app: &App, entry: &Entry) -> El {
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

/// What the integration runs and needs, and the buttons that install it or not.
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
