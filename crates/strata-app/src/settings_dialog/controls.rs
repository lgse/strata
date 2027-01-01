// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use std::rc::Rc;

use rune::{Color, Cursor, El, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{
    ControlSize, FieldMetrics, IconButton, IconButtonVariant, Placement, TextInput, popover,
};
use strata_components::{
    controls::{
        number_field::{NumberField, NumberFieldState},
        settings_search::{Navigate, SearchIndex, SearchLabels, SettingsSearch},
        switch::Switch,
    },
    scroll::{Bar, BarLook, BarMode, anchor},
};
use strata_core::i18n::{count, tr};
use strata_desktop::{
    keys::bindings::{DOWN, END_KEY, ESCAPE_ANY, FOCUS_NEXT, FOCUS_PREVIOUS, HOME_KEY, UP},
    settings::Preferences,
};
use strata_kit::{icons::IconName, look::Look};

use super::{PageId, responsive::ResponsiveLayout, search_index::translated};
use crate::{
    App, buttons,
    commands::{self, Situation},
    shell,
};

pub(super) use super::surfaces::{
    DialogButton, PRESS_SCALE, accent_button, action_states, action_surface, cancel_surface,
    category_chip_colors, category_chip_states, check_surface, clear_states, confirm_surface,
    danger_states, dialog_button, entry_kit, entry_surface, form_button, form_surface,
    lit_form_states, menu_row_states, prerelease_badge, row_pad, section_description,
    segment_states,
};

#[cfg(test)]
mod tests;

pub(super) const PAGE_SCROLL: &str = "settings-page";
pub(super) const SCROLLBAR_EDGE_INSET: f32 = 2.0;
pub(super) const SCROLLBAR_END_INSET: f32 = 4.0;
pub(super) const DISABLED_OPACITY: f32 = 0.45;
/// Opacity applied to a disabled setting's title while keeping its muted description legible.
pub(super) const DISABLED_TITLE_OPACITY: f32 = 0.65;

/// A Settings scroll bar: shown whenever its viewport overflows, hidden when it fits.
pub(super) fn settings_bar() -> Bar {
    let bar = Bar::new();
    bar.set_mode(BarMode::Always);
    bar
}

pub(super) fn settings_bar_look(look: &Look, edge: f32, ends: f32) -> BarLook {
    let mut bar_look = BarLook::app(look);
    bar_look.edge = edge;
    bar_look.ends = ends;
    bar_look
}

pub(super) fn bounded_scroll_with_bar(
    viewport: El,
    bar: &Bar,
    (bar_key, scroll_key): (&str, &str),
    bar_look: BarLook,
) -> El {
    let bar_el = bar
        .build::<App>(bar_key, scroll_key, bar_look)
        .wheel_scrolls(scroll_key.to_owned());
    col()
        .w_full()
        .shrink()
        .min_h(0.0)
        .child(viewport)
        .child(anchor(0.0, 0.0, bar_el))
}

#[derive(Clone, Copy)]
pub(super) struct PageCtx<'a> {
    pub(super) app: &'a App,
    pub(super) search: &'a SettingsSearch<App>,
    pub(super) layout: ResponsiveLayout,
}

pub(super) fn search_handle() -> SettingsSearch<App> {
    SettingsSearch::new(
        "settings-search",
        |app: &App| &app.settings_dialog.search,
        |app: &mut App| &mut app.settings_dialog.search,
        |app: &App| &app.settings_dialog.index,
    )
    .labels(SearchLabels {
        field: tr("Search settings"),
        clear: tr("Clear search"),
        results_title: tr("Search results"),
        no_match: tr("No settings match your search."),
        count: Rc::new(|n| count("results", n)),
    })
    .page_scroll(PAGE_SCROLL)
    .on_navigate(on_search_navigate)
    .on_escape(on_search_escape)
}

fn on_search_navigate(app: &mut App, to: Navigate, tx: &mut Tx) {
    let Some(page) = PageId::from_key(&to.page) else {
        return;
    };
    if to.row.is_some() {
        app.settings_dialog.search_popover_open = false;
    }
    let tenxer_mode = shell::preferences(app).tenxer_mode;
    let changed = app.settings_dialog.select_page(page, tenxer_mode);
    if changed && to.row.is_none() {
        tx.scroll_to_instant(PAGE_SCROLL, 0.0, 0.0);
    }
    match page {
        PageId::General => super::desktop_integration::on_page_selected(app, page),
        PageId::Actions => super::actions::ensure_observing(app),
        PageId::Plugins => {
            super::plugins::ensure_observing(app);
            if let Some(row) = to.row.as_deref()
                && let Some(plugin_id) = super::plugins::plugin_id_from_target(row)
            {
                super::plugins::select_plugin(app, plugin_id);
            }
        }
        PageId::Keyboard => {
            super::keyboard::on_shown(app, to.row.is_some());
        }
        PageId::Integrations => super::integrations::ensure_scanned(app),
        PageId::Updates => super::updates::ensure_method_detected(app),
        _ => {}
    }
}

fn on_search_escape(app: &mut App, tx: &mut Tx) -> bool {
    if app.settings_dialog.search_popover_open {
        app.settings_dialog.search_popover_open = false;
        tx.focus(super::COMPACT_SEARCH_KEY, true);
        return true;
    }
    super::close_settings(app);
    true
}

pub(super) type NumberFieldAccess = (
    fn(&App) -> &NumberFieldState,
    fn(&mut App) -> &mut NumberFieldState,
);
pub(super) type PickHandler = Rc<dyn Fn(&mut App, &mut Tx)>;
pub(super) type SegmentChoice = (String, bool, PickHandler);

pub(super) fn number_field(
    key: &'static str,
    label_key: &'static str,
    access: NumberFieldAccess,
    on_commit: fn(&mut App, f64, &mut Tx),
) -> NumberField<App> {
    NumberField::new(key, access.0, access.1)
        .label(tr(label_key))
        .on_change(on_commit)
}

pub(super) fn mix_srgb(base: Color, other: Color, t: f32) -> Color {
    let ch = |a: f32, b: f32| {
        let sa = rune::color::srgb_encode(a);
        let sb = rune::color::srgb_encode(b);
        rune::color::srgb_decode(sa + (sb - sa) * t)
    };
    Color {
        r: ch(base.r, other.r),
        g: ch(base.g, other.g),
        b: ch(base.b, other.b),
        a: base.a + (other.a - base.a) * t,
    }
}

pub(crate) fn card_surface(look: &Look) -> Color {
    let base = mix_srgb(
        look.transparency.opaque(look.kit.c.bg_base),
        look.fill.muted,
        0.25,
    );
    if look.transparency.enabled {
        Color {
            a: (look.transparency.raised_alpha * 0.65).clamp(0.35, 0.88),
            ..base
        }
    } else {
        base
    }
}

pub(crate) fn panel_border(look: &Look) -> Color {
    let border = look.kit.c.std_border;
    look.kit.alpha(border, border.a * 0.55)
}

pub(super) fn control_border(look: &Look) -> Color {
    let border = look.kit.c.std_border;
    look.kit.alpha(border, border.a * 0.90)
}

pub(super) fn first_section_heading(
    ctx: PageCtx<'_>,
    section_key: &str,
    heading: &str,
) -> Option<El> {
    heading_with_top(ctx, section_key, heading, 0.0)
}

pub(super) fn section_heading(ctx: PageCtx<'_>, section_key: &str, heading: &str) -> Option<El> {
    heading_with_top(ctx, section_key, heading, 30.0)
}

fn heading_with_top(
    ctx: PageCtx<'_>,
    section_key: &str,
    heading: &str,
    top_pad: f32,
) -> Option<El> {
    debug_assert_eq!(
        super::search_index::section_heading(section_key),
        Some(heading),
        "section heading {section_key:?} must stay in sync with search_index::section_heading"
    );
    if !ctx.search.shows_section(ctx.app, section_key) {
        return None;
    }
    let look = &ctx.app.look;
    Some(
        text(tr(heading))
            .font(fonts::heading(look))
            .color(look.kit.c.text_muted)
            .px(4.0)
            .pt(top_pad)
            .pb(10.0),
    )
}

pub(super) fn group_card(look: &Look, rows: Vec<Option<El>>) -> Option<El> {
    let visible: Vec<El> = rows.into_iter().flatten().collect();
    if visible.is_empty() {
        return None;
    }
    let border = panel_border(look);
    let mut card = col()
        .w_full()
        .min_w(0.0)
        .radius(look.round(10.0))
        .fill(card_surface(look))
        .border(1.0, border)
        .border_layout();
    for (idx, item) in visible.into_iter().enumerate() {
        card = card.child(if idx > 0 {
            under_divider(border, item)
        } else {
            item
        });
    }
    Some(card)
}

/// A card row below another: the line between them takes its own pixel, as GTK's border did.
pub(super) fn under_divider(border: Color, item: El) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], border)
        .border_layout()
        .child(item)
}

pub(super) struct RowSpec<'a> {
    pub(super) key: &'a str,
    pub(super) title: &'a str,
    pub(super) description: &'a str,
    pub(super) note: Option<&'a str>,
    pub(super) indented: bool,
    pub(super) disabled: bool,
}

impl<'a> RowSpec<'a> {
    pub(super) const fn new(key: &'a str, title: &'a str, description: &'a str) -> Self {
        Self {
            key,
            title,
            description,
            note: None,
            indented: false,
            disabled: false,
        }
    }

    pub(super) const fn note(mut self, note: Option<&'a str>) -> Self {
        self.note = note;
        self
    }

    pub(super) const fn indented(mut self) -> Self {
        self.indented = true;
        self
    }

    pub(super) const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

pub(super) fn option_row(ctx: PageCtx<'_>, spec: RowSpec<'_>, control: El) -> Option<El> {
    if ctx.layout.compact_content {
        stacked_option_row(ctx, spec, control)
    } else {
        inline_option_row(ctx, spec, control)
    }
}

/// Option row for compact numeric controls that stay inline until `narrow_controls`.
pub(super) fn option_row_narrow(ctx: PageCtx<'_>, spec: RowSpec<'_>, control: El) -> Option<El> {
    if ctx.layout.narrow_controls {
        stacked_option_row(ctx, spec, control)
    } else {
        inline_option_row(ctx, spec, control)
    }
}

fn build_row_copy(ctx: PageCtx<'_>, spec: &RowSpec<'_>, stacked: bool) -> El {
    let look = &ctx.app.look;
    let c = &look.kit.c;
    let title_str = translated(spec.title);
    let desc_str = translated(spec.description);
    let mut title_line = row().gap(8.0).items_center();
    if spec.indented {
        title_line = title_line.child(
            icon(
                look.icon(IconName::CornerDownRight),
                fonts::icon_size(look, 18.0),
            )
            .color(look.kit.alpha(c.icon_accent, 0.45))
            .a11y_hidden(),
        );
    }
    title_line = title_line.child(
        ctx.search
            .title(ctx.app, look, &title_str, fonts::title(look)),
    );
    if spec.disabled {
        title_line = title_line.layer_opacity(DISABLED_TITLE_OPACITY);
    }
    let mut copy = if stacked {
        col().w_full().min_w(0.0).gap(2.0)
    } else {
        col().grow(1.0).min_w(0.0).gap(2.0)
    }
    .child(title_line);
    if !desc_str.is_empty() {
        copy = copy.child(
            text(desc_str)
                .font(fonts::description(look))
                .color(c.text_muted)
                .wrap(),
        );
    }
    if let Some(extra) = spec.note.filter(|s| !s.is_empty()) {
        copy = copy.child(
            text(tr(extra))
                .font(fonts::description(look))
                .color(c.text_muted)
                .wrap(),
        );
    }
    copy
}

fn inline_option_row(ctx: PageCtx<'_>, spec: RowSpec<'_>, control: El) -> Option<El> {
    laid_option_row(ctx, spec, (None, control), false)
}

fn stacked_option_row(ctx: PageCtx<'_>, spec: RowSpec<'_>, control: El) -> Option<El> {
    laid_option_row(ctx, spec, (None, control), true)
}

/// A compact numeric control's row, with `hint` under its description.
pub(super) fn option_row_narrow_hinted(
    ctx: PageCtx<'_>,
    spec: RowSpec<'_>,
    hint: El,
    control: El,
) -> Option<El> {
    laid_option_row(ctx, spec, (Some(hint), control), ctx.layout.narrow_controls)
}

fn laid_option_row(
    ctx: PageCtx<'_>,
    spec: RowSpec<'_>,
    (hint, control): (Option<El>, El),
    stacked: bool,
) -> Option<El> {
    if !ctx.search.shows_row(ctx.app, spec.key) {
        return None;
    }
    let copy = build_row_copy(ctx, &spec, stacked).children(hint.map(|hint| hint.pt(6.0)));
    let line = if stacked {
        col()
            .child(copy)
            .child(col().w_full().min_w(0.0).child(control))
    } else {
        row().items_center().child(copy).child(control)
    };
    let line = line
        .w_full()
        .min_w(0.0)
        .padding(ctx.layout.row_padding())
        .pl(ctx.layout.row_start_padding(spec.indented))
        .gap(16.0);
    ctx.search.row(ctx.app, &ctx.app.look, spec.key, line)
}

pub(super) fn switch_row(
    ctx: PageCtx<'_>,
    spec: RowSpec<'_>,
    checked: bool,
    on_toggle: impl Fn(&mut App, bool, &mut Tx) + 'static,
) -> Option<El> {
    if !ctx.search.shows_row(ctx.app, spec.key) {
        return None;
    }
    let title_str = translated(spec.title);
    let desc_str = translated(spec.description);
    let switch_key = format!("settings-switch-{}", spec.key);
    let mut toggle = Switch::new(checked)
        .label(title_str)
        .disabled(spec.disabled)
        .on_toggle_tx(move |app: &mut App, tx: &mut Tx| {
            on_toggle(app, !checked, tx);
        });
    if !desc_str.is_empty() {
        toggle = toggle.description(desc_str);
    }
    inline_option_row(ctx, spec, toggle.build(&ctx.app.look).key(switch_key))
}

pub(super) fn pref_switch(
    ctx: PageCtx<'_>,
    spec: RowSpec<'_>,
    checked: bool,
    write: fn(&mut Preferences, bool),
) -> Option<El> {
    switch_row(ctx, spec, checked, move |app, on, _| {
        shell::saved(app).change(|s| write(s, on));
    })
}

pub(super) struct ChoiceOption {
    pub(super) label: String,
    pub(super) subtitle: Option<String>,
    pub(super) selected: bool,
    pub(super) on_pick: PickHandler,
}

impl ChoiceOption {
    pub(super) fn new(
        label: impl Into<String>,
        selected: bool,
        on_pick: impl Fn(&mut App, &mut Tx) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            subtitle: None,
            selected,
            on_pick: Rc::new(on_pick),
        }
    }

    pub(super) fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }
}

pub(super) struct ChoiceSpec<'a> {
    pub(super) id: &'static str,
    pub(super) title: &'a str,
    pub(super) current: String,
    pub(super) disabled: bool,
    pub(super) options: Vec<ChoiceOption>,
}

struct PopupSpec<'a> {
    id: &'static str,
    title: &'a str,
    anchor_key: &'a str,
    options: Vec<ChoiceOption>,
}

/// A dropdown face's fill, border and ink. GTK draws an open one as it rests.
fn choice_colors(look: &Look, disabled: bool) -> (Color, Color, Color) {
    let c = &look.kit.c;
    if disabled {
        (c.surface_disabled, c.border_disabled, c.text_muted)
    } else {
        (look.fill.muted, control_border(look), c.text_base)
    }
}

/// How wide a dropdown's closed face is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChoiceWidth {
    /// At least GTK's 160 px.
    Roomy,
    /// The whole row, once the content reflows.
    Stretched,
    /// Its label and chevron only.
    Fitted,
}

impl ChoiceWidth {
    pub(super) const fn for_layout(layout: ResponsiveLayout) -> Self {
        if layout.compact_content {
            Self::Stretched
        } else {
            Self::Roomy
        }
    }
}

pub(super) fn choice_menu(ctx: PageCtx<'_>, spec: ChoiceSpec<'_>, menu_layer: &mut Vec<El>) -> El {
    choice_menu_sized(ctx, spec, ChoiceWidth::for_layout(ctx.layout), menu_layer)
}

/// A dropdown that sits beside another in one row: as wide as its label once the content reflows.
pub(super) fn choice_menu_in_group(
    ctx: PageCtx<'_>,
    spec: ChoiceSpec<'_>,
    menu_layer: &mut Vec<El>,
) -> El {
    let width = if ctx.layout.compact_content {
        ChoiceWidth::Fitted
    } else {
        ChoiceWidth::Roomy
    };
    choice_menu_sized(ctx, spec, width, menu_layer)
}

fn choice_menu_sized(
    ctx: PageCtx<'_>,
    spec: ChoiceSpec<'_>,
    compact: ChoiceWidth,
    menu_layer: &mut Vec<El>,
) -> El {
    let app = ctx.app;
    let id = spec.id;
    let is_open = !spec.disabled && app.settings_dialog.open_choice == Some(id);
    let title = tr(spec.title);
    let toggle_key = format!("settings-choice-{id}-toggle");
    let first_opt_key = format!("settings-choice-{id}-opt-0");
    let toggle = choice_toggle_button(
        &app.look,
        (&title, &spec.current, id),
        (compact, spec.disabled, is_open),
        &first_opt_key,
    );
    if is_open {
        let popup = PopupSpec {
            id,
            title: &title,
            anchor_key: &toggle_key,
            options: spec.options,
        };
        build_choice_popup(
            &app.look,
            &app.settings_dialog.choice_bar,
            popup,
            menu_layer,
        );
    }
    buttons::on_return(toggle_key, toggle)
}

/// The closed face of a dropdown: its value centred beside a chevron on a form control.
pub(super) fn choice_face(
    look: &Look,
    (title, current): (&str, &str),
    (width, disabled, is_open): (ChoiceWidth, bool, bool),
) -> El {
    let c = &look.kit.c;
    let (fill, border, ink) = choice_colors(look, disabled);
    let mut label = text(current.to_owned())
        .font(fonts::text(look))
        .color(ink)
        .a11y_hidden();
    // A growing box measures as empty, so only a stretched face can hold its value in one.
    let value = if width == ChoiceWidth::Stretched {
        label = label.truncate();
        vec![el().grow(1.0).min_w(0.0).center().child(label)]
    } else {
        vec![el().grow(1.0), label, el().grow(1.0)]
    };
    let face = row()
        .role("button")
        .label(title.to_owned())
        .description(current.to_owned())
        .checked(is_open)
        .min_h(fonts::text(look).line_height + 14.0)
        .px(12.0)
        .py(6.0)
        .gap(8.0)
        .items_center()
        .radius(look.round(8.0))
        .fill(fill)
        .border(1.0, border)
        .focus_ring(2.0, -2.0, c.border_focus)
        .focusable(!disabled)
        .disabled(disabled)
        .children(value)
        .child(
            icon(
                look.icon(IconName::ChevronDown),
                fonts::icon_size(look, 14.0),
            )
            .color(ink)
            .a11y_hidden(),
        );
    let face = match width {
        ChoiceWidth::Roomy => face.min_w(160.0),
        ChoiceWidth::Stretched => face.w_full().min_w(0.0),
        ChoiceWidth::Fitted => face,
    };
    if disabled {
        return face.layer_opacity(DISABLED_OPACITY);
    }
    lit_form_states(look, face.cursor(Cursor::Pointer))
}

fn choice_toggle_button(
    look: &Look,
    (title, current, id): (&str, &str, &'static str),
    (width, disabled, is_open): (ChoiceWidth, bool, bool),
    first_opt_key: &str,
) -> El {
    let toggle = choice_face(look, (title, current), (width, disabled, is_open));
    if disabled {
        return toggle;
    }
    let first_opt_key = first_opt_key.to_owned();
    let down_opt_key = first_opt_key.clone();
    let toggle = toggle.on_press(move |app: &mut App, tx: &mut Tx| {
        toggle_choice_popup(app, id, &first_opt_key, tx);
    });
    buttons::open_on_down(
        toggle,
        move |app: &App| app.settings_dialog.open_choice == Some(id),
        move |app: &mut App, tx: &mut Tx| open_choice_popup(app, id, &down_opt_key, true, tx),
    )
}

fn close_choice(app: &mut App) {
    app.settings_dialog.open_choice = None;
    app.settings_dialog.choice_bar.release();
}

fn open_choice_popup(
    app: &mut App,
    id: &'static str,
    first_opt_key: &str,
    show_ring: bool,
    tx: &mut Tx,
) {
    app.settings_dialog.search_popover_open = false;
    app.settings_dialog.font_picker.close();
    app.settings_dialog.updates.close_release_picker();
    app.settings_dialog.plugins.close_popovers();
    app.settings_dialog.choice_bar.release();
    app.settings_dialog.open_choice = Some(id);
    if !first_opt_key.is_empty() {
        tx.focus_when_shown(first_opt_key.to_owned(), show_ring);
    }
}

fn toggle_choice_popup(app: &mut App, id: &'static str, first_opt_key: &str, tx: &mut Tx) {
    if app.settings_dialog.open_choice == Some(id) {
        app.settings_dialog.search_popover_open = false;
        app.settings_dialog.font_picker.close();
        app.settings_dialog.updates.close_release_picker();
        close_choice(app);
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

fn build_choice_popup(
    look: &Look,
    choice_bar: &Bar,
    spec: PopupSpec<'_>,
    menu_layer: &mut Vec<El>,
) {
    let kit = &look.kit;
    let id = spec.id;
    let stops: Vec<String> = (0..spec.options.len())
        .map(|idx| format!("settings-choice-{id}-opt-{idx}"))
        .collect();
    let rows: Vec<El> = spec
        .options
        .into_iter()
        .enumerate()
        .map(|(idx, opt)| build_choice_option(look, &stops[idx], opt, spec.anchor_key))
        .collect();
    let scrolled = choice_scroll_list(look, choice_bar, id, rows);
    let anchor_for_dismiss = spec.anchor_key.to_owned();
    let anchor_for_keys = spec.anchor_key.to_owned();
    let body = col()
        .key(format!("settings-choice-{id}-menu"))
        .role("menu")
        .label(spec.title.to_owned())
        .min_w(196.0)
        .focus_return(spec.anchor_key.to_owned())
        .on_key_preview(commands::key_preview)
        .on_key(move |app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            choice_menu_key(app, ev, tx, (&stops, &anchor_for_keys))
        })
        .modal_tx(true, move |app: &mut App, tx: &mut Tx| {
            close_choice(app);
            tx.focus(anchor_for_dismiss.clone(), true);
        })
        .modal_wheel_outside(true)
        .child(scrolled);
    let surface = strata_kit::transparency::raised_popover(look, body, kit.radius.md)
        .border(1.0, look.transparency.frosted_border(kit.c.border_base));
    menu_layer.push(popover::anchored(
        kit,
        surface,
        spec.anchor_key,
        Placement::Bottom,
        look.space.xs,
    ));
}

fn choice_scroll_list(look: &Look, choice_bar: &Bar, id: &'static str, rows: Vec<El>) -> El {
    let inner = col()
        .w_full()
        .min_w(0.0)
        .pl(look.space.xs)
        .pr(look.space.lg)
        .pt(look.space.xs)
        .pb(look.space.md)
        .gap(look.space.xxs)
        .children(rows);
    let scroll_key = format!("settings-choice-{id}-scroll");
    let bar_key = format!("settings-choice-{id}-scrollbar");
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

fn build_choice_option(look: &Look, key: &str, opt: ChoiceOption, anchor_key: &str) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let check = look.icon(IconName::Check);
    let name = opt.label.clone();
    let sub = opt.subtitle.clone();
    let sub_for_a11y = opt.subtitle;
    let selected = opt.selected;
    let on_pick = opt.on_pick;
    let anchor = anchor_key.to_owned();
    let mut copy = col()
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(text(name).font(kit.ty.ui).color(c.text_base));
    if let Some(sub) = sub {
        copy = copy.child(
            text(sub)
                .font(fonts::description(look))
                .color(c.text_muted)
                .wrap()
                .a11y_hidden(),
        );
    }
    let item = row()
        .w_full()
        .min_h(look.frame.control)
        .px(look.space.sm)
        .py(look.space.xs)
        .gap(10.0)
        .items_center()
        .justify_between()
        .radius(kit.radius.sm);
    let mut item = menu_row_states(look, item)
        .focus_ring(2.0, -2.0, c.border_focus)
        .focusable(true)
        .role("menuitemradio")
        .label(opt.label)
        .checked(selected)
        .on_press(move |app: &mut App, tx: &mut Tx| {
            close_choice(app);
            on_pick(app, tx);
            tx.focus(anchor.clone(), true);
        })
        .child(copy)
        .children(selected.then(|| icon(check, 16.0).color(c.icon_accent).a11y_hidden()));
    if let Some(desc) = sub_for_a11y {
        item = item.description(desc);
    }
    buttons::on_return(key.to_owned(), item)
}

fn choice_menu_key(
    app: &mut App,
    ev: &KeyEvent,
    tx: &mut Tx,
    (stops, anchor): (&[String], &str),
) -> bool {
    let at_ctx = Situation::of(app, tx);
    let press = commands::read(app, ev, &at_ctx, tx).untyped();
    if press.is(ESCAPE_ANY) {
        close_choice(app);
        tx.focus(anchor.to_owned(), true);
        return true;
    }
    let Some(next) = next_choice_stop(&press, tx.focused(), stops) else {
        return false;
    };
    tx.focus(stops[next].clone(), true);
    true
}

pub(super) fn next_choice_stop(
    press: &strata_desktop::keys::KeyPress,
    focused: Option<&str>,
    stops: &[String],
) -> Option<usize> {
    let last = stops.len().checked_sub(1)?;
    let count = stops.len();
    let at = focused.and_then(|f| stops.iter().position(|stop| stop == f));
    Some(match choice_step(press)? {
        ChoiceStep::First => 0,
        ChoiceStep::Last => last,
        ChoiceStep::Next => at.map_or(0, |i| (i + 1) % count),
        ChoiceStep::Back => at.map_or(last, |i| (i + last) % count),
    })
}

#[derive(Clone, Copy)]
enum ChoiceStep {
    Next,
    Back,
    First,
    Last,
}

fn choice_step(press: &strata_desktop::keys::KeyPress) -> Option<ChoiceStep> {
    if press.is(DOWN) || press.is(FOCUS_NEXT) {
        Some(ChoiceStep::Next)
    } else if press.is(UP) || press.is(FOCUS_PREVIOUS) {
        Some(ChoiceStep::Back)
    } else if press.is(HOME_KEY) {
        Some(ChoiceStep::First)
    } else if press.is(END_KEY) {
        Some(ChoiceStep::Last)
    } else {
        None
    }
}

pub(super) struct SearchField {
    pub(super) key: &'static str,
    pub(super) clear_key: &'static str,
    pub(super) label: String,
    pub(super) edit: fn(&App) -> &TextEdit,
    pub(super) edit_mut: fn(&mut App) -> &mut TextEdit,
    /// A fixed width, or none to fill the row.
    pub(super) width: Option<f32>,
}

pub(super) fn search_clear_button(
    look: &Look,
    key: &'static str,
    on_press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    let kit = &look.kit;
    let clear = IconButton::new(look.icon(IconName::Close))
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("Clear search"))
        .on_press(on_press)
        .build(kit);
    let clear = clear_states(look, clear).focus_ring(2.0, -2.0, kit.c.border_focus);
    buttons::on_return(key, clear)
}

pub(super) fn finish_search_input(
    look: &Look,
    edit: &TextEdit,
    key: &'static str,
    input: TextInput,
) -> El {
    let kit = &look.kit;
    let mut field = input.build(&entry_kit(kit)).key(key);
    if !edit.focused && kit.forced.is_none() {
        let metrics = kit.metrics.field.unwrap_or_else(|| FieldMetrics::kit(kit));
        field = field
            .focus_within_ring(
                metrics.focus_width,
                metrics.focus_offset,
                kit.c.border_focus,
            )
            .focus_within_flat();
    }
    field
}

pub(super) fn search_field(app: &App, spec: SearchField) -> El {
    let look = &app.look;
    let edit = (spec.edit)(app);
    let (key, edit_mut) = (spec.key, spec.edit_mut);
    let font = fonts::text(look);
    let mut input = TextInput::new(edit)
        .label(spec.label.clone())
        .placeholder(spec.label)
        .text_style(font)
        .height(font.line_height + 14.0)
        .leading_icon(look.icon(IconName::Search))
        .leading_icon_size(fonts::icon_size(look, 16.0))
        .width(spec.width)
        .on_edit(edit_mut);
    if !edit.text.is_empty() {
        input = input.trailing(search_clear_button(look, spec.clear_key, move |app, tx| {
            edit_mut(app).replace_text("");
            tx.focus(key, true);
        }));
    }
    let mut field = finish_search_input(look, edit, key, input)
        .px(3.0)
        .radius(look.round(8.0))
        .fill(look.fill.muted)
        .border(1.0, control_border(look));
    if spec.width.is_none() {
        field = field.min_w(0.0);
    }
    field
}

pub(super) struct NamedSegment {
    pub(super) visible: String,
    pub(super) accessible: String,
    pub(super) active: bool,
    pub(super) on_pick: PickHandler,
}

pub(super) fn segmented_toggles(
    look: &Look,
    key_prefix: &str,
    group_label: Option<String>,
    choices: Vec<SegmentChoice>,
) -> El {
    let named = choices
        .into_iter()
        .map(|(label, active, on_pick)| NamedSegment {
            accessible: label.clone(),
            visible: label,
            active,
            on_pick,
        })
        .collect();
    segmented_toggles_named(look, key_prefix, group_label, named)
}

pub(super) fn segmented_toggles_named(
    look: &Look,
    key_prefix: &str,
    group_label: Option<String>,
    choices: Vec<NamedSegment>,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let count = choices.len().max(1);
    let keys: Vec<String> = (0..choices.len())
        .map(|idx| format!("{key_prefix}-{idx}"))
        .collect();
    let items: Vec<El> = choices
        .into_iter()
        .enumerate()
        .map(|(idx, seg)| {
            let (fill, ink) = if seg.active {
                (kit.alpha(c.bg_accent, 0.22), c.text_accent)
            } else {
                (Color::TRANSPARENT, c.text_muted)
            };
            let mut label = text(seg.visible)
                .font(fonts::text(look))
                .color(ink)
                .truncate()
                .a11y_hidden();
            if !seg.active {
                label = label.group_color(c.text_base);
            }
            let on_pick = seg.on_pick;
            let btn = row()
                .grid_cell(idx)
                .role("button")
                .label(seg.accessible)
                .checked(seg.active)
                .min_w(0.0)
                .min_h(SEGMENT_MIN_HEIGHT)
                .px(14.0)
                .py(SEGMENT_PAD_Y)
                .center()
                .radius(look.round(4.0))
                .fill(fill);
            let btn = segment_states(look, btn)
                .focusable(true)
                .focus_ring(2.0, -2.0, c.border_focus)
                .cursor(Cursor::Pointer)
                .child(label)
                .on_press(move |app: &mut App, tx: &mut Tx| on_pick(app, tx));
            buttons::on_return(keys[idx].clone(), btn)
        })
        .collect();
    let mut bar = segment_track(look, count)
        .key(key_prefix.to_owned())
        .children(items);
    if let Some(label) = group_label {
        bar = bar.role("group").label(label);
    }
    buttons::horizontal_arrows::<App>(bar, keys)
}

const SEGMENT_MIN_HEIGHT: f32 = 30.0;
const SEGMENT_PAD_Y: f32 = 3.0;
const SEGMENT_TRACK_INSET: f32 = 2.0;

/// How tall [`segmented_toggles`] is, for a button that stands beside it.
pub(super) fn segmented_height(look: &Look) -> f32 {
    let segment = fonts::text(look).line_height + 2.0 * SEGMENT_PAD_Y;
    segment.max(SEGMENT_MIN_HEIGHT) + 2.0 * (SEGMENT_TRACK_INSET + 1.0)
}

/// The bordered track the segments sit in, two pixels inside its border.
fn segment_track(look: &Look, count: usize) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    row()
        .equal_columns(count)
        .padding(SEGMENT_TRACK_INSET)
        .radius(kit.radius.md)
        .fill(kit.alpha(c.bg_base, 0.25))
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.45))
        .border_layout()
}

fn index_changed(current: &SearchIndex, fresh: &SearchIndex, same_locale: bool) -> bool {
    !same_locale || fresh.pages != current.pages || fresh.rows != current.rows
}

pub(super) fn sync_search_index_if_needed(
    index: &mut SearchIndex,
    stamp: &mut super::search_index::IndexStamp,
    inputs: super::search_index::IndexInputs<'_>,
) {
    let now_locale = rust_i18n::locale().to_string();
    if stamp.matches(&now_locale, &inputs) {
        return;
    }
    let fresh = super::search_index::build_index(
        index.revision,
        inputs.avail,
        inputs.keymap,
        inputs.catalog.map(Rc::as_ref),
        inputs.plugins.map(|list| list.as_slice()),
    );
    let same_locale = stamp.locale() == now_locale;
    if index_changed(index, &fresh, same_locale) {
        let mut updated = fresh;
        updated.revision = index.revision + 1;
        *index = updated;
    }
    *stamp = super::search_index::IndexStamp::new(
        now_locale,
        inputs.avail,
        Some(Rc::clone(inputs.keymap)),
        inputs.catalog.cloned(),
        inputs.plugins_revision,
    );
}
