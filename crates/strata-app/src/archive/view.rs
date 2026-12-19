// SPDX-License-Identifier: MIT

use rune::{El, LiveRegion, Tx, row};
use rune_kit::{ControlSize, IconButton, IconButtonVariant};
use strata_components::controls::text_field::text_input;
use strata_components::dialog::{
    Focus, StrataDialog,
    form::{self, EntryState},
};
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};

use super::PasswordForm;
use crate::{App, shell, slots::Frame};

fn dialog_key(generation: u64) -> String {
    format!("extract-password-{generation}")
}

pub(super) fn password_key(generation: u64) -> String {
    format!("{}-password", dialog_key(generation))
}

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let archive = &app.archive;
    let form = archive.form.as_ref()?;
    let mut dialog = StrataDialog::new(dialog_key(form.generation), tr("Extract"), |_| {})
        .on_dismiss_tx(super::cancel)
        .open(archive.open)
        .subtitle(form.job.entry.display_name.clone())
        .icon(IconName::Archive)
        .blocking(!form.password.text.is_empty())
        .children(password_section(&app.look, form))
        .secondary_tx(tr("Cancel"), super::cancel)
        .primary_tx(tr("Extract"), super::submit)
        .initial_focus(Focus::First)
        .close_label(tr("Close dialog"));
    if let Some(view) = shell::view_focus(app) {
        dialog = dialog.return_focus(view);
    }
    dialog.build(&app.look, frame.layer);
    None
}

fn password_section(look: &Look, form: &PasswordForm) -> Vec<El> {
    let label = tr("Password");
    let mut items = vec![
        form::field_label(look, label.clone()),
        password_field(look, form, label),
    ];
    if let Some(err) = form.error {
        items.push(
            form::field_error(look, tr(err))
                .key(format!(
                    "{}-error-{}",
                    dialog_key(form.generation),
                    form.attempt
                ))
                .live_region(LiveRegion::Polite),
        );
    }
    items
}

fn password_field(look: &Look, form: &PasswordForm, label: String) -> El {
    let c = &look.kit.c;
    let key = password_key(form.generation);
    let invalid = form.error.is_some();
    let mut input = text_input(&form.password, form::entry_font(look))
        .single_line()
        .key(key.clone())
        .label(label)
        .color(c.text_base)
        .caret(c.bg_accent, c.bg_accent)
        .selection_style(form::entry_selection(look))
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .invalid(invalid)
        .revealed(form.revealed)
        .on_edit(|app: &mut App| {
            &mut app
                .archive
                .form
                .as_mut()
                .expect("extract password form")
                .password
        })
        .on_input_change(|app: &mut App, _: &mut Tx| super::clear_error(app));
    if let Some(err) = form.error {
        input = input.description(tr(err));
    }
    let inner = row()
        .key(format!("{key}-frame"))
        .gap(4.0)
        .items_center()
        .min_w(0.0)
        .child(input)
        .child(peek_button(look, &key, form.revealed));
    let state = EntryState {
        focused: form.password.focused,
        invalid,
        disabled: false,
    };
    form::entry_frame(look, inner, state)
}

fn peek_button(look: &Look, key: &str, revealed: bool) -> El {
    let (icon, label) = if revealed {
        (IconName::EyeOff, tr("Hide password"))
    } else {
        (IconName::Eye, tr("Show password"))
    };
    let button = IconButton::new(look.icon(icon))
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(label)
        .on_press(super::toggle_reveal)
        .build(&look.kit)
        .focus_ring(2.0, 0.0, look.kit.c.border_focus);
    crate::buttons::on_return(format!("{key}-reveal"), button)
}
