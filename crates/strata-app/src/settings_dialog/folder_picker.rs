// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use std::path::PathBuf;
#[cfg(test)]
use std::rc::Rc;

use rune::Tx;
use strata_core::i18n::tr;

use crate::{App, chooser::floating};

#[cfg(test)]
pub(super) type FolderPickerOverride = Rc<dyn Fn(&str) -> Result<Option<PathBuf>, String>>;

pub(super) fn pick_folder(
    app: &mut App,
    title: String,
    on_done: impl FnOnce(&mut App, &mut Tx, Result<Option<PathBuf>, String>) -> bool + 'static,
) {
    let override_result = test_pick_folder(app, &title);
    pick_folder_with_override(app, title, override_result, on_done);
}

pub(super) fn pick_folder_with_override(
    app: &mut App,
    title: String,
    override_result: Option<Result<Option<PathBuf>, String>>,
    on_done: impl FnOnce(&mut App, &mut Tx, Result<Option<PathBuf>, String>) -> bool + 'static,
) {
    if let Some(picked) = override_result {
        let weak = app.settings_dialog.later.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let Some(later) = weak.upgrade() else {
                return;
            };
            later.then(move |app, tx| on_done(app, tx, picked));
        });
        return;
    }
    floating::pick_folder(app, title, tr("Choose"), move |app, tx, folder| {
        let _ = on_done(app, tx, Ok(folder));
    });
}

/// Like [`pick_folder`], for one existing file.
pub(super) fn pick_file(
    app: &mut App,
    title: String,
    on_done: impl FnOnce(&mut App, &mut Tx, Result<Option<PathBuf>, String>) -> bool + 'static,
) {
    if let Some(picked) = test_pick_folder(app, &title) {
        pick_folder_with_override(app, title, Some(picked), on_done);
        return;
    }
    floating::pick_file(app, title, tr("Choose"), move |app, tx, file| {
        let _ = on_done(app, tx, Ok(file));
    });
}

fn test_pick_folder(_app: &App, _title: &str) -> Option<Result<Option<PathBuf>, String>> {
    #[cfg(test)]
    if let Some(hook) = &_app.settings_dialog.folder_picker {
        return Some(hook(_title));
    }
    None
}
