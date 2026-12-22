// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use std::rc::Rc;

use rune::{Color, Cursor, El, Pixels, Tx, col, el, icon, row, text};
use strata_components::controls::switch::Switch;
use strata_core::i18n::tr;
use strata_desktop::services::integration_catalog::{Category, Status};
use strata_kit::{icons::IconName, look::Look};

use super::{
    CatalogRow, IntegrationsState, ManualRow, PendingConfirm, RemoveRequest, RestoreRequest,
    UpdateFrom, UpdateRequest, accept_confirm, cancel_confirm, cancel_key, confirm_key,
    enabled_key, remove_key, request_remove, request_restore, request_update, restore_key,
    set_enabled, update_key,
    view::{counted_heading, logo_tile, note_text},
};
use crate::{
    App, buttons,
    settings_dialog::controls::{
        PickHandler, accent_button, action_states, cancel_surface, confirm_surface, danger_states,
        form_button, group_card, panel_border, row_pad,
    },
    settings_dialog::extras::integration_offer,
};

struct InstalledRowData<'a> {
    id: &'a str,
    name: String,
    origin: &'static str,
    category: Category,
    logo: Option<&'a Pixels>,
    enabled: bool,
    update: Option<(UpdateFrom, bool)>,
    /// With whether the installed copy was edited, when there is a version to go back to.
    previous: Option<bool>,
    notes: Vec<String>,
    remove_question: Option<&'static str>,
}

pub(super) fn ordered_ids(state: &IntegrationsState) -> Vec<String> {
    let mut rows: Vec<(String, &str)> = state
        .rows
        .iter()
        .filter(|row| row.status != Status::NotInstalled)
        .map(|row| (row.entry.shown_name().to_lowercase(), row.entry.id.as_str()))
        .collect();
    rows.extend(state.manual.iter().map(|row| {
        (
            row.installation.name.to_lowercase(),
            row.installation.id.as_str(),
        )
    }));
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows.into_iter().map(|(_, id)| id.to_owned()).collect()
}

pub(super) fn section(app: &App, state: &IntegrationsState) -> Option<El> {
    let mut rows = collect_installed_rows(app, state);
    if rows.is_empty() {
        return None;
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let look = &app.look;
    let pad = row_pad(app);
    let count = rows.len();
    let built: Vec<Option<El>> = rows
        .into_iter()
        .map(|(_, data)| Some(build_installed_row(look, state, data, pad)))
        .collect();
    let card = group_card(look, built)?;
    Some(
        col()
            .key("integrations-installed-section")
            .w_full()
            .min_w(0.0)
            .child(counted_heading(look, "INSTALLED", count))
            .child(card),
    )
}

fn collect_installed_rows<'a>(
    app: &'a App,
    state: &'a IntegrationsState,
) -> Vec<(String, InstalledRowData<'a>)> {
    let mut items: Vec<(String, InstalledRowData<'_>)> = state
        .rows
        .iter()
        .filter(|row| row.status != Status::NotInstalled)
        .map(|row| catalog_installed_data(app, row))
        .collect();
    items.extend(state.manual.iter().map(manual_installed_data));
    items
}

fn catalog_installed_data<'a>(app: &App, row: &'a CatalogRow) -> (String, InstalledRowData<'a>) {
    let name = row.entry.shown_name().to_owned();
    let (update, modified) = match row.status {
        Status::Installed { update, modified } => (update, modified),
        Status::Manual | Status::NotInstalled => (false, false),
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
    (
        name.to_lowercase(),
        InstalledRowData {
            id: &row.entry.id,
            name,
            origin: if manual {
                "Manually installed"
            } else if row.extra.is_some() {
                "Installed from the community list"
            } else {
                "Installed via catalog"
            },
            category: row.entry.category,
            logo: row.logo.as_ref(),
            enabled: row.enabled,
            update: from.map(|from| (from, modified)),
            previous: row
                .extra
                .as_ref()
                .is_some_and(|extra| extra.has_previous)
                .then_some(modified),
            notes: offer.map_or_else(Vec::new, |offer| offer.notes),
            remove_question,
        },
    )
}

fn manual_installed_data(row: &ManualRow) -> (String, InstalledRowData<'_>) {
    let name = row.installation.name.clone();
    (
        name.to_lowercase(),
        InstalledRowData {
            id: &row.installation.id,
            name,
            origin: "Manually installed",
            category: Category::Other,
            logo: row.logo.as_ref(),
            enabled: row.installation.enabled,
            update: None,
            previous: None,
            notes: Vec::new(),
            remove_question: Some(
                "This copy was not installed from the catalog. Its folder is deleted.",
            ),
        },
    )
}

fn build_installed_row(
    look: &Look,
    state: &IntegrationsState,
    data: InstalledRowData<'_>,
    pad: f32,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let id = data.id;
    let confirm = state.confirmations.get(id);
    let locked = state.busy.contains_key(id) || confirm.is_some();
    let copy = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(
            text(data.name.clone())
                .font(fonts::title(look))
                .color(c.text_base)
                .wrap(),
        )
        .child(
            text(tr(data.origin))
                .key(format!("integration-{id}-origin"))
                .font(fonts::description(look))
                .color(c.text_muted),
        )
        .children(
            data.notes
                .iter()
                .map(|note| note_text(look, note.clone(), false)),
        );
    let actions = row_actions(look, &data, locked);
    let logo = logo_tile(look, data.logo, data.category);
    let heading = installed_row_heading(logo, copy, actions);
    let mut container = col()
        .key(format!("integration-{id}"))
        .w_full()
        .min_w(0.0)
        .padding(pad)
        .gap(6.0)
        .child(heading);
    if let Some(message) = state.row_messages.get(id) {
        container = container
            .child(note_text(look, message.clone(), true).key(format!("integration-{id}-message")));
    }
    if let Some(pending) = confirm {
        container = container.child(confirmation_bar(look, id, pending));
    }
    container
}

fn installed_row_heading(logo: El, copy: El, actions: El) -> El {
    row()
        .w_full()
        .min_w(0.0)
        .gap(12.0)
        .items_center()
        .child(logo)
        .child(copy)
        .child(actions)
}

fn enabled_toggle(look: &Look, data: &InstalledRowData<'_>, locked: bool) -> El {
    let id = data.id.to_owned();
    let enabled = data.enabled;
    let state_label = text(tr(if enabled { "Enabled" } else { "Disabled" }))
        .font(fonts::description(look))
        .color(look.kit.c.text_muted);
    let switch = Switch::new(enabled)
        .label(rust_i18n::t!("Enable %{name}", name = data.name).into_owned())
        .disabled(locked)
        .on_toggle_tx(move |app: &mut App, tx: &mut Tx| set_enabled(app, id.clone(), !enabled, tx))
        .build(look)
        .key(enabled_key(data.id));
    row()
        .gap(8.0)
        .items_center()
        .child(state_label)
        .child(switch)
}

fn row_actions(look: &Look, data: &InstalledRowData<'_>, locked: bool) -> El {
    let separator = el().w(1.0).h(20.0).mx(2.0).fill(panel_border(look));
    let mut bar = row()
        .gap(6.0)
        .items_center()
        .child(enabled_toggle(look, data, locked))
        .child(separator);
    if let Some((from, modified)) = data.update.clone() {
        let name = data.name.clone();
        bar = bar.child(borderless_icon_button(
            look,
            IconActionSpec {
                key: update_key(data.id),
                icon: IconName::Refresh,
                tooltip: tr("Update"),
                accessible: rust_i18n::t!("Update %{name}", name = data.name).into_owned(),
                danger: false,
                disabled: locked,
                on_press: Rc::new(move |app, tx| {
                    request_update(
                        app,
                        UpdateRequest {
                            from: from.clone(),
                            name: name.clone(),
                            modified,
                        },
                        tx,
                    );
                }),
            },
        ));
    }
    if let Some(modified) = data.previous {
        let id = data.id.to_owned();
        let name = data.name.clone();
        bar = bar.child(borderless_icon_button(
            look,
            IconActionSpec {
                key: restore_key(data.id),
                icon: IconName::Undo,
                tooltip: tr("Go back to the previous version"),
                accessible: rust_i18n::t!(
                    "Go back to the previous version of %{name}",
                    name = data.name
                )
                .into_owned(),
                danger: false,
                disabled: locked,
                on_press: Rc::new(move |app, tx| {
                    request_restore(
                        app,
                        RestoreRequest {
                            id: id.clone(),
                            name: name.clone(),
                            modified,
                        },
                        tx,
                    );
                }),
            },
        ));
    }
    let remove_id = data.id.to_owned();
    let remove_name = data.name.clone();
    let question = data.remove_question;
    bar = bar.child(borderless_icon_button(
        look,
        IconActionSpec {
            key: remove_key(data.id),
            icon: IconName::Trash,
            tooltip: tr("Remove"),
            accessible: rust_i18n::t!("Remove %{name}", name = data.name).into_owned(),
            danger: true,
            disabled: locked,
            on_press: Rc::new(move |app, tx| {
                request_remove(
                    app,
                    RemoveRequest {
                        id: remove_id.clone(),
                        name: remove_name.clone(),
                        question,
                    },
                    tx,
                );
            }),
        },
    ));
    bar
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

fn confirmation_bar(look: &Look, id: &str, pending: &PendingConfirm) -> El {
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
