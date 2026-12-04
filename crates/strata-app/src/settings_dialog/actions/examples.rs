// SPDX-License-Identifier: MIT

use crate::settings_dialog::fonts;
use rune::{Color, Cursor, El, KeyEvent, ScrollSpec, TextEdit, Tx, col, icon, row, text};
use rune_kit::{Placement, TextInput, popover};
use strata_components::scroll::Bar;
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
        bounded_scroll_with_bar, category_chip_colors, category_chip_states, finish_search_input,
        menu_row_states, search_clear_button, settings_bar_look,
    },
};

pub(super) const EXAMPLES_BTN_KEY: &str = "settings-action-editor-library";
pub(super) const EXAMPLES_SEARCH_KEY: &str = "settings-action-library-search";
const EXAMPLES_CLEAR_KEY: &str = "settings-action-library-clear";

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
        .on_press_tx(|app: &mut App, tx: &mut Tx| toggle_popover(app, tx));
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
    let query = session.examples_query.text.to_lowercase();
    let visible: Vec<&'static ActionExample> = ACTION_EXAMPLES
        .iter()
        .filter(|example| matches(example, &query, session.examples_category))
        .collect();
    let first_match = visible.first().copied();
    let mut body = col()
        .key("settings-action-library-popover")
        .role("dialog")
        .label(tr("Script library"))
        .w(440.0)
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
        Placement::Bottom,
        look.space.xs,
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

fn search_bar(
    look: &Look,
    edit: &TextEdit,
    divider: Color,
    first_match: Option<&'static ActionExample>,
) -> El {
    let label = tr("Search templates");
    let mut input = TextInput::new(edit)
        .label(label.clone())
        .placeholder(label)
        .width(None)
        .on_edit(|app: &mut App| {
            &mut app
                .settings_dialog
                .actions
                .editor
                .as_mut()
                .expect("editor open")
                .examples_query
        })
        .on_change(|app: &mut App, _| {
            if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
                editor.pending_example = None;
            }
        })
        .on_key(move |app: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            popover_key(app, ev, tx, first_match)
        });
    if !edit.text.is_empty() {
        input = input.trailing(search_clear_button(look, EXAMPLES_CLEAR_KEY, |app, tx| {
            if let Some(editor) = app.settings_dialog.actions.editor.as_mut() {
                editor.examples_query.replace_text("");
                editor.pending_example = None;
            }
            tx.focus(EXAMPLES_SEARCH_KEY, true);
        }));
    }
    row()
        .w_full()
        .padding(6.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], divider)
        .child(
            finish_search_input(look, edit, EXAMPLES_SEARCH_KEY, input)
                .grow(1.0)
                .min_w(0.0),
        )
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
        .children(chips)
}

fn category_chip(look: &Look, name: &'static str, active: bool) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let (fill, border, ink) = category_chip_colors(look, active);
    let label = tr(name);
    let radius = look.round(14.0).min(11.0);
    let chip = row()
        .role("button")
        .label(label.clone())
        .checked(active)
        .min_h(22.0)
        .px(9.0)
        .center()
        .radius(radius)
        .fill(fill)
        .border(1.0, border);
    let chip = category_chip_states(look, chip, active)
        .focusable(true)
        .focus_ring(2.0, -2.0, c.border_focus)
        .cursor(Cursor::Pointer)
        .child(
            text(label)
                .font(fonts::description(look))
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
    let mut inner = col()
        .w_full()
        .min_w(0.0)
        .pl(6.0)
        .pr(12.0)
        .pt(6.0)
        .pb(10.0)
        .gap(4.0);
    if visible.is_empty() {
        inner = inner.child(
            text(tr("No templates match your search."))
                .font(fonts::description(look))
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
    let note = |copy: String| {
        text(copy)
            .font(fonts::description(look))
            .color(c.text_muted)
            .wrap()
            .a11y_hidden()
    };
    let content = col()
        .w_full()
        .gap(4.0)
        .child(template_row_heading(look, &name, example.runtime().label()))
        .child(note(tr(example.description)))
        .child(note(inputs.clone()))
        .child(note(req_line));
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
        .on_press_tx(move |app: &mut App, tx: &mut Tx| pick_example(app, example, tx));
    buttons::on_return(example_key(example), btn)
}

fn template_row_heading(look: &Look, name: &str, runtime_label: &str) -> El {
    let kit = &look.kit;
    let c = &kit.c;
    let badge = row()
        .px(5.0)
        .py(1.0)
        .radius(look.round(4.0))
        .border(1.0, kit.alpha(c.std_border, c.std_border.a * 0.40))
        .child(
            text(runtime_label.to_owned())
                .font(fonts::description(look))
                .color(c.text_muted)
                .a11y_hidden(),
        );
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(
            text(name.to_owned())
                .font(fonts::title(look))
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
    .on_press_tx(move |app: &mut App, tx: &mut Tx| apply_confirmed(app, pending, tx));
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
        .join(" ")
        .to_lowercase();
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
