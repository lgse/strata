// SPDX-License-Identifier: MIT

use rune::{El, KeyEvent, LiveRegion, TextEdit, Tx, col, text};
use rune_kit::TextInput;
use strata_core::i18n::tr;
use strata_desktop::{keys::bindings::ENTER, settings::ColumnWidthRatios};

use super::{
    controls::{PageCtx, RowSpec, entry_kit, entry_surface, option_row_narrow},
    fonts,
};
use crate::{
    App,
    commands::{self, Situation},
    shell,
};

pub(super) const INPUT_KEY: &str = "settings-columns-width-ratio";

#[derive(Default)]
pub(super) struct Draft {
    pub(super) input: TextEdit,
}

impl Draft {
    pub(super) fn new(ratios: &ColumnWidthRatios) -> Self {
        Self {
            input: TextEdit::new(ratios.format()),
        }
    }

    pub(super) fn sync(&mut self, ratios: &ColumnWidthRatios) {
        let formatted = ratios.format();
        if !self.input.focused && self.input.text != formatted {
            self.input.replace_text(formatted);
        }
    }
}

fn commit(app: &mut App, normalize_text: bool, tx: &mut Tx) {
    let Some(parsed) = ColumnWidthRatios::parse(&app.settings_dialog.column_ratio.input.text)
    else {
        return;
    };
    if normalize_text {
        let formatted = parsed.format();
        if app.settings_dialog.column_ratio.input.text != formatted {
            app.settings_dialog
                .column_ratio
                .input
                .replace_text(formatted);
        }
    }
    if shell::preferences(app).columns_width_ratio != parsed {
        shell::saved(app).change(|prefs| prefs.columns_width_ratio = parsed);
        shell::sync_live_preferences(app, tx);
    }
}

pub(super) fn row(ctx: PageCtx<'_>) -> Option<El> {
    let app = ctx.app;
    let look = &app.look;
    let kit = &look.kit;
    let draft = &app.settings_dialog.column_ratio.input;
    let invalid = ColumnWidthRatios::parse(&draft.text).is_none();
    let error_msg = tr("Enter comma-separated numbers between 0.25 and 10 (e.g. 1, 2, 3).");
    let fill = ctx.layout.narrow_controls;
    let mut field = TextInput::new(draft)
        .label(tr("Column width ratio"))
        .placeholder("1")
        .invalid(invalid)
        .on_edit(|app: &mut App| &mut app.settings_dialog.column_ratio.input)
        .on_change(|app: &mut App, tx: &mut Tx| commit(app, false, tx))
        .on_key(|app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let at = Situation::of(app, tx);
            if commands::read(app, ev, &at, tx).untyped().is(ENTER) {
                commit(app, true, tx);
                return true;
            }
            false
        });
    if invalid {
        field = field.description(error_msg.clone());
    }
    if fill {
        field = field.width(None);
    } else {
        field = field.width(Some(160.0));
    }
    let input = entry_surface(look, field.build(&entry_kit(kit)).key(INPUT_KEY));
    let mut control = if fill {
        col().w_full().min_w(0.0).gap(4.0).child(input.w_full())
    } else {
        col().items_end().gap(4.0).child(input)
    };
    if invalid {
        control = control.child(
            text(error_msg)
                .key("settings-columns-width-ratio-error")
                .font(fonts::description(look))
                .color(kit.c.danger.fg)
                .live_region(LiveRegion::Polite)
                .wrap(),
        );
    }
    option_row_narrow(
        ctx,
        RowSpec::new(
            "columns-width-ratio",
            "Column width ratio",
            "Width multipliers for trailing panes in Columns view (e.g. 1, 2, 3). A single value scales all panes.",
        ),
        control,
    )
}
