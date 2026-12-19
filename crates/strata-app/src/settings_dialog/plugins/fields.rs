// SPDX-License-Identifier: MIT

//! Keyed dynamic controls and state synchronization for schema-driven plugin settings.

use std::collections::HashSet;
use std::rc::Rc;

use rune::{
    Color, Cursor, El, KeyEvent, ScrollSpec, TextEdit, TextStyle, Tx, col, el, icon, row, text,
};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Placement, TextInput, popover};
use serde_json::{Map, Value, json};
use strata_components::controls::{
    number_field::{NumberField, NumberFieldState, Range},
    slider::{Slider, SliderChange},
    text_field::without_text_drag,
};
use strata_core::i18n::tr;
use strata_desktop::keys::bindings::ESCAPE_ANY;
use strata_kit::{icons::IconName, look::Look};
use strata_plugin_ir::{PluginDescriptor, SettingFieldKind, SettingFieldSchema};

use super::super::{
    controls::{
        ChoiceOption, ChoiceWidth, PageCtx, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET,
        action_states, bounded_scroll_with_bar, choice_face, danger_states, entry_kit,
        entry_surface, menu_row_states, next_choice_stop, settings_bar_look,
    },
    fonts,
    slider_field::SliderFieldState,
};
use super::color_field::{ColorSyncSpec, sync_color_entry};
use super::{NumericCommitFn, PluginsPageState};
use crate::{
    App, buttons,
    commands::{self, Situation},
};

pub(super) type ValueCommitFn = Rc<dyn Fn(&mut App, Value)>;
pub(super) type TextChangeFn = Rc<dyn Fn(&mut App, String)>;
pub(super) type PressHandler = Rc<dyn Fn(&mut App, &mut Tx)>;

const SLIDER_WIDTH: f32 = 180.0;
const FIELD_SLOT_WIDTH: f32 = 72.0;
const DEFAULT_SPAN: f64 = 1_000_000.0;
const SAFE_NUMERIC_LIMIT: f64 = 1e12;
const MIN_FLOAT_STEP: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NumericControlKind {
    Slider,
    Stepper,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BadgeTone {
    Accent,
    Success,
    Warning,
    Danger,
    Muted,
}

pub(super) fn numeric_control_kind(kind: &SettingFieldKind) -> NumericControlKind {
    match kind {
        SettingFieldKind::Int { min, max, .. } => match (min, max) {
            (Some(lo), Some(hi))
                if hi > lo
                    && hi.saturating_sub(*lo) <= 1000
                    && (*lo as f64).abs() <= SAFE_NUMERIC_LIMIT
                    && (*hi as f64).abs() <= SAFE_NUMERIC_LIMIT =>
            {
                NumericControlKind::Slider
            }
            _ => NumericControlKind::Stepper,
        },
        SettingFieldKind::Float { min, max, .. } => match (min, max) {
            (Some(lo), Some(hi))
                if lo.is_finite()
                    && hi.is_finite()
                    && hi > lo
                    && (hi - lo).is_finite()
                    && lo.abs() <= SAFE_NUMERIC_LIMIT
                    && hi.abs() <= SAFE_NUMERIC_LIMIT =>
            {
                NumericControlKind::Slider
            }
            _ => NumericControlKind::Stepper,
        },
        _ => NumericControlKind::Stepper,
    }
}

fn clamp_safe(value: f64) -> f64 {
    value.clamp(-SAFE_NUMERIC_LIMIT, SAFE_NUMERIC_LIMIT)
}

fn resolve_bounds(min: Option<f64>, max: Option<f64>, step: f64) -> (f64, f64) {
    let span = DEFAULT_SPAN.max(step);
    let (mut lo, mut hi) = match (min, max) {
        (Some(lo), Some(hi)) => (clamp_safe(lo), clamp_safe(hi)),
        (Some(lo), None) => {
            let lo = clamp_safe(lo);
            (lo, clamp_safe(lo + span))
        }
        (None, Some(hi)) => {
            let hi = clamp_safe(hi);
            (clamp_safe(hi - span), hi)
        }
        (None, None) => (-span, span),
    };
    let delta = step.max(lo.abs().max(hi.abs()) * 1e-9).max(MIN_FLOAT_STEP);
    if hi <= lo {
        hi = clamp_safe(lo + delta);
    }
    if hi <= lo {
        lo = clamp_safe(hi - delta);
    }
    (lo, hi)
}

pub(super) fn int_range(min: Option<i64>, max: Option<i64>, step: Option<i64>) -> Range {
    let st = (step.unwrap_or(1).max(1) as f64).clamp(1.0, SAFE_NUMERIC_LIMIT);
    let (lo, hi) = resolve_bounds(min.map(|v| v as f64), max.map(|v| v as f64), st);
    Range::new(lo, hi, st)
}

pub(super) fn float_range(min: Option<f64>, max: Option<f64>, step: Option<f64>) -> Range {
    let min_f = min.filter(|v| v.is_finite());
    let max_f = max.filter(|v| v.is_finite());
    let explicit_step = step
        .filter(|s| s.is_finite() && *s > 0.0)
        .map(|s| s.clamp(MIN_FLOAT_STEP, SAFE_NUMERIC_LIMIT));
    let provisional = explicit_step.unwrap_or(1.0);
    let (lo, hi) = resolve_bounds(min_f, max_f, provisional);
    let st = explicit_step
        .unwrap_or_else(|| default_float_step(lo, hi).clamp(MIN_FLOAT_STEP, SAFE_NUMERIC_LIMIT));
    Range::new(lo, hi, st)
}

fn default_float_step(lo: f64, hi: f64) -> f64 {
    let span = (hi - lo).abs();
    if span <= 1.0 {
        0.05
    } else if span <= 10.0 {
        0.1
    } else {
        1.0
    }
}

pub(super) fn unit_suffix(unit: Option<&str>) -> String {
    let Some(u) = unit.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    if u.starts_with('%') || u.starts_with('\u{00D7}') {
        u.to_owned()
    } else {
        format!(" {u}")
    }
}

pub(super) fn field_state_key(plugin_id: &str, path: &str) -> String {
    format!("{plugin_id}:{path}")
}

pub(super) fn choice_toggle_key(choice_id: &str) -> String {
    format!("settings-plugin-choice-{choice_id}-toggle")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SettingPathStep {
    Key(String),
    Index(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SettingPath {
    pub(super) plugin_id: String,
    pub(super) root_key: String,
    pub(super) steps: Vec<SettingPathStep>,
}

impl SettingPath {
    pub(super) fn root(plugin_id: &str, root_key: &str) -> Self {
        Self {
            plugin_id: plugin_id.to_owned(),
            root_key: root_key.to_owned(),
            steps: Vec::new(),
        }
    }

    pub(super) fn child_object_field(&self, index: usize, sub_key: &str) -> Self {
        let mut steps = self.steps.clone();
        steps.push(SettingPathStep::Index(index));
        steps.push(SettingPathStep::Key(sub_key.to_owned()));
        Self {
            plugin_id: self.plugin_id.clone(),
            root_key: self.root_key.clone(),
            steps,
        }
    }

    pub(super) fn element_prefix(&self) -> String {
        let mut key = format!("settings-plugin-field-{}-{}", self.plugin_id, self.root_key);
        for step in &self.steps {
            match step {
                SettingPathStep::Index(idx) => key.push_str(&format!("-item-{idx}")),
                SettingPathStep::Key(k) => key.push_str(&format!("-{k}")),
            }
        }
        key
    }
}

fn get_at_path<'a>(mut cursor: &'a Value, steps: &[SettingPathStep]) -> Option<&'a Value> {
    for step in steps {
        cursor = match step {
            SettingPathStep::Key(key) => cursor.as_object()?.get(key)?,
            SettingPathStep::Index(idx) => cursor.as_array()?.get(*idx)?,
        };
    }
    Some(cursor)
}

fn set_at_path(mut cursor: &mut Value, steps: &[SettingPathStep], value: Value) -> bool {
    let Some((last, prefix)) = steps.split_last() else {
        *cursor = value;
        return true;
    };
    for step in prefix {
        cursor = match step {
            SettingPathStep::Key(key) => {
                match cursor.as_object_mut().and_then(|m| m.get_mut(key)) {
                    Some(next) => next,
                    None => return false,
                }
            }
            SettingPathStep::Index(idx) => {
                match cursor.as_array_mut().and_then(|a| a.get_mut(*idx)) {
                    Some(next) => next,
                    None => return false,
                }
            }
        };
    }
    match last {
        SettingPathStep::Key(key) => {
            let Some(map) = cursor.as_object_mut() else {
                return false;
            };
            map.insert(key.clone(), value);
            true
        }
        SettingPathStep::Index(idx) => {
            let Some(slot) = cursor.as_array_mut().and_then(|a| a.get_mut(*idx)) else {
                return false;
            };
            *slot = value;
            true
        }
    }
}

/// Commits a value at any valid schema nesting depth against the latest effective UI state.
pub(super) fn commit_setting_path(app: &mut App, path: &SettingPath, value: Value) {
    let service = crate::plugins::service(app);
    if path.steps.is_empty() {
        service.set_setting(&path.plugin_id, path.root_key.clone(), value);
        return;
    }
    let descriptors = service.effective_descriptors();
    let Some(mut root_val) = descriptors
        .iter()
        .find(|d| d.manifest.id == path.plugin_id)
        .and_then(|d| d.settings.get(&path.root_key))
        .cloned()
    else {
        return;
    };
    if set_at_path(&mut root_val, &path.steps, value) {
        service.set_setting(&path.plugin_id, path.root_key.clone(), root_val);
    }
}

/// Applies an in-place mutation to the latest effective array value at `path` and persists it.
pub(super) fn mutate_array_at_path(
    app: &mut App,
    path: &SettingPath,
    mutate: impl FnOnce(&mut Vec<Value>),
) {
    let service = crate::plugins::service(app);
    let descriptors = service.effective_descriptors();
    let mut items = descriptors
        .iter()
        .find(|d| d.manifest.id == path.plugin_id)
        .and_then(|d| d.settings.get(&path.root_key))
        .and_then(|root| get_at_path(root, &path.steps))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    mutate(&mut items);
    commit_setting_path(app, path, Value::Array(items));
}

pub(super) fn default_object_for_fields(item_fields: &[SettingFieldSchema]) -> Map<String, Value> {
    let mut obj = Map::new();
    for field in item_fields {
        let value = match &field.kind {
            SettingFieldKind::Bool => Value::Bool(false),
            SettingFieldKind::Int { min, .. } => json!(min.unwrap_or(0)),
            SettingFieldKind::Float { min, .. } => {
                json!(min.filter(|v| v.is_finite()).unwrap_or(0.0))
            }
            SettingFieldKind::Enum { options } => Value::String(
                options
                    .first()
                    .map_or_else(String::new, |o| o.value.clone()),
            ),
            SettingFieldKind::String { .. } | SettingFieldKind::Color { .. } => {
                Value::String(String::new())
            }
            SettingFieldKind::StringList | SettingFieldKind::ObjectList { .. } => {
                Value::Array(Vec::new())
            }
        };
        obj.insert(field.key.clone(), value);
    }
    obj
}

struct SyncTracker {
    sliders: HashSet<String>,
    numbers: HashSet<String>,
    texts: HashSet<String>,
    drafts: HashSet<String>,
    choices: HashSet<String>,
    colors: HashSet<String>,
}

impl SyncTracker {
    fn new() -> Self {
        Self {
            sliders: HashSet::new(),
            numbers: HashSet::new(),
            texts: HashSet::new(),
            drafts: HashSet::new(),
            choices: HashSet::new(),
            colors: HashSet::new(),
        }
    }
}

/// Keeps all dynamic field states aligned with `desc.settings` while preserving focused edits.
pub(super) fn sync_schema_fields(
    state: &mut PluginsPageState,
    look: &Look,
    desc: &PluginDescriptor,
) {
    let mut active = SyncTracker::new();
    let plugin_id = desc.manifest.id.as_str();
    for field in &desc.manifest.settings_schema {
        let current = desc.settings.get(&field.key);
        let state_key = field_state_key(plugin_id, &field.key);
        let path = SettingPath::root(plugin_id, &field.key);
        sync_single_field(
            state,
            &mut active,
            look,
            (&state_key, &path, field, current),
        );
    }
    prune_inactive_fields(state, &active);
}

fn sync_single_field(
    state: &mut PluginsPageState,
    active: &mut SyncTracker,
    look: &Look,
    (state_key, path, field, current): (&str, &SettingPath, &SettingFieldSchema, Option<&Value>),
) {
    match &field.kind {
        SettingFieldKind::Int { .. } | SettingFieldKind::Float { .. } => {
            let path_owned = path.clone();
            let commit: ValueCommitFn = Rc::new(move |app, val| {
                commit_setting_path(app, &path_owned, val);
            });
            sync_numeric_field(state, active, (state_key, field, current), commit);
        }
        SettingFieldKind::Enum { options } if options.len() > 3 => {
            active.choices.insert(state_key.to_owned());
        }
        SettingFieldKind::String { .. } => {
            let value = current.and_then(Value::as_str).unwrap_or("");
            active.texts.insert(state_key.to_owned());
            let edit = state
                .text_edits
                .entry(state_key.to_owned())
                .or_insert_with(|| TextEdit::new(value));
            if !edit.focused && edit.text != value {
                edit.replace_text(value);
            }
        }
        SettingFieldKind::Color {
            alpha,
            default_tone,
        } => {
            let raw = current.and_then(Value::as_str).unwrap_or("");
            let path_owned = path.clone();
            let commit: TextChangeFn = Rc::new(move |app, val| {
                commit_setting_path(app, &path_owned, Value::String(val));
            });
            sync_color_entry(
                state,
                &mut active.colors,
                look,
                ColorSyncSpec {
                    state_key,
                    element_key: path.element_prefix(),
                    raw,
                    alpha: *alpha,
                    default_tone: *default_tone,
                    commit,
                },
            );
        }
        SettingFieldKind::StringList => {
            active.drafts.insert(state_key.to_owned());
            state
                .string_list_drafts
                .entry(state_key.to_owned())
                .or_default();
        }
        SettingFieldKind::ObjectList { item_fields } => {
            if let Some(items) = current.and_then(Value::as_array) {
                sync_object_list_items(state, active, look, (state_key, path, item_fields, items));
            }
        }
        SettingFieldKind::Bool | SettingFieldKind::Enum { .. } => {}
    }
}

fn sync_numeric_field(
    state: &mut PluginsPageState,
    active: &mut SyncTracker,
    (state_key, field, current): (&str, &SettingFieldSchema, Option<&Value>),
    commit: ValueCommitFn,
) {
    let (value, range, suffix, numeric_commit): (f64, Range, String, NumericCommitFn) =
        match &field.kind {
            SettingFieldKind::Int {
                min,
                max,
                step,
                unit,
            } => {
                let range = int_range(*min, *max, *step);
                let val = current
                    .and_then(|v| v.as_i64().map(|n| n as f64).or_else(|| v.as_f64()))
                    .unwrap_or_else(|| range.clamp(0.0));
                let cb: NumericCommitFn = Rc::new(move |app, v| {
                    #[expect(clippy::cast_possible_truncation, reason = "integer schema field")]
                    commit(app, json!(v.round() as i64));
                });
                (val, range, unit_suffix(unit.as_deref()), cb)
            }
            SettingFieldKind::Float {
                min,
                max,
                step,
                unit,
            } => {
                let range = float_range(*min, *max, *step);
                let val = current
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite())
                    .unwrap_or_else(|| range.clamp(0.0));
                let cb: NumericCommitFn = Rc::new(move |app, v| commit(app, json!(v)));
                (val, range, unit_suffix(unit.as_deref()), cb)
            }
            _ => return,
        };
    sync_numeric_entry(
        state,
        active,
        state_key,
        numeric_control_kind(&field.kind),
        (value, range, suffix),
        numeric_commit,
    );
}

fn sync_object_list_items(
    state: &mut PluginsPageState,
    active: &mut SyncTracker,
    look: &Look,
    (list_state_key, list_path, item_fields, items): (
        &str,
        &SettingPath,
        &[SettingFieldSchema],
        &[Value],
    ),
) {
    for (idx, item) in items.iter().enumerate() {
        let obj = item.as_object();
        for sub in item_fields {
            let sub_key = format!("{list_state_key}:{idx}:{}", sub.key);
            let sub_path = list_path.child_object_field(idx, &sub.key);
            let sub_val = obj.and_then(|map| map.get(&sub.key));
            sync_single_field(state, active, look, (&sub_key, &sub_path, sub, sub_val));
        }
    }
}

fn sync_numeric_entry(
    state: &mut PluginsPageState,
    active: &mut SyncTracker,
    state_key: &str,
    kind: NumericControlKind,
    (value, range, suffix): (f64, Range, String),
    commit: NumericCommitFn,
) {
    state.numeric_commits.insert(state_key.to_owned(), commit);
    match kind {
        NumericControlKind::Slider => {
            active.sliders.insert(state_key.to_owned());
            match state.slider_fields.get_mut(state_key) {
                Some(existing)
                    if existing.field().range() == range && existing.field().unit() == suffix =>
                {
                    existing.sync(value);
                }
                _ => {
                    state.slider_fields.insert(
                        state_key.to_owned(),
                        SliderFieldState::new(value, range, suffix),
                    );
                }
            }
        }
        NumericControlKind::Stepper => {
            active.numbers.insert(state_key.to_owned());
            match state.number_fields.get_mut(state_key) {
                Some(existing) if existing.range() == range && existing.unit() == suffix => {
                    if !existing.edit().focused && !existing.held() {
                        existing.set_value(value);
                    }
                }
                _ => {
                    let nf = NumberFieldState::new(value, range).suffix(suffix);
                    state.number_fields.insert(state_key.to_owned(), nf);
                }
            }
        }
    }
}

fn prune_inactive_fields(state: &mut PluginsPageState, active: &SyncTracker) {
    state
        .slider_fields
        .retain(|k, _| active.sliders.contains(k));
    state
        .number_fields
        .retain(|k, _| active.numbers.contains(k));
    state.text_edits.retain(|k, _| active.texts.contains(k));
    state
        .string_list_drafts
        .retain(|k, _| active.drafts.contains(k));
    state
        .numeric_commits
        .retain(|k, _| active.sliders.contains(k) || active.numbers.contains(k));
    state.color_pickers.retain(|k, _| active.colors.contains(k));
    state.revealed_secrets.retain(|k| active.texts.contains(k));
    if state
        .open_choice_key
        .as_deref()
        .is_some_and(|key| !active.choices.contains(key))
    {
        state.close_popovers();
    }
}

pub(super) struct KeyedSliderSpec {
    pub(super) state_key: String,
    pub(super) element_key: String,
    pub(super) label: String,
    pub(super) on_change: NumericCommitFn,
}

pub(super) fn keyed_slider_field(app: &App, compact: bool, spec: KeyedSliderSpec) -> El {
    let look = &app.look;
    let value_text = app
        .settings_dialog
        .plugins
        .slider_fields
        .get(&spec.state_key)
        .unwrap_or(&app.settings_dialog.plugins.fallback_slider)
        .field()
        .value_text();
    let field = build_paired_number_field(
        &spec.state_key,
        &spec.element_key,
        &spec.label,
        &spec.on_change,
    )
    .build(app, look);
    let slider = build_keyed_slider(app, spec, value_text);
    let slider_slot = if compact {
        row().grow(1.0).min_w(0.0).items_center().child(slider)
    } else {
        row().w(SLIDER_WIDTH).items_center().child(slider)
    };
    let mut container = row()
        .gap(look.space.md)
        .items_center()
        .child(slider_slot)
        .child(
            row()
                .min_w(FIELD_SLOT_WIDTH)
                .justify_end()
                .items_center()
                .child(field),
        );
    if compact {
        container = container.w_full().min_w(0.0);
    }
    container
}

fn build_keyed_slider(app: &App, spec: KeyedSliderSpec, value_text: String) -> El {
    let sk_get = spec.state_key.clone();
    let sk_mut = spec.state_key.clone();
    let sk_sync = spec.state_key;
    let on_change = spec.on_change;
    Slider::new_with(
        spec.element_key,
        move |app: &App| {
            app.settings_dialog
                .plugins
                .slider_fields
                .get(&sk_get)
                .unwrap_or(&app.settings_dialog.plugins.fallback_slider)
                .slider()
        },
        move |app: &mut App| {
            let p = &mut app.settings_dialog.plugins;
            p.slider_fields
                .get_mut(&sk_mut)
                .unwrap_or(&mut p.fallback_slider)
                .slider_mut()
        },
    )
    .label(spec.label)
    .value_text(value_text)
    .on_change(move |app, value, change: SliderChange, _| {
        if let Some(st) = app.settings_dialog.plugins.slider_fields.get_mut(&sk_sync) {
            st.set_from_slider(value);
        }
        if matches!(change, SliderChange::Live | SliderChange::Commit) {
            on_change(app, value);
        }
    })
    .build(app, &app.look)
}

fn build_paired_number_field(
    state_key: &str,
    element_key: &str,
    label: &str,
    on_change: &NumericCommitFn,
) -> NumberField<App> {
    let sk_get = state_key.to_owned();
    let sk_mut = state_key.to_owned();
    let sk_sync = state_key.to_owned();
    let commit = Rc::clone(on_change);
    NumberField::new_with(
        format!("{element_key}-field"),
        move |app: &App| {
            app.settings_dialog
                .plugins
                .slider_fields
                .get(&sk_get)
                .unwrap_or(&app.settings_dialog.plugins.fallback_slider)
                .field()
        },
        move |app: &mut App| {
            let p = &mut app.settings_dialog.plugins;
            p.slider_fields
                .get_mut(&sk_mut)
                .unwrap_or(&mut p.fallback_slider)
                .field_mut()
        },
    )
    .label(label.to_owned())
    .steppers(false)
    .on_change(move |app, value, _| {
        if let Some(st) = app.settings_dialog.plugins.slider_fields.get_mut(&sk_sync) {
            st.set_from_field(value);
        }
        commit(app, value);
    })
}

pub(super) struct KeyedNumberSpec {
    pub(super) state_key: String,
    pub(super) element_key: String,
    pub(super) label: String,
    pub(super) on_change: NumericCommitFn,
}

pub(super) fn keyed_number_field(app: &App, spec: KeyedNumberSpec) -> El {
    let sk_get = spec.state_key.clone();
    let sk_mut = spec.state_key;
    let on_change = spec.on_change;
    NumberField::new_with(
        spec.element_key,
        move |app: &App| {
            app.settings_dialog
                .plugins
                .number_fields
                .get(&sk_get)
                .unwrap_or(&app.settings_dialog.plugins.fallback_number)
        },
        move |app: &mut App| {
            let p = &mut app.settings_dialog.plugins;
            p.number_fields
                .get_mut(&sk_mut)
                .unwrap_or(&mut p.fallback_number)
        },
    )
    .label(spec.label)
    .on_change(move |app, value, _| on_change(app, value))
    .build(app, &app.look)
}

pub(super) struct KeyedTextSpec {
    pub(super) state_key: String,
    pub(super) element_key: String,
    pub(super) label: String,
    pub(super) placeholder: Option<String>,
    pub(super) secret: bool,
    pub(super) width: Option<f32>,
    pub(super) on_change: TextChangeFn,
}

pub(super) fn keyed_text_input(app: &App, spec: KeyedTextSpec) -> El {
    let look = &app.look;
    let kit = &look.kit;
    let state = &app.settings_dialog.plugins;
    let edit = state
        .text_edits
        .get(&spec.state_key)
        .unwrap_or(&state.fallback_text);
    let revealed = state.revealed_secrets.contains(&spec.state_key);
    let sk_edit = spec.state_key.clone();
    let sk_change = spec.state_key.clone();
    let on_change = spec.on_change;

    let mut input = TextInput::new(edit)
        .label(spec.label)
        .width(spec.width)
        .on_edit(move |app: &mut App| {
            app.settings_dialog
                .plugins
                .text_edits
                .entry(sk_edit.clone())
                .or_default()
        })
        .on_change(move |app: &mut App, _: &mut Tx| {
            let value = app
                .settings_dialog
                .plugins
                .text_edits
                .get(&sk_change)
                .map_or_else(String::new, |e| e.text.clone());
            on_change(app, value);
        });
    if let Some(ph) = spec.placeholder.filter(|p| !p.is_empty()) {
        input = input.placeholder(ph);
    }
    if spec.secret && !revealed {
        input = input.secure();
    }
    if spec.secret {
        input = input.trailing(secret_toggle_button(
            look,
            &spec.state_key,
            &spec.element_key,
            revealed,
        ));
    }
    let field = without_text_drag(input.build(&entry_kit(kit))).key(spec.element_key);
    entry_surface(look, field)
}

fn secret_toggle_button(look: &Look, state_key: &str, element_key: &str, revealed: bool) -> El {
    let kit = &look.kit;
    let tip = tr(if revealed {
        "Hide secret"
    } else {
        "Show secret"
    });
    let glyph = look.icon(if revealed {
        IconName::EyeOff
    } else {
        IconName::Eye
    });
    let sk = state_key.to_owned();
    let btn = IconButton::new(glyph)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tip.clone())
        .on_press(move |app: &mut App, _: &mut Tx| {
            let secrets = &mut app.settings_dialog.plugins.revealed_secrets;
            if !secrets.remove(&sk) {
                secrets.insert(sk.clone());
            }
        })
        .build(kit)
        .help(tip)
        .focus_ring(2.0, -2.0, kit.c.border_focus);
    buttons::on_return(format!("{element_key}-reveal"), btn)
}

pub(super) struct KeyedChoiceSpec {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) current: String,
    pub(super) options: Vec<ChoiceOption>,
}

pub(super) fn keyed_choice_menu(
    ctx: PageCtx<'_>,
    spec: KeyedChoiceSpec,
    menu_layer: &mut Vec<El>,
) -> El {
    let app = ctx.app;
    let is_open = app.settings_dialog.plugins.open_choice_key.as_deref() == Some(spec.id.as_str());
    let toggle_key = choice_toggle_key(&spec.id);
    let first_opt_key = format!("settings-plugin-choice-{}-opt-0", spec.id);
    let width = ChoiceWidth::for_layout(ctx.layout);
    let face = choice_face(
        &app.look,
        (&spec.title, &spec.current),
        (width, false, is_open),
    );

    let id_press = spec.id.clone();
    let id_down = spec.id.clone();
    let id_check = spec.id.clone();
    let first_press = first_opt_key.clone();
    let first_down = first_opt_key;
    let toggle = face.on_press(move |app: &mut App, tx: &mut Tx| {
        toggle_choice_popup(app, &id_press, &first_press, tx);
    });
    let toggle = buttons::open_on_down(
        toggle,
        move |app: &App| {
            app.settings_dialog.plugins.open_choice_key.as_deref() == Some(id_check.as_str())
        },
        move |app: &mut App, tx: &mut Tx| {
            open_choice_popup(app, &id_down, &first_down, true, tx);
        },
    );

    if is_open {
        push_choice_popup(app, &spec, &toggle_key, menu_layer);
    }
    buttons::on_return(toggle_key, toggle)
}

fn open_choice_popup(app: &mut App, id: &str, first_opt_key: &str, show_ring: bool, tx: &mut Tx) {
    app.settings_dialog.search_popover_open = false;
    app.settings_dialog.open_choice = None;
    app.settings_dialog.font_picker.close();
    app.settings_dialog.updates.close_release_picker();
    app.settings_dialog.plugins.close_color_popovers();
    app.settings_dialog.plugins.choice_bar.release();
    app.settings_dialog.plugins.open_choice_key = Some(id.to_owned());
    if !first_opt_key.is_empty() {
        tx.focus_when_shown(first_opt_key.to_owned(), show_ring);
    }
}

fn toggle_choice_popup(app: &mut App, id: &str, first_opt_key: &str, tx: &mut Tx) {
    if app.settings_dialog.plugins.open_choice_key.as_deref() == Some(id) {
        app.settings_dialog.plugins.close_popovers();
    } else {
        open_choice_popup(
            app,
            id,
            first_opt_key,
            tx.focus_visible() || tx.by_keys(),
            tx,
        );
    }
}

fn push_choice_popup(
    app: &App,
    spec: &KeyedChoiceSpec,
    anchor_key: &str,
    menu_layer: &mut Vec<El>,
) {
    let look = &app.look;
    let kit = &look.kit;
    let stops: Vec<String> = (0..spec.options.len())
        .map(|idx| format!("settings-plugin-choice-{}-opt-{idx}", spec.id))
        .collect();
    let rows: Vec<El> = spec
        .options
        .iter()
        .enumerate()
        .map(|(idx, opt)| build_choice_option(look, &stops[idx], opt, anchor_key))
        .collect();
    let scrolled = build_choice_scroll_list(app, &spec.id, rows);
    let anchor_keys = anchor_key.to_owned();
    let anchor_dismiss = anchor_key.to_owned();
    let body = col()
        .key(format!("settings-plugin-choice-{}-menu", spec.id))
        .role("menu")
        .label(spec.title.clone())
        .min_w(196.0)
        .focus_return(anchor_key.to_owned())
        .on_key_preview(commands::key_preview)
        .on_key(move |app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            choice_popup_key(app, ev, tx, &stops, &anchor_keys)
        })
        .modal_tx(true, move |app: &mut App, tx: &mut Tx| {
            app.settings_dialog.plugins.close_popovers();
            tx.focus(anchor_dismiss.clone(), true);
        })
        .modal_wheel_outside(true)
        .child(scrolled);
    let surface = strata_kit::transparency::raised_popover(look, body, kit.radius.md)
        .border(1.0, look.transparency.frosted_border(kit.c.border_base));
    menu_layer.push(popover::anchored(
        kit,
        surface,
        anchor_key,
        Placement::Bottom,
        look.space.xs,
    ));
}

fn build_choice_scroll_list(app: &App, id: &str, rows: Vec<El>) -> El {
    let look = &app.look;
    let choice_bar = &app.settings_dialog.plugins.choice_bar;
    let inner = col()
        .w_full()
        .min_w(0.0)
        .pl(look.space.xs)
        .pr(look.space.lg)
        .pt(look.space.xs)
        .pb(look.space.md)
        .gap(look.space.xxs)
        .children(rows);
    let scroll_key = format!("settings-plugin-choice-{id}-scroll");
    let bar_key = format!("settings-plugin-choice-{id}-scrollbar");
    let viewport = col()
        .key(scroll_key.clone())
        .w_full()
        .max_h(320.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(choice_bar.watch())
        .child(inner);
    bounded_scroll_with_bar(
        viewport,
        choice_bar,
        (&bar_key, &scroll_key),
        settings_bar_look(look, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET),
    )
}

fn build_choice_option(look: &Look, key: &str, opt: &ChoiceOption, anchor_key: &str) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let mut copy = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(text(opt.label.clone()).font(kit.ty.ui).color(c.text_base));
    if let Some(sub) = &opt.subtitle {
        copy = copy.child(
            text(sub.clone())
                .font(fonts::description(look))
                .color(c.text_muted)
                .a11y_hidden(),
        );
    }
    let on_pick = Rc::clone(&opt.on_pick);
    let anchor = anchor_key.to_owned();
    let mut item = menu_row_states(
        look,
        row()
            .w_full()
            .min_h(look.frame.control)
            .px(look.space.sm)
            .py(look.space.xs)
            .gap(10.0)
            .items_center()
            .radius(kit.radius.sm),
    )
    .focus_ring(2.0, -2.0, c.border_focus)
    .focusable(true)
    .role("menuitemradio")
    .label(opt.label.clone())
    .checked(opt.selected)
    .on_press(move |app: &mut App, tx: &mut Tx| {
        app.settings_dialog.plugins.close_popovers();
        on_pick(app, tx);
        tx.focus(anchor.clone(), true);
    })
    .child(copy)
    .children(opt.selected.then(|| {
        icon(look.icon(IconName::Check), 16.0)
            .color(c.icon_accent)
            .a11y_hidden()
    }));
    if let Some(desc) = &opt.subtitle {
        item = item.description(desc.clone());
    }
    buttons::on_return(key.to_owned(), item)
}

fn choice_popup_key(
    app: &mut App,
    ev: &KeyEvent,
    tx: &mut Tx,
    stops: &[String],
    anchor: &str,
) -> bool {
    let at_ctx = Situation::of(app, tx);
    let press = commands::read(app, ev, &at_ctx, tx).untyped();
    if press.is(ESCAPE_ANY) {
        app.settings_dialog.plugins.close_popovers();
        tx.focus(anchor.to_owned(), true);
        return true;
    }
    let Some(next) = next_choice_stop(&press, tx.focused(), stops) else {
        return false;
    };
    tx.focus(stops[next].clone(), true);
    true
}

pub(super) struct IconActionSpec {
    pub(super) key: String,
    pub(super) accessible: String,
    pub(super) tooltip: String,
    pub(super) glyph: IconName,
    pub(super) danger: bool,
    pub(super) on_press: PressHandler,
}

/// Icon-only 28×28 action button (with tooltip, honoring Strata's tooltip policy).
pub(super) fn icon_action_button(look: &Look, spec: IconActionSpec) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (border, ink, ring, states): (_, _, _, fn(&Look, El) -> El) = if spec.danger {
        (
            kit.alpha(c.danger.fg, 0.40),
            c.danger.icon,
            c.danger.fg,
            danger_states,
        )
    } else {
        (
            kit.alpha(c.std_border, c.std_border.a * 0.54),
            c.text_base,
            kit.alpha(c.border_focus, 0.50),
            action_states,
        )
    };
    let on_press = spec.on_press;
    let btn = row()
        .role("button")
        .label(spec.accessible)
        .help(spec.tooltip)
        .size(28.0, 28.0)
        .center()
        .radius(look.round(5.0))
        .fill(Color::TRANSPARENT)
        .border(1.0, border);
    let btn = states(look, btn)
        .focusable(true)
        .focus_ring(2.0, 1.0, ring)
        .cursor(Cursor::Pointer)
        .child(
            icon(look.icon(spec.glyph), fonts::icon_size(look, 16.0))
                .color(ink)
                .a11y_hidden(),
        )
        .on_press(move |app: &mut App, tx: &mut Tx| on_press(app, tx));
    buttons::on_return(spec.key, btn)
}

/// Compact pill badge styled strictly with semantic `strata-kit::Look` tokens.
pub(super) fn badge_pill(look: &Look, label: String, tone: BadgeTone) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (fill, border, ink) = match tone {
        BadgeTone::Accent => (
            kit.alpha(c.bg_accent, 0.14),
            kit.alpha(c.bg_accent, 0.45),
            c.text_accent,
        ),
        BadgeTone::Success => (c.success.bg, c.success.border, c.success.fg),
        BadgeTone::Warning => (c.warning.bg, c.warning.border, c.warning.fg),
        BadgeTone::Danger => (c.danger.bg, c.danger.border, c.danger.fg),
        BadgeTone::Muted => (
            look.fill.muted,
            kit.alpha(c.std_border, c.std_border.a * 0.55),
            c.text_muted,
        ),
    };
    let ui = kit.ty.ui;
    el().px(8.0)
        .py(2.0)
        .radius(look.round(999.0))
        .fill(fill)
        .border(1.0, border)
        .child(
            text(label)
                .font(TextStyle {
                    size: ui.size * 0.78,
                    weight: 600.0,
                    ..kit.ty.small
                })
                .color(ink),
        )
}
