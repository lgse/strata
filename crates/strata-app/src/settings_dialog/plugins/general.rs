// SPDX-License-Identifier: MIT

//! The card above the list: the switch for all plugins, and behind a disclosure the plugins
//! folder and the automatic updates.

use rune::{Cursor, El, Tx, col, row, text};
use rune_kit::headless::Disclosure;
use strata_core::i18n::tr;
use strata_kit::icons::IconName;

use super::super::{
    controls::{
        PageCtx, RowSpec, action_surface, first_section_heading, form_button, group_card,
        option_row, row_pad, switch_row, under_divider,
    },
    extras, fonts, general_more,
};
use super::{GLOBAL_ENABLE_KEY, PLUGINS_FOLDER_KEY, open_plugins_folder};
use crate::{App, buttons, shell};

pub(super) const RELOAD_ALL_KEY: &str = "settings-plugins-reload-all";
pub(super) const OPEN_FOLDER_KEY: &str = "settings-plugins-open-folder";
pub(super) const OPTIONS_KEY: &str = "settings-plugins-options";

pub(super) fn build(ctx: PageCtx<'_>) -> Vec<El> {
    let app = ctx.app;
    let prefs = shell::preferences(app);
    let enable = switch_row(
        ctx,
        RowSpec::new(
            GLOBAL_ENABLE_KEY,
            "Enable plugins",
            "Run custom Luau plugins for file previews, folder annotations, sidebar sections, and search sources.",
        ),
        prefs.plugins_enabled,
        |app, on, tx| {
            shell::saved(app).change(|s| s.plugins_enabled = on);
            shell::sync_live_preferences(app, tx);
        },
    );
    // A search of Settings shows the rows it matches, not what hides them.
    let rows = if app.settings_dialog.search.searching() {
        vec![enable, folder_row(ctx), extras::automatic_row(ctx)]
    } else {
        vec![enable, Some(options(ctx))]
    };
    let Some(card) = group_card(&app.look, rows) else {
        return Vec::new();
    };
    let heading = first_section_heading(ctx, "plugins-general", "PLUGINS");
    heading.into_iter().chain([card]).collect()
}

fn plugins_dir(app: &App) -> String {
    general_more::abbreviate_home(&crate::plugins::service(app).plugins_dir())
}

fn folder_row(ctx: PageCtx<'_>) -> Option<El> {
    let look = &ctx.app.look;
    let reload_btn = form_button(tr("Reload plugins"))
        .on_press(|app: &mut App, _: &mut Tx| {
            crate::plugins::service(app).reload_all();
        })
        .build(&look.kit);
    let open_btn = form_button(tr("Open plugins folder"))
        .on_press(|app: &mut App, _: &mut Tx| open_plugins_folder(app))
        .build(&look.kit);
    let mut actions = row()
        .gap(8.0)
        .items_center()
        .flex_wrap()
        .child(buttons::on_return(
            RELOAD_ALL_KEY,
            action_surface(look, reload_btn),
        ))
        .child(buttons::on_return(
            OPEN_FOLDER_KEY,
            action_surface(look, open_btn),
        ));
    if ctx.layout.compact_content {
        actions = actions.w_full().min_w(0.0);
    }
    option_row(
        ctx,
        RowSpec::new(PLUGINS_FOLDER_KEY, "Plugins folder", "").note(None),
        col()
            .gap(6.0)
            .child(
                text(plugins_dir(ctx.app))
                    .font(fonts::description(look))
                    .color(look.kit.c.text_muted)
                    .truncate(),
            )
            .child(actions),
    )
}

/// The rows few people need, closed until asked for so that the list starts near the top.
fn options(ctx: PageCtx<'_>) -> El {
    let look = &ctx.app.look;
    let c = &look.kit.c;
    let open = ctx.app.settings_dialog.plugins.library.options_open;
    let chevron = if open {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    let title = tr("Folder and updates");
    let face = row()
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(look.space.sm)
        .items_center()
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, -2.0, c.border_focus)
        .hover_fill(look.kit.alpha(c.bg_accent, 0.08))
        .child(fonts::glyph(look, chevron, 16.0).color(c.icon_accent))
        .child(
            text(title.clone())
                .font(fonts::title(look))
                .color(c.text_base),
        )
        .children((!open).then(|| {
            text(plugins_dir(ctx.app))
                .font(fonts::description(look))
                .color(c.text_muted)
                .truncate()
                .min_w(0.0)
                .grow(1.0)
                .a11y_hidden()
        }));
    let border = super::super::controls::panel_border(look);
    let (trigger, rows) = Disclosure::new("settings-plugins-options-row", open)
        .trigger_key(OPTIONS_KEY)
        .content_key("settings-plugins-options-rows")
        .label(title)
        .trigger(face)
        .content_with(|| {
            let rows = [folder_row(ctx), extras::automatic_row(ctx)];
            col().w_full().min_w(0.0).children(
                rows.into_iter()
                    .flatten()
                    .map(|row| under_divider(border, row)),
            )
        })
        .on_toggle_tx(move |app: &mut App, tx| {
            app.settings_dialog.plugins.library.options_open = !open;
            tx.focus(OPTIONS_KEY, tx.by_keys() || tx.focus_visible());
        })
        .build_parts();
    col().w_full().min_w(0.0).child(trigger).children(rows)
}
