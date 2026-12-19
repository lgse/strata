// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{
    Align, Color, Cursor, Drag, El, GesturePhase, Key, KeyEvent, Phase, PointerPress, TextEdit, Tx,
    WheelEvent, col, el, icon, row, text,
};
use rune_kit::{Placement, popover, scrim};
use serde_json::{Value, json};
use strata_kit::icons::IconName;
use strata_kit::look::Look;
use strata_plugin_ir::{
    ActionBinding, ActionRef, ButtonVariant, ChoiceOption, NodeProps, PluginKeyEvent, SliderTick,
};

use crate::controls::number_field::{NumberFieldState, key_step};
use crate::controls::slider::{Range, SliderChange, SliderState, takes_wheel};
use crate::controls::switch::Switch;
use crate::controls::text_field::text_input;

use super::LuauViewLabels;
use super::state::{LuauViewState, number_range, slider_range};
use super::style::{apply_node_style, resolve_named_icon};

const POPUP_MIN_WIDTH: f32 = 160.0;

/// Typed interactive intent emitted by [`super::LuauView`].
#[derive(Clone, Debug, PartialEq)]
pub enum LuauViewIntent {
    /// Plugin action triggered by a control or event binding.
    Action { handler: String, payload: Value },
    /// Request to copy a string (e.g. from a copyable `InfoRow`) to the clipboard.
    CopyText(String),
    /// Key event dispatched from a focused node with an `on_key` binding.
    KeyPressed(PluginKeyEvent),
}

pub(crate) type GetState<S> = fn(&S) -> &LuauViewState;
pub(crate) type GetStateMut<S> = fn(&mut S) -> &mut LuauViewState;
pub(crate) type IntentFn<S> = Rc<dyn Fn(&mut S, LuauViewIntent, &mut Tx)>;
type SliderReportFn<S> = Rc<dyn Fn(&mut S, f64, SliderChange, &mut Tx)>;

pub(crate) struct ControlCtx<'a, S> {
    pub state: &'a LuauViewState,
    pub get_mut: GetStateMut<S>,
    pub intent: Option<IntentFn<S>>,
    pub look: &'a Look,
    pub labels: &'a LuauViewLabels,
}

impl<S> Clone for ControlCtx<'_, S> {
    fn clone(&self) -> Self {
        Self {
            state: self.state,
            get_mut: self.get_mut,
            intent: self.intent.clone(),
            look: self.look,
            labels: self.labels,
        }
    }
}

pub(crate) fn emit_action<S>(
    intent: &Option<IntentFn<S>>,
    s: &mut S,
    action: &ActionRef,
    extra: Option<Value>,
    tx: &mut Tx,
) {
    let Some(emit) = intent else { return };
    let payload = match extra {
        Some(ev) => merge_payload(action.payload.as_ref(), ev),
        None => action.payload.clone().unwrap_or(Value::Null),
    };
    emit(
        s,
        LuauViewIntent::Action {
            handler: action.handler.clone(),
            payload,
        },
        tx,
    );
}

pub(crate) fn attach_events<S: 'static>(
    mut element: El,
    node_key: &str,
    events: &ActionBinding,
    allow_tooltip: bool,
    ctx: &ControlCtx<'_, S>,
) -> El {
    if allow_tooltip && let Some(tip) = events.tooltip.as_deref().filter(|t| !t.is_empty()) {
        element = element.help(crate::tooltip::wrappable(tip).into_owned());
    }
    element = attach_pointer_events(element, events, ctx);
    element = attach_wheel_and_drag(element, node_key, events, ctx);
    attach_key_events(element, events, ctx)
}

fn attach_pointer_events<S: 'static>(
    mut element: El,
    events: &ActionBinding,
    ctx: &ControlCtx<'_, S>,
) -> El {
    if let Some(act) = events.on_press.clone() {
        let intent = ctx.intent.clone();
        element = element
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut S, tx: &mut Tx| emit_action(&intent, s, &act, None, tx));
    }
    if let Some(act) = events.on_secondary_press.clone() {
        let intent = ctx.intent.clone();
        element = element.on_secondary_press(move |s: &mut S, p: PointerPress, tx: &mut Tx| {
            emit_action(&intent, s, &act, Some(json!({ "x": p.x, "y": p.y })), tx);
        });
    }
    if let Some(act) = events.on_double_press.clone() {
        let intent = ctx.intent.clone();
        element = element.on_double_press(move |s: &mut S, tx: &mut Tx| {
            emit_action(&intent, s, &act, None, tx);
        });
    }
    if let Some(act) = events.on_hover_change.clone() {
        let intent = ctx.intent.clone();
        element = element.on_hover_change(move |s: &mut S, hovered: bool, tx: &mut Tx| {
            emit_action(&intent, s, &act, Some(json!({ "hovered": hovered })), tx);
        });
    }
    element
}

fn attach_wheel_and_drag<S: 'static>(
    mut element: El,
    node_key: &str,
    events: &ActionBinding,
    ctx: &ControlCtx<'_, S>,
) -> El {
    if let Some(act) = events.on_wheel.clone() {
        let intent = ctx.intent.clone();
        let get_mut = ctx.get_mut;
        let key_owned = node_key.to_owned();
        element = element.on_wheel(move |s: &mut S, w: WheelEvent, tx: &mut Tx| {
            let ended = w.phase == GesturePhase::Ended;
            let (sx, sy) = get_mut(s).push_wheel(&key_owned, w.dx, w.dy, w.precise, w.notch, ended);
            if sx == 0 && sy == 0 {
                return false;
            }
            emit_action(&intent, s, &act, Some(json!({ "dx": sx, "dy": sy })), tx);
            true
        });
    }
    if let Some(act) = events.on_drag.clone() {
        let intent = ctx.intent.clone();
        element = element.on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
            let phase = match d.phase {
                Phase::Down => "down",
                Phase::Move => "move",
                Phase::Up => "up",
            };
            let ev = json!({
                "phase": phase, "x": d.x, "y": d.y,
                "dx": d.dx, "dy": d.dy, "cancelled": d.cancelled(),
            });
            emit_action(&intent, s, &act, Some(ev), tx);
        });
    }
    element
}

fn attach_key_events<S: 'static>(
    element: El,
    events: &ActionBinding,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let Some(act) = events.on_key.clone() else {
        return element;
    };
    let intent = ctx.intent.clone();
    element
        .focusable(true)
        .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let pk = key_event_to_plugin(ev);
            let data = json!({
                "key": pk.key, "ctrl": pk.ctrl, "alt": pk.alt,
                "shift": pk.shift, "super": pk.super_key,
            });
            emit_action(&intent, s, &act, Some(data), tx);
            if let Some(emit) = &intent {
                emit(s, LuauViewIntent::KeyPressed(pk), tx);
            }
            !host_keeps(ev)
        })
}

/// A plugin that consumed these would trap keyboard focus in its panel and switch off the
/// application's shortcuts while one of its nodes is focused.
fn host_keeps(ev: &KeyEvent) -> bool {
    let chord = ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo;
    chord || matches!(ev.key, Key::Tab | Key::Escape | Key::Function(_))
}

pub(crate) struct ButtonSpec<'a> {
    pub props: &'a NodeProps,
    pub label: Option<&'a str>,
    pub icon: Option<&'a str>,
    pub variant: ButtonVariant,
    pub disabled: bool,
    pub active: bool,
}

pub(crate) fn render_button<S: 'static>(
    spec: &ButtonSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let kit = &look.kit;
    let (fill, hover, border, ink) = button_palette(spec.variant, spec.active, look);
    let icon_only = spec.icon.is_some() && spec.label.is_none();
    let radius = match spec.variant {
        ButtonVariant::Pill => look.round(999.0),
        _ => look.round(6.0),
    };
    let mut btn = row()
        .key(node_key.to_owned())
        .role("button")
        .items_center()
        .justify_center()
        .gap(look.space.xs)
        .px(if icon_only {
            look.space.sm
        } else {
            look.space.md
        })
        .py(look.space.xs)
        .min_h(look.frame.control + look.space.xs)
        .radius(radius)
        .fill(fill)
        .border(1.0, border)
        .focus_ring(2.0, 1.0, kit.c.border_focus);
    if let Some(name) = spec.icon
        && let Some(glyph) = resolve_named_icon(name, look)
    {
        btn = btn.child(icon(glyph, look.icon_size.md).color(ink).a11y_hidden());
    }
    if let Some(lbl) = spec.label {
        btn = btn.label(lbl.to_owned()).child(
            text(lbl.to_owned())
                .font(kit.ty.ui_compact)
                .color(ink)
                .a11y_hidden(),
        );
    } else if let Some(tip) = spec.props.events.tooltip.as_deref() {
        btn = btn.label(tip.to_owned());
    }
    if spec.active {
        btn = btn.checked(true);
    }
    btn = apply_node_style(btn, &spec.props.style, look);
    if spec.disabled {
        return btn.disabled(true).layer_opacity(0.45);
    }
    let btn = btn
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover(hover)
        .press(kit.c.pressed)
        .press_on_return();
    attach_events(btn, node_key, &spec.props.events, icon_only, ctx)
}

fn button_palette(
    variant: ButtonVariant,
    active: bool,
    look: &Look,
) -> (Color, Color, Color, Color) {
    let kit = &look.kit;
    let c = &kit.c;
    if active
        && matches!(
            variant,
            ButtonVariant::Default | ButtonVariant::Ghost | ButtonVariant::Pill
        )
    {
        return (
            kit.alpha(c.bg_accent, 0.18),
            kit.alpha(c.bg_accent, 0.28),
            kit.alpha(c.bg_accent, 0.5),
            c.text_accent,
        );
    }
    match variant {
        ButtonVariant::Default | ButtonVariant::Pill => {
            (look.fill.muted, c.hover, c.border_base, c.text_base)
        }
        ButtonVariant::Primary => (
            c.bg_accent,
            kit.alpha(c.bg_accent, 0.85),
            c.bg_accent,
            look.ink_on(c.bg_accent),
        ),
        ButtonVariant::Ghost => (Color::TRANSPARENT, c.hover, Color::TRANSPARENT, c.text_base),
        ButtonVariant::Danger => (c.danger.bg, c.hover, c.danger.border, c.danger.fg),
    }
}

pub(crate) fn render_toggle<S: 'static>(
    props: &NodeProps,
    checked: bool,
    label: Option<&str>,
    disabled: bool,
    on_change: Option<&ActionRef>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let mut sw = Switch::<S>::new(checked).disabled(disabled);
    if let Some(l) = label {
        sw = sw.label(l);
    }
    if let Some(act) = on_change.cloned() {
        let intent = ctx.intent.clone();
        let next = !checked;
        sw = sw.on_toggle_tx(move |s: &mut S, tx: &mut Tx| {
            emit_action(&intent, s, &act, Some(json!({ "checked": next })), tx);
        });
    }
    let switch_el = sw.build(look).key(format!("{node_key}-switch"));
    let Some(lbl) = label else {
        return apply_node_style(switch_el.key(node_key.to_owned()), &props.style, look);
    };
    let ink = if disabled {
        look.kit.c.text_muted
    } else {
        look.kit.c.text_base
    };
    let wrap = row()
        .key(node_key.to_owned())
        .items_center()
        .gap(look.space.md)
        .child(switch_el)
        .child(
            text(lbl.to_owned())
                .font(look.kit.ty.ui)
                .color(ink)
                .a11y_hidden(),
        );
    apply_node_style(wrap, &props.style, look)
}

pub(crate) struct SliderSpec<'a> {
    pub props: &'a NodeProps,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: Option<f64>,
    pub unit: Option<&'a str>,
    pub ticks: &'a [SliderTick],
    pub disabled: bool,
    pub on_change: Option<&'a ActionRef>,
}

pub(crate) fn render_slider<S: 'static>(
    spec: &SliderSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let range = slider_range(spec.min, spec.max, spec.step);
    let fallback = SliderState::new(spec.value, range);
    let st = ctx.state.sliders.get(node_key).unwrap_or(&fallback);
    let val = if st.dragging() {
        st.value()
    } else {
        range.clamp(spec.value)
    };
    let value_str = match spec.unit {
        Some(u) if !u.is_empty() => format!("{}{u}", range.format(val)),
        _ => range.format(val),
    };
    let knob = look.icon_size.md.min(look.frame.control);
    let mut track = build_slider_track(spec, node_key, st, range, val, &value_str, look);
    track = if spec.disabled {
        track.disabled(true).layer_opacity(0.45)
    } else {
        wire_slider(track, spec, node_key, knob, ctx)
    };

    let mut container = row()
        .items_center()
        .gap(look.space.sm)
        .w_full()
        .child(col().grow(1.0).min_w(0.0).child(track));
    if spec.unit.is_some() {
        container = container.child(
            text(value_str)
                .font(look.kit.ty.small)
                .color(look.kit.c.text_muted)
                .a11y_hidden(),
        );
    }
    apply_node_style(container, &spec.props.style, look)
}

fn build_slider_track(
    spec: &SliderSpec<'_>,
    node_key: &str,
    st: &SliderState,
    range: Range,
    val: f64,
    value_str: &str,
    look: &Look,
) -> El {
    let c = &look.kit.c;
    let height = look.frame.control;
    let knob = look.icon_size.md.min(height);
    let track_h = (knob * 0.375).round().max(4.0);
    let mid = height * 0.5;
    let w = if st.width() > 0.0 { st.width() } else { 180.0 };
    let x = knob * 0.5 + range.fraction(val) as f32 * (w - knob).max(0.0);
    let track_r = look.round(999.0).min(track_h * 0.5);
    let knob_r = look.round(999.0).min(knob * 0.5);

    let mut track = el()
        .key(node_key.to_owned())
        .role("slider")
        .w_full()
        .min_w(120.0)
        .h(height)
        .range_value(val, range.min(), range.max())
        .range_step(range.step())
        .a11y_value(value_str.to_owned())
        .child(
            el().key(format!("{node_key}-track"))
                .pin(Some(0.0), Some(mid - track_h * 0.5), None, None)
                .size(w, track_h)
                .radius(track_r)
                .fill(look.fill.muted)
                .border(1.0, c.border_base)
                .a11y_hidden(),
        )
        .child(
            el().key(format!("{node_key}-fill"))
                .pin(Some(0.0), Some(mid - track_h * 0.5), None, None)
                .size(x, track_h)
                .radius(track_r)
                .fill(c.bg_accent)
                .a11y_hidden(),
        );

    for (i, tick) in spec
        .ticks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.value.is_finite())
    {
        let tx_pos = knob * 0.5 + range.fraction(tick.value) as f32 * (w - knob).max(0.0);
        track = track.child(
            el().key(format!("{node_key}-tick-{i}"))
                .pin(Some(tx_pos - 0.5), Some(height - 4.0), None, None)
                .size(1.0, 4.0)
                .fill(c.text_muted)
                .a11y_hidden(),
        );
    }

    track.child(
        el().key(format!("{node_key}-knob"))
            .pin(Some(x - knob * 0.5), Some(mid - knob * 0.5), None, None)
            .size(knob, knob)
            .radius(knob_r)
            .fill(look.transparency.opaque(c.surface_raised))
            .border(1.5, c.border_active)
            .focus_ring(2.0, 2.0, c.border_focus)
            .a11y_hidden(),
    )
}

fn wire_slider<S: 'static>(
    track: El,
    spec: &SliderSpec<'_>,
    node_key: &str,
    knob: f32,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let report = make_slider_report(ctx.intent.clone(), spec.on_change.cloned());
    let track = wire_slider_drag_and_layout(track, spec, node_key, knob, ctx, &report);
    wire_slider_steps_and_wheel(track, spec, node_key, ctx, &report)
}

fn make_slider_report<S: 'static>(
    intent: Option<IntentFn<S>>,
    action: Option<ActionRef>,
) -> SliderReportFn<S> {
    Rc::new(move |s, v, change, tx| {
        let Some(act) = &action else { return };
        let phase = match change {
            SliderChange::Live => "live",
            SliderChange::Commit => "commit",
            SliderChange::Cancel => "cancel",
        };
        emit_action(
            &intent,
            s,
            act,
            Some(json!({ "value": v, "phase": phase })),
            tx,
        );
    })
}

fn wire_slider_drag_and_layout<S: 'static>(
    track: El,
    spec: &SliderSpec<'_>,
    node_key: &str,
    knob: f32,
    ctx: &ControlCtx<'_, S>,
    report: &SliderReportFn<S>,
) -> El {
    let get_mut = ctx.get_mut;
    let (init, min, max, step) = (spec.value, spec.min, spec.max, spec.step);
    let snap_within = ctx.look.space.lg;
    let snaps: Rc<[f64]> = spec
        .ticks
        .iter()
        .filter(|t| t.value.is_finite())
        .map(|t| t.value)
        .collect();
    let layout_key = node_key.to_owned();
    let drag_key = node_key.to_owned();
    let drag_report = report.clone();

    track
        .cursor(Cursor::Pointer)
        .focusable(true)
        .on_layout_tx(move |s: &mut S, r: [f32; 4], tx: &mut Tx| {
            let st = get_mut(s).slider_mut(&layout_key, init, min, max, step);
            if !st.set_width(r[2]) {
                tx.live_only();
            }
        })
        .on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
            let st = get_mut(s).slider_mut(&drag_key, init, min, max, step);
            let change = match d.phase {
                Phase::Down => st.press(d.x, knob, &snaps, snap_within, false),
                Phase::Move => st.drag(d.x, knob, &snaps, snap_within, false),
                Phase::Up => st.release(d.cancelled()),
            };
            if let Some(ch) = change {
                let v = st.value();
                drag_report(s, v, ch, tx);
            }
        })
}

fn wire_slider_steps_and_wheel<S: 'static>(
    track: El,
    spec: &SliderSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
    report: &SliderReportFn<S>,
) -> El {
    let get_mut = ctx.get_mut;
    let (init, min, max, step) = (spec.value, spec.min, spec.max, spec.step);
    let wheel_step = slider_range(min, max, step).step();
    let step_key = node_key.to_owned();
    let lim_key = node_key.to_owned();
    let wheel_key = node_key.to_owned();
    let step_report = report.clone();
    let lim_report = report.clone();
    let wheel_report = report.clone();

    track
        .on_step(move |s: &mut S, steps: i32, tx: &mut Tx| {
            let st = get_mut(s).slider_mut(&step_key, init, min, max, step);
            if st.step(steps) {
                let v = st.value();
                step_report(s, v, SliderChange::Commit, tx);
            }
        })
        .on_step_limit(move |s: &mut S, to_max: bool, tx: &mut Tx| {
            let st = get_mut(s).slider_mut(&lim_key, init, min, max, step);
            if st.jump_to_end(to_max) {
                let v = st.value();
                lim_report(s, v, SliderChange::Commit, tx);
            }
        })
        .on_wheel(move |s: &mut S, w: WheelEvent, tx: &mut Tx| {
            if !takes_wheel(&w) {
                return false;
            }
            let st = get_mut(s).slider_mut(&wheel_key, init, min, max, step);
            if st.wheel(w.dy, w.precise, wheel_step) {
                let v = st.value();
                wheel_report(s, v, SliderChange::Commit, tx);
            }
            true
        })
}

pub(crate) struct DropdownSpec<'a> {
    pub props: &'a NodeProps,
    pub value: &'a str,
    pub options: &'a [ChoiceOption],
    pub placeholder: Option<&'a str>,
    pub disabled: bool,
    pub on_change: Option<&'a ActionRef>,
}

pub(crate) fn render_dropdown<S: 'static>(
    spec: &DropdownSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
    overlays: &mut Vec<El>,
) -> El {
    let is_open = !spec.disabled && ctx.state.open_dropdown.as_deref() == Some(node_key);
    let trigger_key = format!("{node_key}-trigger");
    let trigger = build_dropdown_trigger(spec, node_key, &trigger_key, is_open, ctx);
    if is_open {
        push_dropdown_popover(spec, node_key, &trigger_key, ctx, overlays);
    }
    let wrapper = col().key(node_key.to_owned()).child(trigger);
    apply_node_style(wrapper, &spec.props.style, ctx.look)
}

fn build_dropdown_trigger<S: 'static>(
    spec: &DropdownSpec<'_>,
    node_key: &str,
    trigger_key: &str,
    is_open: bool,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let kit = &look.kit;
    let c = &kit.c;
    let current_label = spec
        .options
        .iter()
        .find(|o| o.value == spec.value)
        .map(|o| o.label.as_str())
        .or(spec.placeholder)
        .unwrap_or(ctx.labels.dropdown_placeholder.as_str());
    let chevron = look.icon(if is_open {
        IconName::ChevronUp
    } else {
        IconName::ChevronDown
    });
    let mut trigger = row()
        .key(trigger_key.to_owned())
        .role("combobox")
        .label(current_label.to_owned())
        .expanded(is_open)
        .items_center()
        .justify_between()
        .gap(look.space.sm)
        .px(look.space.md)
        .py(look.space.xs)
        .min_h(look.frame.control + look.space.xs)
        .radius(look.round(6.0))
        .fill(look.fill.muted)
        .border(
            1.0,
            if is_open {
                c.border_focus
            } else {
                c.border_base
            },
        )
        .focus_ring(2.0, 1.0, c.border_focus)
        .child(
            text(current_label.to_owned())
                .font(kit.ty.ui_compact)
                .color(c.text_base)
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden(),
        )
        .child(
            icon(chevron, look.icon_size.sm)
                .color(c.icon_muted)
                .a11y_hidden(),
        );
    if spec.disabled {
        return trigger.disabled(true).layer_opacity(0.45);
    }
    let get_mut = ctx.get_mut;
    let key_owned = node_key.to_owned();
    let chosen_idx = spec
        .options
        .iter()
        .position(|o| o.value == spec.value)
        .unwrap_or(0);
    let first_opt = format!("{node_key}-opt-{chosen_idx}");
    trigger = trigger
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover(c.hover)
        .press(c.pressed)
        .press_on_return()
        .on_press(move |s: &mut S, tx: &mut Tx| {
            let st = get_mut(s);
            if st.open_dropdown.as_deref() == Some(key_owned.as_str()) {
                st.open_dropdown = None;
            } else {
                st.open_dropdown = Some(key_owned.clone());
                let ring = tx.focus_visible() || tx.by_keys();
                tx.focus_when_shown(first_opt.clone(), ring);
            }
        });
    trigger
}

fn push_dropdown_popover<S: 'static>(
    spec: &DropdownSpec<'_>,
    node_key: &str,
    trigger_key: &str,
    ctx: &ControlCtx<'_, S>,
    overlays: &mut Vec<El>,
) {
    let look = ctx.look;
    let kit = &look.kit;
    let c = &kit.c;
    let get_mut = ctx.get_mut;
    let rows = spec
        .options
        .iter()
        .enumerate()
        .map(|(i, opt)| build_dropdown_option(spec, node_key, i, opt, ctx));
    let mut menu = col()
        .key(format!("{node_key}-menu"))
        .role("listbox")
        .focus_group()
        .focus_return(trigger_key)
        .min_w(POPUP_MIN_WIDTH)
        .padding(look.space.xs)
        .gap(look.space.xxs)
        .radius(look.round(8.0))
        .fill(look.transparency.opaque(c.surface_raised))
        .border(1.0, c.border_strong)
        .children(rows)
        .modal(true, move |s: &mut S| get_mut(s).open_dropdown = None)
        .modal_wheel_outside(true);
    if look.glow.on {
        menu = menu.shadow(0.0, look.glow.radius, look.glow.color.alpha(0.24));
    }
    overlays.push(scrim(format!("{node_key}-scrim"), move |s: &mut S| {
        get_mut(s).open_dropdown = None;
    }));
    overlays.push(popover::anchored(
        kit,
        menu,
        trigger_key,
        Placement::BottomStart,
        look.space.xs,
    ));
}

fn build_dropdown_option<S: 'static>(
    spec: &DropdownSpec<'_>,
    node_key: &str,
    idx: usize,
    opt: &ChoiceOption,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let c = &look.kit.c;
    let selected = opt.value == spec.value;
    let mut item = row()
        .key(format!("{node_key}-opt-{idx}"))
        .role("option")
        .label(opt.label.clone())
        .checked(selected)
        .focus_selected(selected)
        .w_full()
        .items_center()
        .justify_between()
        .gap(look.space.sm)
        .px(look.space.sm)
        .py(look.space.xs)
        .radius(look.round(5.0))
        .fill(if selected {
            look.fill.highlight
        } else {
            Color::TRANSPARENT
        })
        .child(
            text(opt.label.clone())
                .font(look.kit.ty.ui_compact)
                .color(if selected { c.text_accent } else { c.text_base })
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden(),
        );
    if selected {
        item = item.child(
            icon(look.icon(IconName::Check), look.icon_size.sm)
                .color(c.icon_accent)
                .a11y_hidden(),
        );
    }
    if opt.disabled {
        return item.disabled(true).layer_opacity(0.45);
    }
    let get_mut = ctx.get_mut;
    let intent = ctx.intent.clone();
    let act = spec.on_change.cloned();
    let val = opt.value.clone();
    item.focusable(true)
        .cursor(Cursor::Pointer)
        .hover(c.hover)
        .press(c.pressed)
        .press_on_return()
        .on_press(move |s: &mut S, tx: &mut Tx| {
            get_mut(s).open_dropdown = None;
            if let Some(a) = &act {
                emit_action(&intent, s, a, Some(json!({ "value": val })), tx);
            }
        })
}

pub(crate) fn render_segmented<S: 'static>(
    props: &NodeProps,
    value: &str,
    options: &[ChoiceOption],
    disabled: bool,
    on_change: Option<&ActionRef>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let items = options.iter().enumerate().map(|(idx, opt)| {
        build_segment_button(
            node_key,
            idx,
            opt,
            opt.value == value,
            disabled,
            on_change,
            ctx,
        )
    });
    let group = row()
        .key(node_key.to_owned())
        .role("radiogroup")
        .items_center()
        .padding(look.space.xxs)
        .gap(look.space.xxs)
        .radius(look.round(8.0))
        .fill(look.fill.muted)
        .border(1.0, look.kit.c.border_base)
        .children(items);
    apply_node_style(group, &props.style, look)
}

fn build_segment_button<S: 'static>(
    node_key: &str,
    idx: usize,
    opt: &ChoiceOption,
    selected: bool,
    group_disabled: bool,
    on_change: Option<&ActionRef>,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let c = &look.kit.c;
    let mut seg = row()
        .key(format!("{node_key}-seg-{idx}"))
        .role("radio")
        .label(opt.label.clone())
        .checked(selected)
        .items_center()
        .justify_center()
        .gap(look.space.xs)
        .px(look.space.md)
        .py(look.space.xs)
        .radius(look.round(6.0))
        .fill(if selected {
            look.transparency.opaque(c.surface_raised)
        } else {
            Color::TRANSPARENT
        })
        .border(
            1.0,
            if selected {
                c.border_strong
            } else {
                Color::TRANSPARENT
            },
        )
        .focus_ring(2.0, 0.0, c.border_focus);
    if let Some(icon_name) = opt.icon.as_deref()
        && let Some(glyph) = resolve_named_icon(icon_name, look)
    {
        seg = seg.child(
            icon(glyph, look.icon_size.sm)
                .color(if selected {
                    c.icon_accent
                } else {
                    c.icon_muted
                })
                .a11y_hidden(),
        );
    }
    seg = seg.child(
        text(opt.label.clone())
            .font(look.kit.ty.ui_compact)
            .color(if selected { c.text_base } else { c.text_muted })
            .a11y_hidden(),
    );
    if group_disabled || opt.disabled {
        return seg.disabled(true).layer_opacity(0.45);
    }
    let intent = ctx.intent.clone();
    let act = on_change.cloned();
    let val = opt.value.clone();
    seg.focusable(true)
        .cursor(Cursor::Pointer)
        .hover(c.hover)
        .press(c.pressed)
        .press_on_return()
        .on_press(move |s: &mut S, tx: &mut Tx| {
            if let Some(a) = &act {
                emit_action(&intent, s, a, Some(json!({ "value": val })), tx);
            }
        })
}

pub(crate) struct TextFieldSpec<'a> {
    pub props: &'a NodeProps,
    pub value: &'a str,
    pub placeholder: Option<&'a str>,
    pub multiline: bool,
    pub secret: bool,
    pub disabled: bool,
    pub on_change: Option<&'a ActionRef>,
    pub on_submit: Option<&'a ActionRef>,
}

pub(crate) fn render_text_field<S: 'static>(
    spec: &TextFieldSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let kit = &look.kit;
    let c = &kit.c;
    let fallback = TextEdit::new(spec.value);
    let edit = ctx.state.text_edits.get(node_key).unwrap_or(&fallback);
    let focused = edit.focused && !spec.disabled;

    let mut input = text_input(edit, kit.ty.ui_compact)
        .key(format!("{node_key}-input"))
        .label(spec.placeholder.unwrap_or(node_key).to_owned())
        .w_full()
        .color(c.text_base)
        .caret(c.text_base, kit.selection())
        .spellcheck(false);
    if !spec.multiline {
        input = input.single_line();
    }
    if spec.secret {
        input = input.secure();
    }
    if let Some(ph) = spec.placeholder {
        input = input.placeholder(ph.to_owned(), c.text_faint);
    }
    input = if spec.disabled {
        input.disabled(true)
    } else {
        wire_text_field(input, spec, node_key, ctx)
    };

    let mut frame = row()
        .key(node_key.to_owned())
        .role("textbox")
        .w_full()
        .min_h(if spec.multiline {
            72.0
        } else {
            look.frame.control + look.space.md
        })
        .px(look.space.md)
        .py(look.space.xs)
        .items_center()
        .radius(look.round(6.0))
        .fill(if spec.disabled {
            c.surface_disabled
        } else {
            look.fill.muted
        })
        .border(
            1.0,
            if focused {
                c.border_focus
            } else {
                c.border_base
            },
        )
        .child(input);
    if spec.disabled {
        frame = frame.layer_opacity(0.45);
    }
    apply_node_style(frame, &spec.props.style, look)
}

fn wire_text_field<S: 'static>(
    mut input: El,
    spec: &TextFieldSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let get_mut = ctx.get_mut;
    let key = node_key.to_owned();
    let initial = spec.value.to_owned();
    let edit_key = key.clone();
    let edit_init = initial.clone();
    input = input.on_edit(move |s: &mut S| get_mut(s).text_edit_mut(&edit_key, &edit_init));

    let focus_key = format!("{node_key}-input");
    input = input.on_focus_change(move |s: &mut S, focused: bool, _: &mut Tx| {
        let st = get_mut(s);
        if focused {
            st.focused_input = Some(focus_key.clone());
        } else if st.focused_input.as_deref() == Some(focus_key.as_str()) {
            st.focused_input = None;
        }
    });

    if let Some(act) = spec.on_change.cloned() {
        let intent = ctx.intent.clone();
        let ch_key = key.clone();
        let ch_init = initial.clone();
        input = input.on_input_change(move |s: &mut S, tx: &mut Tx| {
            let val = get_mut(s).text_edit_mut(&ch_key, &ch_init).text.clone();
            emit_action(&intent, s, &act, Some(json!({ "value": val })), tx);
        });
    }
    if !spec.multiline
        && let Some(act) = spec.on_submit.cloned()
    {
        let intent = ctx.intent.clone();
        input = input.on_input_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key != Key::Enter || ev.mods.shift || ev.mods.ctrl || ev.mods.alt || ev.mods.cmd {
                return false;
            }
            let val = get_mut(s).text_edit_mut(&key, &initial).text.clone();
            emit_action(&intent, s, &act, Some(json!({ "value": val })), tx);
            true
        });
    }
    input
}

pub(crate) struct NumberFieldSpec<'a> {
    pub props: &'a NodeProps,
    pub value: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub unit: Option<&'a str>,
    pub disabled: bool,
    pub on_change: Option<&'a ActionRef>,
}

pub(crate) fn render_number_field<S: 'static>(
    spec: &NumberFieldSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let range = number_range(spec.min, spec.max, spec.step);
    let mut fallback = NumberFieldState::new(spec.value, range);
    if let Some(u) = spec.unit {
        fallback = fallback.suffix(u);
    }
    let st = ctx.state.number_fields.get(node_key).unwrap_or(&fallback);
    let frame = build_number_frame(spec, node_key, st, ctx);

    let mut spin = el()
        .key(node_key.to_owned())
        .role("spinbutton")
        .range_value(st.value(), range.min(), range.max())
        .range_step(range.step())
        .a11y_value(st.value_text())
        .child(frame);
    spin = if spec.disabled {
        spin.disabled(true).layer_opacity(0.45)
    } else {
        wire_number_spin(spin, spec, node_key, ctx)
    };
    apply_node_style(spin, &spec.props.style, ctx.look)
}

fn build_number_frame<S: 'static>(
    spec: &NumberFieldSpec<'_>,
    node_key: &str,
    st: &NumberFieldState,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let kit = &look.kit;
    let c = &kit.c;
    let height = (look.frame.control + look.space.md).max(32.0);
    let focused = st.edit().focused && !spec.disabled;
    let invalid = st.invalid() && !spec.disabled;

    let mut field = text_input(st.edit(), kit.ty.ui_compact)
        .single_line()
        .key(format!("{node_key}-input"))
        .w(56.0)
        .align(Align::Center)
        .color(if invalid { c.danger.fg } else { c.text_base })
        .caret(c.text_base, kit.selection())
        .spellcheck(false)
        .invalid(invalid);
    field = if spec.disabled {
        field.disabled(true)
    } else {
        wire_number_input(field, spec, node_key, ctx)
    };

    let mut value_box = row()
        .px(look.space.sm)
        .gap(look.space.xxs)
        .center()
        .child(field);
    if let Some(unit) = spec.unit.filter(|u| !u.is_empty()) {
        value_box = value_box.child(
            text(unit.to_owned())
                .font(kit.ty.ui_compact)
                .color(c.text_muted)
                .a11y_hidden(),
        );
    }

    row()
        .role("textbox")
        .h(height)
        .items_center()
        .radius(look.round(8.0))
        .fill(if spec.disabled {
            c.surface_disabled
        } else {
            look.fill.muted
        })
        .border(
            1.0,
            if invalid {
                c.danger.fg
            } else if focused {
                c.border_focus
            } else {
                c.border_strong
            },
        )
        .child(number_stepper(spec, node_key, false, height, ctx))
        .child(value_box)
        .child(number_stepper(spec, node_key, true, height, ctx))
}

fn wire_number_input<S: 'static>(
    input: El,
    spec: &NumberFieldSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let get_mut = ctx.get_mut;
    let key = node_key.to_owned();
    let (val, min, max, step) = (spec.value, spec.min, spec.max, spec.step);
    let unit = spec.unit.map(str::to_owned);
    let intent = ctx.intent.clone();
    let act = spec.on_change.cloned();

    let (k1, u1) = (key.clone(), unit.clone());
    let (k2, u2) = (key.clone(), unit.clone());
    let (k3, u3) = (key.clone(), unit.clone());
    let (blur_intent, blur_act) = (intent.clone(), act.clone());
    let focus_key = format!("{node_key}-input");

    input
        .on_edit(move |s: &mut S| {
            get_mut(s)
                .number_field_mut(&k1, val, min, max, step, u1.as_deref())
                .edit_mut()
        })
        .on_focus_change(move |s: &mut S, focused: bool, tx: &mut Tx| {
            let st = get_mut(s);
            if focused {
                st.focused_input = Some(focus_key.clone());
                return;
            }
            if st.focused_input.as_deref() == Some(focus_key.as_str()) {
                st.focused_input = None;
            }
            let moved = st
                .number_field_mut(&k3, val, min, max, step, u3.as_deref())
                .commit_text();
            if let (Some(v), Some(a)) = (moved, &blur_act) {
                emit_action(&blur_intent, s, a, Some(json!({ "value": v })), tx);
            }
        })
        .on_input_change(move |s: &mut S, _: &mut Tx| {
            get_mut(s)
                .number_field_mut(&k2, val, min, max, step, u2.as_deref())
                .edited();
        })
        .on_input_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let nf = get_mut(s).number_field_mut(&key, val, min, max, step, unit.as_deref());
            let Some(moved) = key_step(nf, ev) else {
                return false;
            };
            if let (Some(v), Some(a)) = (moved, &act) {
                emit_action(&intent, s, a, Some(json!({ "value": v })), tx);
            }
            true
        })
}

fn wire_number_spin<S: 'static>(
    spin: El,
    spec: &NumberFieldSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let get_mut = ctx.get_mut;
    let key = node_key.to_owned();
    let (val, min, max, step) = (spec.value, spec.min, spec.max, spec.step);
    let unit = spec.unit.map(str::to_owned);
    let intent = ctx.intent.clone();
    let act = spec.on_change.cloned();

    let (k1, u1, i1, a1) = (key.clone(), unit.clone(), intent.clone(), act.clone());
    spin.on_step(move |s: &mut S, steps: i32, tx: &mut Tx| {
        let moved = get_mut(s)
            .number_field_mut(&k1, val, min, max, step, u1.as_deref())
            .step(steps);
        if let (Some(v), Some(a)) = (moved, &a1) {
            emit_action(&i1, s, a, Some(json!({ "value": v })), tx);
        }
    })
    .focusable(false)
    .on_wheel(move |s: &mut S, w: WheelEvent, tx: &mut Tx| {
        if !takes_wheel(&w) {
            return false;
        }
        let moved = get_mut(s)
            .number_field_mut(&key, val, min, max, step, unit.as_deref())
            .wheel(w.dy, w.precise);
        if let (Some(v), Some(a)) = (moved, &act) {
            emit_action(&intent, s, a, Some(json!({ "value": v })), tx);
        }
        true
    })
}

fn number_stepper<S: 'static>(
    spec: &NumberFieldSpec<'_>,
    node_key: &str,
    up: bool,
    height: f32,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let c = &look.kit.c;
    let glyph = look.icon(if up { IconName::Plus } else { IconName::Minus });
    let sides = if up {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        [0.0, 1.0, 0.0, 0.0]
    };
    let btn = el()
        .key(format!("{node_key}-{}", if up { "inc" } else { "dec" }))
        .role("button")
        .w(height.max(30.0))
        .h(height - 2.0)
        .border_sides(sides, c.border_strong)
        .center()
        .child(icon(glyph, look.icon_size.sm).color(if spec.disabled {
            c.icon_faint
        } else {
            c.icon_accent
        }))
        .a11y_hidden();
    if spec.disabled {
        return btn;
    }
    let get_mut = ctx.get_mut;
    let key = node_key.to_owned();
    let (val, min, max, step) = (spec.value, spec.min, spec.max, spec.step);
    let unit = spec.unit.map(str::to_owned);
    let intent = ctx.intent.clone();
    let act = spec.on_change.cloned();
    btn.cursor(Cursor::Pointer)
        .hit()
        .hover(c.hover)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            let moved = get_mut(s)
                .number_field_mut(&key, val, min, max, step, unit.as_deref())
                .step(if up { 1 } else { -1 });
            if let (Some(v), Some(a)) = (moved, &act) {
                emit_action(&intent, s, a, Some(json!({ "value": v })), tx);
            }
        })
        .focusable(false)
}

pub(crate) struct MenuRowSpec<'a> {
    pub props: &'a NodeProps,
    pub label: &'a str,
    pub description: Option<&'a str>,
    pub icon: Option<&'a str>,
    pub shortcut: Option<&'a str>,
    pub active: bool,
    pub disabled: bool,
}

pub(crate) fn render_menu_row<S: 'static>(
    spec: &MenuRowSpec<'_>,
    node_key: &str,
    ctx: &ControlCtx<'_, S>,
) -> El {
    let look = ctx.look;
    let c = &look.kit.c;
    let mut item = row()
        .key(node_key.to_owned())
        .role("menuitem")
        .label(spec.label.to_owned())
        .w_full()
        .items_center()
        .gap(look.space.md)
        .px(look.space.md)
        .py(look.space.sm)
        .radius(look.round(6.0))
        .fill(if spec.active {
            look.fill.highlight
        } else {
            Color::TRANSPARENT
        })
        .focus_ring(2.0, 0.0, c.border_focus);
    if let Some(icon_name) = spec.icon
        && let Some(glyph) = resolve_named_icon(icon_name, look)
    {
        item = item.child(
            icon(glyph, look.icon_size.md)
                .color(if spec.active {
                    c.icon_accent
                } else {
                    c.icon_muted
                })
                .a11y_hidden(),
        );
    }
    item = item.child(build_menu_row_title(spec, look));
    if let Some(sc) = spec.shortcut {
        item = item.child(
            text(sc.to_owned())
                .font(look.kit.ty.small)
                .color(c.text_faint)
                .a11y_hidden(),
        );
    }
    item = apply_node_style(item, &spec.props.style, look);
    if spec.disabled {
        return item.disabled(true).layer_opacity(0.45);
    }
    let item = item
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover(c.hover)
        .press(c.pressed)
        .press_on_return();
    attach_events(item, node_key, &spec.props.events, false, ctx)
}

fn build_menu_row_title(spec: &MenuRowSpec<'_>, look: &Look) -> El {
    let c = &look.kit.c;
    let mut title_col = col().grow(1.0).min_w(0.0).gap(look.space.xxs).child(
        text(spec.label.to_owned())
            .font(look.kit.ty.ui)
            .color(if spec.active {
                c.text_accent
            } else {
                c.text_base
            })
            .truncate()
            .a11y_hidden(),
    );
    if let Some(desc) = spec.description {
        title_col = title_col.child(
            text(desc.to_owned())
                .font(look.kit.ty.small)
                .color(c.text_muted)
                .truncate()
                .a11y_hidden(),
        );
    }
    title_col
}

/// Converts a Rune [`KeyEvent`] into a pure-data [`PluginKeyEvent`].
#[must_use]
pub fn key_event_to_plugin(ev: &KeyEvent) -> PluginKeyEvent {
    let key = match &ev.key {
        Key::Escape => "Escape".to_owned(),
        Key::Enter => "Enter".to_owned(),
        Key::Tab => "Tab".to_owned(),
        Key::Backspace => "Backspace".to_owned(),
        Key::Delete => "Delete".to_owned(),
        Key::Up => "Up".to_owned(),
        Key::Down => "Down".to_owned(),
        Key::Left => "Left".to_owned(),
        Key::Right => "Right".to_owned(),
        Key::Home => "Home".to_owned(),
        Key::End => "End".to_owned(),
        Key::PageUp => "PageUp".to_owned(),
        Key::PageDown => "PageDown".to_owned(),
        Key::Text(s) if s == " " => "Space".to_owned(),
        Key::Text(s) => s.clone(),
        Key::Function(n) => format!("F{n}"),
        other => format!("{other:?}"),
    };
    PluginKeyEvent {
        key,
        ctrl: ev.mods.ctrl,
        alt: ev.mods.alt,
        shift: ev.mods.shift,
        super_key: ev.mods.logo,
    }
}

fn merge_payload(static_payload: Option<&Value>, event_data: Value) -> Value {
    match (static_payload, event_data) {
        (None | Some(Value::Null), ev) => ev,
        (Some(Value::Object(base)), Value::Object(extra)) => {
            let mut merged = base.clone();
            for (k, v) in extra {
                merged.insert(k, v);
            }
            Value::Object(merged)
        }
        (Some(base), Value::Object(mut extra)) => {
            extra.insert("context".to_owned(), base.clone());
            Value::Object(extra)
        }
        (Some(base), _) => base.clone(),
    }
}
