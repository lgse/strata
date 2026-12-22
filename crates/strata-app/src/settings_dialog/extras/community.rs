// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, col, row, text};
use strata_core::i18n::{join_sentences, list, tr};
use strata_desktop::build_info::updater_enabled;
use strata_desktop::services::{
    extras::{Entry, Kind, moved},
    integration_catalog::RequirementResult,
};
use strata_kit::{icons::IconName, look::Look};

use super::{
    BROWSE_KEY, Browse, ExtrasState, Page, Review, UPDATE_ALL_KEY,
    actions::{
        cancel_key, cancel_review, confirm_key, install_integration, install_key, install_plugin,
        review_integration,
    },
    browse,
    installed::permission_chips,
    updates,
};
use crate::{
    App,
    settings_dialog::{
        controls::{
            PageCtx, RowSpec, group_card, option_row, row_pad, section_heading, switch_row,
        },
        fonts,
        integrations::{
            ConfirmButtonSpec, IconLabelButton, confirm_button, icon_label_button, installed_label,
            note_text,
        },
        plugins::{BadgeTone, badge_pill},
    },
    shell,
};

/// The card that opens the community list, and the list once it is open.
pub(in crate::settings_dialog) fn section(ctx: PageCtx<'_>, page: Page) -> Vec<El> {
    let state = &ctx.app.settings_dialog.extras;
    let (section_key, row) = match page {
        Page::Plugins => (
            "plugins-community",
            RowSpec::new(
                "plugins-community",
                "Community plugins",
                "Plugins made by other people. The list is downloaded from GitHub when you open it.",
            ),
        ),
        Page::Integrations => (
            "integrations-community",
            RowSpec::new(
                "integrations-community",
                "Community integrations",
                "Integrations made by other people. The list is downloaded from GitHub when you open it. They run with your permissions, like any program you install.",
            ),
        ),
    };
    let look = &ctx.app.look;
    let browse = option_row(ctx, row, buttons(ctx.app, page));
    let browsing = browse.is_some();
    let mut rows = vec![browse];
    if page == Page::Plugins {
        rows.push(automatic_row(ctx));
        if browsing {
            let moved = missed(ctx.app).into_iter();
            rows.extend(moved.map(|(id, name)| Some(moved_row(ctx, id, &tr(name)))));
        }
    }
    if rows.iter().all(Option::is_none) {
        return Vec::new();
    }
    match &state.browse {
        Browse::Failed(message) if browsing => {
            rows.push(Some(message_row(ctx, message.clone(), true)))
        }
        Browse::Open if browsing => rows.extend(listed_rows(ctx, page)),
        _ => {}
    }
    section_heading(ctx, section_key, "COMMUNITY")
        .into_iter()
        .chain(group_card(look, rows))
        .collect()
}

fn automatic_row(ctx: PageCtx<'_>) -> Option<El> {
    let prefs = shell::preferences(ctx.app);
    switch_row(
        ctx,
        RowSpec::new(
            "plugins-auto-updates",
            "Install plugin updates automatically",
            "Updates that ask for new permissions, and plugins you changed, still wait for you.",
        )
        .disabled(!prefs.check_for_updates || !updater_enabled()),
        prefs.install_plugin_updates,
        |app, on, _| {
            shell::saved(app).change(|saved| saved.install_plugin_updates = on);
            if on {
                updates::check(app);
            }
        },
    )
}

/// The plugins, each with its English name, that the user had turned on while Strata still
/// bundled them and has not installed since. None until every worker has looked: a plugin that
/// is not found yet is not a missing one.
pub(super) fn missed(app: &App) -> Vec<(&'static str, &'static str)> {
    let service = crate::plugins::service(app);
    if !service.discovered() {
        return Vec::new();
    }
    let config = service.plugins_config_snapshot();
    let known = service.descriptors();
    moved::PLUGINS
        .into_iter()
        .filter(|(id, _)| {
            let turned_on = config.plugins.get(*id).and_then(|stored| stored.enabled);
            turned_on == Some(true) && !known.iter().any(|desc| desc.manifest.id == *id)
        })
        .collect()
}

fn moved_row(ctx: PageCtx<'_>, id: &'static str, name: &str) -> El {
    let look = &ctx.app.look;
    let note = rust_i18n::t!(
        "%{name} no longer comes with Strata. To keep using it, install it from the community list.",
        name = name
    );
    let dismiss = icon_label_button(
        look,
        IconLabelButton {
            key: dismiss_key(id),
            icon: IconName::Close,
            label: tr("Dismiss"),
            accessible: join_sentences(&tr("Dismiss"), name),
            disabled: false,
            on_press: Rc::new(move |app, tx| {
                crate::plugins::service(app).set_enabled(id, false);
                tx.focus_when_shown(BROWSE_KEY, tx.focus_visible() || tx.by_keys());
            }),
        },
    );
    row()
        .key(format!("extras-moved-{id}"))
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(16.0)
        .items_center()
        .child(
            note_text(look, note.into_owned(), false)
                .min_w(0.0)
                .grow(1.0),
        )
        .child(dismiss)
}

pub(super) fn dismiss_key(id: &str) -> String {
    format!("extras-moved-dismiss-{id}")
}

fn buttons(app: &App, page: Page) -> El {
    let (look, state) = (&app.look, &app.settings_dialog.extras);
    let update_all = updates::any_ready(page).then(|| {
        icon_label_button(
            look,
            IconLabelButton {
                key: UPDATE_ALL_KEY.to_owned(),
                icon: IconName::Downloads,
                label: tr("Update all"),
                accessible: tr("Update all"),
                disabled: !updates::any_idle(app, page),
                on_press: Rc::new(move |app, tx| updates::update_all(app, page, tx)),
            },
        )
    });
    row()
        .gap(8.0)
        .flex_wrap()
        .children(update_all)
        .child(browse_button(look, state))
}

fn browse_button(look: &Look, state: &ExtrasState) -> El {
    let (icon, label) = match state.browse {
        Browse::Closed => (IconName::Globe, "Browse"),
        Browse::Loading => (IconName::Globe, "Loading…"),
        Browse::Open => (IconName::Refresh, "Reload"),
        Browse::Failed(_) => (IconName::Refresh, "Try again"),
    };
    icon_label_button(
        look,
        IconLabelButton {
            key: BROWSE_KEY.to_owned(),
            icon,
            label: tr(label),
            accessible: tr(label),
            disabled: state.browse == Browse::Loading,
            on_press: Rc::new(|app, tx| browse(app, tx)),
        },
    )
}

fn message_row(ctx: PageCtx<'_>, message: String, error: bool) -> El {
    col()
        .key("extras-message")
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .child(note_text(&ctx.app.look, message, error))
}

fn listed_rows(ctx: PageCtx<'_>, page: Page) -> Vec<Option<El>> {
    let state = &ctx.app.settings_dialog.extras;
    let mut entries: Vec<&Entry> = state
        .index
        .iter()
        .flat_map(|index| &index.entries)
        .filter(|entry| page.lists(entry))
        .collect();
    if entries.is_empty() {
        let message = match page {
            Page::Plugins => "There are no community plugins yet.",
            Page::Integrations => "There are no community integrations yet.",
        };
        return vec![Some(message_row(ctx, tr(message), false))];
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
    let added = is_added(ctx.app, entry);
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

/// Whether the user has it, from the community list or not.
fn is_added(app: &App, entry: &Entry) -> bool {
    match entry.kind {
        Kind::Plugin(_) => crate::plugins::service(app)
            .descriptors()
            .iter()
            .any(|desc| desc.manifest.id == entry.id),
        Kind::Integration(_) => app.settings_dialog.integrations.has(&entry.id),
    }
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
    let chips = match &entry.kind {
        Kind::Plugin(info) => permission_chips(look, &info.permissions),
        Kind::Integration(_) => Vec::new(),
    };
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
        .children(unmaintained)
        .children(chips);
    let maintainer = entry
        .maintainer
        .as_ref()
        .map(|login| rust_i18n::t!("Maintained by %{name} on GitHub.", name = login).into_owned());
    let mut notes = Vec::new();
    if !entry.supported && !added {
        notes.push((unsupported_text(entry), false));
    }
    if added && awaits_switch(ctx.app, entry) {
        notes.push((tr("Turn it on in the list above to use it."), false));
    }
    if let Some(message) = state.messages.get(&entry.id) {
        notes.push((message.clone(), true));
    }
    // Until it is installed it has no row on the page to say why it was not.
    let page = &ctx.app.settings_dialog.integrations;
    if let (Kind::Integration(_), false, Some(message)) =
        (&entry.kind, added, page.row_messages.get(&entry.id))
    {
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

fn unsupported_text(entry: &Entry) -> String {
    tr(match entry.kind {
        Kind::Plugin(_) => "Update Strata to install this plugin.",
        Kind::Integration(_) => "Update Strata to install this integration.",
    })
}

fn awaits_switch(app: &App, entry: &Entry) -> bool {
    matches!(entry.kind, Kind::Plugin(_))
        && crate::plugins::service(app)
            .effective_descriptors()
            .iter()
            .any(|desc| desc.manifest.id == entry.id && !desc.enabled)
}

fn install_button(app: &App, entry: &Entry) -> El {
    let state = &app.settings_dialog.extras;
    let id = entry.id.clone();
    let plugin = matches!(entry.kind, Kind::Plugin(_));
    let reviewing = state
        .review
        .as_ref()
        .is_some_and(|review| review.entry.id == entry.id);
    let installing = !plugin
        && app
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
            on_press: Rc::new(move |app, tx| {
                if plugin {
                    install_plugin(app, &id, false, tx);
                } else {
                    review_integration(app, &id, tx);
                }
            }),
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
