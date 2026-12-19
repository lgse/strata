// SPDX-License-Identifier: MIT

use rune::{El, LiveRegion, TextEdit, Tx, col, row};
use rune_kit::{ControlSize, IconButton, IconButtonVariant};
use strata_components::controls::text_field::text_input;
use strata_components::dialog::form::{self, EntryState, Segment};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use strata_core::{i18n::tr, model::ArchiveFormat};
use strata_kit::{icons::IconName, look::Look};

use super::{Form, Notice};
use crate::{App, buttons, shell, slots::Frame};

const FORMATS: [(&str, &str, ArchiveFormat); 4] = [
    ("zip", "ZIP", ArchiveFormat::Zip),
    ("7z", "7Z", ArchiveFormat::SevenZ),
    ("tar-gz", "TAR.GZ", ArchiveFormat::TarGz),
    ("tar", "TAR", ArchiveFormat::Tar),
];

pub(super) fn name_key(generation: u64) -> String {
    format!("compress-{generation}-name")
}

pub(super) fn password_key(generation: u64) -> String {
    format!("compress-{generation}-password")
}

fn confirm_key(generation: u64) -> String {
    format!("compress-{generation}-confirm")
}

pub(super) fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let compress = &app.compress;
    if let Some(form) = &compress.form {
        let mut dialog = StrataDialog::new(
            format!("compress-{}", form.generation),
            form.title.clone(),
            super::cancel,
        )
        .open(compress.open)
        .subtitle(form.subtitle.clone())
        .icon(IconName::PackagePlus)
        .blocking(form.is_dirty())
        .children(body(&app.look, form))
        .secondary(tr("Cancel"), super::cancel)
        .primary_tx(tr("Compress"), super::submit)
        .initial_focus(Focus::First)
        .close_label(tr("Close dialog"));
        if let Some(view) = shell::view_focus(app) {
            dialog = dialog.return_focus(view);
        }
        dialog.build(&app.look, frame.layer);
    }
    if let Some(notice) = &compress.notice {
        build_notice(&app.look, notice, compress.notice_open, frame);
    }
    None
}

fn build_notice(look: &Look, notice: &Notice, open: bool, frame: &mut Frame<'_, App>) {
    StrataDialog::new(
        format!("compress-notice-{}", notice.generation),
        notice.title.clone(),
        super::close_notice,
    )
    .open(open)
    .stacked(true)
    .icon(IconName::Close)
    .tone(Tone::Danger)
    .subtitle(tr("The operation could not be completed"))
    .message(notice.message.clone())
    .primary(tr("Close"), super::close_notice)
    .initial_focus(Focus::Primary)
    .close_label(tr("Close dialog"))
    .width(MESSAGE_WIDTH)
    .build(look, frame.layer);
}

fn body(look: &Look, form: &Form) -> Vec<El> {
    let generation = form.generation;
    let mut items = vec![
        form::field_label(look, tr("Archive name")),
        name_field(look, form),
    ];
    if let Some(error) = form.name_error {
        items.push(
            form::field_error(look, tr(error))
                .key(format!(
                    "{}-error-{}",
                    name_key(generation),
                    form.name_error_attempt
                ))
                .live_region(LiveRegion::Polite),
        );
    }
    items.push(form::field_label(look, tr("archive.format")));
    items.push(format_choices(look, form));
    if form.format.supports_password() {
        items.push(protection_section(look, form));
    }
    items
}

fn name_field(look: &Look, form: &Form) -> El {
    let key = name_key(form.generation);
    let invalid = form.name_error.is_some();
    let mut input = field_input(look, &form.name, key.clone(), tr("Archive name"))
        .invalid(invalid)
        .on_edit(|app: &mut App| {
            let form = app.compress.form.as_mut().expect("compress form");
            &mut form.name
        })
        .on_input_change(|app: &mut App, _: &mut Tx| super::name_changed(app));
    if let Some(error) = form.name_error {
        input = input.description(tr(error));
    }
    let state = EntryState {
        focused: form.name.focused,
        invalid,
        disabled: false,
    };
    form::entry_frame(look, field_row(format!("{key}-frame")).child(input), state)
}

fn field_input(look: &Look, edit: &TextEdit, key: String, label: String) -> El {
    let ink = look.kit.c.text_base;
    text_input(edit, form::entry_font(look))
        .single_line()
        .key(key)
        .label(label)
        .color(ink)
        .caret(look.kit.c.bg_accent, look.kit.c.bg_accent)
        .selection_style(form::entry_selection(look))
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
}

fn format_choices(look: &Look, form: &Form) -> El {
    let generation = form.generation;
    let keys = FORMATS.map(|(slug, _, _)| format!("compress-{generation}-format-{slug}"));
    let segments = FORMATS
        .iter()
        .zip(&keys)
        .map(|(&(_, label, format), key)| {
            Segment::new(
                key.clone(),
                tr(label),
                form.format == format,
                move |app: &mut App, _: &mut Tx| super::choose_format(app, format),
            )
        })
        .collect();
    buttons::horizontal_arrows::<App>(
        form::segmented(look, format!("compress-{generation}-format"), segments),
        keys.into(),
    )
}

fn protection_section(look: &Look, form: &Form) -> El {
    let generation = form.generation;
    let none_key = format!("compress-{generation}-protection-none");
    let pass_key = format!("compress-{generation}-protection-password");
    let segments = vec![
        Segment::new(
            none_key.clone(),
            tr("No password"),
            !form.password_protected,
            |app: &mut App, tx: &mut Tx| super::set_password_protected(app, false, tx),
        ),
        Segment::new(
            pass_key.clone(),
            tr("Password protected"),
            form.password_protected,
            |app: &mut App, tx: &mut Tx| super::set_password_protected(app, true, tx),
        ),
    ];
    let bar = buttons::horizontal_arrows::<App>(
        form::segmented(look, format!("compress-{generation}-protection"), segments),
        vec![none_key, pass_key],
    );
    let mut group = col()
        .w_full()
        .gap(form::GROUP_GAP)
        .child(form::field_label(look, tr("Protection")))
        .child(bar);
    if form.password_protected {
        group = group.child(password_fields(look, form));
    }
    group
}

fn password_fields(look: &Look, form: &Form) -> El {
    let generation = form.generation;
    let password = secret_field(
        look,
        &form.password,
        SecretSpec {
            key: password_key(generation),
            label: tr("Password"),
            revealed: form.password_revealed,
            on_edit: |app| &mut app.compress.form.as_mut().expect("compress form").password,
            on_toggle: |app| {
                if let Some(form) = &mut app.compress.form {
                    form.password_revealed = !form.password_revealed;
                }
            },
        },
    );
    let confirm = secret_field(
        look,
        &form.confirm,
        SecretSpec {
            key: confirm_key(generation),
            label: tr("Confirm password"),
            revealed: form.confirm_revealed,
            on_edit: |app| &mut app.compress.form.as_mut().expect("compress form").confirm,
            on_toggle: |app| {
                if let Some(form) = &mut app.compress.form {
                    form.confirm_revealed = !form.confirm_revealed;
                }
            },
        },
    );
    col()
        .w_full()
        .gap(form::GROUP_GAP)
        .child(form::field_label(look, tr("Password")))
        .child(password)
        .child(form::field_label(look, tr("Confirm password")))
        .child(confirm)
}

struct SecretSpec {
    key: String,
    label: String,
    revealed: bool,
    on_edit: fn(&mut App) -> &mut TextEdit,
    on_toggle: fn(&mut App),
}

fn secret_field(look: &Look, edit: &TextEdit, spec: SecretSpec) -> El {
    let input = field_input(look, edit, spec.key.clone(), spec.label)
        .revealed(spec.revealed)
        .on_edit(spec.on_edit);
    let peek_icon = if spec.revealed {
        IconName::EyeOff
    } else {
        IconName::Eye
    };
    let peek_label = if spec.revealed {
        tr("Hide password")
    } else {
        tr("Show password")
    };
    let peek = crate::buttons::on_return(
        format!("{}-reveal", spec.key),
        IconButton::new(look.icon(peek_icon))
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(peek_label)
            .on_press(spec.on_toggle)
            .build(&look.kit)
            .focus_ring(2.0, 0.0, look.kit.c.border_focus),
    );
    let inner = field_row(format!("{}-frame", spec.key))
        .child(input)
        .child(peek);
    let state = EntryState {
        focused: edit.focused,
        ..EntryState::default()
    };
    form::entry_frame(look, inner, state)
}

fn field_row(key: String) -> El {
    row().key(key).gap(4.0).items_center().min_w(0.0)
}
