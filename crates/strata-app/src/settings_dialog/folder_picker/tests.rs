// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, KeyEvent, Mods};
use strata_core::{i18n::tr, model::Location};

use crate::{
    App,
    chooser::floating::{self, FloatingRequest},
    error_dialog,
    host::offscreen::Offscreen,
    portal::{ChooserKind, PortalError, SelectedResult, local_uri},
    settings_dialog::{
        exclusions::BROWSE_KEY,
        general_more,
        tests::{click, press},
    },
    shell,
    test_support::{
        PATIENCE, hosted, send_key,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::folder_picker::tests";
const DEFAULT_DIR_CHOOSE_KEY: &str = "settings-default-dir-choose";
const IMPORT_ACTION_KEY: &str = "settings-actions-import";
const CHOOSER_ACCEPT_KEY: &str = "chooser-accept";

fn open_folder(host: &mut Offscreen, dir: &Path) {
    let target = Location::local(dir);
    host.app().open(target.clone());
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().browser().active_location().as_ref() == Some(&target)
        }),
        "browser opens {}",
        dir.display()
    );
    idle(host);
}

fn answer(host: &mut Offscreen, request: FloatingRequest, folder: Option<&Path>) {
    let result = match folder {
        Some(folder) => Ok(SelectedResult {
            uris: vec![local_uri(folder).expect("local URI")],
            ..SelectedResult::default()
        }),
        None => Err(PortalError::Cancelled("dismissed".into())),
    };
    (request.completion)(result);
    idle(host);
}

fn assert_settings_chooser(request: &FloatingRequest, expected_title: &str, expected_dir: &Path) {
    let asked = &request.request;
    assert_eq!(asked.title, expected_title);
    assert_eq!(asked.accept_label, tr("Choose"));
    assert!(asked.modal, "{expected_title}: modal chooser");
    assert_eq!(asked.initial_directory, expected_dir);
    assert_eq!(
        asked.kind,
        ChooserKind::Open {
            directory: true,
            multiple: false,
        }
    );
}

fn write_sample_action(root: &Path, id: &str, name: &str) {
    let dir = root.join(id);
    fs::create_dir_all(&dir).expect("create action dir");
    fs::write(
        dir.join("action.toml"),
        format!(
            "schema_version = 1\n\
             id = \"{id}\"\n\
             name = \"{name}\"\n\
             enabled = true\n\
             menu = \"submenu\"\n\n\
             [when]\n\n\
             [run]\n\
             runtime = \"command\"\n\
             program = \"/bin/sh\"\n\
             args = [\"-c\", \"true\"]\n"
        ),
    )
    .expect("write action.toml");
}

#[test]
fn settings_folder_pickers_open_in_process_chooser_and_deliver_selection_or_cancel() {
    hosted(
        MODULE,
        "settings_folder_pickers_open_in_process_chooser_and_deliver_selection_or_cancel",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let active_dir = temp.path().join("workspace");
            let chosen_default = temp.path().join("default-dir");
            let chosen_exclude = temp.path().join("exclude-dir");
            let export_dir = temp.path().join("export-dir");
            for dir in [&active_dir, &chosen_default, &chosen_exclude, &export_dir] {
                fs::create_dir_all(dir).expect("create dir");
            }
            write_sample_action(temp.path(), "portable-tool", "Portable Tool");
            let import_src = temp.path().join("portable-tool");

            open_folder(&mut host, &active_dir);
            click(&mut host, "header-settings");

            // 1. Default directory: opens in-process chooser, deduplicates, cancels, then selects.
            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            idle(&mut host);
            assert!(
                error_dialog::shown_details(host.app()).is_none(),
                "Default directory opens without a portal error dialog"
            );
            let request = floating::take(host.app_mut()).expect("Default directory chooser");
            assert_settings_chooser(&request, &tr("Select default directory"), &active_dir);

            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            assert!(
                floating::take(host.app_mut()).is_none(),
                "a second click while open does not open a duplicate chooser"
            );
            assert!(
                floating::take_raise(host.app_mut()),
                "a second click raises the open chooser"
            );

            answer(&mut host, request, None);
            assert!(shell::preferences(host.app()).default_directory.is_none());
            assert!(error_dialog::shown_details(host.app()).is_none());

            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            let request = floating::take(host.app_mut()).expect("reopened Default directory");
            answer(&mut host, request, Some(&chosen_default));
            assert_eq!(
                shell::preferences(host.app()).default_directory.as_deref(),
                Some(chosen_default.as_path()),
                "selecting a folder saves default_directory"
            );
            assert!(error_dialog::shown_details(host.app()).is_none());

            // 2. Global search exclusions -> Browse…
            click(&mut host, BROWSE_KEY);
            idle(&mut host);
            assert!(
                error_dialog::shown_details(host.app()).is_none(),
                "Browse… opens without a portal error dialog"
            );
            let request = floating::take(host.app_mut()).expect("Exclusions chooser");
            assert_settings_chooser(&request, &tr("Select folder to exclude"), &active_dir);
            answer(&mut host, request, Some(&chosen_exclude));
            assert_eq!(
                host.app().settings_dialog.exclusions.input.text,
                general_more::abbreviate_home(&chosen_exclude),
                "Browse… populates exclusion input with chosen path"
            );

            // 3. Actions -> Import…
            click(&mut host, "settings-nav-actions");
            click(&mut host, IMPORT_ACTION_KEY);
            idle(&mut host);
            assert!(
                error_dialog::shown_details(host.app()).is_none(),
                "Import… opens without a portal error dialog"
            );
            let request = floating::take(host.app_mut()).expect("Import… chooser");
            assert_settings_chooser(&request, &tr("Import an action folder"), &active_dir);
            answer(&mut host, request, Some(&import_src));
            let imported_title = tr("Action imported");
            assert!(
                host.run_until(PATIENCE, |h| {
                    !view::all(&h.tree(), &|node| {
                        node["role"] == "dialog" && view::text(node, "name") == imported_title
                    })
                    .is_empty()
                }),
                "Import… completes through in-process chooser"
            );
            press(&mut host, Key::Escape, Mods::default());

            // 4. Actions -> Export…
            click(&mut host, "settings-action-export-portable-tool");
            idle(&mut host);
            assert!(
                error_dialog::shown_details(host.app()).is_none(),
                "Export… opens without a portal error dialog"
            );
            let request = floating::take(host.app_mut()).expect("Export… chooser");
            assert_settings_chooser(&request, &tr("Export this action to a folder"), &active_dir);
            answer(&mut host, request, Some(&export_dir));
            let exported_title = tr("Action exported");
            assert!(
                host.run_until(PATIENCE, |h| {
                    !view::all(&h.tree(), &|node| {
                        node["role"] == "dialog" && view::text(node, "name") == exported_title
                    })
                    .is_empty()
                }),
                "Export… completes through in-process chooser"
            );
            assert!(export_dir.join("portable-tool/action.toml").exists());
            assert!(error_dialog::shown_details(host.app()).is_none());
        },
    );
}

#[test]
fn in_process_settings_folder_picker_completes_and_cancels_through_chooser_ui() {
    hosted(
        MODULE,
        "in_process_settings_folder_picker_completes_and_cancels_through_chooser_ui",
        |mut host| {
            let temp = tempfile::tempdir().expect("tempdir");
            let active_dir = temp.path().join("projects");
            fs::create_dir_all(&active_dir).expect("create dir");
            let canonical_active = fs::canonicalize(&active_dir).expect("canonical dir");

            open_folder(&mut host, &active_dir);
            click(&mut host, "header-settings");

            // Mount the chooser produced by Default directory and click Choose.
            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            let FloatingRequest {
                request,
                source,
                destination,
                completion,
            } = floating::take(host.app_mut()).expect("Default directory chooser");
            let initial = Location::local(request.initial_directory.clone());
            let ui = crate::startup::UiThread::claim().expect("UI thread");
            let chooser_app = App::new_chooser(
                &ui,
                crate::startup::load_settings(),
                (request, source, Some(destination), completion),
            );
            chooser_app.open(initial.clone());
            let mut chooser = Offscreen::from_app(ui, chooser_app, (800.0, 560.0));
            assert!(chooser.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&initial)
            }));
            idle(&mut chooser);

            click(&mut chooser, CHOOSER_ACCEPT_KEY);
            assert!(
                chooser.run_until(PATIENCE, |h| {
                    h.app()
                        .chooser
                        .active
                        .as_ref()
                        .is_some_and(|a| a.completion.is_none())
                }),
                "Choose completes the in-process chooser"
            );
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::preferences(h.app()).default_directory.as_deref()
                        == Some(canonical_active.as_path())
                }),
                "chosen folder updates default_directory"
            );
            assert!(error_dialog::shown_details(host.app()).is_none());

            // Open again and cancel with Escape; preference stays unchanged and chooser unlocks.
            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            let FloatingRequest {
                request,
                source,
                destination,
                completion,
            } = floating::take(host.app_mut()).expect("second Default directory chooser");
            let initial = Location::local(request.initial_directory.clone());
            let ui = crate::startup::UiThread::claim().expect("UI thread");
            let chooser_app = App::new_chooser(
                &ui,
                crate::startup::load_settings(),
                (request, source, Some(destination), completion),
            );
            chooser_app.open(initial.clone());
            let mut chooser = Offscreen::from_app(ui, chooser_app, (800.0, 560.0));
            assert!(chooser.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&initial)
            }));
            idle(&mut chooser);

            send_key(
                &mut chooser,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            assert!(
                chooser.run_until(PATIENCE, |h| {
                    h.app()
                        .chooser
                        .active
                        .as_ref()
                        .is_some_and(|a| a.completion.is_none())
                }),
                "Escape cancels the in-process chooser"
            );
            idle(&mut host);
            assert_eq!(
                shell::preferences(host.app()).default_directory.as_deref(),
                Some(canonical_active.as_path()),
                "cancelling leaves default_directory unchanged"
            );
            assert!(error_dialog::shown_details(host.app()).is_none());
            // Confirm floating chooser unlocked so Settings can open it again.
            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            assert!(floating::take(host.app_mut()).is_some());
            press(&mut host, Key::Escape, Mods::default());
        },
    );
}
