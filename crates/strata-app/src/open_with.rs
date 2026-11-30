// SPDX-License-Identifier: MIT

mod apps;
mod icons;
pub(crate) mod launch;
mod menu;
mod portal;
mod recent;
mod view;

#[cfg(test)]
mod tests;

use std::{cell::Cell, rc::Rc};

use gio::prelude::*;
use rune::{KeyEvent, Tx};
use strata_core::i18n::tr;
use strata_desktop::keys::{
    KeyPress, Map, Modifiers,
    bindings::{BACKSPACE, DOWN, ENTER, ESCAPE_ANY, OPEN_WITH, UP},
};
use strata_fs::app::BrowserEvent;

use crate::{
    App,
    commands::{self, Action, Holds, Keys, Situation, Stage},
    error_dialog::{self, Error},
    preview, shell,
    slots::{Later, Listener, Part, Place, Setup},
};

pub(crate) use launch::open_location_at;
pub(crate) use menu::{
    RefusalReport, cancel_target_lookup, open_selection_default, open_targets_in_view, prepare_menu,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenWithContext {
    Explicit,
    ActivationFallback,
}

impl OpenWithContext {
    pub(super) fn empty_message(self) -> &'static str {
        match self {
            Self::Explicit => "No compatible applications were found.",
            Self::ActivationFallback => "No application is registered for this file",
        }
    }
}

pub(super) struct ChooserSpec {
    pub(super) files: Vec<gio::File>,
    pub(super) content_types: Vec<String>,
    pub(super) choices: apps::Choices,
    pub(super) context: OpenWithContext,
}

pub(crate) struct OpenWith {
    later: Later<App>,
    icons: icons::IconStore,
    form: Option<view::Form>,
    open: bool,
    opened: u64,
    menu_generation: Rc<Cell<u64>>,
    menu_selection: Option<menu::MenuSelection>,
    folder_selection: Option<menu::FolderSelection>,
    target_generation: Rc<Cell<u64>>,
}

impl OpenWith {
    fn bump_menu_generation(&self) -> u64 {
        let next = self.menu_generation.get().wrapping_add(1);
        self.menu_generation.set(next);
        next
    }

    fn bump_target_generation(&self) -> u64 {
        let next = self.target_generation.get().wrapping_add(1);
        self.target_generation.set(next);
        next
    }

    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
}

impl Part for OpenWith {
    const PLACE: Place<App> = Place::Dialogs(view::build);

    fn new(setup: &Setup<'_>) -> Self {
        {
            let _startup = strata_core::util::ui_thread::allow(
                strata_core::util::ui_thread::Exception::Startup,
            );
            let _ = apps::uses_portal();
        }
        Self {
            later: setup.later.clone(),
            icons: icons::IconStore::default(),
            form: None,
            open: false,
            opened: 0,
            menu_generation: Rc::new(Cell::new(0)),
            menu_selection: None,
            folder_selection: None,
            target_generation: Rc::new(Cell::new(0)),
        }
    }

    fn poll(app: &mut App, _: f64, _: &mut Tx) -> bool {
        let settled = app.open_with.icons.take_settled();
        app.open_with.open && settled
    }

    fn listen(_: &Setup<'_>) -> Option<Listener<App>> {
        Some(Box::new(|event, browser, heard| {
            if browser.is_chooser_mode() {
                return;
            }
            if let BrowserEvent::OpenRequested { location } = event {
                let location = location.clone();
                heard.then(move |app: &mut App, tx: &mut Tx| {
                    let position = preview::prepare_handoff(app, &location, tx);
                    launch::open_location_at(app, &location, position);
                    shell::settle(app, tx);
                    true
                });
            }
        }))
    }

    fn keyboard(app: &App) -> Option<Holds> {
        let open_with = &app.open_with;
        let form = open_with.form.as_ref().filter(|_| open_with.open)?;
        Some(Holds::Modal {
            field: form.field_focused(),
        })
    }

    const COMMANDS: &'static [Action<App>] = &[Action::new("open-with", menu::command)
        .command(OPEN_WITH)
        .keys(&[
            Keys::at(Stage::DirectCommands, &[OPEN_WITH.in_map(Map::Default)])
                .when(|app, at| !shell::preferences(app).tenxer_mode && !at.text() && at.in_view()),
            Keys::at(Stage::FileCommands, &[OPEN_WITH.in_map(Map::Tenxer)])
                .when(|app, at| shell::preferences(app).tenxer_mode && !at.text() && at.in_view()),
        ])];
}

pub(super) fn foreign_modal_open(app: &App) -> bool {
    shell::parts(app).active().any(|part| {
        part.name != "open_with" && matches!((part.keyboard)(app), Some(Holds::Modal { .. }))
    })
}

pub(super) fn show_chooser(app: &mut App, spec: ChooserSpec) {
    if apps::uses_portal() {
        let always_ask = matches!(spec.context, OpenWithContext::Explicit);
        launch::launch_with_portal(spec.files, always_ask, app.open_with.later.clone());
        return;
    }
    let open_with = &mut app.open_with;
    open_with.opened += 1;
    let generation = open_with.opened;
    open_with.form = Some(view::Form::new(generation, spec));
    open_with.open = true;
}

fn cancel(app: &mut App) {
    app.open_with.open = false;
}

fn dismiss_by_escape_not_close(tx: &Tx, close_key: &str) -> bool {
    tx.by_keys() && tx.focused() != Some(close_key)
}

fn clear_search_and_focus(form: &mut view::Form, tx: &mut Tx) {
    let generation = form.generation;
    form.search.replace_text(String::new());
    form.search.focused = true;
    form.sync_selection();
    tx.focus(view::search_key(generation), true);
}

fn non_empty_search_form(open_with: &mut OpenWith) -> Option<&mut view::Form> {
    open_with
        .form
        .as_mut()
        .filter(|form| !form.search.text.is_empty())
}

fn dismiss_or_clear_search(app: &mut App, tx: &mut Tx, close_key: &str) {
    if dismiss_by_escape_not_close(tx, close_key)
        && let Some(form) = non_empty_search_form(&mut app.open_with)
    {
        clear_search_and_focus(form, tx);
        return;
    }
    app.open_with.open = false;
}

fn toggle_always_use(app: &mut App) {
    if let Some(form) = app.open_with.form.as_mut() {
        form.always_use = !form.always_use;
    }
}

fn search_changed(app: &mut App) {
    if let Some(form) = app.open_with.form.as_mut() {
        form.sync_selection();
    }
}

fn search_key_pressed(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let composing = app
        .open_with
        .form
        .as_ref()
        .is_some_and(|form| form.search.is_composing());
    if composing {
        return false;
    }
    let at = Situation::of(app, tx);
    let press = commands::read(app, ev, &at, tx).untyped();
    let Some(form) = app.open_with.form.as_mut() else {
        return false;
    };
    if press.is(ESCAPE_ANY) {
        return handle_search_escape(form, tx);
    }
    if press.is(DOWN) {
        return step_from_search(form, true, tx);
    }
    if press.is(UP) {
        return step_from_search(form, false, tx);
    }
    false
}

fn handle_search_escape(form: &mut view::Form, tx: &Tx) -> bool {
    if tx.key_repeat() {
        return true;
    }
    if form.search.text.is_empty() {
        return false;
    }
    form.search.replace_text(String::new());
    form.sync_selection();
    true
}

fn step_from_search(form: &mut view::Form, down: bool, tx: &mut Tx) -> bool {
    let generation = form.generation;
    if let Some(selected) = form.step_selection(down) {
        tx.scroll_into_view(view::row_key(generation, selected));
    }
    true
}

fn select_row(app: &mut App, index: usize, tx: &mut Tx) {
    if let Some(form) = app.open_with.form.as_mut() {
        let generation = form.generation;
        form.selected = Some(index);
        form.search.focused = false;
        tx.focus_when_shown(view::row_key(generation, index), false);
    }
}

fn activate_row(app: &mut App, index: usize) {
    if let Some(form) = app.open_with.form.as_mut() {
        form.selected = Some(index);
    }
    confirm_selected(app);
}

fn list_key_pressed(app: &mut App, index: usize, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let at = Situation::of(app, tx);
    let press = commands::read(app, ev, &at, tx).untyped();
    if press.is(ENTER) {
        if !tx.key_repeat() {
            submit(app, tx);
        }
        return true;
    }
    if press.is(ESCAPE_ANY) {
        return handle_list_escape(app, tx);
    }
    if press.is(DOWN) {
        return step_focused_row(app, index, true, tx);
    }
    if press.is(UP) {
        return step_focused_row(app, index, false, tx);
    }
    redirect_list_typing(app, &press, ev, tx)
}

fn handle_list_escape(app: &mut App, tx: &mut Tx) -> bool {
    if tx.key_repeat() {
        return true;
    }
    let Some(form) = app.open_with.form.as_mut() else {
        return false;
    };
    if form.search.text.is_empty() {
        return false;
    }
    clear_search_and_focus(form, tx);
    true
}

fn step_focused_row(app: &mut App, index: usize, down: bool, tx: &mut Tx) -> bool {
    let Some(form) = app.open_with.form.as_mut() else {
        return false;
    };
    let generation = form.generation;
    let visible = form.filtered_indices();
    let Some(pos) = visible.iter().position(|&idx| idx == index) else {
        return false;
    };
    if !down && pos == 0 {
        form.search.focused = true;
        tx.focus(view::search_key(generation), true);
        return true;
    }
    if let Some(next) = form.step_selection(down)
        && next != index
    {
        let key = view::row_key(generation, next);
        tx.focus_when_shown(key.clone(), true);
        tx.scroll_into_view(key);
    }
    true
}

fn redirect_list_typing(app: &mut App, press: &KeyPress, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(form) = app.open_with.form.as_mut() else {
        return false;
    };
    let generation = form.generation;
    if !apply_list_typing(&mut form.search.text, press, ev) {
        return false;
    }
    let updated = form.search.text.clone();
    form.search.replace_text(updated);
    form.search.focused = true;
    form.sync_selection();
    tx.focus(view::search_key(generation), true);
    true
}

fn apply_list_typing(text: &mut String, press: &KeyPress, ev: &KeyEvent) -> bool {
    if press.is(BACKSPACE.ignoring(Modifiers::SHIFT_MASK)) {
        text.pop();
        return true;
    }
    if let Some(ch) = press.text() {
        text.push(ch);
        return true;
    }
    if let Some(committed) = committed_text(ev) {
        text.push_str(committed);
        return true;
    }
    false
}

fn committed_text(ev: &KeyEvent) -> Option<&str> {
    if [ev.mods.ctrl, ev.mods.alt, ev.mods.cmd, ev.mods.logo].contains(&true) {
        return None;
    }
    let rune::Key::Text(text) = &ev.key else {
        return None;
    };
    (!text.is_empty() && !text.chars().any(char::is_control)).then_some(text.as_str())
}

fn submit(app: &mut App, _: &mut Tx) {
    confirm_selected(app);
}

fn confirm_selected(app: &mut App) {
    if !app.open_with.open {
        return;
    }
    let Some(form) = app.open_with.form.as_ref() else {
        return;
    };
    let Some(selected) = form.selected.and_then(|idx| form.entries.get(idx)) else {
        return;
    };
    let chosen = selected.app.clone();
    let files = form.files.clone();
    let content_types = form.content_types.clone();
    let always_use = form.always_use;
    if always_use {
        set_as_default(&chosen, &content_types);
    }
    let context = launch::launch_context();
    let launched = launch::launch(
        &chosen,
        launch::LaunchBatch {
            files: &files,
            content_types: &content_types,
        },
        Some(&context),
    );
    app.open_with.open = false;
    if let Err(error) = launched {
        error_dialog::show(
            app,
            Error::new(tr("Unable to open file"), error.message().to_owned()),
        );
    }
}

fn set_as_default(app: &gio::AppInfo, content_types: &[String]) {
    for content_type in content_types {
        if let Err(error) = app.set_as_default_for_type(content_type) {
            tracing::warn!(%content_type, %error, "unable to set default application");
        }
    }
}
