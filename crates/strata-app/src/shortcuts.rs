// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use rune::{El, Tx};
use strata_components::footer::reference::{ReferenceState, ShortcutData, ShortcutReference};
use strata_desktop::keys::{Active, Keymap, Modifiers, bindings::REFERENCE};

use crate::{
    App,
    commands::{Action, Call, Holds, Keys, Outcome, Situation, Stage},
    shell,
    slots::{Frame, Part, Place, Setup},
};

mod contents;
mod data;
mod sections;
mod tenxer;

pub(crate) use contents::CUSTOM_ACTION;
use contents::{ChooserRequest, ChooserScope, Mode};
pub(crate) use data::chord as binding_chord;
pub(crate) use sections::command_sections;

/// The reference's key: its dialog is `shortcuts-dialog`, its search field `shortcuts-search`.
const KEY: &str = "shortcuts";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CloseFocus {
    #[default]
    Idle,
    Open,
    /// Closed before the commit ran `sync_modals`; restore the view if focus landed on `None`.
    AwaitingReturn {
        after_build: u64,
        ring: bool,
    },
}

pub(crate) struct Shortcuts {
    pub(crate) reference: ReferenceState,
    data: ShortcutData,
    /// What `data` was built from.
    built: Option<Built>,
    /// Commit counter incremented in [`build`], so close focus checks wait until `sync_modals` runs.
    builds: Cell<u64>,
    last_open_build: Cell<u64>,
    /// Tracks dismissal so closing after an unmounted opener restores the active file view.
    close_focus: CloseFocus,
}

#[derive(Clone)]
struct Built {
    keymap: Rc<Keymap>,
    mode: Mode,
    chooser: Option<ChooserScope>,
    typing: bool,
    tenxer: bool,
    locale: String,
}

impl PartialEq for Built {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.keymap, &other.keymap)
            && self.mode == other.mode
            && self.chooser == other.chooser
            && self.typing == other.typing
            && self.tenxer == other.tenxer
            && self.locale == other.locale
    }
}

impl Part for Shortcuts {
    const PLACE: Place<App> = Place::Dialogs(build);

    fn new(_: &Setup<'_>) -> Self {
        Self {
            reference: ReferenceState::new(),
            data: ShortcutData::default(),
            built: None,
            builds: Cell::new(0),
            last_open_build: Cell::new(0),
            close_focus: CloseFocus::Idle,
        }
    }

    fn poll(app: &mut App, _: f64, tx: &mut Tx) -> bool {
        let open = app.shortcuts.reference.is_open();
        let refreshed = refresh(app) && open;
        let restored = restore_after_close(app, open, tx);
        refreshed || restored
    }

    fn tab_shown(app: &mut App, _: &mut Tx) {
        refresh(app);
    }

    fn keyboard(app: &App) -> Option<Holds> {
        // The search field has the keyboard when it opens, and typing there is the field's.
        app.shortcuts
            .reference
            .is_open()
            .then_some(Holds::Modal { field: true })
    }

    const COMMANDS: &'static [Action<App>] = &[Action::new("shortcut-reference", toggle)
        .command(REFERENCE)
        .keys(&[
            Keys::at(Stage::InputOwner, &[REFERENCE.ignoring(Modifiers::empty())])
                .when(outside_rename),
        ])];
}

fn outside_rename(_: &App, at: &Situation) -> bool {
    at.holds() != Some(Holds::Edit)
}

fn toggle(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    refresh(app);
    if !app.shortcuts.reference.is_open() {
        leave_location_edit(app, tx);
    }
    app.shortcuts.reference.toggle();
    Outcome::Ran
}

fn leave_location_edit(app: &mut App, tx: &mut Tx) {
    if !app.location.is_editing() {
        return;
    }
    crate::location::end_edit(app, tx);
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
}

fn restore_after_close(app: &mut App, open: bool, tx: &mut Tx) -> bool {
    if open {
        app.shortcuts.close_focus = CloseFocus::Open;
        return false;
    }
    let current_build = app.shortcuts.builds.get();
    match app.shortcuts.close_focus {
        CloseFocus::Idle => false,
        CloseFocus::Open => {
            let ring = tx.focus_visible() || tx.by_keys();
            if current_build != app.shortcuts.last_open_build.get() {
                app.shortcuts.close_focus = CloseFocus::Idle;
                return tx.focused().is_none() && focus_view(app, ring, tx);
            }
            app.shortcuts.close_focus = CloseFocus::AwaitingReturn {
                after_build: current_build,
                ring,
            };
            tx.wake_after(std::time::Duration::ZERO);
            false
        }
        CloseFocus::AwaitingReturn { after_build, ring } => {
            if current_build == after_build {
                tx.wake_after(std::time::Duration::ZERO);
                return false;
            }
            app.shortcuts.close_focus = CloseFocus::Idle;
            tx.focused().is_none() && focus_view(app, ring, tx)
        }
    }
}

fn focus_view(app: &App, ring: bool, tx: &mut Tx) -> bool {
    let Some(view) = shell::view_focus(app) else {
        return false;
    };
    tx.focus(view, ring);
    true
}

/// Builds the rows again when what they depend on changed. True when they were.
fn refresh(app: &mut App) -> bool {
    let now = Built {
        keymap: shell::live_keys(app).keymap(),
        mode: mode(app),
        chooser: chooser_scope(app),
        typing: shell::preferences(app).type_to_search,
        tenxer: shell::preferences(app).tenxer_mode,
        locale: rust_i18n::locale().to_string(),
    };
    let shortcuts = &mut app.shortcuts;
    if shortcuts.built.as_ref() == Some(&now) {
        return false;
    }
    let revision = shortcuts.data.revision + 1;
    shortcuts.data = data::rows(now.mode, now.tenxer, now.chooser, revision);
    shortcuts.built = Some(now);
    true
}

fn chooser_scope(app: &App) -> Option<ChooserScope> {
    let active = app.chooser.active.as_ref()?;
    let (request, multiple) = match active.request.kind {
        crate::portal::ChooserKind::Open {
            directory: true,
            multiple,
        } => (ChooserRequest::Folders, multiple),
        crate::portal::ChooserKind::Open {
            directory: false,
            multiple,
        } => (ChooserRequest::Files, multiple),
        crate::portal::ChooserKind::SaveFile { .. } => (ChooserRequest::SaveFile, false),
        crate::portal::ChooserKind::SaveFiles { .. } => (ChooserRequest::SaveFiles, false),
    };
    Some(ChooserScope {
        request,
        multiple,
        confined: active.is_confined(),
    })
}

fn mode(app: &App) -> Mode {
    let shows = |mode: &str| shell::shown_view(app).is_some_and(|view| (view.shows)(mode));
    if shows("icons") {
        Mode::Icons
    } else if shows("list") {
        Mode::List
    } else {
        Mode::Columns
    }
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let build_id = app.shortcuts.builds.get().wrapping_add(1);
    app.shortcuts.builds.set(build_id);
    if !app.shortcuts.reference.is_open() {
        return None;
    }
    app.shortcuts.last_open_build.set(build_id);
    ShortcutReference::new(
        KEY,
        |app: &App| &app.shortcuts.reference,
        |app: &mut App| &mut app.shortcuts.reference,
        |app: &App| &app.shortcuts.data,
    )
    .labels(data::labels())
    .keys(data::panel_keys(shell::preferences(app).tenxer_mode))
    .reduced_motion(frame.cx.is_reduced_motion())
    .build(app, &app.look, frame.layer);
    None
}

#[cfg(test)]
pub(crate) fn row_keys(app: &App, action: &str) -> Option<String> {
    app.shortcuts
        .data
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.action == action)
        .map(strata_components::footer::reference::Shortcut::key_text)
}

#[cfg(test)]
mod tests;
