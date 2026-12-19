// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use rune::{Color, Cursor, El, KeyEvent, ScrollSpec, TextEdit, Tx, col, icon, row, text};
use rune_kit::{Placement, popover};
use strata_components::controls::text_field::text_input;
use strata_components::{
    contract::search_fold,
    dialog::form::{self, EntryState},
    scroll::Bar,
};
use strata_core::{
    i18n::tr,
    model::action::examples::{ACTION_EXAMPLES, ActionExample},
};
use strata_desktop::keys::bindings::{DOWN, ENTER, ESCAPE_ANY};
use strata_kit::{icons::IconName, look::Look};

use super::editor::EditorSession;
use crate::{
    App, buttons,
    commands::{self, Situation},
    settings_dialog::controls::{
        PRESS_SCALE, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET, action_states,
        bounded_scroll_with_bar, category_chip_colors, category_chip_states, menu_row_states,
        search_clear_button, settings_bar_look,
    },
};

pub(super) const EXAMPLES_BTN_KEY: &str = "settings-action-editor-library";
pub(super) const EXAMPLES_SEARCH_KEY: &str = "settings-action-library-search";
const EXAMPLES_CLEAR_KEY: &str = "settings-action-library-clear";

/// `min-width: 440px` inside the popover's 1 px border.
const POPOVER_WIDTH: f32 = 442.0;
const SEARCH_PAD: f32 = 6.0;
/// The search entry's `padding-left: calc(1em + 24px)`, around its 15 px glyph.
const SEARCH_ICON: f32 = 15.0;
const SEARCH_ICON_INSET: f32 = 3.0;
const SEARCH_TEXT_GAP: f32 = 10.0;
const SEARCH_ICON_ALPHA: f32 = 0.65;
const CHIP_MIN_H: f32 = 22.0;
const CHIP_RADIUS: f32 = 14.0;
const LIST_PAD: f32 = 6.0;
/// The dialog's `.settings-option-description` size, which outranks `.action-library-requirements`.
const NOTE_EM: f32 = 0.88;
const BADGE_EM: f32 = 0.75;

pub(super) fn library_button(look: &Look, open: bool) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let glyph = look
        .icon_named("strata-library")
        .unwrap_or_else(|| look.icon(IconName::FileCode));
    let (fill, border, ink) = if open {
        (kit.alpha(c.bg_accent, 0.22), c.border_active, c.text_accent)
    } else {
        (
            Color::TRANSPARENT,
            kit.alpha(c.std_border, c.std_border.a * 0.54),
            c.text_base,
        )
    };
    let btn = row()
        .role("button")
        .label(tr("Library"))
        .description(tr("Choose a bundled script template"))
        .checked(open)
        .min_h(26.0)
        .px(10.0)
        .py(4.0)
        .gap(6.0)
        .items_center()
        .radius(look.round(5.0))
        .fill(fill)
        .border(1.0, border);
    // Open, GTK keeps the pressed look and lights nothing more on hover.
    let btn = if open {
        btn.press_scale(PRESS_SCALE)
    } else {
        action_states(look, btn).press_color(c.text_accent)
    };
    let btn = btn
        .focusable(true)
        .focus_ring(2.0, 1.0, kit.alpha(c.border_focus, 0.50))
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 15.0).color(c.icon_accent).a11y_hidden())
        .child(text(tr("Library")).font(kit.ty.ui).color(ink).a11y_hidden())
        .on_press(|app: &mut App, tx: &mut Tx| toggle_popover(app, tx));
    let btn = buttons::open_on_down(
        btn,
        |app: &App| {
            app.settings_dialog
                .actions
                .editor
                .as_ref()
                .is_none_or(|editor| editor.examples_open)
        },
        |app: &mut App, tx: &mut Tx| open_popover(app, true, tx),
    );
    buttons::on_return(EXAMPLES_BTN_KEY, btn)
}

fn open_popover(app: &mut App, show_ring: bool, tx: &mut Tx) {
    let Some(editor) = app.settings_dialog.actions.editor.as_mut() else {
        return;
    };
    editor.examples_open = true;
    editor.pending_example = None;
    let len = editor.examples_query.text.len();
    editor.examples_query.set_selection(0, len);
    tx.focus_when_shown(EXAMPLES_SEARCH_KEY, show_ring);
}

fn toggle_popover(app: &mut App, tx: &mut Tx) {
    let is_open = app
        .settings_dialog
        .actions
        .editor
        .as_ref()
        .is_some_and(|editor| editor.examples_open);
    if is_open {
        if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
            editor.examples_open = false;
            editor.pending_example = None;
            editor.examples_bar.release();
        }
    } else {
        open_popover(app, tx.focus_visible() || tx.by_keys(), tx);
    }
}

pub(super) fn close_popover(app: &mut App, tx: &mut Tx) {
    if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
        editor.examples_open = false;
        editor.examples_bar.release();
        editor.pending_example = None;
        editor.examples_query.focused = false;
    }
    tx.focus(EXAMPLES_BTN_KEY, true);
}

pub(super) fn build_popover(look: &Look, session: &EditorSession, layer: &mut Vec<El>) {
    if !session.examples_open {
        return;
    }
    let kit = &look.kit;
    let c = &kit.c;
    let divider = kit.alpha(c.std_border, c.std_border.a * 0.35);
    let query = search_fold(&session.examples_query.text);
    let visible: Vec<&'static ActionExample> = ACTION_EXAMPLES
        .iter()
        .filter(|example| matches(example, &query, session.examples_category))
        .collect();
    let first_match = visible.first().copied();
    let mut body = col()
        .key("settings-action-library-popover")
        .role("dialog")
        .label(tr("Script library"))
        .w(POPOVER_WIDTH)
        .focus_return(EXAMPLES_BTN_KEY)
        .on_key_preview(commands::key_preview)
        .on_key(move |app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            popover_key(app, ev, tx, first_match)
        })
        .modal_tx(true, close_popover)
        .modal_wheel_outside(true)
        .child(search_bar(
            look,
            &session.examples_query,
            divider,
            first_match,
        ))
        .child(category_bar(look, session.examples_category, divider))
        .child(template_list(look, &session.examples_bar, &visible));
    if let Some(pending) = session.pending_example {
        body = body.child(replace_confirmation(look, pending, divider));
    }
    let surface = strata_kit::transparency::raised_popover(look, body, look.round(9.0));
    layer.push(popover::anchored(
        kit,
        surface,
        EXAMPLES_BTN_KEY,
        Placement::BottomEnd,
        0.0,
    ));
}

fn popover_key(
    app: &mut App,
    ev: &KeyEvent,
    tx: &mut Tx,
    first_match: Option<&'static ActionExample>,
) -> bool {
    let at = Situation::of(app, tx);
    let press = commands::read(app, ev, &at, tx).untyped();
    if press.is(ESCAPE_ANY) {
        close_popover(app, tx);
        return true;
    }
    let search_focused = app
        .settings_dialog
        .actions
        .editor
        .as_ref()
        .is_some_and(|editor| editor.examples_query.focused);
    if search_focused {
        if press.is(ENTER) {
            if let Some(example) = first_match {
                pick_example(app, example, tx);
            }
            return true;
        }
        if press.is(DOWN) {
            if let Some(example) = first_match {
                tx.focus(example_key(example), true);
            }
            return true;
        }
    }
    false
}

/// GTK's `.action-library-search`: a Settings search entry drawn without its box until focused.
fn search_input(look: &Look, edit: &TextEdit, first_match: Option<&'static ActionExample>) -> El {
    let c = &look.kit.c;
    let label = tr("Search templates");
    text_input(edit, form::entry_font(look))
        .single_line()
        .key(EXAMPLES_SEARCH_KEY)
        .label(label.clone())
        .placeholder(label, c.text_faint)
        .color(c.text_base)
        .caret(c.bg_accent, c.bg_accent)
        .selection_style(form::entry_selection(look))
        .spellcheck(false)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .on_edit(|app: &mut App| {
            &mut app
                .settings_dialog
                .actions
                .editor
                .as_mut()
                .expect("editor open")
                .examples_query
        })
        .on_input_change(|app: &mut App, _: &mut Tx| {
            if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
                editor.pending_example = None;
            }
        })
        .on_input_key(move |app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            popover_key(app, ev, tx, first_match)
        })
}

fn search_bar(
    look: &Look,
    edit: &TextEdit,
    divider: Color,
    first_match: Option<&'static ActionExample>,
) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let input = search_input(look, edit, first_match);
    let mut inner = row()
        .key("settings-action-library-search-frame")
        .items_center()
        .gap(SEARCH_TEXT_GAP)
        .min_w(0.0)
        .child(
            icon(look.icon(IconName::Search), SEARCH_ICON)
                .color(kit.alpha(c.text_base, SEARCH_ICON_ALPHA))
                .ml(SEARCH_ICON_INSET)
                .a11y_hidden(),
        )
        .child(input);
    if !edit.text.is_empty() {
        inner = inner.child(search_clear_button(look, EXAMPLES_CLEAR_KEY, |app, tx| {
            if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
                editor.examples_query.replace_text("");
                editor.pending_example = None;
            }
            tx.focus(EXAMPLES_SEARCH_KEY, true);
        }));
    }
    let state = EntryState {
        focused: edit.focused,
        invalid: false,
        disabled: false,
    };
    let mut field = form::entry_frame(look, inner, state).fill(Color::TRANSPARENT);
    if !edit.focused {
        field = field.border(1.0, Color::TRANSPARENT);
    }
    row()
        .w_full()
        .padding(SEARCH_PAD)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], divider)
        .border_layout()
        .child(field)
}

fn category_bar(look: &Look, active: &'static str, divider: Color) -> El {
    let mut categories = vec!["All"];
    for example in ACTION_EXAMPLES {
        if !categories.contains(&example.category) {
            categories.push(example.category);
        }
    }
    let chips: Vec<El> = categories
        .into_iter()
        .map(|name| category_chip(look, name, name == active))
        .collect();
    row()
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(6.0)
        .flex_wrap()
        .border_sides([0.0, 0.0, 1.0, 0.0], divider)
        .border_layout()
        .children(chips)
}

fn category_chip(look: &Look, name: &'static str, active: bool) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (fill, border, ink) = category_chip_colors(look, active);
    let label = tr(name);
    let chip = row()
        .role("button")
        .label(label.clone())
        .checked(active)
        .min_h(CHIP_MIN_H + 2.0)
        .px(9.0)
        .center()
        .radius(look.round(CHIP_RADIUS))
        .fill(fill)
        .border(1.0, border)
        .border_layout();
    let chip = category_chip_states(look, chip, active)
        .focusable(true)
        .focus_ring(2.0, -2.0, c.border_focus)
        .cursor(Cursor::Pointer)
        .child(
            text(label)
                .font(form::entry_font(look))
                .color(ink)
                .group_color(c.text_base)
                .a11y_hidden(),
        )
        .on_press(move |app: &mut App| {
            if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
                editor.examples_category = name;
                editor.pending_example = None;
            }
        });
    buttons::on_return(format!("settings-action-library-cat-{name}"), chip)
}

fn template_list(look: &Look, bar: &Bar, visible: &[&'static ActionExample]) -> El {
    let mut inner = col().w_full().min_w(0.0).padding(LIST_PAD).gap(4.0);
    if visible.is_empty() {
        inner = inner.child(
            text(tr("No templates match your search."))
                .font(form::font(look, NOTE_EM))
                .color(look.kit.c.text_muted)
                .padding(8.0)
                .wrap(),
        );
    } else {
        for &example in visible {
            inner = inner.child(template_row(look, example));
        }
    }
    let viewport = col()
        .key("settings-action-library-list")
        .w_full()
        .max_h(270.0)
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(bar.watch())
        .child(inner);
    bounded_scroll_with_bar(
        viewport,
        bar,
        (
            "settings-action-library-scrollbar",
            "settings-action-library-list",
        ),
        settings_bar_look(look, SCROLLBAR_EDGE_INSET, SCROLLBAR_END_INSET),
    )
}

fn template_row(look: &Look, example: &'static ActionExample) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let name = tr(example.name);
    let inputs = tr(example.inputs);
    let requirement_text = tr(example.requirements);
    let req_line = rust_i18n::t!("Requires: %{value1}", value1 = requirement_text).into_owned();
    let note = |copy: String, em: f32| {
        text(copy)
            .font(form::font(look, em))
            .color(c.text_muted)
            .wrap()
            .a11y_hidden()
    };
    let content = col()
        .w_full()
        .gap(4.0)
        .child(template_row_heading(look, &name, example.runtime().label()))
        .child(note(tr(example.description), NOTE_EM))
        .child(note(inputs.clone(), NOTE_EM))
        .child(note(req_line, NOTE_EM));
    let btn = col()
        .role("button")
        .label(name)
        .description(format!("{requirement_text} · {inputs}"))
        .w_full()
        .px(8.0)
        .py(10.0)
        .radius(look.round(6.0));
    // GTK's template rows are menu rows that do not shrink when pressed.
    let btn = menu_row_states(look, btn)
        .press_scale(1.0)
        .focusable(true)
        .focus_ring(2.0, -2.0, c.border_focus)
        .cursor(Cursor::Pointer)
        .child(content)
        .on_press(move |app: &mut App, tx: &mut Tx| pick_example(app, example, tx));
    buttons::on_return(example_key(example), btn)
}

fn template_row_heading(look: &Look, name: &str, runtime_label: &str) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let badge = row()
        .px(5.0)
        .radius(look.round(4.0))
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.40))
        .border_layout()
        .child(
            text(runtime_label.to_owned())
                .font(form::font(look, BADGE_EM))
                .color(c.text_muted)
                .a11y_hidden(),
        );
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            text(name.to_owned())
                .font(form::entry_font(look))
                .color(c.text_base)
                .grow(1.0)
                .a11y_hidden(),
        )
        .child(badge)
}

fn replace_confirmation(look: &Look, pending: &'static ActionExample, divider: Color) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let question = rust_i18n::t!(
        "Replace your %{value1} draft with %{value2}? Code can be undone in the editor.",
        value1 = pending.runtime().label(),
        value2 = tr(pending.name)
    )
    .into_owned();
    let keep = small_button(look, "settings-action-library-keep", tr("Keep draft")).on_press(
        |app: &mut App| {
            if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
                editor.pending_example = None;
            }
        },
    );
    let replace = small_button(
        look,
        "settings-action-library-replace",
        tr("Replace script"),
    )
    .on_press(move |app: &mut App, tx: &mut Tx| apply_confirmed(app, pending, tx));
    col()
        .key("settings-action-library-confirm")
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], divider)
        .child(
            text(question)
                .font(fonts::description(look))
                .color(c.text_muted)
                .wrap(),
        )
        .child(
            row()
                .w_full()
                .justify_end()
                .gap(8.0)
                .child(keep)
                .child(replace),
        )
}

/// GTK's outlined action button, which both of the draft prompt's answers are.
fn small_button(look: &Look, key: &'static str, label: String) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let btn = row()
        .role("button")
        .label(label.clone())
        .min_h(26.0)
        .px(10.0)
        .py(4.0)
        .center()
        .radius(look.round(5.0))
        .fill(Color::TRANSPARENT)
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.54));
    let btn = action_states(look, btn)
        .press_color(c.text_accent)
        .focusable(true)
        .focus_ring(2.0, 1.0, kit.alpha(c.border_focus, 0.50))
        .cursor(Cursor::Pointer)
        .child(text(label).font(kit.ty.ui).color(c.text_base).a11y_hidden());
    buttons::on_return(key, btn)
}

fn pick_example(app: &mut App, example: &'static ActionExample, tx: &mut Tx) {
    let replaces = app
        .settings_dialog
        .actions
        .editor
        .as_ref()
        .is_some_and(|editor| editor.replaces_draft(example.runtime()));
    if replaces {
        if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
            editor.pending_example = Some(example);
        }
        tx.focus_when_shown("settings-action-library-replace", true);
    } else {
        apply_confirmed(app, example, tx);
    }
}

fn apply_confirmed(app: &mut App, example: &'static ActionExample, tx: &mut Tx) {
    let later = app.settings_dialog.actions.later.downgrade();
    if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
        editor.apply_example(example, later);
        tx.focus_when_shown("field", true);
    }
}

pub(super) fn matches(example: &ActionExample, query: &str, category: &str) -> bool {
    if category != "All" && example.category != category {
        return false;
    }
    let fields = [
        example.name,
        example.description,
        example.requirements,
        example.category,
        example.inputs,
    ];
    // English stays searchable alongside the displayed language.
    let text = fields
        .iter()
        .flat_map(|field| [(*field).to_owned(), tr(field)])
        .chain([example.runtime().label().to_owned()])
        .collect::<Vec<_>>()
        .join(" ");
    let text = search_fold(&text);
    query.split_whitespace().all(|word| text.contains(word))
}

fn example_key(example: &ActionExample) -> String {
    let slug: String = example
        .name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("settings-action-library-item-{slug}")
}
