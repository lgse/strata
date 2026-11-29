// SPDX-License-Identifier: MIT

use rune::{El, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant};
use strata_components::dialog::keep_words_whole;
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};

use super::{
    Applying, DesktopIntegrationState, InlineMessage, PORTAL_PACKAGE_NOTE, PortalRowState,
    UDISKIE_PACKAGE_NOTE, UdiskieRowState, apply_portal, apply_udiskie,
};
use crate::{
    App, buttons, portal_offer,
    settings_dialog::controls::{PageCtx, group_card},
};

const PORTAL_DESCRIPTION: &str = "Use Strata for Open and Save dialogs, opening folders, and Reveal in File Manager. On Omarchy, this also sets file-manager keyboard shortcuts. Close open file dialogs before changing setup.";
const UDISKIE_DESCRIPTION: &str = "When you plug in an encrypted drive, open Strata with the password prompt instead of udiskie's dialog. On Omarchy this edits `~/.config/udiskie/config.yml` and restarts udiskie.";

pub(in crate::settings_dialog) fn section(ctx: PageCtx<'_>) -> Option<El> {
    let state = &ctx.app.settings_dialog.desktop_integration;
    let rows = if state.runtime_enabled() {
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
        .px(18.0)
        .py(16.0)
        .gap(3.0)
        .child(
            ctx.search
                .title(ctx.app, look, &tr(title), kit.ty.ui_medium),
        )
        .child(
            text(keep_words_whole(description))
                .label(description.to_owned())
                .font(kit.ty.small)
                .color(kit.c.text_muted)
                .wrap(),
        )
}

fn portal_row(ctx: PageCtx<'_>, state: &PortalRowState) -> Option<El> {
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
    content = content.child(portal_actions(look, state));
    ctx.search.row(ctx.app, look, "desktop", content)
}

fn portal_actions(look: &Look, state: &PortalRowState) -> El {
    let (configured, installed) = match state.status {
        Some((chooser, manager)) => (
            chooser.configured
                && manager.default
                && manager.has_service
                && manager.shortcuts != Some(false),
            chooser.configured
                || chooser.has_installation
                || manager.default
                || manager.has_installation
                || manager.shortcuts == Some(true),
        ),
        None => (false, false),
    };
    let disabled = !state.known || state.busy() || portal_offer::setup_running();
    let complete_label = match state.applying {
        Some(Applying::Enable) => tr("Completing setup…"),
        _ if !state.known && !state.has_error() => tr("Checking status…"),
        _ => tr("Complete setup"),
    };
    let restore_label = match state.applying {
        Some(Applying::Disable) => tr("Restoring defaults…"),
        _ => tr("Restore default"),
    };
    let mut buttons_bar = actions_bar(look);
    if state.known && installed {
        buttons_bar = buttons_bar.child(action_button(
            look,
            "settings-desktop-restore",
            restore_label,
            ButtonVariant::Neutral,
            disabled,
            |app, _| apply_portal(app, false),
        ));
    }
    if !configured || !state.known {
        buttons_bar = buttons_bar.child(action_button(
            look,
            "settings-desktop-complete",
            complete_label,
            ButtonVariant::Submit,
            disabled,
            |app, _| apply_portal(app, true),
        ));
    }
    buttons_bar
}

fn udiskie_row(ctx: PageCtx<'_>, state: &DesktopIntegrationState) -> Option<El> {
    if !state.udiskie.available || !ctx.search.shows_row(ctx.app, "udiskie-unlock") {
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
    content = content.child(udiskie_actions(look, udiskie));
    ctx.search.row(ctx.app, look, "udiskie-unlock", content)
}

fn udiskie_actions(look: &Look, state: &UdiskieRowState) -> El {
    let (configured, installed) = match state.status {
        Some(status) => (status.configured, status.has_installation),
        None => (false, false),
    };
    let disabled = !state.known || state.busy() || portal_offer::setup_running();
    let use_label = match state.applying {
        Some(Applying::Enable) => tr("Using Strata…"),
        _ if !state.known && !state.has_error() => tr("Checking status…"),
        _ => tr("Use Strata"),
    };
    let restore_label = match state.applying {
        Some(Applying::Disable) => tr("Restoring defaults…"),
        _ => tr("Restore default"),
    };
    let mut buttons_bar = actions_bar(look);
    if state.known && installed {
        buttons_bar = buttons_bar.child(action_button(
            look,
            "settings-udiskie-restore",
            restore_label,
            ButtonVariant::Neutral,
            disabled,
            |app, _| apply_udiskie(app, false),
        ));
    }
    if !configured || !state.known {
        buttons_bar = buttons_bar.child(action_button(
            look,
            "settings-udiskie-use",
            use_label,
            ButtonVariant::Submit,
            disabled,
            |app, _| apply_udiskie(app, true),
        ));
    }
    buttons_bar
}

fn indicator_list(look: &Look, items: &[(&'static str, &'static str, Option<bool>)]) -> El {
    let mut list = col().w_full().min_w(0.0).pt(8.0).pb(4.0).gap(4.0);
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
    let glyph_color = if configured {
        kit.c.icon_accent
    } else {
        kit.c.text_muted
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
        .child(
            icon(look.icon(glyph), look.icon_size.sm)
                .color(glyph_color)
                .a11y_hidden(),
        )
        .child(
            text(tr(name))
                .font(kit.ty.ui)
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
    let color = if message.is_error {
        kit.c.danger.fg
    } else {
        kit.c.text_muted
    };
    col().w_full().min_w(0.0).pt(6.0).child(
        text(keep_words_whole(&message.text))
            .key(key)
            .label(message.text.clone())
            .font(kit.ty.small)
            .color(color)
            .wrap(),
    )
}

fn actions_bar(look: &Look) -> El {
    row()
        .w_full()
        .min_w(0.0)
        .pt(10.0)
        .gap(look.space.sm)
        .flex_wrap()
        .justify_end()
        .items_center()
}

fn action_button(
    look: &Look,
    key: &'static str,
    label: String,
    variant: ButtonVariant,
    disabled: bool,
    on_press: fn(&mut App, &mut Tx),
) -> El {
    let button = Button::new(label)
        .variant(variant)
        .disabled(disabled)
        .on_press_tx(on_press)
        .build(&look.kit);
    buttons::on_return(key, button)
}
