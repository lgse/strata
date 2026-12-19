// SPDX-License-Identifier: MIT

//! Drive Properties, Set label…, Format Drive, and Missing tools dialogs.

use std::{cell::Cell, rc::Rc};

use rune::{El, Tx};
use strata_core::i18n::tr;

use crate::{
    App,
    commands::Holds,
    drive_ops,
    missing_tools::MissingToolsDialog,
    mount_prompts::operation::{BoundOperation, OperationOptions},
    shell,
    slots::{Frame, Part, Place, Scope, Setup},
};

pub(crate) mod facts;
mod format;
mod format_progress;
mod label;
mod properties;

#[cfg(test)]
mod tests;

pub(crate) use facts::{
    DriveFacts, DriveFactsRequest, DriveTarget, FormatFacts, PropertiesRelease,
};
pub(crate) use properties::capacity_meter;

enum ActiveDialog {
    Properties(properties::PropertiesState),
    Label(label::LabelState),
    Format(format::FormatState),
    MissingTools(MissingToolsDialog),
}

pub(crate) struct DriveDialogs {
    generation: u64,
    open: bool,
    dialog: Option<ActiveDialog>,
    formatting_count: Rc<Cell<usize>>,
    registered_siblings: bool,
}

impl DriveDialogs {
    fn next_generation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }
}

pub(crate) fn is_open(app: &App) -> bool {
    app.drive_dialogs.open
}

#[cfg(test)]
pub(crate) fn shown_properties_mount_path(app: &App) -> Option<std::path::PathBuf> {
    use gio::prelude::FileExt;
    if !app.drive_dialogs.open {
        return None;
    }
    match &app.drive_dialogs.dialog {
        Some(ActiveDialog::Properties(state)) => {
            state.target.mount_root.as_ref().and_then(FileExt::path)
        }
        _ => None,
    }
}

pub(crate) fn formatting_active(app: &App) -> bool {
    app.drive_dialogs.formatting_count.get() > 0
}

pub(crate) fn dismiss(app: &mut App) {
    app.drive_dialogs.open = false;
}

/// Opens Drive Properties for `target`, showing metadata immediately and filling
/// probed facts (filesystem, capacity, usage) off the UI thread.
pub(crate) fn open_properties(
    app: &mut App,
    target: DriveTarget,
    release: Option<PropertiesRelease>,
    tx: &mut Tx,
) {
    open_properties_with(app, target, release, facts::gather_drive_facts, tx);
}

fn open_properties_with(
    app: &mut App,
    target: DriveTarget,
    release: Option<PropertiesRelease>,
    gather: fn(DriveFactsRequest) -> DriveFacts,
    tx: &mut Tx,
) {
    let return_focus = shell::view_focus(app).map(str::to_owned);
    let generation = app.drive_dialogs.next_generation();
    let request = target.facts_request();
    app.drive_dialogs.dialog = Some(ActiveDialog::Properties(properties::PropertiesState {
        generation,
        target,
        release,
        facts: None,
        return_focus,
    }));
    app.drive_dialogs.open = true;
    let _ = tx;

    let weak = shell::window_later(app).downgrade();
    glib::MainContext::default().spawn_local(async move {
        let Ok(facts) = gio::spawn_blocking(move || gather(request)).await else {
            return;
        };
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(move |app: &mut App, _: &mut Tx| {
            let Some(ActiveDialog::Properties(state)) = &mut app.drive_dialogs.dialog else {
                return false;
            };
            if state.generation != generation || !app.drive_dialogs.open {
                return false;
            }
            state.facts = Some(facts);
            true
        });
        crate::host::queues::wake_pending();
    });
}

/// Opens the Set label… dialog for `target` when it has a stable label identity.
pub(crate) fn open_set_label(app: &mut App, target: DriveTarget, tx: &mut Tx) {
    open_set_label_for_target(app, target, tx);
}

pub(super) fn open_set_label_for_target(app: &mut App, target: DriveTarget, tx: &mut Tx) {
    let Some(label_id) = target.label_id else {
        return;
    };
    let return_focus = shell::view_focus(app).map(str::to_owned);
    open_label(
        app,
        label::Target::Device {
            id: label_id,
            name: target.name,
        },
        return_focus,
        tx,
    );
}

pub(crate) fn open_pin_label(
    app: &mut App,
    location: &strata_core::model::Location,
    anchor: String,
    tx: &mut Tx,
) {
    open_label(app, label::Target::Pin(location.clone()), Some(anchor), tx);
}

fn open_label(app: &mut App, target: label::Target, return_focus: Option<String>, tx: &mut Tx) {
    let current = target.saved(app);
    let generation = app.drive_dialogs.next_generation();
    let state = label::LabelState::new(generation, target, current, return_focus);
    let input_key = state.input_key();
    app.drive_dialogs.dialog = Some(ActiveDialog::Label(state));
    app.drive_dialogs.open = true;
    tx.focus_when_shown(input_key, true);
}

/// Opens Format Drive for `target`, running async tool/facts preflight off the UI thread.
pub(crate) fn open_format(app: &mut App, target: DriveTarget, tx: &mut Tx) {
    open_format_for_target(app, target, tx);
}

pub(super) fn open_format_for_target(app: &mut App, target: DriveTarget, tx: &mut Tx) {
    let Some(volume) = target.volume.clone() else {
        return;
    };
    let starter: format::FormatStarter = Box::new(move |app, choice| {
        let bound = BoundOperation::new(
            shell::window_later(app).downgrade(),
            OperationOptions::default(),
        );
        let operation = bound.operation().clone();
        Box::pin(async move {
            let _bound = bound;
            drive_ops::format_volume(
                volume,
                operation,
                choice.fs_type,
                choice.label,
                choice.quick,
            )
            .await
        })
    });
    open_format_with(app, target, facts::gather_format_facts, starter, tx);
}

fn open_format_with(
    app: &mut App,
    target: DriveTarget,
    gather: fn(DriveFactsRequest) -> FormatFacts,
    starter: format::FormatStarter,
    tx: &mut Tx,
) {
    let return_focus = shell::view_focus(app).map(str::to_owned);
    let generation = app.drive_dialogs.next_generation();
    let request = target.facts_request();
    let state = format::FormatState::new(generation, target, starter, return_focus);
    app.drive_dialogs.dialog = Some(ActiveDialog::Format(state));
    app.drive_dialogs.open = true;
    let ring = tx.by_keys();

    let weak = shell::window_later(app).downgrade();
    glib::MainContext::default().spawn_local(async move {
        let Ok(facts) = gio::spawn_blocking(move || gather(request)).await else {
            return;
        };
        let Some(later) = weak.upgrade() else {
            return;
        };
        later.then(move |app: &mut App, tx: &mut Tx| {
            let still_matching = matches!(
                &app.drive_dialogs.dialog,
                Some(ActiveDialog::Format(state))
                    if state.generation == generation && app.drive_dialogs.open
            );
            if !still_matching {
                return false;
            }
            match facts {
                FormatFacts::Ready(facts) => {
                    if let Some(ActiveDialog::Format(state)) = &mut app.drive_dialogs.dialog {
                        state.apply_facts(facts);
                        tx.focus_when_shown(state.fs_key(), false);
                    }
                }
                FormatFacts::MissingTools { tools, manager } => {
                    let missing: Vec<_> = tools
                        .into_iter()
                        .map(drive_ops::FilesystemType::required_tool)
                        .collect();
                    let next_gen = app.drive_dialogs.next_generation();
                    let dialog = MissingToolsDialog::new(
                        next_gen,
                        tr("Formatting drives requires additional filesystem tools."),
                        &missing,
                        manager,
                    );
                    let primary = format!("{}-primary", dialog.dialog_key());
                    app.drive_dialogs.dialog = Some(ActiveDialog::MissingTools(dialog));
                    tx.focus_when_shown(primary, ring);
                }
            }
            true
        });
        crate::host::queues::wake_pending();
    });
}

fn copy_missing_tools_command(app: &mut App, tx: &mut Tx) {
    let App {
        drive_dialogs,
        clipboard,
        ..
    } = app;
    if let Some(ActiveDialog::MissingTools(dialog)) = &mut drive_dialogs.dialog {
        dialog.copy_command(clipboard, tx);
    }
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let state = &app.drive_dialogs;
    let Some(dialog) = &state.dialog else {
        return None;
    };
    match dialog {
        ActiveDialog::Properties(prop) => properties::build(app, prop, state.open, frame.layer),
        ActiveDialog::Label(lbl) => label::build(app, lbl, state.open, frame.layer),
        ActiveDialog::Format(fmt) => format::build(app, fmt, state.open, frame.layer),
        ActiveDialog::MissingTools(missing) => missing.build(
            state.open,
            &app.look,
            dismiss,
            copy_missing_tools_command,
            shell::view_focus(app).map(str::to_owned),
            frame.layer,
        ),
    }
    None
}

impl Part for DriveDialogs {
    const PLACE: Place<App> = Place::Dialogs(build);
    const SCOPE: Scope = Scope::Window;

    fn new(_: &Setup<'_>) -> Self {
        Self {
            generation: 0,
            open: false,
            dialog: None,
            formatting_count: Rc::new(Cell::new(0)),
            registered_siblings: false,
        }
    }

    fn keyboard(app: &App) -> Option<Holds> {
        if !app.drive_dialogs.open {
            return None;
        }
        let field = matches!(
            &app.drive_dialogs.dialog,
            Some(ActiveDialog::Label(_))
                | Some(ActiveDialog::Format(format::FormatState {
                    stage: format::FormatStage::Configure,
                    ..
                }))
        );
        Some(Holds::Modal { field })
    }

    fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
        match &mut app.drive_dialogs.dialog {
            Some(ActiveDialog::MissingTools(dialog)) => dialog.poll(clock, tx),
            _ => false,
        }
    }
}
