// SPDX-License-Identifier: MIT

//! Selected plugin error diagnostics, behavior controls, and schema-driven settings form.

use std::rc::Rc;

use rune::{Align, Color, El, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::TextInput;
use serde_json::{Value, json};
use strata_components::controls::{switch::Switch, text_field::without_text_drag};
use strata_core::i18n::tr;
use strata_desktop::keys::bindings::ENTER;
use strata_kit::{icons::IconName, look::Look};
use strata_plugin_ir::{
    EnumOption, PluginDescriptor, PluginHealth, PluginKind, PluginSource, SettingFieldKind,
    SettingFieldSchema,
};

use super::super::{
    controls::{
        ChoiceOption, NamedSegment, PageCtx, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET,
        action_surface, bounded_scroll_with_bar, card_surface, entry_kit, entry_surface,
        form_button, group_card, panel_border, row_pad, segmented_toggles_named, settings_bar_look,
    },
    fonts,
};
use super::color_field::{ColorControlSpec, keyed_color_picker};
use super::fields::{
    IconActionSpec, KeyedChoiceSpec, KeyedNumberSpec, KeyedSliderSpec, KeyedTextSpec,
    NumericControlKind, SettingPath, commit_setting_path, default_object_for_fields,
    field_state_key, icon_action_button, keyed_choice_menu, keyed_number_field, keyed_slider_field,
    keyed_text_input, mutate_array_at_path, numeric_control_kind,
};
use super::{NumericCommitFn, manifest_text, setting_target_id};
use crate::{
    App, buttons,
    commands::{self, Situation},
    plugins::PluginService,
};

pub(super) const ERROR_CARD_KEY: &str = "settings-plugin-error-card";
pub(super) const COPY_TRACEBACK_KEY: &str = "settings-plugin-copy-traceback";
pub(super) const ERROR_RELOAD_KEY: &str = "settings-plugin-error-reload";
const TRACEBACK_SCROLL_KEY: &str = "settings-plugin-traceback-scroll";
const TRACEBACK_BAR_KEY: &str = "settings-plugin-traceback-scrollbar";

type CommitValueFn = Rc<dyn Fn(&mut App, Value)>;

pub(super) fn build_selected_plugin(
    ctx: PageCtx<'_>,
    desc: &PluginDescriptor,
    service: &PluginService,
    menu_layer: &mut Vec<El>,
) -> Vec<El> {
    let mut out = Vec::new();
    let searching = ctx.app.settings_dialog.search.searching();

    if let PluginHealth::Error { message, traceback } = &desc.health {
        let name = manifest_text(desc.source, &desc.manifest.name);
        out.push(build_error_diagnostics_card(
            ctx,
            &desc.manifest.id,
            &name,
            message,
            traceback,
        ));
    }

    if !searching && let Some(behavior) = build_behavior_section(ctx, desc, service) {
        out.extend(behavior);
    }

    out.extend(build_schema_sections(ctx, desc, menu_layer));
    out
}

fn split_error_diagnostics<'a>(message: &'a str, traceback: &'a str) -> (&'a str, &'a str) {
    let tb = traceback.trim();
    if !tb.is_empty() {
        return (message.trim(), tb);
    }
    if let Some((head, tail)) = message.split_once("\nstack traceback:") {
        return (head.trim(), tail.trim());
    }
    (message.trim(), "")
}

fn build_error_diagnostics_card(
    ctx: PageCtx<'_>,
    plugin_id: &str,
    plugin_name: &str,
    message: &str,
    traceback: &str,
) -> El {
    let app = ctx.app;
    let look = &app.look;
    let kit = &look.kit;
    let c = &kit.c;
    let (summary, tb) = split_error_diagnostics(message, traceback);
    let copy_payload = if tb.is_empty() {
        summary.to_owned()
    } else if summary.is_empty() {
        tb.to_owned()
    } else {
        format!("{summary}\n{tb}")
    };

    let header = row()
        .items_center()
        .gap(look.space.sm)
        .child(
            icon(look.icon(IconName::Warning), fonts::icon_size(look, 18.0))
                .color(c.danger.fg)
                .a11y_hidden(),
        )
        .child(
            col()
                .gap(2.0)
                .child(
                    text(tr("Plugin error"))
                        .font(fonts::title(look))
                        .color(c.text_base),
                )
                .child(
                    text(plugin_name.to_owned())
                        .font(fonts::description(look))
                        .color(c.text_muted),
                ),
        );

    let actions = build_error_action_bar(look, plugin_id, &copy_payload);

    col()
        .key(ERROR_CARD_KEY)
        .w_full()
        .min_w(0.0)
        .mt(20.0)
        .padding(row_pad(app))
        .gap(10.0)
        .radius(look.round(10.0))
        .fill(card_surface(look))
        .border(1.0, c.danger.border)
        .child(header)
        .child(
            text(summary.to_owned())
                .font(fonts::text(look))
                .color(c.text_base)
                .selectable(true)
                .selection_color(kit.selection())
                .wrap(),
        )
        .children(build_traceback_scroll(app, tb))
        .child(actions)
}

fn build_traceback_scroll(app: &App, traceback: &str) -> Option<El> {
    let trimmed = traceback.trim();
    if trimmed.is_empty() {
        return None;
    }
    let look = &app.look;
    let kit = &look.kit;
    let c = &kit.c;
    let bar = &app.settings_dialog.plugins.traceback_bar;

    let inner = col().w_full().min_w(0.0).padding(look.space.md).child(
        text(trimmed.to_owned())
            .key("settings-plugin-traceback-text")
            .font(kit.ty.mono)
            .color(c.text_muted)
            .align(Align::Start)
            .selectable(true)
            .selection_color(kit.selection())
            .wrap_anywhere(),
    );
    let viewport = col()
        .key(TRACEBACK_SCROLL_KEY)
        .w_full()
        .max_h(200.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(bar.watch())
        .child(inner);
    let scrolled = bounded_scroll_with_bar(
        viewport,
        bar,
        (TRACEBACK_BAR_KEY, TRACEBACK_SCROLL_KEY),
        settings_bar_look(look, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET),
    );
    Some(
        col()
            .w_full()
            .min_w(0.0)
            .radius(look.round(6.0))
            .fill(c.danger.bg)
            .border(1.0, c.border_muted)
            .child(scrolled),
    )
}

fn build_error_action_bar(look: &Look, plugin_id: &str, traceback: &str) -> El {
    let mut bar = row().gap(8.0).flex_wrap().items_center();
    if !traceback.trim().is_empty() {
        let copied = traceback.to_owned();
        let copy_btn = form_button(tr("Copy traceback"))
            .on_press(move |app: &mut App, _: &mut Tx| {
                app.clipboard.write_text(&copied);
            })
            .build(&look.kit);
        bar = bar.child(buttons::on_return(
            COPY_TRACEBACK_KEY,
            action_surface(look, copy_btn),
        ));
    }
    let pid = plugin_id.to_owned();
    let reload_btn = form_button(tr("Reload"))
        .on_press(move |app: &mut App, _: &mut Tx| {
            crate::plugins::service(app).reload_plugin(&pid);
        })
        .build(&look.kit);
    bar.child(buttons::on_return(
        ERROR_RELOAD_KEY,
        action_surface(look, reload_btn),
    ))
}

fn build_behavior_section(
    ctx: PageCtx<'_>,
    desc: &PluginDescriptor,
    service: &PluginService,
) -> Option<Vec<El>> {
    let look = &ctx.app.look;
    let id = &desc.manifest.id;
    let has_preview = desc.manifest.has_kind(PluginKind::Preview);
    let has_overrides = service.has_setting_overrides(id);
    if !has_preview && !has_overrides {
        return None;
    }

    let mut rows = Vec::new();
    if has_preview {
        let pid = id.clone();
        let override_on = desc.override_builtin;
        let toggle = Switch::new(override_on)
            .label(tr("Override built-in previews"))
            .description(tr(
                "Use this plugin before Strata’s built-in previewer for matching files.",
            ))
            .on_toggle_tx(move |app: &mut App, _: &mut Tx| {
                crate::plugins::service(app).set_override_builtin(&pid, !override_on);
            })
            .build(look)
            .key(format!("settings-plugin-override-{id}"));
        rows.push(Some(verbatim_option_row(
            ctx,
            &tr("Override built-in previews"),
            Some(&tr(
                "Use this plugin before Strata’s built-in previewer for matching files.",
            )),
            toggle,
            false,
        )));
    }

    if has_overrides {
        let pid = id.clone();
        let reset_btn = form_button(tr("Reset to defaults"))
            .on_press(move |app: &mut App, _: &mut Tx| {
                crate::plugins::service(app).reset_settings(&pid);
                app.settings_dialog.plugins.prune_transient_fields();
                super::sync_selected_plugin_state(app);
            })
            .build(&look.kit);
        let control = buttons::on_return(
            format!("settings-plugin-reset-{id}"),
            action_surface(look, reset_btn),
        );
        rows.push(Some(verbatim_option_row(
            ctx,
            &tr("Reset to defaults"),
            Some(&tr(
                "Restore this plugin’s settings to their default values.",
            )),
            control,
            ctx.layout.compact_content,
        )));
    }

    let card = group_card(look, rows)?;
    let heading = section_title_text(look, tr("BEHAVIOR"), 24.0);
    Some(vec![heading, card])
}

fn build_schema_sections(
    ctx: PageCtx<'_>,
    desc: &PluginDescriptor,
    menu_layer: &mut Vec<El>,
) -> Vec<El> {
    let look = &ctx.app.look;
    if desc.manifest.settings_schema.is_empty() {
        if ctx.app.settings_dialog.search.searching() {
            return Vec::new();
        }
        let empty_row = col()
            .key("settings-plugin-no-schema")
            .w_full()
            .padding(row_pad(ctx.app))
            .child(
                text(tr("This plugin has no configurable settings."))
                    .font(fonts::description(look))
                    .color(look.kit.c.text_muted)
                    .wrap(),
            );
        return group_card(look, vec![Some(empty_row)])
            .map(|card| vec![section_title_text(look, tr("SETTINGS"), 24.0), card])
            .unwrap_or_default();
    }

    let groups = group_fields_by_section(&desc.manifest.settings_schema);
    let mut out = Vec::new();
    for (section_key, fields) in groups {
        let mut rows = Vec::new();
        for field in fields {
            let target = setting_target_id(&desc.manifest.id, &field.key);
            if !ctx.search.shows_row(ctx.app, &target) {
                continue;
            }
            let current = desc.settings.get(&field.key);
            let path = SettingPath::root(&desc.manifest.id, &field.key);
            let path_for_commit = path.clone();
            let commit: CommitValueFn = Rc::new(move |app, val| {
                commit_setting_path(app, &path_for_commit, val);
            });
            let state_key = field_state_key(&desc.manifest.id, &field.key);
            let el_prefix = format!("settings-plugin-field-{}-{}", desc.manifest.id, field.key);
            let row_el = render_schema_field_row(
                ctx,
                FieldRenderSpec {
                    source: desc.source,
                    path,
                    state_key: &state_key,
                    element_prefix: &el_prefix,
                    field,
                    current,
                    commit,
                    highlight_title: true,
                },
                menu_layer,
            );
            rows.push(ctx.search.row(ctx.app, look, &target, row_el));
        }
        if let Some(card) = group_card(look, rows) {
            let heading =
                section_key.map_or_else(|| tr("SETTINGS"), |sec| manifest_text(desc.source, sec));
            out.push(section_title_text(look, heading, 24.0));
            out.push(card);
        }
    }
    out
}

pub(super) fn group_fields_by_section<'a>(
    schema: &'a [SettingFieldSchema],
) -> Vec<(Option<&'a str>, Vec<&'a SettingFieldSchema>)> {
    let mut groups: Vec<(Option<&'a str>, Vec<&'a SettingFieldSchema>)> = Vec::new();
    for field in schema {
        let key = field
            .section
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some((_, list)) = groups.iter_mut().find(|(existing, _)| *existing == key) {
            list.push(field);
        } else {
            groups.push((key, vec![field]));
        }
    }
    groups
}

fn section_title_text(look: &Look, heading: String, top_pad: f32) -> El {
    text(heading)
        .font(fonts::heading(look))
        .color(look.kit.c.text_muted)
        .px(4.0)
        .pt(top_pad)
        .pb(10.0)
}

struct FieldRenderSpec<'a> {
    source: PluginSource,
    path: SettingPath,
    state_key: &'a str,
    element_prefix: &'a str,
    field: &'a SettingFieldSchema,
    current: Option<&'a Value>,
    commit: CommitValueFn,
    highlight_title: bool,
}

fn render_schema_field_row(
    ctx: PageCtx<'_>,
    spec: FieldRenderSpec<'_>,
    menu_layer: &mut Vec<El>,
) -> El {
    match &spec.field.kind {
        SettingFieldKind::StringList => render_string_list_row(ctx, &spec),
        SettingFieldKind::ObjectList { item_fields } => {
            render_object_list_row(ctx, &spec, item_fields, menu_layer)
        }
        _ => {
            let stacked = match &spec.field.kind {
                SettingFieldKind::Bool | SettingFieldKind::Color { .. } => false,
                SettingFieldKind::Int { .. } | SettingFieldKind::Float { .. } => {
                    ctx.layout.narrow_controls
                }
                _ => ctx.layout.compact_content,
            };
            let control = render_inline_control(ctx, &spec, menu_layer);
            field_option_row(ctx, &spec, control, stacked)
        }
    }
}

fn render_inline_control(
    ctx: PageCtx<'_>,
    spec: &FieldRenderSpec<'_>,
    menu_layer: &mut Vec<El>,
) -> El {
    let app = ctx.app;
    let look = &app.look;
    let label = manifest_text(spec.source, &spec.field.label);
    match &spec.field.kind {
        SettingFieldKind::Bool => {
            let checked = spec.current.and_then(Value::as_bool).unwrap_or(false);
            let commit = Rc::clone(&spec.commit);
            let mut sw =
                Switch::new(checked)
                    .label(label)
                    .on_toggle_tx(move |app: &mut App, _: &mut Tx| {
                        commit(app, Value::Bool(!checked));
                    });
            if let Some(desc) = spec.field.description.as_deref().filter(|s| !s.is_empty()) {
                sw = sw.description(manifest_text(spec.source, desc));
            }
            sw.build(look).key(spec.element_prefix.to_owned())
        }
        SettingFieldKind::Int { .. } => render_numeric_control(ctx, spec, true),
        SettingFieldKind::Float { .. } => render_numeric_control(ctx, spec, false),
        SettingFieldKind::Enum { options } => render_enum_control(ctx, spec, options, menu_layer),
        SettingFieldKind::String {
            placeholder,
            secret,
        } => {
            let commit = Rc::clone(&spec.commit);
            let width = (!ctx.layout.compact_content).then_some(220.0);
            let placeholder = placeholder
                .as_deref()
                .map(|p| manifest_text(spec.source, p));
            keyed_text_input(
                app,
                KeyedTextSpec {
                    state_key: spec.state_key.to_owned(),
                    element_key: spec.element_prefix.to_owned(),
                    label,
                    placeholder,
                    secret: *secret,
                    width,
                    on_change: Rc::new(move |app, val| commit(app, Value::String(val))),
                },
            )
        }
        SettingFieldKind::Color {
            alpha,
            default_tone,
        } => {
            let commit = Rc::clone(&spec.commit);
            let raw = spec
                .current
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            keyed_color_picker(
                app,
                ColorControlSpec {
                    state_key: spec.state_key.to_owned(),
                    element_key: spec.element_prefix.to_owned(),
                    label,
                    raw,
                    alpha: *alpha,
                    default_tone: *default_tone,
                    on_change: Rc::new(move |app, val| commit(app, Value::String(val))),
                },
                menu_layer,
            )
        }
        SettingFieldKind::StringList | SettingFieldKind::ObjectList { .. } => el(),
    }
}

fn render_numeric_control(ctx: PageCtx<'_>, spec: &FieldRenderSpec<'_>, is_int: bool) -> El {
    let commit = Rc::clone(&spec.commit);
    let on_change: NumericCommitFn = Rc::new(move |app, v| {
        if is_int {
            #[expect(clippy::cast_possible_truncation, reason = "integer schema field")]
            commit(app, json!(v.round() as i64));
        } else {
            commit(app, json!(v));
        }
    });
    let label = manifest_text(spec.source, &spec.field.label);
    match numeric_control_kind(&spec.field.kind) {
        NumericControlKind::Slider => keyed_slider_field(
            ctx.app,
            ctx.layout.compact_content,
            KeyedSliderSpec {
                state_key: spec.state_key.to_owned(),
                element_key: spec.element_prefix.to_owned(),
                label,
                on_change,
            },
        ),
        NumericControlKind::Stepper => keyed_number_field(
            ctx.app,
            KeyedNumberSpec {
                state_key: spec.state_key.to_owned(),
                element_key: spec.element_prefix.to_owned(),
                label,
                on_change,
            },
        ),
    }
}

fn render_enum_control(
    ctx: PageCtx<'_>,
    spec: &FieldRenderSpec<'_>,
    options: &[EnumOption],
    menu_layer: &mut Vec<El>,
) -> El {
    let current = spec.current.and_then(Value::as_str).unwrap_or("");
    let field_label = manifest_text(spec.source, &spec.field.label);
    if options.len() <= 3 {
        let segments: Vec<NamedSegment> = options
            .iter()
            .map(|opt| {
                let val = opt.value.clone();
                let commit = Rc::clone(&spec.commit);
                let opt_label = manifest_text(spec.source, &opt.label);
                NamedSegment {
                    visible: opt_label.clone(),
                    accessible: opt_label,
                    active: opt.value == current,
                    on_pick: Rc::new(move |app, _| commit(app, Value::String(val.clone()))),
                }
            })
            .collect();
        return segmented_toggles_named(
            &ctx.app.look,
            spec.element_prefix,
            Some(field_label),
            segments,
        );
    }

    let current_label = options.iter().find(|o| o.value == current).map_or_else(
        || {
            options
                .first()
                .map_or_else(String::new, |o| manifest_text(spec.source, &o.label))
        },
        |o| manifest_text(spec.source, &o.label),
    );
    let choice_options: Vec<ChoiceOption> = options
        .iter()
        .map(|opt| {
            let val = opt.value.clone();
            let commit = Rc::clone(&spec.commit);
            let mut item = ChoiceOption::new(
                manifest_text(spec.source, &opt.label),
                opt.value == current,
                move |app, _| {
                    commit(app, Value::String(val.clone()));
                },
            );
            if let Some(desc) = opt.description.as_deref().filter(|s| !s.is_empty()) {
                item = item.subtitle(manifest_text(spec.source, desc));
            }
            item
        })
        .collect();
    keyed_choice_menu(
        ctx,
        KeyedChoiceSpec {
            id: spec.state_key.to_owned(),
            title: field_label,
            current: current_label,
            options: choice_options,
        },
        menu_layer,
    )
}

fn render_string_list_row(ctx: PageCtx<'_>, spec: &FieldRenderSpec<'_>) -> El {
    let app = ctx.app;
    let items: Vec<String> = spec
        .current
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let input_row = build_string_list_input_row(app, spec);
    let list_el = build_string_list_items(&app.look, spec, &items);

    col()
        .w_full()
        .min_w(0.0)
        .padding(row_pad(app))
        .gap(8.0)
        .child(build_field_header(ctx, spec))
        .child(input_row)
        .child(list_el)
}

fn build_string_list_input_row(app: &App, spec: &FieldRenderSpec<'_>) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let draft_key = spec.state_key.to_owned();
    let draft_edit = app
        .settings_dialog
        .plugins
        .string_list_drafts
        .get(&draft_key)
        .unwrap_or(&app.settings_dialog.plugins.fallback_text);
    let add_handler = make_string_list_adder(draft_key.clone(), spec.path.clone());
    let add_on_enter = Rc::clone(&add_handler);
    let dk_edit = draft_key;
    let field = TextInput::new(draft_edit)
        .label(manifest_text(spec.source, &spec.field.label))
        .placeholder(tr("Add item…"))
        .width(None)
        .on_edit(move |app: &mut App| {
            app.settings_dialog
                .plugins
                .string_list_drafts
                .entry(dk_edit.clone())
                .or_default()
        })
        .on_key(move |app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            let at = Situation::of(app, tx);
            if commands::read(app, ev, &at, tx).untyped().is(ENTER) {
                add_on_enter(app);
                return true;
            }
            false
        })
        .build(&entry_kit(kit));
    let input = without_text_drag(field).key(format!("{}-draft", spec.element_prefix));
    let add_btn = form_button(tr("Add"))
        .on_press(move |app: &mut App, _: &mut Tx| add_handler(app))
        .build(kit);
    row()
        .w_full()
        .min_w(0.0)
        .gap(8.0)
        .items_center()
        .child(entry_surface(look, input).grow(1.0).min_w(0.0))
        .child(buttons::on_return(
            format!("{}-add", spec.element_prefix),
            action_surface(look, add_btn),
        ))
}

fn make_string_list_adder(draft_key: String, path: SettingPath) -> Rc<dyn Fn(&mut App)> {
    Rc::new(move |app: &mut App| {
        let draft = app
            .settings_dialog
            .plugins
            .string_list_drafts
            .get(&draft_key)
            .map_or_else(String::new, |e| e.text.trim().to_owned());
        if draft.is_empty() {
            return;
        }
        if let Some(edit) = app
            .settings_dialog
            .plugins
            .string_list_drafts
            .get_mut(&draft_key)
        {
            edit.replace_text("");
        }
        mutate_array_at_path(app, &path, |items| items.push(Value::String(draft)));
        super::sync_selected_plugin_state(app);
    })
}

fn build_string_list_items(look: &Look, spec: &FieldRenderSpec<'_>, items: &[String]) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let divider = kit.alpha(c.std_border, c.std_border.a * 0.35);

    let inner = if items.is_empty() {
        col().w_full().min_w(0.0).padding(8.0).child(
            text(tr("No items yet."))
                .font(fonts::description(look))
                .color(c.text_muted),
        )
    } else {
        let rows: Vec<El> = items
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let rm_path = spec.path.clone();
                let rm = icon_action_button(
                    look,
                    IconActionSpec {
                        key: format!("{}-remove-{idx}", spec.element_prefix),
                        accessible: tr("Remove item"),
                        tooltip: tr("Remove item"),
                        glyph: IconName::Trash,
                        danger: true,
                        on_press: Rc::new(move |app, _| {
                            mutate_array_at_path(app, &rm_path, |arr| {
                                if idx < arr.len() {
                                    arr.remove(idx);
                                }
                            });
                            super::sync_selected_plugin_state(app);
                        }),
                    },
                );
                let mut line = row()
                    .key(format!("{}-item-{idx}", spec.element_prefix))
                    .w_full()
                    .min_w(0.0)
                    .padding(8.0)
                    .gap(8.0)
                    .items_center()
                    .child(
                        text(item.clone())
                            .font(kit.ty.ui)
                            .color(c.text_base)
                            .truncate()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(rm);
                if idx > 0 {
                    line = line.border_sides([1.0, 0.0, 0.0, 0.0], divider);
                }
                line
            })
            .collect();
        col().w_full().min_w(0.0).children(rows)
    };

    col()
        .w_full()
        .min_w(0.0)
        .radius(look.round(8.0))
        .fill(look.transparency.overlay_color(kit.c.bg_base))
        .border(1.0, panel_border(look))
        .child(inner)
}

fn render_object_list_row(
    ctx: PageCtx<'_>,
    spec: &FieldRenderSpec<'_>,
    item_fields: &[SettingFieldSchema],
    menu_layer: &mut Vec<El>,
) -> El {
    let app = ctx.app;
    let look = &app.look;
    let objects: Vec<serde_json::Map<String, Value>> = spec
        .current
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_object().cloned().unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();

    let mut cards = col().w_full().min_w(0.0).gap(8.0);
    if objects.is_empty() {
        cards = cards.child(
            col()
                .w_full()
                .padding(10.0)
                .radius(look.round(8.0))
                .fill(look.transparency.overlay_color(look.kit.c.bg_base))
                .border(1.0, panel_border(look))
                .child(
                    text(tr("No entries yet."))
                        .font(fonts::description(look))
                        .color(look.kit.c.text_muted),
                ),
        );
    } else {
        for (idx, obj) in objects.iter().enumerate() {
            cards = cards.child(build_object_list_card(
                ctx,
                spec,
                item_fields,
                (idx, obj),
                menu_layer,
            ));
        }
    }

    let add_path = spec.path.clone();
    let add_fields = item_fields.to_vec();
    let add_btn = form_button(tr("Add entry"))
        .on_press(move |app: &mut App, _: &mut Tx| {
            mutate_array_at_path(app, &add_path, |items| {
                items.push(Value::Object(default_object_for_fields(&add_fields)));
            });
            super::sync_selected_plugin_state(app);
        })
        .build(&look.kit);
    let add_el = buttons::on_return(
        format!("{}-add", spec.element_prefix),
        action_surface(look, add_btn),
    );

    col()
        .w_full()
        .min_w(0.0)
        .padding(row_pad(app))
        .gap(10.0)
        .child(build_field_header(ctx, spec))
        .child(cards)
        .child(row().child(add_el))
}

fn build_object_list_card(
    ctx: PageCtx<'_>,
    spec: &FieldRenderSpec<'_>,
    item_fields: &[SettingFieldSchema],
    (idx, obj): (usize, &serde_json::Map<String, Value>),
    menu_layer: &mut Vec<El>,
) -> El {
    let look = &ctx.app.look;
    let card_header = build_object_card_header(look, spec, idx);
    let mut sub_rows = col().w_full().min_w(0.0).gap(8.0);
    for sub in item_fields {
        sub_rows = sub_rows.child(build_object_sub_field(
            ctx,
            spec,
            (idx, obj, sub),
            menu_layer,
        ));
    }
    col()
        .key(format!("{}-card-{idx}", spec.element_prefix))
        .w_full()
        .min_w(0.0)
        .padding(10.0)
        .gap(8.0)
        .radius(look.round(8.0))
        .fill(look.fill.muted)
        .border(1.0, panel_border(look))
        .child(card_header)
        .child(sub_rows)
}

fn build_object_card_header(look: &Look, spec: &FieldRenderSpec<'_>, idx: usize) -> El {
    let rm_path = spec.path.clone();
    let rm_prefix = format!("{}:", spec.state_key);
    let remove_btn = icon_action_button(
        look,
        IconActionSpec {
            key: format!("{}-remove-{idx}", spec.element_prefix),
            accessible: tr("Remove entry"),
            tooltip: tr("Remove entry"),
            glyph: IconName::Trash,
            danger: true,
            on_press: Rc::new(move |app, _| {
                prune_object_list_prefix(&mut app.settings_dialog.plugins, &rm_prefix);
                mutate_array_at_path(app, &rm_path, |items| {
                    if idx < items.len() {
                        items.remove(idx);
                    }
                });
                super::sync_selected_plugin_state(app);
            }),
        },
    );
    row()
        .w_full()
        .items_center()
        .child(
            text(rust_i18n::t!("Entry %{index}", index = idx + 1).into_owned())
                .font(fonts::caption(look))
                .color(look.kit.c.text_muted)
                .grow(1.0),
        )
        .child(remove_btn)
}

fn build_object_sub_field(
    ctx: PageCtx<'_>,
    spec: &FieldRenderSpec<'_>,
    (idx, obj, sub): (usize, &serde_json::Map<String, Value>, &SettingFieldSchema),
    menu_layer: &mut Vec<El>,
) -> El {
    let sub_state_key = format!("{}:{idx}:{}", spec.state_key, sub.key);
    let sub_el_prefix = format!("{}-item-{idx}-{}", spec.element_prefix, sub.key);
    let sub_path = spec.path.child_object_field(idx, &sub.key);
    let path_for_commit = sub_path.clone();
    let sub_commit: CommitValueFn = Rc::new(move |app, val| {
        commit_setting_path(app, &path_for_commit, val);
    });
    let sub_spec = FieldRenderSpec {
        source: spec.source,
        path: sub_path,
        state_key: &sub_state_key,
        element_prefix: &sub_el_prefix,
        field: sub,
        current: obj.get(&sub.key),
        commit: sub_commit,
        highlight_title: false,
    };
    match &sub.kind {
        SettingFieldKind::StringList => render_string_list_row(ctx, &sub_spec),
        SettingFieldKind::ObjectList {
            item_fields: nested,
        } => render_object_list_row(ctx, &sub_spec, nested, menu_layer),
        _ => {
            let control = render_inline_control(ctx, &sub_spec, menu_layer);
            let sub_label = manifest_text(spec.source, &sub.label);
            sub_field_row(
                &ctx.app.look,
                sub_label,
                control,
                ctx.layout.compact_content,
            )
        }
    }
}

fn sub_field_row(look: &Look, label: String, control: El, compact: bool) -> El {
    let label = text(label)
        .font(fonts::text(look))
        .color(look.kit.c.text_base);
    if compact {
        col()
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .child(label)
            .child(control)
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .items_center()
            .child(col().grow(1.0).min_w(0.0).child(label))
            .child(control)
    }
}

fn prune_object_list_prefix(state: &mut super::PluginsPageState, prefix: &str) {
    state.text_edits.retain(|k, _| !k.starts_with(prefix));
    state.slider_fields.retain(|k, _| !k.starts_with(prefix));
    state.number_fields.retain(|k, _| !k.starts_with(prefix));
    state
        .string_list_drafts
        .retain(|k, _| !k.starts_with(prefix));
    state.numeric_commits.retain(|k, _| !k.starts_with(prefix));
    state.color_pickers.retain(|k, _| !k.starts_with(prefix));
    state.revealed_secrets.retain(|k| !k.starts_with(prefix));
    if state
        .open_choice_key
        .as_deref()
        .is_some_and(|k| k.starts_with(prefix))
    {
        state.close_popovers();
    }
}

fn build_field_header(ctx: PageCtx<'_>, spec: &FieldRenderSpec<'_>) -> El {
    let look = &ctx.app.look;
    let label = manifest_text(spec.source, &spec.field.label);
    let title = if spec.highlight_title {
        ctx.search.title(ctx.app, look, &label, fonts::title(look))
    } else {
        text(label)
            .font(fonts::title(look))
            .color(look.kit.c.text_base)
    };
    let mut header = col().w_full().min_w(0.0).gap(2.0).child(title);
    if let Some(desc) = spec.field.description.as_deref().filter(|s| !s.is_empty()) {
        header = header.child(
            text(manifest_text(spec.source, desc))
                .font(fonts::description(look))
                .color(look.kit.c.text_muted)
                .wrap(),
        );
    }
    header
}

fn field_option_row(
    ctx: PageCtx<'_>,
    spec: &FieldRenderSpec<'_>,
    control: El,
    stacked: bool,
) -> El {
    let look = &ctx.app.look;
    let label = manifest_text(spec.source, &spec.field.label);
    let title = if spec.highlight_title {
        ctx.search.title(ctx.app, look, &label, fonts::title(look))
    } else {
        text(label)
            .font(fonts::title(look))
            .color(look.kit.c.text_base)
    };
    let mut copy = if stacked {
        col().w_full().min_w(0.0).gap(2.0)
    } else {
        col().grow(1.0).min_w(0.0).gap(2.0)
    }
    .child(title);
    if let Some(desc) = spec.field.description.as_deref().filter(|s| !s.is_empty()) {
        copy = copy.child(
            text(manifest_text(spec.source, desc))
                .font(fonts::description(look))
                .color(look.kit.c.text_muted)
                .wrap(),
        );
    }
    let line = if stacked {
        col()
            .child(copy)
            .child(col().w_full().min_w(0.0).child(control))
    } else {
        row().items_center().child(copy).child(control)
    };
    line.w_full()
        .min_w(0.0)
        .padding(ctx.layout.row_padding())
        .gap(16.0)
        .fill(Color::TRANSPARENT)
}

fn verbatim_option_row(
    ctx: PageCtx<'_>,
    title: &str,
    description: Option<&str>,
    control: El,
    stacked: bool,
) -> El {
    let look = &ctx.app.look;
    let mut copy = if stacked {
        col().w_full().min_w(0.0).gap(2.0)
    } else {
        col().grow(1.0).min_w(0.0).gap(2.0)
    }
    .child(
        text(title.to_owned())
            .font(fonts::title(look))
            .color(look.kit.c.text_base),
    );
    if let Some(desc) = description.filter(|s| !s.is_empty()) {
        copy = copy.child(
            text(desc.to_owned())
                .font(fonts::description(look))
                .color(look.kit.c.text_muted)
                .wrap(),
        );
    }
    let line = if stacked {
        col()
            .child(copy)
            .child(col().w_full().min_w(0.0).child(control))
    } else {
        row().items_center().child(copy).child(control)
    };
    line.w_full()
        .min_w(0.0)
        .padding(ctx.layout.row_padding())
        .gap(16.0)
}
