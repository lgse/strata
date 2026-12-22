// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Color, Cursor, El, Tx, col, row, text};
use rune_kit::headless::Disclosure;
use strata_components::controls::switch::Switch;
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};
use strata_plugin_ir::{
    Capability, PluginDescriptor, PluginHealth, PluginKind, PluginSource, ProcessScope,
};

use super::super::{
    controls::{
        PageCtx, RowSpec, action_surface, first_section_heading, form_button, group_card,
        option_row, row_pad, section_heading, switch_row,
    },
    extras, fonts, general_more,
};
use super::fields::{BadgeTone, IconActionSpec, badge_pill, icon_action_button};
use super::{
    GLOBAL_ENABLE_KEY, PLUGINS_FOLDER_KEY, collapse_plugin, open_plugins_folder, plugin_target_id,
    reveal_plugin, schema_form,
};
use crate::{App, buttons, plugins::PluginText, shell};

pub(super) const SUMMARY_KEY: &str = "settings-plugin-summary";

pub(super) const RELOAD_ALL_KEY: &str = "settings-plugins-reload-all";
pub(super) const OPEN_FOLDER_KEY: &str = "settings-plugins-open-folder";
pub(super) const EMPTY_OPEN_FOLDER_KEY: &str = "settings-plugins-empty-open-folder";

pub(super) fn build_global_section(ctx: PageCtx<'_>) -> Vec<El> {
    let app = ctx.app;
    let prefs = shell::preferences(app);
    let look = &app.look;
    let dir_display = general_more::abbreviate_home(&crate::plugins::service(app).plugins_dir());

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

    let rows = vec![
        switch_row(
            ctx,
            RowSpec::new(
                GLOBAL_ENABLE_KEY,
                "Enable plugins",
                "Run custom Luau plugins for file previews and folder annotations.",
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
    visible: &[&PluginDescriptor],
    selected_id: Option<&str>,
    menu_layer: &mut Vec<El>,
) -> Vec<El> {
    let look = &ctx.app.look;
    let searching = ctx.app.settings_dialog.search.searching();

    if visible.is_empty() {
        // While the workers are still looking, "No plugins installed" would be a guess.
        if searching || !crate::plugins::service(ctx.app).discovered() {
            return Vec::new();
        }
        return build_empty_installed_section(ctx);
    }

    let rows = visible
        .iter()
        .map(|desc| {
            let expanded = selected_id == Some(desc.manifest.id.as_str());
            Some(plugin_list_row(ctx, desc, expanded, menu_layer))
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
        .on_press(|app: &mut App, _: &mut Tx| open_plugins_folder(app))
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

pub(super) fn trigger_key(id: &str) -> String {
    format!("settings-plugin-select-{id}")
}

pub(super) fn header_key(id: &str) -> String {
    format!("settings-plugin-header-{id}")
}

fn plugin_list_row(
    ctx: PageCtx<'_>,
    desc: &PluginDescriptor,
    expanded: bool,
    menu_layer: &mut Vec<El>,
) -> El {
    let look = &ctx.app.look;
    let id = &desc.manifest.id;
    let name = PluginText::of(desc).tr(&desc.manifest.name);
    let row_key = format!("settings-plugin-row-{id}");
    let toggle_id = id.clone();
    let (trigger, drawer) = Disclosure::new(&row_key, expanded)
        .trigger_key(trigger_key(id))
        .content_key(format!("settings-plugin-drawer-{id}"))
        .label(rust_i18n::t!("Select %{name}", name = name).into_owned())
        .trigger(plugin_info_button(ctx, desc, &name, expanded))
        .content_with(|| plugin_drawer(ctx, desc, menu_layer))
        .on_toggle_tx(move |app: &mut App, tx| {
            if expanded {
                collapse_plugin(app);
            } else {
                reveal_plugin(app, &toggle_id, tx);
            }
            tx.focus(trigger_key(&toggle_id), tx.by_keys() || tx.focus_visible());
        })
        .build_parts();

    let controls = plugin_row_controls(look, id, &name, desc.enabled);
    let header = plugin_header(ctx, trigger, controls, expanded).key(header_key(id));
    // Field-only matches still need a trigger. Scope search jumps and flashes to the
    // header, even when the drawer is taller than the viewport.
    let target = plugin_target_id(id);
    let header = if ctx.search.shows_row(ctx.app, &target) {
        ctx.search.row(ctx.app, look, &target, header)
    } else {
        Some(header)
    };
    col()
        .key(row_key)
        .w_full()
        .min_w(0.0)
        .children(header)
        .children(drawer)
}

fn plugin_header(ctx: PageCtx<'_>, trigger: El, controls: El, expanded: bool) -> El {
    let kit = &ctx.app.look.kit;
    let pad = row_pad(ctx.app);
    let trigger = trigger.padding(pad);
    let header = if ctx.layout.narrow_controls {
        col()
            .child(trigger.w_full())
            .child(row().w_full().pr(pad).pb(pad).justify_end().child(controls))
    } else {
        row()
            .pr(pad)
            .items_center()
            .child(trigger.grow(1.0))
            .child(controls)
    };
    // The header owns the hover so it reaches the row's edges, under the controls too.
    let (rest, hovered) = if expanded {
        (kit.alpha(kit.c.bg_accent, 0.08), 0.15)
    } else {
        (Color::TRANSPARENT, 0.08)
    };
    header
        .w_full()
        .min_w(0.0)
        .fill(rest)
        .hover_fill(kit.alpha(kit.c.bg_accent, hovered))
}

fn plugin_info_button(ctx: PageCtx<'_>, desc: &PluginDescriptor, name: &str, expanded: bool) -> El {
    let look = &ctx.app.look;
    let c = &look.kit.c;
    let chevron = if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    let header = row()
        .grow(1.0)
        .min_w(0.0)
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
        .children(extras::plugin_badges(ctx.app, &desc.manifest.id))
        .child(health_badge(look, &desc.health))
        .children(
            crate::plugins::service(ctx.app)
                .awaits_consent(desc)
                .then(|| badge_pill(look, tr("New permissions"), BadgeTone::Warning)),
        )
        .children(switch_grants(look, desc, expanded));

    row()
        .min_w(0.0)
        .gap(look.space.sm)
        .items_center()
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, -2.0, c.border_focus)
        .child(fonts::glyph(look, chevron, 16.0).color(c.icon_accent))
        .child(header)
}

fn plugin_drawer(ctx: PageCtx<'_>, desc: &PluginDescriptor, menu_layer: &mut Vec<El>) -> El {
    let look = &ctx.app.look;
    let description = if desc.manifest.description.is_empty() {
        desc.manifest.id.clone()
    } else {
        PluginText::of(desc).tr(&desc.manifest.description)
    };
    let summary = col()
        .key(SUMMARY_KEY)
        .min_w(0.0)
        .gap(look.space.sm)
        .child(
            text(description)
                .font(fonts::description(look))
                .color(look.kit.c.text_base)
                .wrap(),
        )
        .children(plugin_chips_row(look, desc))
        .children(extras::plugin_controls(
            ctx.app,
            desc,
            &PluginText::of(desc).tr(&desc.manifest.name),
        ));

    col()
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .fill(look.kit.alpha(look.kit.c.bg_accent, 0.04))
        .child(summary)
        .children(schema_form::build_selected_plugin(
            ctx,
            desc,
            &crate::plugins::service(ctx.app),
            menu_layer,
        ))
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

/// Turning a user plugin on allows what its manifest asks for, so a closed row shows that
/// beside the switch. An open row lists it in its drawer.
fn switch_grants(look: &Look, desc: &PluginDescriptor, expanded: bool) -> Vec<El> {
    let mut chips = Vec::new();
    if desc.source == PluginSource::User && !desc.enabled && !expanded {
        push_capability_chips(look, desc, &mut chips);
        push_process_chips(look, desc, &mut chips);
        push_unix_http_chips(look, desc, &mut chips);
    }
    chips
}

fn plugin_chips_row(look: &Look, desc: &PluginDescriptor) -> Option<El> {
    let mut chips = Vec::new();
    push_kind_chips(look, desc, &mut chips);
    push_preview_chips(look, desc, &mut chips);
    push_annotation_chips(look, desc, &mut chips);
    push_sidebar_chips(look, desc, &mut chips);
    push_capability_chips(look, desc, &mut chips);
    push_process_chips(look, desc, &mut chips);
    push_unix_http_chips(look, desc, &mut chips);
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

fn push_kind_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    if desc.manifest.has_kind(PluginKind::Preview) {
        chips.push(badge_pill(look, tr("Preview"), BadgeTone::Muted));
    }
    if desc.manifest.has_kind(PluginKind::Annotations) {
        chips.push(badge_pill(look, tr("Annotations"), BadgeTone::Muted));
    }
    if desc.manifest.has_kind(PluginKind::Sidebar) {
        chips.push(badge_pill(look, tr("Sidebar"), BadgeTone::Muted));
    }
}

fn push_preview_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(matcher) = &desc.manifest.preview else {
        return;
    };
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

fn push_annotation_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(annotations) = &desc.manifest.annotations else {
        return;
    };
    for col in &annotations.columns {
        let title = PluginText::of(desc).title(&col.title);
        if !title.is_empty() {
            chips.push(badge_pill(look, title, BadgeTone::Muted));
        }
    }
}

fn push_sidebar_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(sidebar) = &desc.manifest.sidebar else {
        return;
    };
    for section in &sidebar.sections {
        let title = PluginText::of(desc).title(&section.title);
        if !title.is_empty() {
            chips.push(badge_pill(look, title, BadgeTone::Muted));
        }
    }
}

fn push_capability_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    for cap in &desc.manifest.capabilities {
        let (label, tone) = capability_chip(*cap);
        chips.push(badge_pill(look, label, tone));
    }
}

fn push_process_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(policy) = &desc.manifest.process else {
        return;
    };
    let programs: Vec<&str> = policy
        .allowed_programs
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|prog| !prog.is_empty())
        .collect();
    if !programs.is_empty() {
        chips.push(badge_pill(look, programs.join(", "), BadgeTone::Warning));
    }
    let scope_label = match policy.scope {
        ProcessScope::ActiveFile => None,
        ProcessScope::Directory => Some("directory"),
        ProcessScope::AncestorRoot => Some("ancestor_root"),
    };
    if let Some(scope) = scope_label {
        chips.push(badge_pill(look, scope.to_owned(), BadgeTone::Muted));
    }
}

fn push_unix_http_chips(look: &Look, desc: &PluginDescriptor, chips: &mut Vec<El>) {
    let Some(policy) = &desc.manifest.unix_http else {
        return;
    };
    // The whole path: a file name alone does not say whose socket it is.
    let mut sockets: Vec<&str> = Vec::new();
    for socket in policy.allowed_sockets.iter().map(|socket| socket.trim()) {
        if !socket.is_empty() && !sockets.contains(&socket) {
            sockets.push(socket);
        }
    }
    chips.extend(
        sockets
            .into_iter()
            .map(|socket| badge_pill(look, socket.to_owned(), BadgeTone::Warning)),
    );
    let paths: Vec<&str> = policy
        .allowed_paths
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .collect();
    if !paths.is_empty() {
        chips.push(badge_pill(look, paths.join(", "), BadgeTone::Muted));
    }
}

fn capability_chip(cap: Capability) -> (String, BadgeTone) {
    match cap {
        Capability::Clipboard => (tr("plugin_capability.clipboard"), BadgeTone::Muted),
        Capability::Fs => (tr("plugin_capability.fs"), BadgeTone::Muted),
        Capability::Timer => (tr("plugin_capability.timer"), BadgeTone::Muted),
        Capability::Process => (tr("plugin_capability.process"), BadgeTone::Warning),
        Capability::UnixHttp => (tr("plugin_capability.unix_http"), BadgeTone::Warning),
    }
}
