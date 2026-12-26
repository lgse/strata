// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use std::rc::Rc;

use rune::{Color, Cursor, El, Tx, col, el, icon, row};
use strata_components::controls::switch::Switch;
use strata_core::i18n::tr;
use strata_desktop::services::integration_catalog::Status;
use strata_kit::{icons::IconName, look::Look};

use super::{
    CatalogRow, ManualRow, PendingConfirm, RemoveRequest, RestoreRequest, UpdateFrom,
    UpdateRequest, accept_confirm, cancel_confirm, cancel_key, confirm_key, enabled_key,
    remove_key, request_remove, request_restore, request_update, restore_key, set_enabled,
    update_key, view::note_text,
};
use crate::{
    App, buttons,
    settings_dialog::controls::{
        PickHandler, accent_button, action_states, cancel_surface, confirm_surface, danger_states,
        form_button, panel_border,
    },
    settings_dialog::extras::integration_offer,
};

/// What the row of an installed integration says and offers.
pub(super) struct Installed {
    /// How it got here, as the opened row says it.
    pub(super) origin: &'static str,
    pub(super) enabled: bool,
    pub(super) update: Option<(UpdateFrom, bool)>,
    /// With whether the installed copy was edited, when there is a version to go back to.
    pub(super) previous: Option<bool>,
    pub(super) notes: Vec<String>,
    pub(super) remove_question: Option<&'static str>,
}

/// None for a catalog entry that is not installed.
pub(super) fn of_catalog(app: &App, row: &CatalogRow) -> Option<Installed> {
    let (update, modified) = match row.status {
        Status::Installed { update, modified } => (update, modified),
        Status::Manual => (false, false),
        Status::NotInstalled => return None,
    };
    let offer = row
        .extra
        .as_ref()
        .map(|extra| integration_offer(app, &row.entry.id, &extra.fingerprint));
    let from = match &offer {
        Some(offer) => offer.update.then(|| UpdateFrom::Extras {
            id: row.entry.id.clone(),
        }),
        None => update.then(|| UpdateFrom::Bundled(Box::new(row.entry.clone()))),
    };
    let manual = row.status == Status::Manual;
    let remove_question = if manual {
        Some("This copy was not installed from the catalog. Its folder is deleted.")
    } else if modified {
        Some("The installed copy has local changes that are deleted with it.")
    } else {
        None
    };
    Some(Installed {
        origin: if manual {
            "Manually installed"
        } else if row.extra.is_some() {
            "Installed from the community list"
        } else {
            "Installed via catalog"
        },
        enabled: row.enabled,
        update: from.map(|from| (from, modified)),
        previous: row
            .extra
            .as_ref()
            .is_some_and(|extra| extra.has_previous)
            .then_some(modified),
        notes: offer.map_or_else(Vec::new, |offer| offer.notes),
        remove_question,
    })
}

pub(super) fn of_manual(row: &ManualRow) -> Installed {
    Installed {
        origin: "Manually installed",
        enabled: row.installation.enabled,
        update: None,
        previous: None,
        notes: Vec::new(),
        remove_question: Some(
            "This copy was not installed from the catalog. Its folder is deleted.",
        ),
    }
}

fn enabled_switch(look: &Look, (id, name): (&str, &str), enabled: bool, locked: bool) -> El {
    let target = id.to_owned();
    Switch::new(enabled)
        .label(rust_i18n::t!("Enable %{name}", name = name).into_owned())
        .disabled(locked)
        .on_toggle_tx(move |app: &mut App, tx: &mut Tx| {
            set_enabled(app, target.clone(), !enabled, tx);
        })
        .build(look)
        .key(enabled_key(id))
}

/// The switch, and the buttons that update the integration, go back a version and remove it.
pub(super) fn row_actions(
    look: &Look,
    (id, name): (&str, &str),
    data: &Installed,
    locked: bool,
) -> El {
    let separator = el().w(1.0).h(20.0).mx(2.0).fill(panel_border(look));
    let update = data.update.clone();
    let update = update.map(|change| update_button(look, (id, name), change, locked));
    let restore = data.previous;
    let restore = restore.map(|modified| restore_button(look, (id, name), modified, locked));
    row()
        .gap(6.0)
        .items_center()
        .child(enabled_switch(look, (id, name), data.enabled, locked))
        .child(separator)
        .children(update)
        .children(restore)
        .child(remove_button(
            look,
            (id, name),
            data.remove_question,
            locked,
        ))
}

fn update_button(
    look: &Look,
    (id, name): (&str, &str),
    (from, modified): (UpdateFrom, bool),
    locked: bool,
) -> El {
    let name = name.to_owned();
    borderless_icon_button(
        look,
        IconActionSpec {
            key: update_key(id),
            icon: IconName::Refresh,
            tooltip: tr("Update"),
            accessible: rust_i18n::t!("Update %{name}", name = name).into_owned(),
            danger: false,
            disabled: locked,
            on_press: Rc::new(move |app, tx| {
                let (from, name) = (from.clone(), name.clone());
                request_update(
                    app,
                    UpdateRequest {
                        from,
                        name,
                        modified,
                    },
                    tx,
                );
            }),
        },
    )
}

fn restore_button(look: &Look, (id, name): (&str, &str), modified: bool, locked: bool) -> El {
    let (id, name) = (id.to_owned(), name.to_owned());
    let accessible = rust_i18n::t!("Go back to the previous version of %{name}", name = name);
    borderless_icon_button(
        look,
        IconActionSpec {
            key: restore_key(&id),
            icon: IconName::Undo,
            tooltip: tr("Go back to the previous version"),
            accessible: accessible.into_owned(),
            danger: false,
            disabled: locked,
            on_press: Rc::new(move |app, tx| {
                let (id, name) = (id.clone(), name.clone());
                request_restore(app, RestoreRequest { id, name, modified }, tx);
            }),
        },
    )
}

fn remove_button(
    look: &Look,
    (id, name): (&str, &str),
    question: Option<&'static str>,
    locked: bool,
) -> El {
    let (id, name) = (id.to_owned(), name.to_owned());
    borderless_icon_button(
        look,
        IconActionSpec {
            key: remove_key(&id),
            icon: IconName::Trash,
            tooltip: tr("Remove"),
            accessible: rust_i18n::t!("Remove %{name}", name = name).into_owned(),
            danger: true,
            disabled: locked,
            on_press: Rc::new(move |app, tx| {
                let (id, name) = (id.clone(), name.clone());
                request_remove(app, RemoveRequest { id, name, question }, tx);
            }),
        },
    )
}

struct IconActionSpec {
    key: String,
    icon: IconName,
    tooltip: String,
    accessible: String,
    danger: bool,
    disabled: bool,
    on_press: PickHandler,
}

fn borderless_icon_button(look: &Look, spec: IconActionSpec) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (ink, ring) = if spec.danger {
        (c.danger.icon, c.danger.fg)
    } else {
        (c.icon_base, kit.alpha(c.border_focus, 0.50))
    };
    let mut btn = row()
        .role("button")
        .label(spec.accessible)
        .help(spec.tooltip)
        .size(28.0, 28.0)
        .center()
        .radius(look.round(5.0))
        .fill(Color::TRANSPARENT)
        .focusable(!spec.disabled)
        .disabled(spec.disabled)
        .child(
            icon(look.icon(spec.icon), fonts::icon_size(look, 16.0))
                .color(ink)
                .a11y_hidden(),
        );
    if spec.disabled {
        return btn.key(spec.key).layer_opacity(0.45);
    }
    let on_press = spec.on_press;
    let states = if spec.danger {
        danger_states
    } else {
        action_states
    };
    // GTK keeps these buttons' border clear in every state.
    btn = states(look, btn)
        .hover_border(Color::TRANSPARENT)
        .press_border(Color::TRANSPARENT)
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, 1.0, ring)
        .on_press(move |app: &mut App, tx: &mut Tx| on_press(app, tx));
    buttons::on_return(spec.key, btn)
}

/// The question a change waits on, with the buttons that answer it.
pub(super) fn confirmation_bar(look: &Look, id: &str, pending: &PendingConfirm) -> El {
    let cancel_id = id.to_owned();
    let confirm_id = id.to_owned();
    let cancel = confirm_button(
        look,
        ConfirmButtonSpec {
            key: cancel_key(id),
            label: tr("Cancel"),
            accessible: tr("Cancel"),
            primary: false,
            on_press: Rc::new(move |app, tx| cancel_confirm(app, &cancel_id, tx)),
        },
    );
    let proceed = confirm_button(
        look,
        ConfirmButtonSpec {
            key: confirm_key(id),
            label: tr(pending.accept_label),
            accessible: pending.accessible.clone(),
            primary: true,
            on_press: Rc::new(move |app, tx| accept_confirm(app, confirm_id.clone(), tx)),
        },
    );
    col()
        .key(format!("integration-{id}-confirmation"))
        .w_full()
        .pt(4.0)
        .gap(8.0)
        .child(note_text(look, tr(pending.question), false))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .items_center()
                .child(cancel)
                .child(proceed),
        )
}

pub(in crate::settings_dialog) struct ConfirmButtonSpec {
    pub(in crate::settings_dialog) key: String,
    pub(in crate::settings_dialog) label: String,
    pub(in crate::settings_dialog) accessible: String,
    pub(in crate::settings_dialog) primary: bool,
    pub(in crate::settings_dialog) on_press: PickHandler,
}

pub(in crate::settings_dialog) fn confirm_button(look: &Look, spec: ConfirmButtonSpec) -> El {
    let on_press = spec.on_press;
    let button = if spec.primary {
        accent_button(look, spec.label)
    } else {
        form_button(spec.label)
    };
    let built = button
        .on_press(move |app: &mut App, tx: &mut Tx| on_press(app, tx))
        .build(&look.kit)
        .label(spec.accessible);
    let surface = if spec.primary {
        confirm_surface(look, built)
    } else {
        cancel_surface(look, built)
    };
    buttons::on_return(spec.key, surface)
}
