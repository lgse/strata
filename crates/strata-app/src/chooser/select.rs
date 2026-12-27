// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{El, HasPopup, Tx, col, el, icon, row, text};
use rune_kit::{Kit, Placement, PopupRowMetrics, Select, SelectAppearance, popover, scrim};

use strata_kit::look::Look;

use crate::App;

fn popup_row_metrics(kit: &Kit) -> PopupRowMetrics {
    kit.metrics
        .popup_row
        .unwrap_or_else(|| PopupRowMetrics::kit(kit))
}

/// Six full rows plus a partial seventh so overflowing lists visibly scroll.
fn listbox_max_height(row_height: f32) -> f32 {
    4.0 + 6.0 * (row_height + 2.0) + (row_height - 6.0).max(0.0)
}

pub(super) struct IndexedSelect<'a> {
    pub(super) key: String,
    pub(super) label: String,
    pub(super) width: f32,
    pub(super) options: &'a [String],
    pub(super) selected: Option<usize>,
    pub(super) open: bool,
}

pub(super) type ChooseFn = Rc<dyn Fn(&mut App, usize, &mut Tx)>;

pub(super) struct SelectHandlers {
    pub(super) on_toggle: Box<dyn Fn(&mut App)>,
    pub(super) on_close: Rc<dyn Fn(&mut App)>,
    pub(super) on_choose: ChooseFn,
}

/// Renders a `rune_kit::Select` trigger with an index-addressed listbox so duplicate labels
/// remain distinct both visually and when chosen.
pub(super) fn build_indexed_select(
    spec: IndexedSelect<'_>,
    handlers: SelectHandlers,
    look: &Look,
    layer: &mut Vec<El>,
) -> El {
    let kit = &look.kit;
    let current = spec
        .selected
        .and_then(|idx| spec.options.get(idx))
        .map(String::as_str);
    let anchor_key = format!("{}-trigger", spec.key);
    let content_key = format!("{}-content", spec.key);
    let on_toggle = handlers.on_toggle;
    let trigger = Select::new(&spec.key, &[] as &[&str])
        .appearance(SelectAppearance::Field)
        .width(spec.width)
        .label(spec.label.clone())
        .current(current)
        .open(spec.open)
        .on_toggle(move |app: &mut App| on_toggle(app))
        .trigger(kit)
        .has_popup(HasPopup::Listbox)
        .controls(content_key.clone());
    if !spec.open {
        return trigger;
    }
    let close_scrim = handlers.on_close.clone();
    layer.push(scrim(
        format!("{}-scrim", spec.key),
        move |app: &mut App| {
            close_scrim(app);
        },
    ));
    let list = build_option_rows(spec.options, spec.selected, &handlers.on_choose, kit);
    let row_m = popup_row_metrics(kit);
    let listbox = col()
        .key(content_key)
        .role("listbox")
        .label(spec.label)
        .focus_group()
        .focus_return(&anchor_key)
        .max_h(listbox_max_height(row_m.height))
        .min_h(0.0)
        .shrink()
        .min_w(160.0)
        .max_w(368.0)
        .radius(kit.radius.md)
        .fill(kit.c.layer_01)
        .backdrop_blur(look.transparency.backdrop_blur)
        .child(popover::fit_scroll(list));
    let close_modal = handlers.on_close;
    let surface = kit
        .elevate(listbox, &kit.elevation.floating)
        .on_key_preview(crate::commands::key_preview)
        .modal(true, move |app: &mut App| close_modal(app))
        .modal_wheel_outside(true);
    layer.push(popover::anchored(
        kit,
        surface,
        &anchor_key,
        Placement::TopStart,
        2.0,
    ));
    trigger
}

fn build_option_rows(
    options: &[String],
    selected: Option<usize>,
    on_choose: &ChooseFn,
    kit: &Kit,
) -> El {
    let c = &kit.c;
    let row_m = popup_row_metrics(kit);
    let count = options.len();
    let mut list = col().key("rows").padding(4.0).items_stretch();
    for (i, label) in options.iter().enumerate() {
        let is_selected = selected == Some(i);
        let choose = on_choose.clone();
        let item = row()
            .key(format!("option{i}"))
            .role("option")
            .focusable(true)
            .focus_selected(is_selected)
            .label(label.clone())
            .position_in_set(i + 1, count)
            .h(row_m.height)
            .pl(12.0)
            .pr(6.0)
            .gap(8.0)
            .center_y()
            .radius(row_m.radius)
            .mt(if i > 0 { 2.0 } else { 0.0 })
            .focus_highlight(c.hover)
            .child(
                text(label.clone())
                    .key("label")
                    .font(kit.ty.ui_compact)
                    .color(c.text_base)
                    .grow(1.0)
                    .shrink()
                    .truncate()
                    .a11y_hidden(),
            )
            .child(
                el().key("indicator")
                    .size(16.0, 16.0)
                    .center()
                    .a11y_hidden()
                    .child(
                        icon(kit.glyph.check_small, 14.0)
                            .color(c.icon_base)
                            .opacity(if is_selected { 1.0 } else { 0.0 }),
                    ),
            )
            .on_press(move |app: &mut App, tx: &mut Tx| choose(app, i, tx));
        list = list.child(item);
    }
    list
}
