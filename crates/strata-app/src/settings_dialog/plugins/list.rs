// SPDX-License-Identifier: MIT

//! Global plugin controls card and installed plugins list for Settings → Plugins.

use std::rc::Rc;

use rune::{Color, Cursor, El, Tx, col, row, text};
use strata_components::controls::switch::Switch;
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};
use strata_plugin_ir::{Capability, PluginDescriptor, PluginHealth, PluginSource};

use super::super::{
    controls::{
        PageCtx, RowSpec, action_surface, first_section_heading, form_button, group_card,
        option_row, row_pad, section_heading, switch_row,
    },
    fonts, general_more,
};
use super::fields::{BadgeTone, IconActionSpec, badge_pill, icon_action_button};
use super::{
    GLOBAL_ENABLE_KEY, PLUGINS_FOLDER_KEY, open_plugins_folder, plugin_target_id, select_plugin,
};
use crate::{App, buttons, shell};

pub(super) const RELOAD_ALL_KEY: &str = "settings-plugins-reload-all";
pub(super) const OPEN_FOLDER_KEY: &str = "settings-plugins-open-folder";
pub(super) const EMPTY_OPEN_FOLDER_KEY: &str = "settings-plugins-empty-open-folder";

pub(super) fn build_global_section(ctx: PageCtx<'_>) -> Vec<El> {
    let app = ctx.app;
    let prefs = shell::preferences(app);
    let look = &app.look;
    let dir_display = general_more::abbreviate_home(&crate::plugins::service(app).plugins_dir());

    let reload_btn = form_button(tr("Reload plugins"))
        .on_press_tx(|app: &mut App, _: &mut Tx| {
            crate::plugins::service(app).reload_all();
        })
        .build(&look.kit);
    let open_btn = form_button(tr("Open plugins folder"))
        .on_press_tx(|app: &mut App, _: &mut Tx| open_plugins_folder(app))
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

    let rows = vec![
        switch_row(
            ctx,
            RowSpec::new(
                GLOBAL_ENABLE_KEY,
                "Enable plugins",
                "Run custom Luau preview plugins for supported file types.",
            ),
            prefs.plugins_enabled,
            |app, on, tx| {
                shell::saved(app).change(|s| s.plugins_enabled = on);
                shell::sync_live_preferences(app, tx);
            },
        ),
        option_row(
            ctx,
            RowSpec::new(PLUGINS_FOLDER_KEY, "Plugins folder", "").note(None),
            col()
                .gap(6.0)
                .child(
                    text(dir_display)
                        .font(fonts::description(look))
                        .color(look.kit.c.text_muted)
                        .truncate(),
                )
                .child(actions),
        ),
    ];

    let Some(card) = group_card(look, rows) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(heading) = first_section_heading(ctx, "plugins-general", "PLUGINS") {
        out.push(heading);
    }
    out.push(card);
    out
}

pub(super) fn build_installed_section(
    ctx: PageCtx<'_>,
    all_descriptors: &[PluginDescriptor],
    visible: &[&PluginDescriptor],
    selected_id: Option<&str>,
) -> Vec<El> {
    let look = &ctx.app.look;
    let searching = ctx.app.settings_dialog.search.searching();

    if all_descriptors.is_empty() {
        if searching {
            return Vec::new();
        }
        return build_empty_installed_section(ctx);
    }

    if visible.is_empty() {
        return Vec::new();
    }

    let rows: Vec<Option<El>> = visible
        .iter()
        .map(|desc| {
            let target = plugin_target_id(&desc.manifest.id);
            let is_selected = selected_id == Some(desc.manifest.id.as_str());
            let row_el = plugin_list_row(ctx, desc, is_selected);
            if ctx.search.shows_row(ctx.app, &target) {
                ctx.search.row(ctx.app, look, &target, row_el)
            } else {
                Some(row_el)
            }
        })
        .collect();

    let Some(card) = group_card(look, rows) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(heading) = section_heading(ctx, "plugins-installed", "INSTALLED") {
        out.push(heading);
    }
    out.push(card);
    out
}

fn build_empty_installed_section(ctx: PageCtx<'_>) -> Vec<El> {
    let look = &ctx.app.look;
    let dir_display =
        general_more::abbreviate_home(&crate::plugins::service(ctx.app).plugins_dir());
    let open_btn = form_button(tr("Open plugins folder"))
        .on_press_tx(|app: &mut App, _: &mut Tx| open_plugins_folder(app))
        .build(&look.kit);
    let empty_body = col()
        .key("settings-plugins-empty")
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(10.0)
        .child(
            text(tr("No plugins installed"))
                .font(fonts::title(look))
                .color(look.kit.c.text_base),
        )
        .child(
            text(
                rust_i18n::t!(
                    "Place plugins in %{path} and reload to activate them.",
                    path = dir_display
                )
                .into_owned(),
            )
            .font(fonts::description(look))
            .color(look.kit.c.text_muted)
            .wrap(),
        )
        .child(row().child(buttons::on_return(
            EMPTY_OPEN_FOLDER_KEY,
            action_surface(look, open_btn),
        )));

    let mut out = Vec::new();
    if let Some(heading) = section_heading(ctx, "plugins-installed", "INSTALLED") {
        out.push(heading);
    }
    if let Some(card) = group_card(look, vec![Some(empty_body)]) {
        out.push(card);
    }
    out
}

fn plugin_list_row(ctx: PageCtx<'_>, desc: &PluginDescriptor, selected: bool) -> El {
    let look = &ctx.app.look;
    let kit = &look.kit;
    let c = &kit.c;
    let id = &desc.manifest.id;
    let name = &desc.manifest.name;

    let info_btn = plugin_info_button(ctx, desc);
    let controls = plugin_row_controls(look, id, name, desc.enabled);
    let fill = if selected {
        kit.alpha(c.bg_accent, 0.08)
    } else {
        Color::TRANSPARENT
    };
    let pad = row_pad(ctx.app);
    let row_key = format!("settings-plugin-row-{id}");

    if ctx.layout.compact_content {
        col()
            .key(row_key)
            .w_full()
            .min_w(0.0)
            .padding(pad)
            .gap(10.0)
            .fill(fill)
            .child(info_btn)
            .child(row().w_full().justify_end().child(controls))
    } else {
        row()
            .key(row_key)
            .w_full()
            .min_w(0.0)
            .padding(pad)
            .gap(12.0)
            .items_center()
            .fill(fill)
            .child(info_btn)
            .child(controls)
    }
}

fn plugin_info_button(ctx: PageCtx<'_>, desc: &PluginDescriptor) -> El {
    let look = &ctx.app.look;
    let c = &look.kit.c;
    let id = desc.manifest.id.clone();
    let name = &desc.manifest.name;
    let id_for_press = id.clone();

    let header = row()
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(
            ctx.search
                .title(ctx.app, look, name, fonts::title(look))
                .truncate(),
        )
        .child(
            text(format!("v{}", desc.manifest.version))
                .font(fonts::description(look))
                .color(c.text_muted),
        )
        .child(badge_pill(
            look,
            rust_i18n::t!("API v%{version}", version = desc.manifest.api_version).into_owned(),
            BadgeTone::Muted,
        ))
        .child(source_badge(look, desc.source))
        .child(health_badge(look, &desc.health));

    let desc_line = if desc.manifest.description.is_empty() {
        desc.manifest.id.clone()
    } else {
        desc.manifest.description.clone()
    };

    let chips = plugin_chips_row(look, desc);

    let btn = col()
        .role("button")
        .label(rust_i18n::t!("Select %{name}", name = name).into_owned())
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .cursor(Cursor::Pointer)
        .focusable(true)
        .focus_ring(2.0, -2.0, c.border_focus)
        .child(header)
        .child(
            text(desc_line)
                .font(fonts::description(look))
                .color(c.text_muted)
                .wrap(),
        )
        .children(chips)
        .on_press_tx(move |app: &mut App, _: &mut Tx| select_plugin(app, &id_for_press));

    buttons::on_return(format!("settings-plugin-select-{id}"), btn)
}

fn plugin_row_controls(look: &Look, id: &str, name: &str, enabled: bool) -> El {
    let id_toggle = id.to_owned();
    let switch_el = Switch::new(enabled)
        .label(rust_i18n::t!("Enable %{name}", name = name).into_owned())
        .on_toggle_tx(move |app: &mut App, _: &mut Tx| {
            crate::plugins::service(app).set_enabled(&id_toggle, !enabled);
        })
        .build(look)
        .key(format!("settings-plugin-enabled-{id}"));

    let id_reload = id.to_owned();
    let reload_btn = icon_action_button(
        look,
        IconActionSpec {
            key: format!("settings-plugin-reload-{id}"),
            accessible: rust_i18n::t!("Reload %{name}", name = name).into_owned(),
            tooltip: tr("Reload"),
            glyph: IconName::Refresh,
            danger: false,
            on_press: Rc::new(move |app, _| {
                crate::plugins::service(app).reload_plugin(&id_reload);
            }),
        },
    );

    row()
        .gap(8.0)
        .items_center()
        .child(switch_el)
        .child(reload_btn)
}

fn source_badge(look: &Look, source: PluginSource) -> El {
    match source {
        PluginSource::Bundled => badge_pill(look, tr("Bundled"), BadgeTone::Accent),
        PluginSource::User => badge_pill(look, tr("User"), BadgeTone::Muted),
    }
}

fn health_badge(look: &Look, health: &PluginHealth) -> El {
    match health {
        PluginHealth::Active => badge_pill(look, tr("Active"), BadgeTone::Success),
        PluginHealth::Disabled => badge_pill(look, tr("Disabled"), BadgeTone::Muted),
        PluginHealth::Error { .. } => badge_pill(look, tr("Error"), BadgeTone::Danger),
    }
}

fn plugin_chips_row(look: &Look, desc: &PluginDescriptor) -> Option<El> {
    let mut chips = Vec::new();
    if let Some(matcher) = &desc.manifest.preview {
        for ext in &matcher.extensions {
            let trimmed = ext.trim().trim_start_matches('.');
            if !trimmed.is_empty() {
                chips.push(badge_pill(look, format!(".{trimmed}"), BadgeTone::Muted));
            }
        }
        for mime in &matcher.mime_types {
            let trimmed = mime.trim();
            if !trimmed.is_empty() {
                chips.push(badge_pill(look, trimmed.to_owned(), BadgeTone::Muted));
            }
        }
        for glob in &matcher.filename_globs {
            if !glob.is_empty() {
                chips.push(badge_pill(look, glob.clone(), BadgeTone::Muted));
            }
        }
    }
    for cap in &desc.manifest.capabilities {
        let (label, tone) = capability_chip(*cap);
        chips.push(badge_pill(look, label, tone));
    }
    if chips.is_empty() {
        return None;
    }
    Some(
        row()
            .gap(4.0)
            .pt(2.0)
            .flex_wrap()
            .items_center()
            .children(chips),
    )
}

fn capability_chip(cap: Capability) -> (String, BadgeTone) {
    match cap {
        Capability::Clipboard => (tr("plugin_capability.clipboard"), BadgeTone::Muted),
        Capability::Fs => (tr("plugin_capability.fs"), BadgeTone::Muted),
        Capability::Timer => (tr("plugin_capability.timer"), BadgeTone::Muted),
        Capability::Process => (tr("plugin_capability.process"), BadgeTone::Warning),
    }
}
