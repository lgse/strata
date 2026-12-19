// SPDX-License-Identifier: MIT

use rune::{El, Key, KeyEvent, LiveRegion, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::TextInput;
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::{
    Caps, DrawerLabels, DrawerState, FIND_MAX_CHARS, FindStatus, Shared,
    header::{Action, action_button},
};
use crate::controls::text_field::without_text_drag;

/// The query field's key.
const FIELD_KEY: &str = "preview-find-field";

/// Minimum query text width (in ems of the field font) kept on a single row before stacking.
const MIN_FIELD_EMS: f32 = 8.0;

/// Lower bound on single-row field width at small text sizes.
const MIN_FIELD_FLOOR: f32 = 112.0;

pub(super) struct BarLayout<'a> {
    pub caps: &'a Caps,
    pub width: f32,
}

struct StatusMeasure<'a> {
    text: Option<&'a str>,
    partial: Option<&'a str>,
}

struct StepSpec<'a> {
    icon: IconName,
    label: &'a str,
    key: &'static str,
    forward: bool,
    disabled: bool,
}

pub(super) fn bar<S: 'static>(
    shared: &Shared<S>,
    st: &DrawerState,
    layout: BarLayout<'_>,
    look: &Look,
) -> El {
    let labels = &shared.labels;
    let status = layout.caps.status.unwrap_or_default();
    // No status while the query is empty, or while the view hasn't answered yet.
    let status_text = (!st.find.query.text.is_empty() && layout.caps.status.is_some())
        .then(|| status_words(status, labels));
    let partial_label = layout
        .caps
        .find_partial
        .then_some(labels.partial_results.as_str());
    let stacked = needs_stacked_layout(
        layout.width,
        StatusMeasure {
            text: status_text.as_deref(),
            partial: partial_label,
        },
        look,
    );

    let field = query_field(shared, st, look);
    let previous = step_button(
        shared,
        StepSpec {
            icon: IconName::Up,
            label: &labels.find_previous,
            key: "preview-find-previous",
            forward: false,
            disabled: status.total == 0,
        },
        look,
    );
    let next = step_button(
        shared,
        StepSpec {
            icon: IconName::Down,
            label: &labels.find_next,
            key: "preview-find-next",
            forward: true,
            disabled: status.total == 0,
        },
        look,
    );
    let close_btn = close_button(shared, look);
    let status_el = status_text.map(|words| status_group(words, partial_label, look));

    if stacked {
        stacked_bar(field, status_el, (previous, next, close_btn), look)
    } else {
        single_row_bar(field, status_el, (previous, next, close_btn), look)
    }
}

fn query_field<S: 'static>(shared: &Shared<S>, st: &DrawerState, look: &Look) -> El {
    let labels = &shared.labels;
    let access = shared.access;
    let on_change = shared.clone();
    let on_key = shared.clone();
    let field = TextInput::new(&st.find.query)
        .label(labels.find_field.clone())
        .placeholder(labels.find_field.clone())
        .width(None)
        .on_edit(move |s: &mut S| &mut access(s).find.query)
        .on_change(move |s: &mut S, tx: &mut Tx| {
            let query = &mut (on_change.access)(s).find.query;
            if query.text.chars().count() > FIND_MAX_CHARS {
                let cut: String = query.text.chars().take(FIND_MAX_CHARS).collect();
                query.replace_text(cut);
            }
            let q = query.text.clone();
            on_change.with_view(s, |v| v.find(&q));
            tx.wake_after(std::time::Duration::ZERO);
        })
        .on_key(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                close(&on_key, s, tx);
                return true;
            }
            // Enter and Shift+Enter step only while focus is in the field.
            if ev.key == Key::Enter && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt {
                let forward = !ev.mods.shift;
                on_key.with_view(s, |v| v.find_step(forward));
                tx.wake_after(std::time::Duration::ZERO);
                return true;
            }
            false
        })
        .build(&look.kit);
    without_text_drag(field).key(FIELD_KEY).grow(1.0).min_w(0.0)
}

fn step_button<S: 'static>(shared: &Shared<S>, spec: StepSpec<'_>, look: &Look) -> El {
    let sh = shared.clone();
    let forward = spec.forward;
    action_button(
        Action {
            key: spec.key,
            icon: spec.icon,
            label: spec.label,
            active: false,
            disabled: spec.disabled,
        },
        look,
        move |s: &mut S, tx: &mut Tx| {
            sh.with_view(s, |v| v.find_step(forward));
            tx.wake_after(std::time::Duration::ZERO);
        },
    )
    .keeps_text_selection()
}

fn close_button<S: 'static>(shared: &Shared<S>, look: &Look) -> El {
    let sh = shared.clone();
    action_button(
        Action {
            key: "preview-find-close",
            icon: IconName::Close,
            label: &shared.labels.find_close,
            active: false,
            disabled: false,
        },
        look,
        move |s: &mut S, tx: &mut Tx| close(&sh, s, tx),
    )
    .keeps_text_selection()
}

fn single_row_bar(field: El, status_el: Option<El>, buttons: (El, El, El), look: &Look) -> El {
    let (previous, next, close_btn) = buttons;
    let primary = row()
        .key("preview-find-primary")
        .grow(1.0)
        .min_w(0.0)
        .gap(look.space.xs)
        .items_center()
        .child(field);
    let mut controls = row()
        .key("preview-find-controls")
        .shrink()
        .min_w(0.0)
        .gap(look.space.xs)
        .items_center();
    if let Some(status_el) = status_el {
        controls = controls.child(status_el);
    }
    controls = controls.child(previous).child(next).child(close_btn);
    row()
        .key("preview-find-bar")
        .w_full()
        .px(look.space.md)
        .py(look.space.xs)
        .gap(look.space.xs)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], look.kit.c.border_base)
        .child(primary)
        .child(controls)
}

fn stacked_bar(field: El, status_el: Option<El>, buttons: (El, El, El), look: &Look) -> El {
    let (previous, next, close_btn) = buttons;
    let primary = row()
        .key("preview-find-primary")
        .w_full()
        .min_w(0.0)
        .gap(look.space.xs)
        .items_center()
        .child(field)
        .child(close_btn);
    let status_slot = status_el
        .unwrap_or_else(|| el().key("preview-find-status-group"))
        .grow(1.0)
        .min_w(0.0)
        .clip_soft(0.0);
    let controls = row()
        .key("preview-find-controls")
        .w_full()
        .min_w(0.0)
        .gap(look.space.xs)
        .items_center()
        .child(status_slot)
        .child(previous)
        .child(next);
    col()
        .key("preview-find-bar")
        .w_full()
        .px(look.space.md)
        .py(look.space.xs)
        .gap(look.space.xs)
        .border_sides([0.0, 0.0, 1.0, 0.0], look.kit.c.border_base)
        .child(primary)
        .child(controls)
}

fn min_field_width(look: &Look) -> f32 {
    let text_px = look.kit.ty.ui_compact.size;
    let inner_pad = 2.0 * look.space.md;
    (text_px * MIN_FIELD_EMS + inner_pad).max(MIN_FIELD_FLOOR)
}

fn measure_text(s: &str, style: TextStyle) -> f32 {
    rune::text::measure(s, &[], style, None).0.ceil()
}

fn status_width(status: StatusMeasure<'_>, look: &Look) -> f32 {
    let Some(words) = status.text else {
        return 0.0;
    };
    let mut width = measure_text(words, look.kit.ty.small) + look.space.xs;
    if let Some(partial) = status.partial {
        width += look.icon_size.sm
            + look.space.xxs
            + measure_text(partial, look.kit.ty.small)
            + look.space.xs;
    }
    width
}

fn needs_stacked_layout(pane_width: f32, status: StatusMeasure<'_>, look: &Look) -> bool {
    if pane_width <= 0.0 {
        return false;
    }
    let horizontal_pad = 2.0 * look.space.md;
    let buttons = 3.0 * look.frame.control + 2.0 * look.space.xs;
    let required = horizontal_pad
        + min_field_width(look)
        + look.space.xs
        + status_width(status, look)
        + buttons;
    required > pane_width
}

fn status_words(status: FindStatus, labels: &DrawerLabels) -> String {
    match status.current {
        Some(n) if status.total > 0 => (labels.match_of)(n, status.total),
        _ if status.total == 0 => labels.no_matches.clone(),
        _ => (labels.match_of)(0, status.total),
    }
}

fn status_group(words: String, partial: Option<&str>, look: &Look) -> El {
    let k = &look.kit;
    let mut group = row()
        .key("preview-find-status-group")
        .shrink()
        .min_w(0.0)
        .gap(look.space.xs)
        .items_center()
        .child(
            text(words)
                .key("preview-find-status")
                .font(k.ty.small)
                .color(k.c.text_muted)
                .truncate()
                .live_region(LiveRegion::Polite),
        );
    if let Some(label) = partial {
        group = group.child(partial_indicator(label, look));
    }
    group
}

fn partial_indicator(label: &str, look: &Look) -> El {
    let k = &look.kit;
    row()
        .key("preview-find-partial")
        .role("note")
        .label(label.to_owned())
        .shrink()
        .min_w(0.0)
        .gap(look.space.xxs)
        .items_center()
        .child(
            icon(look.icon(IconName::Warning), look.icon_size.sm)
                .color(k.c.text_accent)
                .a11y_hidden(),
        )
        .child(
            text(label.to_owned())
                .font(k.ty.small)
                .color(k.c.text_accent)
                .truncate()
                .a11y_hidden(),
        )
}

/// Closes the find bar: the view keeps its selected match, and keys go back to the document.
pub(super) fn close<S: 'static>(shared: &Shared<S>, s: &mut S, tx: &mut Tx) {
    let kept = tx
        .text_selection()
        .and_then(|sel| {
            sel.texts()
                .iter()
                .find(|t| t.is_selected() && t.path().split('/').any(|seg| seg == super::BODY_KEY))
        })
        .and_then(|t| {
            let keyed = t
                .path()
                .split('/')
                .filter(|seg| !seg.starts_with('#'))
                .collect::<Vec<_>>()
                .join("/");
            (!keyed.is_empty()).then(|| (keyed, t.range()))
        });
    let st = (shared.access)(s);
    st.find.open = false;
    st.find.query.focused = false;
    st.focus_content();
    shared.with_view(s, |v| v.find_end());
    if let Some((selector, range)) = kept {
        tx.select_text(selector, range);
    }
    tx.wake_after(std::time::Duration::ZERO);
}

pub(super) fn open<S: 'static>(shared: &Shared<S>, s: &mut S, tx: &mut Tx) {
    let st = (shared.access)(s);
    st.open_find();
    let query = st.find.query.text.clone();
    if !query.is_empty() {
        shared.with_view(s, |v| v.find(&query));
        tx.wake_after(std::time::Duration::ZERO);
    }
}
