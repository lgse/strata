// SPDX-License-Identifier: MIT

//! The list of plugins: a row with a switch for each one on the disk, and a row with an
//! Install button for each one the community list offers.

use std::rc::Rc;

use rune::{Color, Cursor, El, LiveRegion, Tx, col, row, text};
use rune_kit::headless::Disclosure;
use strata_components::controls::switch::Switch;
use strata_core::i18n::tr;
use strata_desktop::services::extras::Entry;
use strata_kit::{icons::IconName, look::Look};
use strata_plugin_ir::{PluginDescriptor, PluginHealth, PluginSource};

use super::super::{
    controls::{
        PageCtx, action_surface, category_chip_colors, category_chip_states, form_button,
        group_card, row_pad, section_heading,
    },
    extras, fonts, general_more,
    integrations::note_text,
};
use super::chips::{plugin_chips_row, switch_grants};
use super::fields::{BadgeTone, IconActionSpec, badge_pill, icon_action_button};
use super::library::{Item, Listed, Shown, category_label};
use super::{
    collapse_plugin, open_plugins_folder, plugin_target_id, reveal_plugin, reveal_row, schema_form,
};
use crate::{App, buttons};

pub(super) const SUMMARY_KEY: &str = "settings-plugin-summary";
pub(super) const EMPTY_OPEN_FOLDER_KEY: &str = "settings-plugins-empty-open-folder";
pub(super) const NO_MATCH_KEY: &str = "settings-plugins-no-match";

pub(super) fn build_list(
    ctx: PageCtx<'_>,
    shown: &Shown<'_>,
    open: Option<&str>,
    menu_layer: &mut Vec<El>,
) -> Vec<El> {
    let look = &ctx.app.look;
    let searching = ctx.app.settings_dialog.search.searching();
    if shown.rows.is_empty() {
        // While the workers are still looking, "No plugins installed" would be a guess.
        if searching || !crate::plugins::service(ctx.app).discovered() {
            return Vec::new();
        }
        let empty = if shown.total == 0 {
            none_installed(ctx)
        } else {
            no_match(look)
        };
        return list_card(look, vec![Some(empty)]).into_iter().collect();
    }
    let rows = shown
        .rows
        .iter()
        .map(|listed| {
            let expanded = open == Some(listed.id);
            Some(match listed.item {
                Item::Installed(desc) => installed_row(ctx, (listed, desc), expanded, menu_layer),
                Item::Offered(entry) => offered_row(ctx, (listed, entry), expanded),
            })
        })
        .collect();
    // The toolbar heads the list, except in a search of Settings, which hides it.
    let heading = searching
        .then(|| section_heading(ctx, "plugins-installed", "INSTALLED"))
        .flatten();
    heading.into_iter().chain(list_card(look, rows)).collect()
}

/// Keyed, because the toolbar above it comes and goes with a search of Settings.
fn list_card(look: &Look, rows: Vec<Option<El>>) -> Option<El> {
    group_card(look, rows).map(|card| card.key("settings-plugins-list"))
}

fn none_installed(ctx: PageCtx<'_>) -> El {
    let look = &ctx.app.look;
    let dir_display =
        general_more::abbreviate_home(&crate::plugins::service(ctx.app).plugins_dir());
    let open_btn = form_button(tr("Open plugins folder"))
        .on_press(|app: &mut App, _: &mut Tx| open_plugins_folder(app))
        .build(&look.kit);
    col()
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
        )))
}

fn no_match(look: &Look) -> El {
    let message = tr("No matching plugins");
    col()
        .key(NO_MATCH_KEY)
        .role("status")
        .live_region(LiveRegion::Polite)
        .label(message.clone())
        .w_full()
        .min_w(0.0)
        .px(look.space.lg)
        .py(look.space.xl)
        .items_center()
        .child(
            text(message)
                .font(look.kit.ty.ui)
                .color(look.kit.c.text_muted)
                .a11y_hidden(),
        )
}

pub(super) fn trigger_key(id: &str) -> String {
    format!("settings-plugin-select-{id}")
}

pub(super) fn header_key(id: &str) -> String {
    format!("settings-plugin-header-{id}")
}

pub(super) fn offered_trigger_key(id: &str) -> String {
    format!("extras-entry-select-{id}")
}

pub(super) fn topic_key(id: &str, topic: &str) -> String {
    format!("settings-plugin-topic-{id}-{topic}")
}

fn installed_row(
    ctx: PageCtx<'_>,
    (listed, desc): (&Listed<'_>, &PluginDescriptor),
    expanded: bool,
    menu_layer: &mut Vec<El>,
) -> El {
    let look = &ctx.app.look;
    let id = &desc.manifest.id;
    let name = &listed.name;
    let row_key = format!("settings-plugin-row-{id}");
    let toggle_id = id.clone();
    let title = ctx
        .search
        .title(ctx.app, look, name, fonts::title(look))
        .truncate();
    let face = row_face(
        ctx,
        listed,
        (title, installed_badges(ctx.app, desc, expanded)),
        expanded,
    );
    let (trigger, drawer) = Disclosure::new(&row_key, expanded)
        .trigger_key(trigger_key(id))
        .content_key(format!("settings-plugin-drawer-{id}"))
        .label(rust_i18n::t!("Select %{name}", name = name).into_owned())
        .trigger(face)
        .content_with(|| installed_drawer(ctx, (listed, desc), menu_layer))
        .on_toggle_tx(move |app: &mut App, tx| {
            if expanded {
                collapse_plugin(app);
            } else {
                reveal_plugin(app, &toggle_id, tx);
            }
            tx.focus(trigger_key(&toggle_id), tx.by_keys() || tx.focus_visible());
        })
        .build_parts();

    let controls = plugin_row_controls(look, id, name, desc.enabled);
    let header = row_header(ctx, trigger, controls, expanded).key(header_key(id));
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

fn offered_row(ctx: PageCtx<'_>, (listed, entry): (&Listed<'_>, &Entry), expanded: bool) -> El {
    let look = &ctx.app.look;
    let id = entry.id.clone();
    let row_key = format!("extras-entry-{id}");
    let title = text(listed.name.clone())
        .font(fonts::title(look))
        .color(look.kit.c.text_base)
        .truncate();
    let unmaintained = entry
        .unmaintained
        .then(|| badge_pill(look, tr("Unmaintained"), BadgeTone::Warning));
    let face = row_face(
        ctx,
        listed,
        (title, unmaintained.into_iter().collect()),
        expanded,
    );
    let toggle_id = id.clone();
    let (trigger, drawer) = Disclosure::new(&row_key, expanded)
        .trigger_key(offered_trigger_key(&id))
        .content_key(format!("extras-entry-drawer-{id}"))
        .label(rust_i18n::t!("Select %{name}", name = listed.name).into_owned())
        .trigger(face)
        .content_with(|| offered_drawer(ctx, listed, entry))
        .on_toggle_tx(move |app: &mut App, tx| {
            let trigger = offered_trigger_key(&toggle_id);
            if expanded {
                collapse_plugin(app);
            } else {
                reveal_row(app, &toggle_id, trigger.clone(), tx);
            }
            tx.focus(trigger, tx.by_keys() || tx.focus_visible());
        })
        .build_parts();
    let install = extras::install_button(ctx.app, entry);
    col()
        .key(row_key)
        .w_full()
        .min_w(0.0)
        .child(row_header(ctx, trigger, install, expanded))
        .children(offered_alerts(ctx, entry, expanded))
        .children(drawer)
}

/// Why the Install button cannot be pressed, or why pressing it failed. A closed row says it
/// too: the button it is about is in the row, not in the drawer.
fn offered_alerts(ctx: PageCtx<'_>, entry: &Entry, expanded: bool) -> Option<El> {
    let look = &ctx.app.look;
    let alerts = extras::offered_alerts(ctx.app, entry);
    if alerts.is_empty() {
        return None;
    }
    let pad = row_pad(ctx.app);
    let notes = alerts
        .into_iter()
        .enumerate()
        .map(|(at, (message, error))| {
            note_text(look, message, error).key(format!("extras-entry-{}-note-{at}", entry.id))
        });
    Some(
        col()
            .w_full()
            .min_w(0.0)
            // Under the name, past the chevron.
            .pl(pad + 16.0 + look.space.sm)
            .pr(pad)
            .pb(pad)
            .gap(look.space.sm)
            .fill(header_fill(&look.kit, expanded).0)
            .children(notes),
    )
}

/// How a row's header is filled at rest, and how strongly under the pointer.
fn header_fill(kit: &rune_kit::Kit, expanded: bool) -> (Color, f32) {
    if expanded {
        (kit.alpha(kit.c.bg_accent, 0.08), 0.15)
    } else {
        (Color::TRANSPARENT, 0.08)
    }
}

fn row_header(ctx: PageCtx<'_>, trigger: El, controls: El, expanded: bool) -> El {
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
    let (rest, hovered) = header_fill(kit, expanded);
    header
        .w_full()
        .min_w(0.0)
        .fill(rest)
        .hover_fill(kit.alpha(kit.c.bg_accent, hovered))
}

/// What a row's disclosure shows: the name with its version, category and badges, and under
/// them, while the row is closed, one line of what the plugin does.
fn row_face(
    ctx: PageCtx<'_>,
    listed: &Listed<'_>,
    (title, badges): (El, Vec<El>),
    expanded: bool,
) -> El {
    let look = &ctx.app.look;
    let c = &look.kit.c;
    let chevron = if expanded {
        IconName::ChevronDown
    } else {
        IconName::ChevronRight
    };
    let muted = |label: String| {
        text(label)
            .font(fonts::description(look))
            .color(c.text_muted)
    };
    let heading = row()
        .min_w(0.0)
        .gap(6.0)
        .items_center()
        .flex_wrap()
        .child(title)
        .children(
            listed
                .version
                .as_ref()
                .map(|version| muted(format!("v{version}"))),
        )
        .child(muted(category_label(listed.category)))
        .children(badges);
    let summary = (!expanded && !listed.description.is_empty())
        .then(|| muted(listed.description.clone()).truncate().a11y_hidden());
    row()
        .min_w(0.0)
        .gap(look.space.sm)
        .items_center()
        .cursor(Cursor::Pointer)
        .focus_ring(2.0, -2.0, c.border_focus)
        .child(fonts::glyph(look, chevron, 16.0).color(c.icon_accent))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(heading)
                .children(summary),
        )
}

fn installed_badges(app: &App, desc: &PluginDescriptor, expanded: bool) -> Vec<El> {
    let look = &app.look;
    let id = &desc.manifest.id;
    let mut badges = Vec::new();
    match desc.source {
        PluginSource::Bundled => badges.push(badge_pill(look, tr("Bundled"), BadgeTone::Muted)),
        PluginSource::User if app.settings_dialog.extras.is_local(id) => {
            badges.push(badge_pill(
                look,
                tr("plugin_source.local"),
                BadgeTone::Muted,
            ));
        }
        PluginSource::User => {}
    }
    badges.extend(extras::plugin_badges(app, id));
    if matches!(desc.health, PluginHealth::Error { .. }) {
        badges.push(badge_pill(look, tr("Error"), BadgeTone::Danger));
    }
    if crate::plugins::service(app).awaits_consent(desc) {
        badges.push(badge_pill(look, tr("New permissions"), BadgeTone::Warning));
    }
    badges.extend(switch_grants(look, desc, expanded));
    badges
}

/// Why the plugin has no button that removes it, or who to ask about it.
fn source_note(app: &App, desc: &PluginDescriptor) -> Option<String> {
    let id = &desc.manifest.id;
    match desc.source {
        PluginSource::Bundled => Some(tr(
            "Comes with Strata. It is updated with Strata and cannot be removed, only turned off.",
        )),
        PluginSource::User if app.settings_dialog.extras.is_local(id) => Some(tr(
            "From your plugins folder. Strata never updates or removes it.",
        )),
        PluginSource::User => extras::maintainer_note(app, id),
    }
}

fn description_text(look: &Look, listed: &Listed<'_>) -> El {
    let description = if listed.description.is_empty() {
        listed.id.to_owned()
    } else {
        listed.description.clone()
    };
    text(description)
        .font(fonts::description(look))
        .color(look.kit.c.text_base)
        .wrap()
}

fn installed_drawer(
    ctx: PageCtx<'_>,
    (listed, desc): (&Listed<'_>, &PluginDescriptor),
    menu_layer: &mut Vec<El>,
) -> El {
    let look = &ctx.app.look;
    let note = source_note(ctx.app, desc).map(|note| note_text(look, note, false));
    let summary = col()
        .key(SUMMARY_KEY)
        .min_w(0.0)
        .gap(look.space.sm)
        .child(description_text(look, listed))
        .children(topic_chips(ctx.app, listed))
        .child(plugin_chips_row(look, desc))
        .children(note)
        .children(extras::plugin_controls(ctx.app, desc, &listed.name));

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

fn offered_drawer(ctx: PageCtx<'_>, listed: &Listed<'_>, entry: &Entry) -> El {
    let look = &ctx.app.look;
    let permissions = extras::offered_permissions(look, entry);
    let asks = (!permissions.is_empty()).then(|| {
        row()
            .gap(4.0)
            .pt(2.0)
            .flex_wrap()
            .items_center()
            .children(permissions)
    });
    let maintainer = extras::maintained_by(entry).map(|note| note_text(look, note, false));
    col()
        .key(SUMMARY_KEY)
        .w_full()
        .min_w(0.0)
        .padding(row_pad(ctx.app))
        .gap(look.space.sm)
        .fill(look.kit.alpha(look.kit.c.bg_accent, 0.04))
        .child(description_text(look, listed))
        .children(topic_chips(ctx.app, listed))
        .children(asks)
        .children(maintainer)
}

/// A button for each of the plugin's topics, which narrows the list to the plugins that
/// share it, or widens it again.
fn topic_chips(app: &App, listed: &Listed<'_>) -> Option<El> {
    let look = &app.look;
    let filter = app.settings_dialog.plugins.library.topic.as_deref();
    if listed.topics.is_empty() {
        return None;
    }
    let chips = listed.topics.iter().map(|topic| {
        let active = filter == Some(*topic);
        topic_chip(look, (listed.id, topic), active)
    });
    Some(row().gap(6.0).flex_wrap().items_center().children(chips))
}

fn topic_chip(look: &Look, (id, topic): (&str, &str), active: bool) -> El {
    let (fill, border, ink) = category_chip_colors(look, active);
    let accessible = rust_i18n::t!("Show only the topic %{topic}", topic = topic);
    let chip = row()
        .role("button")
        .label(accessible.into_owned())
        .checked(active)
        .min_h(24.0)
        .px(9.0)
        .py(2.0)
        .items_center()
        .radius(look.round(8.0))
        .fill(fill)
        .border(1.0, border);
    let ring = look.kit.alpha(look.kit.c.border_focus, 0.50);
    let filter = topic.to_owned();
    let chip = category_chip_states(look, chip, active)
        .focusable(true)
        .focus_ring(2.0, 1.0, ring)
        .cursor(Cursor::Pointer)
        .child(
            text(topic.to_owned())
                .font(fonts::description(look))
                .color(ink)
                .group_color(look.kit.c.text_base)
                .a11y_hidden(),
        )
        .on_press(move |app: &mut App| {
            let shown = &mut app.settings_dialog.plugins.library.topic;
            *shown = (!active).then(|| filter.clone());
        });
    buttons::on_return(topic_key(id, topic), chip)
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
