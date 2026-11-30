// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{
    Color, Cursor, El, GrowthSpec, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, icon, row, text,
};
use rune_kit::{IconButton, IconButtonVariant, Placement, TextInput, popover};
use strata_components::scroll::Bar;
use strata_core::i18n::tr;
use strata_desktop::{
    keys::bindings::{DOWN, ENTER, ESCAPE_ANY, FOCUS_NEXT, FOCUS_PREVIOUS, UP},
    settings::normalized_font_family,
};
use strata_kit::{
    icons::IconName,
    look::Look,
    typography::{font_choices, font_label_matches},
};

use super::controls::{
    PageCtx, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET, bounded_scroll_with_bar, choice_colors,
    settings_bar, settings_bar_look,
};
use crate::{
    App, buttons,
    commands::{self, Situation},
    shell,
    slots::Later,
};

#[cfg(test)]
mod tests;

pub(super) const WRAPPER_KEY: &str = "settings-choice-interface-font";
pub(super) const TOGGLE_KEY: &str = "settings-choice-interface-font-toggle";
pub(super) const POPOVER_KEY: &str = "settings-choice-interface-font-menu";
pub(super) const SEARCH_KEY: &str = "settings-choice-interface-font-search";
const CLEAR_KEY: &str = "settings-choice-interface-font-clear";
pub(super) const SCROLL_KEY: &str = "settings-choice-interface-font-scroll";
pub(super) const SCROLLBAR_KEY: &str = "settings-choice-interface-font-scrollbar";
const ROWS_KEY: &str = "settings-choice-interface-font-rows";
pub(super) const EMPTY_KEY: &str = "settings-choice-interface-font-empty";

const POPOVER_WIDTH: f32 = 260.0;
const LIST_MAX_HEIGHT: f32 = 320.0;

#[cfg(test)]
pub(super) type FontLoader = std::sync::Arc<dyn Fn() -> Vec<String> + Send + Sync>;

pub(super) struct FontPickerState {
    later: Later<App>,
    open: bool,
    loading: bool,
    loaded: bool,
    installed: Vec<String>,
    query: TextEdit,
    active: Option<usize>,
    bar: Bar,
    #[cfg(test)]
    loader: Option<FontLoader>,
}

impl FontPickerState {
    pub(super) fn new(later: Later<App>) -> Self {
        Self {
            later,
            open: false,
            loading: false,
            loaded: false,
            installed: Vec::new(),
            query: TextEdit::default(),
            active: None,
            bar: settings_bar(),
            #[cfg(test)]
            loader: None,
        }
    }

    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn has_focused_field(&self) -> bool {
        self.open && self.query.focused
    }

    pub(super) fn release_bar(&self) {
        self.bar.release();
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.query.focused = false;
        self.bar.release();
    }

    pub(super) fn closed(&mut self) {
        self.close();
        self.query.replace_text("");
        self.active = None;
    }

    #[cfg(test)]
    pub(super) fn set_loader(&mut self, loader: FontLoader) {
        self.loader = Some(loader);
        self.installed.clear();
        self.loaded = false;
        self.loading = false;
    }

    #[cfg(test)]
    pub(super) fn is_loaded(&self) -> bool {
        self.loaded
    }
}

pub(super) fn option_key(idx: usize) -> String {
    format!("settings-choice-interface-font-opt-{idx}")
}

/// Builds the full picker option list: `Default` (`None`) first, then case-insensitively
/// sorted installed families, preserving any uninstalled saved custom family in sorted order.
pub(super) fn build_options(installed: &[String], current: Option<&str>) -> Vec<Option<String>> {
    let mut families: Vec<String> = installed.to_vec();
    if let Some(custom) = current.map(str::trim).filter(|s| !s.is_empty()) {
        let custom_lower = custom.to_lowercase();
        let already_present = families
            .iter()
            .any(|name| name.to_lowercase() == custom_lower);
        if !already_present {
            let pos = families.partition_point(|name| name.to_lowercase() < custom_lower);
            families.insert(pos, custom.to_owned());
        }
    }
    std::iter::once(None)
        .chain(families.into_iter().map(Some))
        .collect()
}

pub(super) fn filter_options(
    options: &[Option<String>],
    query: &str,
    default_label: &str,
) -> Vec<Option<String>> {
    options
        .iter()
        .filter(|entry| {
            let label = entry.as_deref().unwrap_or(default_label);
            font_label_matches(label, query)
        })
        .cloned()
        .collect()
}

fn is_selected_option(current: Option<&str>, option: Option<&str>) -> bool {
    match (current, option) {
        (None, None) => true,
        (Some(cur), Some(opt)) => cur == opt || cur.to_lowercase() == opt.to_lowercase(),
        _ => false,
    }
}

fn selected_index(options: &[Option<String>], current: Option<&str>) -> Option<usize> {
    options
        .iter()
        .position(|opt| is_selected_option(current, opt.as_deref()))
        .or_else(|| (!options.is_empty()).then_some(0))
}

fn current_filtered(app: &App) -> Vec<Option<String>> {
    let current = shell::preferences(app).interface_font.as_deref();
    let options = build_options(&app.settings_dialog.font_picker.installed, current);
    let default_label = tr("Default");
    filter_options(
        &options,
        &app.settings_dialog.font_picker.query.text,
        &default_label,
    )
}

pub(super) fn close_open_popover(app: &mut App, return_focus_ring: bool, tx: &mut Tx) -> bool {
    if !app.settings_dialog.font_picker.open {
        return false;
    }
    app.settings_dialog.font_picker.close();
    tx.focus(TOGGLE_KEY, return_focus_ring);
    true
}

fn open_popover(app: &mut App, tx: &mut Tx) {
    app.settings_dialog.open_choice = None;
    app.settings_dialog.search_popover_open = false;
    app.settings_dialog.choice_bar.release();
    let current = shell::preferences(app).interface_font.clone();
    let picker = &mut app.settings_dialog.font_picker;
    picker.query.replace_text("");
    picker.bar.release();
    picker.open = true;
    let options = build_options(&picker.installed, current.as_deref());
    let initial = selected_index(&options, current.as_deref());
    picker.active = initial;
    let already_loaded = picker.loaded;
    ensure_loaded(app);
    tx.focus_when_shown(SEARCH_KEY, true);
    if already_loaded && let Some(idx) = initial.filter(|&i| i > 0) {
        tx.scroll_into_view_in(SCROLL_KEY, option_key(idx));
    }
}

fn toggle_popover(app: &mut App, tx: &mut Tx) {
    if app.settings_dialog.font_picker.open {
        close_open_popover(app, tx.focus_visible() || tx.by_keys(), tx);
    } else {
        open_popover(app, tx);
    }
}

fn ensure_loaded(app: &mut App) {
    let picker = &mut app.settings_dialog.font_picker;
    if picker.loaded || picker.loading {
        return;
    }
    picker.loading = true;
    let weak = picker.later.downgrade();
    #[cfg(test)]
    let loader = picker.loader.clone();
    glib::MainContext::default().spawn_local(async move {
        let loaded = gio::spawn_blocking(move || {
            #[cfg(test)]
            if let Some(loader) = loader {
                return font_choices(loader());
            }
            let raw = rune::text::installed_families()
                .iter()
                .map(|family| family.name().to_owned());
            font_choices(raw)
        })
        .await;
        let Some(later) = weak.upgrade() else {
            return;
        };
        match loaded {
            Ok(families) => {
                later.then(move |app, tx| apply_loaded_families(app, families, tx));
            }
            Err(_) => {
                later.then(|app, _| {
                    app.settings_dialog.font_picker.loading = false;
                    true
                });
            }
        }
    });
}

fn apply_loaded_families(app: &mut App, families: Vec<String>, tx: &mut Tx) -> bool {
    let current = shell::preferences(app).interface_font.clone();
    let picker = &mut app.settings_dialog.font_picker;
    picker.installed = families;
    picker.loaded = true;
    picker.loading = false;
    if !picker.open {
        return false;
    }
    let options = build_options(&picker.installed, current.as_deref());
    let default_label = tr("Default");
    let filtered = filter_options(&options, &picker.query.text, &default_label);
    if picker.query.text.trim().is_empty() {
        let next = selected_index(&filtered, current.as_deref());
        picker.active = next;
        if let Some(idx) = next.filter(|&i| i > 0) {
            tx.scroll_into_view_in(SCROLL_KEY, option_key(idx));
        }
    } else {
        picker.active = (!filtered.is_empty()).then_some(0);
    }
    true
}

fn select_font(app: &mut App, family: Option<String>, return_focus_ring: bool, tx: &mut Tx) {
    let next = normalized_font_family(family);
    shell::saved(app).change(|s| s.interface_font = next);
    shell::follow_look_tx(app, tx);
    app.settings_dialog.font_picker.close();
    tx.focus(TOGGLE_KEY, return_focus_ring);
}

fn on_query_changed(app: &mut App, tx: &mut Tx) {
    let filtered = current_filtered(app);
    let current = shell::preferences(app).interface_font.clone();
    let picker = &mut app.settings_dialog.font_picker;
    picker.active = if picker.query.text.trim().is_empty() {
        selected_index(&filtered, current.as_deref())
    } else {
        (!filtered.is_empty()).then_some(0)
    };
    tx.scroll_to_instant(SCROLL_KEY, 0.0, 0.0);
}

fn step_active(app: &mut App, delta: isize, tx: &mut Tx) {
    let filtered = current_filtered(app);
    if filtered.is_empty() {
        app.settings_dialog.font_picker.active = None;
        return;
    }
    let len = filtered.len();
    let picker = &mut app.settings_dialog.font_picker;
    let next = match picker.active.filter(|&i| i < len) {
        Some(i) => (i.cast_signed() + delta)
            .rem_euclid(len.cast_signed())
            .cast_unsigned(),
        None if delta >= 0 => 0,
        None => len - 1,
    };
    picker.active = Some(next);
    tx.scroll_into_view_in(SCROLL_KEY, option_key(next));
}

fn activate_highlighted(app: &mut App, tx: &mut Tx) {
    let filtered = current_filtered(app);
    if filtered.is_empty() {
        return;
    }
    let idx = app
        .settings_dialog
        .font_picker
        .active
        .filter(|&i| i < filtered.len())
        .unwrap_or(0);
    let chosen = filtered[idx].clone();
    select_font(app, chosen, true, tx);
}

fn handle_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if app.settings_dialog.font_picker.query.is_composing() {
        return false;
    }
    let at = Situation::of(app, tx);
    let press = commands::read(app, ev, &at, tx).untyped();
    if press.is(ESCAPE_ANY) {
        close_open_popover(app, true, tx);
        return true;
    }
    if press.is(DOWN) || press.is(FOCUS_NEXT) {
        step_active(app, 1, tx);
        return true;
    }
    if press.is(UP) || press.is(FOCUS_PREVIOUS) {
        step_active(app, -1, tx);
        return true;
    }
    if press.is(ENTER) {
        activate_highlighted(app, tx);
        return true;
    }
    false
}

pub(super) fn build(ctx: PageCtx<'_>, menu_layer: &mut Vec<El>) -> El {
    let app = ctx.app;
    let compact = ctx.layout.compact_content;
    let is_open = app.settings_dialog.font_picker.open;
    let title = tr("Interface font");
    let current_font = shell::preferences(app).interface_font.as_deref();
    let current_label = current_font.map_or_else(|| tr("Default"), str::to_owned);
    let toggle = toggle_button(&app.look, (&title, &current_label), (compact, is_open));
    let inner = buttons::on_return(TOGGLE_KEY, toggle);
    if is_open {
        build_popover(app, &title, current_font, menu_layer);
    }
    let mut wrapper = el()
        .key(WRAPPER_KEY)
        .role("button")
        .label(title)
        .description(current_label)
        .focusable(false)
        .child(inner);
    if compact {
        wrapper = wrapper.w_full().min_w(0.0);
    }
    wrapper
}

fn toggle_button(
    look: &Look,
    (title, current): (&str, &str),
    (compact, is_open): (bool, bool),
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (fill, border, ink) = choice_colors(look, false, is_open);
    let label_slot = if compact {
        row().grow(1.0).min_w(0.0).child(
            text(current.to_owned())
                .font(kit.ty.ui)
                .color(ink)
                .truncate()
                .a11y_hidden(),
        )
    } else {
        el().grow(1.0).center().child(
            text(current.to_owned())
                .font(kit.ty.ui)
                .color(ink)
                .a11y_hidden(),
        )
    };
    let mut toggle = row()
        .role("button")
        .label(title.to_owned())
        .description(current.to_owned())
        .checked(is_open)
        .min_h(32.0)
        .px(12.0)
        .py(6.0)
        .gap(8.0)
        .items_center()
        .radius(look.round(8.0))
        .fill(fill)
        .border(1.0, border)
        .focus_ring(2.0, -2.0, c.border_focus)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover(c.hover)
        .press(look.fill.highlight)
        .on_press_tx(toggle_popover)
        .child(label_slot)
        .child(
            icon(look.icon(IconName::ChevronDown), 14.0)
                .color(ink)
                .a11y_hidden(),
        );
    toggle = if compact {
        toggle.w_full().min_w(0.0)
    } else {
        toggle.min_w(160.0)
    };
    toggle
}

fn build_popover(app: &App, title: &str, current_font: Option<&str>, menu_layer: &mut Vec<El>) {
    let look = &app.look;
    let kit = &look.kit;
    let picker = &app.settings_dialog.font_picker;
    let default_label = tr("Default");
    let options = build_options(&picker.installed, current_font);
    let filtered = filter_options(&options, &picker.query.text, &default_label);
    let active = picker.active.filter(|&i| i < filtered.len());
    let active_key = active.map(option_key);
    let content = if filtered.is_empty() {
        empty_state(look)
    } else {
        font_list(
            app,
            FontListSpec {
                title,
                filtered,
                current_font,
                default_label: &default_label,
                active,
            },
        )
    };
    let body = col()
        .key(POPOVER_KEY)
        .role("dialog")
        .label(title.to_owned())
        .w(POPOVER_WIDTH)
        .focus_return(TOGGLE_KEY)
        .on_key_preview(commands::key_preview)
        .on_key(handle_key)
        .modal_tx(true, |app: &mut App, tx: &mut Tx| {
            close_open_popover(app, false, tx);
        })
        .modal_wheel_outside(true)
        .child(search_bar(look, &picker.query, active_key))
        .child(content);
    let surface = strata_kit::transparency::raised_popover(look, body, kit.radius.md)
        .border(1.0, look.transparency.frosted_border(kit.c.border_base));
    menu_layer.push(popover::anchored(
        kit,
        surface,
        TOGGLE_KEY,
        Placement::Bottom,
        look.space.xs,
    ));
}

fn search_bar(look: &Look, edit: &TextEdit, active_key: Option<String>) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let divider = kit.alpha(c.std_border, c.std_border.a * 0.35);
    let label = tr("Search fonts");
    let input = TextInput::new(edit)
        .label(label.clone())
        .placeholder(label)
        .width(None)
        .spellcheck(false)
        .active_descendant(active_key)
        .on_edit(|app: &mut App| &mut app.settings_dialog.font_picker.query)
        .on_change(on_query_changed)
        .on_key(handle_key)
        .build(kit)
        .key(SEARCH_KEY)
        .grow(1.0)
        .min_w(0.0);
    let mut bar = row()
        .w_full()
        .padding(look.space.sm)
        .gap(look.space.xs)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], divider)
        .child(input);
    if !edit.text.is_empty() {
        let clear = IconButton::new(look.icon(IconName::Close))
            .variant(IconButtonVariant::Ghost)
            .label(tr("Clear search"))
            .on_press_tx(|app: &mut App, tx: &mut Tx| {
                app.settings_dialog.font_picker.query.replace_text("");
                on_query_changed(app, tx);
                tx.focus(SEARCH_KEY, true);
            })
            .build(kit);
        bar = bar.child(buttons::on_return(CLEAR_KEY, clear));
    }
    bar
}

fn empty_state(look: &Look) -> El {
    text(tr("No fonts match"))
        .key(EMPTY_KEY)
        .font(look.kit.ty.small)
        .color(look.kit.c.text_muted)
        .w_full()
        .px(look.space.lg)
        .py(look.space.lg)
        .wrap()
}

struct FontListSpec<'a> {
    title: &'a str,
    filtered: Vec<Option<String>>,
    current_font: Option<&'a str>,
    default_label: &'a str,
    active: Option<usize>,
}

struct FontListData {
    look: Look,
    items: Vec<Option<String>>,
    current_font: Option<String>,
    default_label: String,
    active: Option<usize>,
    row_height: f32,
}

fn font_list(app: &App, spec: FontListSpec<'_>) -> El {
    let look = &app.look;
    let picker = &app.settings_dialog.font_picker;
    let count = spec.filtered.len();
    let row_height = (look.frame.control + look.space.xs * 2.0).max(28.0);
    let pad_y = look.space.xs;
    #[expect(
        clippy::cast_precision_loss,
        reason = "font family count fits cleanly in f32 viewport height calculation"
    )]
    let viewport_h = (count as f32 * row_height + pad_y * 2.0).min(LIST_MAX_HEIGHT);
    let data = Rc::new(FontListData {
        look: look.clone(),
        items: spec.filtered,
        current_font: spec.current_font.map(str::to_owned),
        default_label: spec.default_label.to_owned(),
        active: spec.active,
        row_height,
    });
    let version = (
        picker.loaded,
        picker.installed.len(),
        picker.query.text.as_str(),
        spec.current_font,
    );
    let rows = col()
        .key(ROWS_KEY)
        .w_full()
        .min_w(0.0)
        .pl(look.space.xs)
        .pr(look.space.lg)
        .py(pad_y)
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            row_height,
            |_: &App, i| option_key(i).into(),
            move |_: &App, i| build_option_row(&data, i),
        )
        .virtual_rows_version(version);
    let viewport = col()
        .key(SCROLL_KEY)
        .role("listbox")
        .label(spec.title.to_owned())
        .w_full()
        .h(viewport_h)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(picker.bar.watch())
        .preserve_focus_on_press(true)
        .child(rows);
    bounded_scroll_with_bar(
        viewport,
        &picker.bar,
        (SCROLLBAR_KEY, SCROLL_KEY),
        settings_bar_look(look, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET),
    )
}

fn build_option_row(data: &FontListData, idx: usize) -> El {
    let look = &data.look;
    let kit = &look.kit;
    let c = &kit.c;
    let family = data.items.get(idx).cloned().flatten();
    let label = family.clone().unwrap_or_else(|| data.default_label.clone());
    let selected = is_selected_option(data.current_font.as_deref(), family.as_deref());
    let is_active = data.active == Some(idx);
    let fill = if is_active {
        look.fill.highlight
    } else {
        Color::TRANSPARENT
    };
    let family_for_pick = family;
    let mut item = row()
        .w_full()
        .h(data.row_height)
        .px(look.space.sm)
        .gap(10.0)
        .items_center()
        .radius(kit.radius.sm)
        .fill(fill)
        .hover(c.hover)
        .cursor(Cursor::Pointer)
        .preserve_focus_on_press(true)
        .role("option")
        .label(label.clone())
        .checked(selected)
        .focus_selected(is_active)
        .on_press_tx(move |app: &mut App, tx: &mut Tx| {
            select_font(
                app,
                family_for_pick.clone(),
                tx.focus_visible() || tx.by_keys(),
                tx,
            );
        })
        .child(
            text(label)
                .font(kit.ty.ui)
                .color(c.text_base)
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .a11y_hidden(),
        )
        .children(selected.then(|| {
            icon(look.icon(IconName::Check), 16.0)
                .color(c.icon_accent)
                .a11y_hidden()
        }));
    if is_active {
        item = item.outline(1.0, -1.0, c.border_focus);
    }
    item
}
