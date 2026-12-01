// SPDX-License-Identifier: MIT

use rune::{El, LiveRegion, TextEdit, Tx, col, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone, keep_words_whole};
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
        .icon(IconName::Archive)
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
    let mut sections = vec![
        name_section(look, form),
        labeled_group(look, &tr("archive.format"), format_choices(look, form)),
    ];
    if form.format.supports_password() {
        sections.push(protection_section(look, form));
    }
    sections
}

fn name_section(look: &Look, form: &Form) -> El {
    let mut group = labeled_group(look, &tr("Archive name"), name_field(look, form));
    if let Some(error) = form.name_error {
        let message = tr(error);
        group = group.child(
            text(keep_words_whole(&message))
                .label(message)
                .key(format!(
                    "{}-error-{}",
                    name_key(form.generation),
                    form.name_error_attempt
                ))
                .font(look.kit.ty.small)
                .color(look.kit.c.danger.fg)
                .wrap()
                .live_region(LiveRegion::Polite),
        );
    }
    group
}

fn labeled_group(look: &Look, label: &str, control: El) -> El {
    col()
        .w_full()
        .gap(look.space.xs)
        .child(
            text(label.to_owned())
                .font(look.kit.ty.ui_medium)
                .color(look.kit.c.text_base),
        )
        .child(control)
}

fn name_field(look: &Look, form: &Form) -> El {
    let kit = &look.kit;
    let key = name_key(form.generation);
    let invalid = form.name_error.is_some();
    let ink = if invalid && kit.invalid_text {
        kit.c.danger.fg
    } else {
        kit.c.text_base
    };
    let mut input = text_input(&form.name, kit.ty.ui)
        .single_line()
        .key(key.clone())
        .label(tr("Archive name"))
        .color(ink)
        .caret(ink, kit.selection())
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .invalid(invalid)
        .on_edit(|app: &mut App| {
            let form = app.compress.form.as_mut().expect("compress form");
            &mut form.name
        })
        .on_input_change(|app: &mut App, _: &mut Tx| super::name_changed(app));
    if let Some(error) = form.name_error {
        input = input.description(tr(error));
    }
    let inner = field_row(look, format!("{key}-frame")).child(input);
    field_frame(look, inner, form.name.focused, invalid)
}

fn format_choices(look: &Look, form: &Form) -> El {
    let generation = form.generation;
    let keys = FORMATS.map(|(slug, _, _)| format!("compress-{generation}-format-{slug}"));
    let buttons = FORMATS.map(|(slug, label, format)| {
        let active = form.format == format;
        segment_button(
            look,
            format!("compress-{generation}-format-{slug}"),
            tr(label),
            active,
        )
        .on_press(move |app: &mut App| super::choose_format(app, format))
    });
    segmented_bar(
        look,
        format!("compress-{generation}-format"),
        buttons,
        keys.into(),
    )
}

fn protection_section(look: &Look, form: &Form) -> El {
    let generation = form.generation;
    let none_key = format!("compress-{generation}-protection-none");
    let pass_key = format!("compress-{generation}-protection-password");
    let choices = [
        segment_button(
            look,
            none_key.clone(),
            tr("No password"),
            !form.password_protected,
        )
        .on_press_tx(|app: &mut App, tx: &mut Tx| super::set_password_protected(app, false, tx)),
        segment_button(
            look,
            pass_key.clone(),
            tr("Password protected"),
            form.password_protected,
        )
        .on_press_tx(|app: &mut App, tx: &mut Tx| super::set_password_protected(app, true, tx)),
    ];
    let bar = segmented_bar(
        look,
        format!("compress-{generation}-protection"),
        choices,
        vec![none_key, pass_key],
    );
    let mut group = labeled_group(look, &tr("Protection"), bar);
    if form.password_protected {
        group = group.child(password_fields(look, form)).gap(look.space.sm);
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
        .gap(look.space.sm)
        .child(labeled_group(look, &tr("Password"), password))
        .child(labeled_group(look, &tr("Confirm password"), confirm))
}

struct SecretSpec {
    key: String,
    label: String,
    revealed: bool,
    on_edit: fn(&mut App) -> &mut TextEdit,
    on_toggle: fn(&mut App),
}

fn secret_field(look: &Look, edit: &TextEdit, spec: SecretSpec) -> El {
    let kit = &look.kit;
    let ink = kit.c.text_base;
    let input = text_input(edit, kit.ty.ui)
        .single_line()
        .key(spec.key.clone())
        .label(spec.label)
        .color(ink)
        .caret(ink, kit.selection())
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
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
            .build(&look.accent_icon_kit())
            .focus_ring(2.0, 0.0, kit.c.border_focus),
    );
    let inner = field_row(look, format!("{}-frame", spec.key))
        .child(input)
        .child(peek);
    field_frame(look, inner, edit.focused, false)
}

fn field_row(look: &Look, key: String) -> El {
    row()
        .key(key)
        .w_full()
        .h(look.frame.control)
        .px(look.space.sm)
        .gap(look.space.xs)
        .items_center()
        .min_w(0.0)
}

fn field_frame(look: &Look, inner: El, focused: bool, invalid: bool) -> El {
    let kit = &look.kit;
    let framed = inner
        .role("textbox")
        .radius(kit.radius.md)
        .fill(kit.c.bg_base)
        .token_motion(kit.motion.control);
    if invalid {
        framed.outline(1.0, -1.0, kit.c.danger.fg)
    } else if focused {
        framed.outline(1.0, -1.0, kit.c.border_focus)
    } else {
        kit.elevate(framed, kit.elevation.input())
    }
}

fn segment_button(look: &Look, key: String, label: String, active: bool) -> SegmentButton<'_> {
    SegmentButton {
        look,
        key,
        label,
        active,
    }
}

struct SegmentButton<'a> {
    look: &'a Look,
    key: String,
    label: String,
    active: bool,
}

impl SegmentButton<'_> {
    fn on_press(self, press: impl Fn(&mut App) + 'static) -> El {
        self.on_press_tx(move |app, _| press(app))
    }

    fn on_press_tx(self, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
        let variant = if self.active {
            ButtonVariant::Neutral
        } else {
            ButtonVariant::Ghost
        };
        Button::new(self.label)
            .variant(variant)
            .control_size(ControlSize::Small)
            .on_press_tx(press)
            .build(&self.look.kit)
            .key(self.key)
            .grow(1.0)
            .checked(self.active)
    }
}

fn segmented_bar<const N: usize>(
    look: &Look,
    key: String,
    bar_buttons: [El; N],
    keys: Vec<String>,
) -> El {
    let kit = &look.kit;
    let bar = row()
        .key(key)
        .w_full()
        .gap(look.space.xxs)
        .px(look.space.xxs)
        .py(look.space.xxs)
        .radius(kit.radius.md)
        .fill(kit.c.layer_01)
        .children(bar_buttons);
    buttons::horizontal_arrows::<App>(bar, keys)
}
