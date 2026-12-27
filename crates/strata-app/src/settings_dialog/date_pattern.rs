// SPDX-License-Identifier: MIT

use rune::{El, KeyEvent, LiveRegion, TextEdit, Tx, col, row, text};
use rune_kit::TextInput;
use strata_core::{i18n::tr, util::custom_date_example};
use strata_desktop::keys::bindings::ENTER;

use super::{
    controls::{PageCtx, entry_kit, entry_surface, form_button, form_surface},
    fonts,
};
use crate::{
    App, buttons,
    commands::{self, Situation},
    shell,
};

#[derive(Default)]
pub(super) struct Draft {
    pub(super) input: TextEdit,
    saved: String,
}

impl Draft {
    pub(super) fn new(pattern: &str) -> Self {
        Self {
            input: TextEdit::new(pattern),
            saved: pattern.to_owned(),
        }
    }

    pub(super) fn sync(&mut self, pattern: &str) {
        if self.saved != pattern {
            if self.input.text == self.saved {
                self.input.replace_text(pattern.to_owned());
            }
            self.saved = pattern.to_owned();
        }
    }
}

fn apply(app: &mut App, tx: &mut Tx) {
    let pattern = &app.settings_dialog.date_pattern.input.text;
    if custom_date_example(pattern).is_none()
        || *pattern == shell::preferences(app).custom_date_format
    {
        return;
    }
    let pattern = pattern.clone();
    shell::saved(app).change(|prefs| prefs.custom_date_format = pattern);
    shell::sync_live_preferences(app, tx);
}

pub(super) fn editor(ctx: PageCtx<'_>) -> El {
    let app = ctx.app;
    let look = &app.look;
    let kit = &look.kit;
    let draft = &app.settings_dialog.date_pattern.input;
    let preview = custom_date_example(&draft.text);
    let invalid = preview.is_none();
    let status = preview.map_or_else(
        || tr("Invalid date format"),
        |value| format!("{}: {value}", tr("Preview")),
    );
    let field = TextInput::new(draft)
        .label(tr("Custom date format"))
        .description(status.clone())
        .width(None)
        .invalid(invalid)
        .on_edit(|app: &mut App| &mut app.settings_dialog.date_pattern.input)
        .on_key(|app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let at = Situation::of(app, tx);
            if commands::read(app, ev, &at, tx).untyped().is(ENTER) {
                apply(app, tx);
                return true;
            }
            false
        })
        .build(&entry_kit(kit))
        .key("settings-date-pattern");
    let button = form_button(tr("Apply"))
        .disabled(invalid || draft.text == shell::preferences(app).custom_date_format)
        .on_press(apply)
        .build(kit);
    col()
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .padding(ctx.layout.row_padding())
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .items_center()
                .gap(8.0)
                .child(entry_surface(look, field).min_w(0.0).grow(1.0))
                .child(buttons::on_return(
                    "settings-date-apply",
                    form_surface(look, button),
                )),
        )
        .child(
            text(status)
                .key("settings-date-preview")
                .font(fonts::text(look))
                .color(if invalid {
                    kit.c.danger.fg
                } else {
                    kit.c.text_base
                })
                .live_region(LiveRegion::Polite)
                .wrap(),
        )
        .child(
            text(tr(
                "%d day · %m month · %Y year · %H hour · %M minute · %S second",
            ))
            .font(fonts::description(look))
            .color(kit.c.text_muted)
            .wrap(),
        )
}
