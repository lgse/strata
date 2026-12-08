// SPDX-License-Identifier: MIT

//! Keyed native color picker controls for `type = "color"` plugin settings.

use std::collections::HashSet;
use std::rc::Rc;

use rune::{El, Tx, row, text};
use strata_components::controls::color_picker::{
    ColorChange, ColorPicker, ColorPickerState, RECENT_MAX, Srgba, Swatch, SwatchRow, remember,
};
use strata_core::i18n::tr;
use strata_kit::{icons::IconName, look::Look};
use strata_plugin_ir::AnnotationTone;

use super::super::fonts;
use super::PluginsPageState;
use super::fields::{IconActionSpec, TextChangeFn, icon_action_button};
use crate::{App, plugins::annotations::ui::chip_fill};

pub(super) struct PluginColorState {
    pub(super) picker: ColorPickerState,
    pub(super) raw: String,
    pub(super) opening_raw: Option<String>,
    pub(super) alpha: bool,
    pub(super) default_tone: Option<AnnotationTone>,
    pub(super) element_key: String,
    pub(super) commit: TextChangeFn,
}

impl PluginColorState {
    pub(super) fn fallback() -> Self {
        Self {
            picker: ColorPickerState::new(Srgba::BLACK),
            raw: String::new(),
            opening_raw: None,
            alpha: false,
            default_tone: None,
            element_key: String::new(),
            commit: Rc::new(|_, _| {}),
        }
    }
}

pub(super) struct ColorSyncSpec<'a> {
    pub(super) state_key: &'a str,
    pub(super) element_key: String,
    pub(super) raw: &'a str,
    pub(super) alpha: bool,
    pub(super) default_tone: Option<AnnotationTone>,
    pub(super) commit: TextChangeFn,
}

pub(super) struct ColorControlSpec {
    pub(super) state_key: String,
    pub(super) element_key: String,
    pub(super) label: String,
    pub(super) raw: String,
    pub(super) alpha: bool,
    pub(super) default_tone: Option<AnnotationTone>,
    pub(super) on_change: TextChangeFn,
}

/// Resolves the live theme colour used when a `color` setting is empty (`""`).
pub(super) fn resolved_default_srgba(
    look: &Look,
    default_tone: Option<AnnotationTone>,
    alpha: bool,
) -> Srgba {
    let color = default_tone.map_or(look.kit.c.bg_accent, |tone| chip_fill(look, tone));
    let srgba = Srgba::from_color(color);
    if alpha { srgba } else { srgba.opaque() }
}

fn resolved_display_srgba(
    look: &Look,
    raw: &str,
    default_tone: Option<AnnotationTone>,
    alpha: bool,
) -> Srgba {
    if !raw.is_empty()
        && let Some(parsed) = Srgba::parse_hex(raw)
    {
        return if alpha { parsed } else { parsed.opaque() };
    }
    resolved_default_srgba(look, default_tone, alpha)
}

/// Keeps a keyed `PluginColorState` aligned with saved plugin settings without disturbing an
/// open popover or focused hex edit.
pub(super) fn sync_color_entry(
    state: &mut PluginsPageState,
    active: &mut HashSet<String>,
    look: &Look,
    spec: ColorSyncSpec<'_>,
) {
    active.insert(spec.state_key.to_owned());
    let target = resolved_display_srgba(look, spec.raw, spec.default_tone, spec.alpha);
    match state.color_pickers.get_mut(spec.state_key) {
        Some(existing) => {
            existing.element_key = spec.element_key;
            existing.alpha = spec.alpha;
            existing.default_tone = spec.default_tone;
            existing.commit = spec.commit;
            if !existing.picker.is_open()
                && !existing.picker.edit().focused
                && !existing.picker.held()
            {
                existing.raw.clear();
                existing.raw.push_str(spec.raw);
                existing.opening_raw = None;
                if existing.picker.has_alpha() != spec.alpha {
                    existing.picker = ColorPickerState::new(target).alpha(spec.alpha);
                } else if existing.picker.value() != target {
                    existing.picker.set_value(target);
                }
            }
        }
        None => {
            state.color_pickers.insert(
                spec.state_key.to_owned(),
                PluginColorState {
                    picker: ColorPickerState::new(target).alpha(spec.alpha),
                    raw: spec.raw.to_owned(),
                    opening_raw: None,
                    alpha: spec.alpha,
                    default_tone: spec.default_tone,
                    element_key: spec.element_key,
                    commit: spec.commit,
                },
            );
        }
    }
}

/// Refreshes closed theme-default color swatches when Strata's active theme changes live.
pub(super) fn sync_theme_defaults(state: &mut PluginsPageState, look: &Look) -> bool {
    let mut changed = false;
    for entry in state.color_pickers.values_mut() {
        if !entry.raw.is_empty()
            || entry.picker.is_open()
            || entry.picker.edit().focused
            || entry.picker.held()
        {
            continue;
        }
        let target = resolved_default_srgba(look, entry.default_tone, entry.alpha);
        if entry.picker.value() != target {
            entry.picker.set_value(target);
            changed = true;
        }
    }
    changed
}

fn build_picker(
    state_key: &str,
    element_key: String,
    label: Option<String>,
    alpha: bool,
    on_change: TextChangeFn,
) -> ColorPicker<App> {
    let sk_get = state_key.to_owned();
    let sk_mut = state_key.to_owned();
    let sk_change = state_key.to_owned();
    let sk_close = state_key.to_owned();
    let mut picker = ColorPicker::new_with(
        element_key,
        move |app: &App| {
            &app.settings_dialog
                .plugins
                .color_pickers
                .get(&sk_get)
                .unwrap_or(&app.settings_dialog.plugins.fallback_color)
                .picker
        },
        move |app: &mut App| {
            let p = &mut app.settings_dialog.plugins;
            &mut p
                .color_pickers
                .get_mut(&sk_mut)
                .unwrap_or(&mut p.fallback_color)
                .picker
        },
    )
    .words(super::super::theme_editor::picker_words())
    .on_change(move |app, color, change, _| {
        handle_picker_change(app, &sk_change, color, change, alpha, &on_change);
    })
    .on_close(move |app, changed, _| {
        handle_picker_close(app, &sk_close, changed);
    });
    if let Some(label) = label {
        picker = picker.label(label);
    }
    picker
}

fn handle_picker_change(
    app: &mut App,
    state_key: &str,
    color: Srgba,
    change: ColorChange,
    alpha: bool,
    on_change: &TextChangeFn,
) {
    match change {
        ColorChange::Commit => {
            let hex = if alpha { color.hex() } else { color.hex_rgb() };
            if let Some(entry) = app.settings_dialog.plugins.color_pickers.get_mut(state_key) {
                if entry.opening_raw.is_none() {
                    entry.opening_raw = Some(entry.raw.clone());
                }
                entry.raw.clone_from(&hex);
            }
            on_change(app, hex);
        }
        ColorChange::Cancel => {
            let revert = app
                .settings_dialog
                .plugins
                .color_pickers
                .get_mut(state_key)
                .and_then(|entry| {
                    let opening = entry.opening_raw.take()?;
                    let changed = opening != entry.raw;
                    entry.raw.clone_from(&opening);
                    Some((opening, changed, entry.default_tone, entry.alpha))
                });
            if let Some((opening, changed, default_tone, has_alpha)) = revert {
                if opening.is_empty() {
                    let target = resolved_default_srgba(&app.look, default_tone, has_alpha);
                    if let Some(entry) =
                        app.settings_dialog.plugins.color_pickers.get_mut(state_key)
                    {
                        entry.picker.set_value(target);
                    }
                }
                if changed {
                    on_change(app, opening);
                }
            }
        }
        ColorChange::Live => {}
    }
}

fn handle_picker_close(app: &mut App, state_key: &str, changed: bool) {
    let remembered = app
        .settings_dialog
        .plugins
        .color_pickers
        .get_mut(state_key)
        .map(|entry| {
            entry.opening_raw = None;
            entry.picker.value()
        });
    if changed && let Some(color) = remembered {
        remember(
            &mut app.settings_dialog.plugins.recent_colors,
            color,
            RECENT_MAX,
        );
    }
}

fn theme_swatches(look: &Look, recent: &[Srgba], alpha: bool) -> Vec<SwatchRow> {
    let tones = [
        (AnnotationTone::Danger, "Danger"),
        (AnnotationTone::Warning, "Warning"),
        (AnnotationTone::Info, "Info"),
        (AnnotationTone::Success, "Success"),
        (AnnotationTone::Accent, "Accent"),
        (AnnotationTone::Neutral, "Neutral"),
        (AnnotationTone::Muted, "Muted"),
    ];
    let theme_dots: Vec<Swatch> = tones
        .into_iter()
        .map(|(tone, name)| {
            let c = Srgba::from_color(chip_fill(look, tone));
            let c = if alpha { c } else { c.opaque() };
            Swatch::new(c).label(tr(name))
        })
        .collect();
    let mut rows = vec![SwatchRow::new(tr("Current theme"), theme_dots)];
    if !recent.is_empty() {
        let recent_dots = recent
            .iter()
            .map(|&c| Swatch::new(if alpha { c } else { c.opaque() }))
            .collect();
        rows.push(SwatchRow::new(tr("Recent"), recent_dots));
    }
    rows
}

/// Renders a schema `color` control: status/hex text, optional reset-to-theme button, and swatch
/// trigger that opens Strata's native HSV/hex color picker popover.
pub(super) fn keyed_color_picker(
    app: &App,
    spec: ColorControlSpec,
    menu_layer: &mut Vec<El>,
) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let swatches = theme_swatches(look, &app.settings_dialog.plugins.recent_colors, spec.alpha);
    let button = build_picker(
        &spec.state_key,
        spec.element_key.clone(),
        Some(spec.label),
        spec.alpha,
        Rc::clone(&spec.on_change),
    )
    .swatches(swatches)
    .button(app, look, menu_layer);

    let is_custom = !spec.raw.is_empty();
    let status = if is_custom {
        text(spec.raw)
            .font(kit.ty.mono)
            .color(kit.c.text_muted)
            .a11y_hidden()
    } else {
        text(tr("Default"))
            .font(fonts::description(look))
            .color(kit.c.text_muted)
            .a11y_hidden()
    };

    let mut controls = row().gap(look.space.sm).items_center().child(status);
    if is_custom {
        let sk = spec.state_key;
        let on_reset = spec.on_change;
        let default_tone = spec.default_tone;
        let alpha = spec.alpha;
        let reset = icon_action_button(
            look,
            IconActionSpec {
                key: format!("{}-reset", spec.element_key),
                accessible: tr("Reset"),
                tooltip: tr("Reset"),
                glyph: IconName::Undo,
                danger: false,
                on_press: Rc::new(move |app, _| {
                    let target = resolved_default_srgba(&app.look, default_tone, alpha);
                    if let Some(entry) = app.settings_dialog.plugins.color_pickers.get_mut(&sk) {
                        entry.picker.dismiss();
                        entry.picker.set_value(target);
                        entry.raw.clear();
                        entry.opening_raw = None;
                    }
                    on_reset(app, String::new());
                }),
            },
        );
        controls = controls.child(reset);
    }
    controls.child(button)
}

/// Polls every active plugin color picker so hex-input blur commits cleanly.
pub(super) fn poll_pickers(app: &mut App, tx: &mut Tx) -> bool {
    let entries: Vec<(String, String, bool, TextChangeFn)> = app
        .settings_dialog
        .plugins
        .color_pickers
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                v.element_key.clone(),
                v.alpha,
                Rc::clone(&v.commit),
            )
        })
        .collect();
    let mut changed = false;
    for (state_key, element_key, alpha, commit) in entries {
        changed |= build_picker(&state_key, element_key, None, alpha, commit).poll(app, tx);
    }
    changed |= sync_theme_defaults(&mut app.settings_dialog.plugins, &app.look);
    changed
}

/// Closes any open plugin color picker popover, returning `true` if one was open.
pub(super) fn close_open_picker(app: &mut App, cancel: bool, tx: &mut Tx) -> bool {
    let open = app
        .settings_dialog
        .plugins
        .color_pickers
        .iter()
        .find(|(_, v)| v.picker.is_open())
        .map(|(k, v)| {
            (
                k.clone(),
                v.element_key.clone(),
                v.alpha,
                Rc::clone(&v.commit),
            )
        });
    let Some((state_key, element_key, alpha, commit)) = open else {
        return false;
    };
    let closed = build_picker(&state_key, element_key.clone(), None, alpha, commit)
        .close_popover(app, cancel, tx);
    if closed && cancel {
        tx.focus(format!("{element_key}-button"), true);
    }
    closed
}
