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

fn answer(host: &mut Offscreen, req: FloatingRequest, folder: Option<&Path>) {
    let result = match folder {
        Some(f) => Ok(SelectedResult {
            uris: vec![local_uri(f).unwrap()],
            ..SelectedResult::default()
        }),
        None => Err(PortalError::Cancelled("dismissed".into())),
    };
    (req.completion)(result);
    idle(host);
}

fn assert_chooser(req: &FloatingRequest, title: &str, dir: &Path) {
    let a = &req.request;
    assert_eq!(
        (
            a.title.as_str(),
            a.accept_label.as_str(),
            a.modal,
            a.initial_directory.as_path()
        ),
        (title, tr("Choose").as_str(), true, dir)
    );
    assert_eq!(
        a.kind,
        ChooserKind::Open {
            directory: true,
            multiple: false
        }
    );
}

fn mount_chooser(req: FloatingRequest) -> Offscreen {
    let FloatingRequest {
        request,
        source,
        destination,
        completion,
    } = req;
    let initial = Location::local(request.initial_directory.clone());
    let ui = crate::startup::UiThread::claim().unwrap();
    let app = App::new_chooser(
        &ui,
        crate::startup::load_settings(),
        (request, source, Some(destination), completion),
    );
    app.open(initial.clone());
    let mut chooser = Offscreen::from_app(ui, app, (800.0, 560.0));
    assert!(
        chooser.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
            == Some(&initial))
    );
    idle(&mut chooser);
    chooser
}

#[test]
fn settings_folder_pickers_open_in_process_chooser_deliver_and_cancel() {
    hosted(
        MODULE,
        "settings_folder_pickers_open_in_process_chooser_deliver_and_cancel",
        |mut host| {
            let temp = tempfile::tempdir().unwrap();
            let (active, chosen_default, chosen_exclude, export_dir) = (
                temp.path().join("workspace"),
                temp.path().join("default-dir"),
                temp.path().join("exclude-dir"),
                temp.path().join("export-dir"),
            );
            for d in [&active, &chosen_default, &chosen_exclude, &export_dir] {
                fs::create_dir_all(d).unwrap();
            }
            let canon_active = fs::canonicalize(&active).unwrap();
            let import_src = temp.path().join("portable-tool");
            fs::create_dir_all(&import_src).unwrap();
            fs::write(
            import_src.join("action.toml"),
            "schema_version = 1\nid = \"portable-tool\"\nname = \"Portable Tool\"\nenabled = true\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"/bin/sh\"\nargs = [\"-c\", \"true\"]\n",
        ).unwrap();

            let target = Location::local(&active);
            host.app().open(target.clone());
            assert!(
                host.run_until(PATIENCE, |h| h.app().browser().active_location().as_ref()
                    == Some(&target))
            );
            idle(&mut host);
            click(&mut host, "header-settings");

            // 1. Default directory: deduplicates open request, raises, cancels, then selects via real chooser UI.
            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            let req = floating::take(host.app_mut()).unwrap();
            assert_chooser(&req, &tr("Select default directory"), &active);
            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            assert!(
                floating::take(host.app_mut()).is_none() && floating::take_raise(host.app_mut())
            );
            answer(&mut host, req, None);
            assert!(shell::preferences(host.app()).default_directory.is_none());

            // Real chooser UI: Choose completes and updates default_directory; Escape cancels and unlocks.
            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            let mut chooser = mount_chooser(floating::take(host.app_mut()).unwrap());
            click(&mut chooser, "chooser-accept");
            assert!(chooser.run_until(PATIENCE, |h| {
                h.app()
                    .chooser
                    .active
                    .as_ref()
                    .is_some_and(|a| a.completion.is_none())
            }));
            assert!(host.run_until(PATIENCE, |h| {
                shell::preferences(h.app()).default_directory.as_deref()
                    == Some(canon_active.as_path())
            }));

            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            let mut chooser = mount_chooser(floating::take(host.app_mut()).unwrap());
            send_key(
                &mut chooser,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            assert!(chooser.run_until(PATIENCE, |h| {
                h.app()
                    .chooser
                    .active
                    .as_ref()
                    .is_some_and(|a| a.completion.is_none())
            }));
            idle(&mut host);
            assert_eq!(
                shell::preferences(host.app()).default_directory.as_deref(),
                Some(canon_active.as_path())
            );

            // Direct completion also updates default_directory.
            click(&mut host, DEFAULT_DIR_CHOOSE_KEY);
            let req = floating::take(host.app_mut()).unwrap();
            answer(&mut host, req, Some(&chosen_default));
            assert_eq!(
                shell::preferences(host.app()).default_directory.as_deref(),
                Some(chosen_default.as_path())
            );

            // 2. Exclusions Browse…
            click(&mut host, BROWSE_KEY);
            let req = floating::take(host.app_mut()).unwrap();
            assert_chooser(&req, &tr("Select folder to exclude"), &active);
            answer(&mut host, req, Some(&chosen_exclude));
            assert_eq!(
                host.app().settings_dialog.exclusions.input.text,
                general_more::abbreviate_home(&chosen_exclude)
            );

            // 3 & 4. Actions Import… and Export…
            click(&mut host, "settings-nav-actions");
            click(&mut host, IMPORT_ACTION_KEY);
            let req = floating::take(host.app_mut()).unwrap();
            assert_chooser(&req, &tr("Import an action folder"), &active);
            answer(&mut host, req, Some(&import_src));
            let imp_title = tr("Action imported");
            assert!(host.run_until(PATIENCE, |h| {
                !view::all(&h.tree(), &|n| {
                    n["role"] == "dialog" && view::text(n, "name") == imp_title
                })
                .is_empty()
            }));
            press(&mut host, Key::Escape, Mods::default());

            click(&mut host, "settings-action-export-portable-tool");
            let req = floating::take(host.app_mut()).unwrap();
            assert_chooser(&req, &tr("Export this action to a folder"), &active);
            answer(&mut host, req, Some(&export_dir));
            let exp_title = tr("Action exported");
            assert!(host.run_until(PATIENCE, |h| {
                !view::all(&h.tree(), &|n| {
                    n["role"] == "dialog" && view::text(n, "name") == exp_title
                })
                .is_empty()
            }));
            assert!(
                export_dir.join("portable-tool/action.toml").exists()
                    && error_dialog::shown_details(host.app()).is_none()
            );
        },
    );
}
