// SPDX-License-Identifier: MIT

use rune::{El, LiveRegion, Tx, col, row, text_input};
use strata_components::{
    controls::form_check::FormCheck,
    dialog::{
        StrataDialog,
        form::{self, EntryState},
    },
};
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};

use super::{Form, cancel, clear_error, recent_list, submit, toggle_pin};
use crate::App;

/// `.action-dialog.wide`'s 520 px and the panel's border.
const WIDE_WIDTH: f32 = 522.0;
/// `.authentication-fields`' spacing.
pub(super) const FIELDS_GAP: f32 = 5.0;

/// URI example placeholder, never translated (`network_location.rs`).
const ADDRESS_EXAMPLE: &str = "smb://server/share";

pub(super) fn dialog_key(generation: u64) -> String {
    format!("connect-server-{generation}")
}

pub(super) fn address_key(generation: u64) -> String {
    format!("{}-address", dialog_key(generation))
}

pub(super) fn pin_key(generation: u64) -> String {
    format!("{}-pin", dialog_key(generation))
}

#[cfg(test)]
pub(super) fn primary_key(generation: u64) -> String {
    format!("{}-primary", dialog_key(generation))
}

pub(super) fn build_dialog(app: &App, form: &Form, open: bool, layer: &mut Vec<El>) {
    let look = &app.look;
    let key = dialog_key(form.generation);
    StrataDialog::new(key, tr("Connect to server"), cancel)
        .open(open)
        .subtitle(tr("Connect to a share or remote server"))
        .icon(IconName::Network)
        .width(WIDE_WIDTH)
        .blocking(form.blocks_backdrop())
        .loading(form.connecting.then(|| tr("Connecting…")))
        .child(address_section(look, form))
        .child(pin_checkbox(look, form))
        .children(recent_list::section(look, form))
        .flex_body(true)
        .secondary(tr("Cancel"), cancel)
        .primary_enabled(!form.connecting)
        .primary_tx(tr("Connect"), submit)
        .close_label(tr("Close dialog"))
        .build(look, layer);
}

fn address_section(look: &Look, form: &Form) -> El {
    let label = tr("Server address");
    let mut group = col()
        .w_full()
        .gap(FIELDS_GAP)
        .child(form::field_label(look, label.clone()))
        .child(address_input(look, form, &label));
    if let Some(message) = &form.error {
        group = group.child(
            form::field_error(look, message.clone())
                .key(format!(
                    "{}-error-{}",
                    dialog_key(form.generation),
                    form.attempt
                ))
                .live_region(LiveRegion::Polite),
        );
    }
    group
}

fn address_input(look: &Look, form: &Form, label: &str) -> El {
    let c = &look.kit.c;
    let key = address_key(form.generation);
    let disabled = form.connecting;
    let invalid = form.error.is_some() && !disabled;
    let ink = if disabled { c.text_muted } else { c.text_base };
    let mut input = text_input(&form.address, form::entry_font(look))
        .single_line()
        .key(key.clone())
        .label(label.to_owned())
        .placeholder(ADDRESS_EXAMPLE, c.text_faint)
        .color(ink)
        .caret(c.bg_accent, c.bg_accent)
        .selection_style(form::entry_selection(look))
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .invalid(invalid);
    if disabled {
        input = input.disabled(true);
    } else {
        input = input
            .on_edit(|app: &mut App| {
                &mut app
                    .connect_server
                    .form
                    .as_mut()
                    .expect("connect-server form")
                    .address
            })
            .on_input_change(|app: &mut App, _: &mut Tx| clear_error(app));
    }
    if let Some(message) = &form.error {
        input = input.description(message.clone());
    }
    let state = EntryState {
        focused: form.address.focused && !disabled,
        invalid,
        disabled,
    };
    let frame = row()
        .key(format!("{key}-frame"))
        .items_center()
        .min_w(0.0)
        .child(input);
    form::entry_frame(look, frame, state)
}

fn pin_checkbox(look: &Look, form: &Form) -> El {
    FormCheck::new(form.pin, tr("Pin to sidebar"))
        .disabled(form.connecting)
        .on_toggle(toggle_pin)
        .build(look)
        .key(pin_key(form.generation))
}
