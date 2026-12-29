// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use rune::{El, Tx, col, row, text};
use strata_components::dialog::keep_words_whole;
use strata_core::i18n::tr;
use strata_desktop::portal_setup::udiskie::UdiskieStatus;
use strata_kit::{icons::IconName, look::Look};

use super::{
    Applying, DesktopIntegrationState, InlineMessage, PORTAL_PACKAGE_NOTE, PortalPair, RowState,
    UDISKIE_PACKAGE_NOTE, apply_portal, apply_udiskie, setup_running,
};
use crate::{
    App, buttons,
    settings_dialog::{
        controls::{
            DialogButton, PageCtx, RowSpec, dialog_button, group_card, pref_switch, row_pad,
        },
        step_aside,
    },
    shell,
};

const PORTAL_DESCRIPTION: &str = "Use Strata for Open and Save dialogs, opening folders, and Reveal in File Manager. On Omarchy, this also sets file-manager keyboard shortcuts. Close open file dialogs before changing setup.";
const UDISKIE_DESCRIPTION: &str = "When you plug in an encrypted drive, open Strata with the password prompt instead of udiskie's dialog. On Omarchy this edits `~/.config/udiskie/config.yml` and restarts udiskie.";

struct ActionButton {
    key: &'static str,
    label: String,
    primary: bool,
    disabled: bool,
    stretched: bool,
    on_press: fn(&mut App, &mut Tx),
}

struct ActionConfig {
    restore_key: &'static str,
    enable_key: &'static str,
    enable_idle: &'static str,
    enable_busy: &'static str,
    on_restore: fn(&mut App, &mut Tx),
    on_enable: fn(&mut App, &mut Tx),
}

struct RowFlags {
    configured: bool,
    installed: bool,
}

const PORTAL_ACTIONS: ActionConfig = ActionConfig {
    restore_key: "settings-desktop-restore",
    enable_key: "settings-desktop-complete",
    enable_idle: "Complete setup",
    enable_busy: "Completing setup…",
    on_restore: |app, tx| {
        step_aside(app, tx);
        apply_portal(app, false);
    },
    on_enable: |app, tx| {
        step_aside(app, tx);
        apply_portal(app, true);
    },
};

const UDISKIE_ACTIONS: ActionConfig = ActionConfig {
    restore_key: "settings-udiskie-restore",
    enable_key: "settings-udiskie-use",
    enable_idle: "Use Strata",
    enable_busy: "Using Strata…",
    on_restore: |app, tx| {
        step_aside(app, tx);
        apply_udiskie(app, false);
    },
    on_enable: |app, tx| {
        step_aside(app, tx);
        apply_udiskie(app, true);
    },
};

pub(in crate::settings_dialog) fn section(ctx: PageCtx<'_>) -> Option<El> {
    let state = &ctx.app.settings_dialog.desktop_integration;
    let mut rows = if state.runtime_enabled() {
        vec![portal_row(ctx, &state.portal), udiskie_row(ctx, state)]
    } else {
        vec![
            package_row(ctx, "desktop", "System file manager", PORTAL_PACKAGE_NOTE),
            package_row(
                ctx,
                "udiskie-unlock",
                "Unlock encrypted volumes",
                UDISKIE_PACKAGE_NOTE,
            ),
        ]
    };
    rows.push(pref_switch(
        ctx,
        RowSpec::new(
            "shared-chooser-folder",
            "Share the last folder across apps",
            "Start Open and Save dialogs in the last folder used instead of the folder suggested by the app.",
        ),
        shell::preferences(ctx.app).shared_chooser_folder,
        |s, v| s.shared_chooser_folder = v,
    ));
    group_card(&ctx.app.look, rows)
}

fn package_row(ctx: PageCtx<'_>, row_key: &str, title: &str, note: &str) -> Option<El> {
    if !ctx.search.shows_row(ctx.app, row_key) {
        return None;
    }
    let look = &ctx.app.look;
    let note_text = tr(note);
    let content = row_container(ctx, title, &note_text);
    ctx.search.row(ctx.app, look, row_key, content)
}

fn row_container(ctx: PageCtx<'_>, title: &str, description: &str) -> El {
    let look = &ctx.app.look;
    let kit = &look.kit;
    col()
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(3.0)
        .child(
            ctx.search
                .title(ctx.app, look, &tr(title), fonts::title(look)),
        )
        .child(
            text(keep_words_whole(description))
                .label(description.to_owned())
                .font(fonts::description(look))
                .color(kit.c.text_muted)
                .wrap(),
        )
}

fn portal_row(ctx: PageCtx<'_>, state: &RowState<PortalPair>) -> Option<El> {
    if !ctx.search.shows_row(ctx.app, "desktop") {
        return None;
    }
    let look = &ctx.app.look;
    let mut content = row_container(ctx, "System file manager", &tr(PORTAL_DESCRIPTION));
    if let Some((chooser, manager)) = state.status {
        let items = [
            (
                "settings-desktop-indicator-dialogs",
                "Open and Save dialogs",
                Some(chooser.configured),
            ),
            (
                "settings-desktop-indicator-folders",
                "Opening folders",
                Some(manager.default),
            ),
            (
                "settings-desktop-indicator-reveal",
                "Reveal in File Manager",
                Some(manager.has_service),
            ),
            (
                "settings-desktop-indicator-shortcuts",
                "Keyboard shortcuts",
                manager.shortcuts,
            ),
        ];
        content = content.child(indicator_list(look, &items));
    }
    if let Some(message) = &state.message {
        content = content.child(inline_message(look, "settings-desktop-message", message));
    }
    content = content.child(row_actions(
        ctx,
        state,
        portal_flags(state.status),
        &PORTAL_ACTIONS,
    ));
    ctx.search.row(ctx.app, look, "desktop", content)
}

fn udiskie_row(ctx: PageCtx<'_>, state: &DesktopIntegrationState) -> Option<El> {
    if !state.udiskie_available || !ctx.search.shows_row(ctx.app, "udiskie-unlock") {
        return None;
    }
    let look = &ctx.app.look;
    let udiskie = &state.udiskie;
    let mut content = row_container(ctx, "Unlock encrypted volumes", &tr(UDISKIE_DESCRIPTION));
    if let Some(status) = udiskie.status {
        let items = [(
            "settings-udiskie-indicator",
            "Unlock encrypted volumes",
            Some(status.configured),
        )];
        content = content.child(indicator_list(look, &items));
    }
    if let Some(message) = &udiskie.message {
        content = content.child(inline_message(look, "settings-udiskie-message", message));
    }
    content = content.child(row_actions(
        ctx,
        udiskie,
        udiskie_flags(udiskie.status),
        &UDISKIE_ACTIONS,
    ));
    ctx.search.row(ctx.app, look, "udiskie-unlock", content)
}

fn portal_flags(status: Option<PortalPair>) -> RowFlags {
    let Some((chooser, manager)) = status else {
        return RowFlags {
            configured: false,
            installed: false,
        };
    };
    let configured = [
        chooser.configured,
        manager.default,
        manager.has_service,
        manager.shortcuts != Some(false),
    ]
    .into_iter()
    .all(|ok| ok);
    let installed = [
        chooser.configured,
        chooser.has_installation,
        manager.default,
        manager.has_installation,
        manager.shortcuts == Some(true),
    ]
    .into_iter()
    .any(|flag| flag);
    RowFlags {
        configured,
        installed,
    }
}

fn udiskie_flags(status: Option<UdiskieStatus>) -> RowFlags {
    match status {
        Some(status) => RowFlags {
            configured: status.configured,
            installed: status.has_installation,
        },
        None => RowFlags {
            configured: false,
            installed: false,
        },
    }
}

fn enable_button_label<T>(state: &RowState<T>, idle: &str, busy: &str) -> String {
    if state.applying == Some(Applying::Enable) {
        return tr(busy);
    }
    if !state.known && !state.has_error() {
        return tr("Checking status…");
    }
    tr(idle)
}

fn restore_button_label<T>(state: &RowState<T>) -> String {
    if state.applying == Some(Applying::Disable) {
        tr("Restoring defaults…")
    } else {
        tr("Restore default")
    }
}

fn row_disabled<T>(state: &RowState<T>) -> bool {
    !state.known || state.busy() || setup_running()
}

fn row_actions<T>(
    ctx: PageCtx<'_>,
    state: &RowState<T>,
    flags: RowFlags,
    config: &ActionConfig,
) -> El {
    let look = &ctx.app.look;
    let stretched = ctx.layout.compact_content;
    let disabled = row_disabled(state);
    let mut bar = actions_bar(stretched);
    if state.known && flags.installed {
        bar = bar.child(action_button(
            look,
            ActionButton {
                key: config.restore_key,
                label: restore_button_label(state),
                primary: false,
                disabled,
                stretched,
                on_press: config.on_restore,
            },
        ));
    }
    if !flags.configured || !state.known {
        bar = bar.child(action_button(
            look,
            ActionButton {
                key: config.enable_key,
                label: enable_button_label(state, config.enable_idle, config.enable_busy),
                primary: true,
                disabled,
                stretched,
                on_press: config.on_enable,
            },
        ));
    }
    bar
}

fn indicator_list(look: &Look, items: &[(&'static str, &'static str, Option<bool>)]) -> El {
    let mut list = col().w_full().min_w(0.0).py(7.0).gap(4.0);
    for &(key, name, configured) in items {
        let Some(configured) = configured else {
            continue;
        };
        list = list.child(indicator_row(look, key, name, configured));
    }
    list
}

fn indicator_row(look: &Look, key: &'static str, name: &'static str, configured: bool) -> El {
    let kit = &look.kit;
    let glyph = if configured {
        IconName::Check
    } else {
        IconName::Close
    };
    let description = indicator_description(name, configured);
    row()
        .key(key)
        .role("status")
        .label(description)
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .items_center()
        .child(fonts::glyph(look, glyph, 16.0).color(kit.c.icon_accent))
        .child(
            text(tr(name))
                .font(fonts::text(look))
                .color(kit.c.text_base)
                .wrap()
                .a11y_hidden(),
        )
}

pub(super) fn indicator_description(name: &str, configured: bool) -> String {
    rust_i18n::t!(
        "%{name}: %{status}",
        name = tr(name),
        status = tr(if configured {
            "Configured"
        } else {
            "Not configured"
        })
    )
    .into_owned()
}

fn inline_message(look: &Look, key: &'static str, message: &InlineMessage) -> El {
    let kit = &look.kit;
    let color = if message.is_error() {
        kit.c.danger.fg
    } else {
        kit.c.text_muted
    };
    col().w_full().min_w(0.0).pt(6.0).child(
        text(keep_words_whole(&message.text))
            .key(key)
            .label(message.text.clone())
            .font(fonts::description(look))
            .color(color)
            .wrap(),
    )
}

/// Side by side at the row's end, or one full-width button per line once the content reflows.
fn actions_bar(stacked: bool) -> El {
    let bar = if stacked {
        col()
    } else {
        row().justify_end().items_center()
    };
    bar.w_full().min_w(0.0).gap(8.0)
}

fn action_button(look: &Look, spec: ActionButton) -> El {
    let surface = dialog_button(
        look,
        DialogButton {
            label: spec.label,
            primary: spec.primary,
            disabled: spec.disabled,
            on_press: spec.on_press,
        },
    );
    let surface = if spec.stretched {
        surface.w_full()
    } else {
        surface
    };
    buttons::on_return(spec.key, surface)
}
