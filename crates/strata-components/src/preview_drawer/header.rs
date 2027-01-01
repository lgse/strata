// SPDX-License-Identifier: MIT

use rune::{El, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::Spinner;
use strata_kit::icons::IconName;
use strata_kit::look::Look;

use super::{DocumentView, DrawerIntent, DrawerState, Parts, Shared, find};

const ACTION_RADIUS: f32 = 5.0;
const DISABLED_OPACITY: f32 = 0.46;
const FOCUS_RING_OPACITY: f32 = 0.52;

/// Configuration for a preview header or find bar icon button (`.preview-header-action`).
pub(crate) struct Action<'a> {
    pub key: &'a str,
    pub icon: IconName,
    pub label: &'a str,
    pub active: bool,
    pub disabled: bool,
}

pub(crate) fn action_button<S: 'static>(
    spec: Action<'_>,
    look: &Look,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let k = &look.kit;
    let side = look.frame.control;
    let ink = if spec.disabled {
        k.c.icon_muted
    } else {
        k.c.icon_accent
    };
    let mut button = row()
        .key(spec.key)
        .role("button")
        .label(spec.label.to_owned())
        .help(spec.label.to_owned())
        .size(side, side)
        .center()
        .radius(look.round(ACTION_RADIUS))
        .child(
            icon(look.icon(spec.icon), look.icon_size.md)
                .key("icon")
                .color(ink)
                .a11y_hidden(),
        );
    if spec.disabled {
        return button
            .disabled(true)
            .focusable(false)
            .opacity(DISABLED_OPACITY);
    }
    if spec.active {
        button = button.fill(k.c.pressed);
    } else {
        button = button.hover(k.c.hover).press(k.c.pressed);
    }
    button
        .focusable(true)
        .focus_ring(2.0, 1.0, k.alpha(k.c.border_focus, FOCUS_RING_OPACITY))
        .on_press(on_press)
        .press_on_return()
}

pub(super) struct HeaderLayout<'a, S> {
    pub parts: &'a Parts<'a, S>,
    pub width: f32,
}

struct HeaderControls {
    els: Vec<El>,
    width: f32,
}

pub(super) struct WindowHeaderControls {
    pub el: El,
    pub width: f32,
}

struct HandleOptions {
    available_width: f32,
    spacious: bool,
}

pub(super) fn header<S: 'static>(
    shared: &Shared<S>,
    st: &DrawerState,
    layout: HeaderLayout<'_, S>,
    look: &Look,
) -> El {
    let k = &look.kit;
    let labels = &shared.labels;
    let controls = header_controls(shared, (st, layout.parts, true), look);
    let bar_pad = look.space.md + look.space.sm;
    let handle_room = available_handle_width(layout.width, &controls, bar_pad, look);
    let handle = header_handle(
        layout.parts,
        &labels.detail_descriptions,
        HandleOptions {
            available_width: handle_room,
            spacious: false,
        },
        look,
    );

    let mut bar = row()
        .key("preview-header")
        .w_full()
        .min_h(look.frame.bar + 2.0 * look.frame.inset)
        .py(look.frame.inset)
        .pl(look.space.md)
        .pr(look.space.sm)
        .gap(look.space.xs)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_base)
        .child(handle)
        .children(controls.els);
    if layout.parts.focused {
        bar = bar
            .fill(strata_kit::slots::columns::header_fill(look))
            .child(
                el().key("preview-header-indicator")
                    .pin(Some(0.0), Some(0.0), Some(0.0), None)
                    .h(strata_kit::slots::columns::header_indicator(look))
                    .fill(k.c.bg_accent)
                    .a11y_hidden()
                    .inert(),
            );
    }
    bar
}

pub(super) struct WindowHeaderLayout<'a, S> {
    pub parts: &'a Parts<'a, S>,
    pub width: f32,
    pub controls: Option<WindowHeaderControls>,
}

pub(super) fn window_header<S: 'static>(
    shared: &Shared<S>,
    st: &DrawerState,
    layout: WindowHeaderLayout<'_, S>,
    look: &Look,
) -> El {
    let k = &look.kit;
    let labels = &shared.labels;
    let controls = header_controls(shared, (st, layout.parts, false), look);
    let has_actions = !controls.els.is_empty();
    let sep_width = if has_actions && layout.controls.is_some() {
        1.0 + 2.0 * look.space.xxs + look.space.xs
    } else {
        0.0
    };
    let trailing_width = layout
        .controls
        .as_ref()
        .map_or(0.0, |c| c.width + look.space.xs + sep_width);
    let bar_pad = 2.0 * look.space.md + trailing_width;
    let handle_room = available_handle_width(layout.width, &controls, bar_pad, look);
    let handle = header_handle(
        layout.parts,
        &labels.detail_descriptions,
        HandleOptions {
            available_width: handle_room,
            spacious: true,
        },
        look,
    );

    let mut bar = row()
        .key("preview-header")
        .w_full()
        .min_h(look.frame.bar + 2.0 * look.space.sm)
        .py(look.space.sm)
        .pl(look.space.md)
        .pr(look.space.md)
        .gap(look.space.xs)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_base)
        .window_drag()
        .child(handle)
        .children(controls.els);
    if let Some(window_controls) = layout.controls {
        if has_actions {
            bar = bar.child(
                el().key("preview-window-controls-sep")
                    .w(1.0)
                    .h(look.icon_size.md)
                    .mx(look.space.xxs)
                    .fill(k.c.border_base)
                    .a11y_hidden(),
            );
        }
        bar = bar.child(window_controls.el);
    }
    bar
}

fn available_handle_width(
    pane_width: f32,
    controls: &HeaderControls,
    pad_and_trailing: f32,
    look: &Look,
) -> f32 {
    if pane_width <= 0.0 {
        return f32::INFINITY;
    }
    let bar_gaps = controls.els.len() as f32 * look.space.xs;
    (pane_width - pad_and_trailing - controls.width - bar_gaps).max(0.0)
}

fn header_controls<S: 'static>(
    shared: &Shared<S>,
    (st, parts, include_close): (&DrawerState, &Parts<'_, S>, bool),
    look: &Look,
) -> HeaderControls {
    let caps = parts.caps;
    let mut els: Vec<El> = Vec::new();
    let mut width = 0.0;
    let mut push = |el: El, item_width: f32| {
        els.push(el);
        width += item_width;
    };
    if let Some(view) = caps.view {
        push(view_switch_button(shared, view, look), look.frame.control);
    }
    if caps.searchable {
        push(find_button(shared, st.find.open, look), look.frame.control);
    }
    if let Some(busy) = &caps.busy {
        push(busy_indicator(busy, look), look.icon_size.md);
    }
    if caps.rotatable {
        push(rotate_button(shared, look), look.frame.control);
    }
    if parts.open_allowed {
        push(
            open_button(shared, parts.open_disabled, look),
            look.frame.control,
        );
    }
    if let Some(on) = caps.wrap {
        push(wrap_button(shared, on, look), look.frame.control);
    }
    if include_close {
        push(close_button(shared, look), look.frame.control);
    }
    HeaderControls { els, width }
}

fn view_switch_button<S: 'static>(shared: &Shared<S>, view: DocumentView, look: &Look) -> El {
    let (icon_name, label) = match view {
        DocumentView::Rendered => (IconName::Source, &shared.labels.view_source),
        DocumentView::Source => (IconName::Rendered, &shared.labels.view_rendered),
    };
    let sh = shared.clone();
    action_button(
        Action {
            key: "preview-view-switch",
            icon: icon_name,
            label,
            active: false,
            disabled: false,
        },
        look,
        move |s: &mut S, tx: &mut Tx| sh.emit(s, DrawerIntent::ShowView(view.other()), tx),
    )
}

fn find_button<S: 'static>(shared: &Shared<S>, open: bool, look: &Look) -> El {
    let sh = shared.clone();
    action_button(
        Action {
            key: "preview-find",
            icon: IconName::Search,
            label: &shared.labels.find,
            active: open,
            disabled: false,
        },
        look,
        move |s: &mut S, tx: &mut Tx| {
            if (sh.access)(s).find.open {
                find::close(&sh, s, tx);
            } else {
                find::open(&sh, s, tx);
            }
        },
    )
    .expanded(open)
}

fn busy_indicator(busy: &str, look: &Look) -> El {
    el().key("preview-busy")
        .role("progressbar")
        .label(busy.to_owned())
        .child(
            Spinner::new()
                .size(look.icon_size.md)
                .build(&look.kit)
                .a11y_hidden(),
        )
}

fn open_button<S: 'static>(shared: &Shared<S>, disabled: bool, look: &Look) -> El {
    let sh = shared.clone();
    action_button(
        Action {
            key: "preview-open",
            icon: IconName::Open,
            label: &shared.labels.open,
            active: false,
            disabled,
        },
        look,
        move |s: &mut S, tx: &mut Tx| sh.emit(s, DrawerIntent::Open, tx),
    )
}

fn rotate_button<S: 'static>(shared: &Shared<S>, look: &Look) -> El {
    let sh = shared.clone();
    action_button(
        Action {
            key: "preview-rotate",
            icon: IconName::Rotate,
            label: &shared.labels.rotate,
            active: false,
            disabled: false,
        },
        look,
        move |s: &mut S, tx: &mut Tx| sh.emit(s, DrawerIntent::Rotate, tx),
    )
}

fn wrap_button<S: 'static>(shared: &Shared<S>, on: bool, look: &Look) -> El {
    let sh = shared.clone();
    action_button(
        Action {
            key: "preview-wrap",
            icon: IconName::Wrap,
            label: &shared.labels.wrap,
            active: on,
            disabled: false,
        },
        look,
        move |s: &mut S, tx: &mut Tx| sh.emit(s, DrawerIntent::SetWrap(!on), tx),
    )
    .checked(on)
}

fn close_button<S: 'static>(shared: &Shared<S>, look: &Look) -> El {
    let sh = shared.clone();
    action_button(
        Action {
            key: "preview-close",
            icon: IconName::ClosePanel,
            label: &shared.labels.close,
            active: false,
            disabled: false,
        },
        look,
        move |s: &mut S, tx: &mut Tx| {
            (sh.access)(s).close_with(sh.animations, tx);
            sh.emit(s, DrawerIntent::Closed, tx);
        },
    )
}

fn header_handle<S: 'static>(
    parts: &Parts<'_, S>,
    descriptions: &[String; 3],
    opts: HandleOptions,
    look: &Look,
) -> El {
    let available_width = opts.available_width;
    let spacious = opts.spacious;
    let k = &look.kit;
    let info = parts.header;
    let icon_slot = look.icon_size.md + look.space.sm;
    let has_text = !info.title.is_empty() || !info.details.is_empty();
    let icon_threshold = if has_text {
        icon_slot + measure_text("00…", title_style(look))
    } else {
        look.icon_size.md
    };
    let icon_el = info
        .icon
        .filter(|_| available_width >= icon_threshold)
        .map(|i| {
            icon(i, look.icon_size.md)
                .color(k.c.icon_accent)
                .a11y_hidden()
        });
    let heading_width = if icon_el.is_some() {
        (available_width - icon_slot).max(0.0)
    } else {
        available_width
    };
    let mut heading = col().grow(1.0).min_w(0.0).clip_soft(0.0);
    if spacious {
        heading = heading.gap(2.0);
    }
    if !info.title.is_empty() {
        heading = heading.child(
            text(info.title.clone())
                .key("preview-title")
                .w_full()
                .font(title_style(look))
                .color(k.c.text_base)
                .truncate(),
        );
    }
    let visible = visible_detail_count(&info.details, heading_width, look);
    if visible > 0 {
        heading = heading.child(details_row(&info.details[..visible], descriptions, look));
    }
    let mut handle = row()
        .key("preview-handle")
        .grow(1.0)
        .min_w(0.0)
        .clip_soft(0.0)
        .gap(look.space.sm)
        .items_center()
        .children(icon_el)
        .child(heading);
    if let Some((dnd, source)) = parts.drag {
        handle = dnd.drag_source_keyed(handle, "preview-handle", source.clone());
    }
    handle
}

/// A step below the UI text on a compact line, so the details sit close under it.
fn title_style(look: &Look) -> TextStyle {
    let ty = &look.kit.ty;
    ty.text_xsmall_medium
        .lh(strata_kit::typography::line_of(ty.ui_compact))
}

fn measure_text(s: &str, style: TextStyle) -> f32 {
    rune::text::measure(s, &[], style, None).0.ceil()
}

fn visible_detail_count(details: &[String], available_width: f32, look: &Look) -> usize {
    if details.is_empty() {
        return 0;
    }
    if !available_width.is_finite() {
        return details.len();
    }
    let style = look.kit.ty.small;
    let ellipsis_w = measure_text("…", style);
    if available_width < ellipsis_w {
        return 0;
    }
    let sep_slot = 2.0 * look.space.xxs + measure_text("·", style);
    let min_truncated = measure_text("00…", style);
    let mut used = measure_text(&details[0], style);
    let mut count = 1;
    for detail in &details[1..] {
        let remaining = available_width - used - sep_slot;
        let width = measure_text(detail, style);
        if remaining < width.min(min_truncated) {
            break;
        }
        count += 1;
        used += sep_slot + width;
    }
    count
}

fn details_row(details: &[String], descriptions: &[String; 3], look: &Look) -> El {
    let k = &look.kit;
    let mut line = row()
        .key("preview-details")
        .w_full()
        .min_w(0.0)
        .clip_soft(0.0)
        .gap(look.space.xxs)
        .items_center();
    for (index, detail) in details.iter().enumerate() {
        if index > 0 {
            line = line.child(
                text("·")
                    .key(format!("preview-detail-sep-{index}"))
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .a11y_hidden(),
            );
        }
        let mut item = text(detail.clone())
            .label(detail.clone())
            .key(format!("preview-detail-{index}"))
            .font(k.ty.small)
            .color(k.c.text_muted);
        if let Some(desc) = descriptions.get(index).filter(|desc| !desc.is_empty()) {
            item = item.description(desc.clone());
        }
        if index + 1 == details.len() {
            item = item.truncate().grow(1.0).min_w(0.0);
        }
        line = line.child(item);
    }
    line
}
