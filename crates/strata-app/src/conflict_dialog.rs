// SPDX-License-Identifier: MIT

use std::{collections::VecDeque, ffi::OsStr, path::Path, rc::Rc};

use rune::El;
use rune_kit::Checkbox;
use strata_components::dialog::{Focus, MESSAGE_WIDTH, StrataDialog, Tone};
use strata_core::{i18n::tr, model::Location};
use strata_fs::{adapters::TransferTargetCollision, services::TransferConflict};
use strata_kit::icons::IconName;

use crate::{
    App,
    commands::Holds,
    shell,
    slots::{Frame, Later, Part, Place, Scope, Setup},
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ConflictChoice {
    Replace,
    Merge,
    Skip,
    KeepBoth,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ConflictFocus {
    #[default]
    Replace,
    KeepBoth,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct ConflictActions {
    pub(crate) replace: bool,
    pub(crate) keep_both: bool,
    pub(crate) merge: bool,
    pub(crate) focus: ConflictFocus,
}

/// What one conflict prompt shows besides Cancel.
pub(crate) struct ConflictPrompt {
    pub(crate) name: String,
    pub(crate) explanation: String,
    pub(crate) apply_to_all_visible: bool,
    pub(crate) skip_visible: bool,
    pub(crate) actions: ConflictActions,
}

impl ConflictPrompt {
    /// Apply to All only matters with collisions left; Skip only when something else remains.
    pub(crate) fn visibility(remaining: usize, accepted: usize) -> (bool, bool) {
        (remaining > 0, accepted > 0 || remaining > 0)
    }
}

pub(crate) fn covered_by_answer<T>(
    remaining: Vec<T>,
    conflict: TransferConflict,
    kinds: impl Fn(&T) -> TransferTargetCollision,
) -> (Vec<T>, Vec<T>) {
    remaining
        .into_iter()
        .partition(|collision| kinds(collision).allows(conflict))
}

pub(crate) fn unreplaceable_explanation(name: &str, folder: &str) -> String {
    rust_i18n::t!(
        "An item named “%{name}” already exists in %{folder}. A file and a folder can’t replace one another.",
        name = name,
        folder = folder
    )
    .into_owned()
}

pub(crate) fn shown_name(name: &OsStr) -> String {
    name.to_string_lossy()
        .chars()
        .map(|c| {
            if c.is_control() {
                char::REPLACEMENT_CHARACTER
            } else {
                c
            }
        })
        .collect()
}

pub(crate) fn compact_display_path(location: &Location) -> String {
    location
        .native_path()
        .map(compact_native_path)
        .unwrap_or_else(|| location.display_path())
}

fn compact_native_path(path: &Path) -> String {
    let home = glib::home_dir();
    if path == home {
        return "~".to_owned();
    }
    path.strip_prefix(&home)
        .ok()
        .map(|suffix| format!("~/{}", suffix.to_string_lossy()))
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

type OnChoice = Rc<dyn Fn(&mut App, ConflictChoice, bool)>;

struct Queued {
    icon: IconName,
    prompt: ConflictPrompt,
    on_choice: OnChoice,
}

struct Shown {
    icon: IconName,
    prompt: ConflictPrompt,
    apply_to_all: bool,
    generation: u64,
    on_choice: Option<OnChoice>,
}

pub(crate) struct ConflictDialog {
    later: Later<App>,
    shown: Option<Shown>,
    queued: VecDeque<Queued>,
    open: bool,
    in_callback: bool,
    opened: u64,
}

impl Part for ConflictDialog {
    const PLACE: Place<App> = Place::Dialogs(build);
    const SCOPE: Scope = Scope::Tab;

    fn new(setup: &Setup<'_>) -> Self {
        Self {
            later: setup.later.clone(),
            shown: None,
            queued: VecDeque::new(),
            open: false,
            in_callback: false,
            opened: 0,
        }
    }

    fn keyboard(app: &App) -> Option<Holds> {
        app.conflict_dialog
            .open
            .then_some(Holds::Modal { field: false })
    }
}

fn open_prompt(dialog: &mut ConflictDialog, item: Queued) {
    dialog.opened += 1;
    let generation = dialog.opened;
    dialog.shown = Some(Shown {
        icon: item.icon,
        prompt: item.prompt,
        apply_to_all: false,
        generation,
        on_choice: Some(item.on_choice),
    });
    dialog.open = true;
}

fn open_next(app: &mut App) -> bool {
    let dialog = &mut app.conflict_dialog;
    if dialog.open {
        return false;
    }
    let Some(next) = dialog.queued.pop_front() else {
        return false;
    };
    open_prompt(dialog, next);
    true
}

/// Opens a conflict prompt; cancelling abandons the operation without calling `on_choice`.
pub(crate) fn prompt(
    app: &mut App,
    prompt: ConflictPrompt,
    on_choice: impl Fn(&mut App, ConflictChoice, bool) + 'static,
) {
    prompt_with_icon(app, IconName::Copy, prompt, on_choice);
}

pub(crate) fn prompt_with_icon(
    app: &mut App,
    icon: IconName,
    prompt: ConflictPrompt,
    on_choice: impl Fn(&mut App, ConflictChoice, bool) + 'static,
) {
    let dialog = &mut app.conflict_dialog;
    let item = Queued {
        icon,
        prompt,
        on_choice: Rc::new(on_choice),
    };
    if dialog.open || (!dialog.in_callback && !dialog.queued.is_empty()) {
        dialog.queued.push_back(item);
        if !dialog.open {
            let later = dialog.later.clone();
            later.then(|app, _| open_next(app));
        }
        return;
    }
    open_prompt(dialog, item);
}

pub(crate) fn is_open(app: &App) -> bool {
    app.conflict_dialog.open
}

#[cfg(test)]
pub(crate) fn shown_name_of_open(app: &App) -> Option<&str> {
    app.conflict_dialog
        .open
        .then(|| {
            app.conflict_dialog
                .shown
                .as_ref()
                .map(|s| s.prompt.name.as_str())
        })
        .flatten()
}

fn toggle_apply_all(app: &mut App) {
    if let Some(shown) = app.conflict_dialog.shown.as_mut() {
        shown.apply_to_all = !shown.apply_to_all;
    }
}

fn dismiss(app: &mut App) {
    if !app.conflict_dialog.open {
        return;
    }
    app.conflict_dialog.open = false;
    if let Some(shown) = app.conflict_dialog.shown.as_mut() {
        shown.on_choice = None;
    }
    let later = app.conflict_dialog.later.clone();
    later.then(|app, _| {
        if !app.conflict_dialog.open && !open_next(app) {
            app.browser.focus_active();
        }
        true
    });
}

fn choose(app: &mut App, choice: ConflictChoice) {
    if !app.conflict_dialog.open {
        return;
    }
    app.conflict_dialog.open = false;
    let Some(shown) = app.conflict_dialog.shown.as_mut() else {
        return;
    };
    let Some(on_choice) = shown.on_choice.take() else {
        return;
    };
    let apply_to_all = shown.apply_to_all;
    let later = app.conflict_dialog.later.clone();
    later.then(move |app, _| {
        app.conflict_dialog.in_callback = true;
        on_choice(app, choice, apply_to_all);
        app.conflict_dialog.in_callback = false;
        if !app.conflict_dialog.open && !open_next(app) {
            app.browser.focus_active();
        }
        true
    });
}

/// A prompt without Replace starts on Keep Both, or on Cancel when it offers neither.
fn initial_focus(actions: ConflictActions) -> Focus {
    let keep_both_first = actions.focus == ConflictFocus::KeepBoth || !actions.replace;
    if keep_both_first && actions.keep_both {
        Focus::Action("keep-both".to_owned())
    } else if actions.replace {
        Focus::Primary
    } else {
        Focus::Action("cancel".to_owned())
    }
}

fn add_actions(mut dialog: StrataDialog<App>, prompt: &ConflictPrompt) -> StrataDialog<App> {
    dialog = dialog.action("cancel", tr("Cancel"), dismiss);
    if prompt.skip_visible {
        dialog = dialog.action("skip", tr("Skip"), |app| choose(app, ConflictChoice::Skip));
    }
    if prompt.actions.keep_both {
        dialog = dialog.action("keep-both", tr("Keep Both"), |app| {
            choose(app, ConflictChoice::KeepBoth)
        });
    }
    if prompt.actions.merge {
        dialog = dialog.action("merge", tr("Merge"), |app| {
            choose(app, ConflictChoice::Merge)
        });
    }
    if prompt.actions.replace {
        dialog = dialog.primary(tr("Replace"), |app| choose(app, ConflictChoice::Replace));
    }
    dialog
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let state = &app.conflict_dialog;
    let shown = state.shown.as_ref()?;
    let prompt = &shown.prompt;
    let key = format!("conflict-{}", shown.generation);
    let mut dialog = StrataDialog::new(key.clone(), tr("File already exists"), dismiss)
        .open(state.open)
        .subtitle(prompt.name.clone())
        .icon(shown.icon)
        .tone(Tone::Danger);
    for paragraph in prompt.explanation.split("\n\n") {
        dialog = dialog.message(paragraph);
    }
    if prompt.apply_to_all_visible {
        let checkbox = Checkbox::new(shown.apply_to_all)
            .label(tr("Apply to All"))
            .on_toggle(toggle_apply_all)
            .build(&app.look.kit)
            .key(format!("{key}-apply-all"));
        dialog = dialog.child(checkbox);
    }
    dialog = add_actions(dialog, prompt)
        .initial_focus(initial_focus(prompt.actions))
        .default_button(false)
        .close_label(tr("Close dialog"))
        .width(MESSAGE_WIDTH);
    if let Some(view) = shell::view_focus(app) {
        dialog = dialog.return_focus(view);
    }
    dialog.build(&app.look, frame.layer);
    None
}
