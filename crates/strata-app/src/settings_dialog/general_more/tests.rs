// SPDX-License-Identifier: MIT

use std::{path::PathBuf, rc::Rc};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::i18n::tr;

use crate::{
    error_dialog,
    host::offscreen::Offscreen,
    launch,
    settings_dialog::tests::{click, element_help, has_state, press},
    shell,
    test_support::{PATIENCE, hosted, view},
};

const MODULE: &str = "settings_dialog::general_more::tests";
const CHOOSE_KEY: &str = "settings-default-dir-choose";
const RESET_KEY: &str = "settings-default-dir-reset";

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|node| node["key"] == key)
        .into_iter()
        .next()
}

fn visible_button_text(host: &Offscreen, button_key: &str) -> String {
    let segment = format!("{button_key}/");
    host.elements()
        .into_iter()
        .find(|el| {
            !el.exiting
                && el.path.contains(&segment)
                && el.key.as_deref() == Some("label")
                && el.text.is_some()
        })
        .and_then(|el| el.text)
        .unwrap_or_else(|| panic!("expected visible text child under {button_key:?}"))
}

fn assert_choose_button_state(host: &Offscreen, expected_value: &str) {
    let tree = host.tree();
    let choose = find_by_key(&tree, CHOOSE_KEY).expect("choose button");
    assert_eq!(view::text(choose, "name"), tr("Default directory"));
    assert_eq!(view::text(choose, "description"), expected_value);
    assert_eq!(visible_button_text(host, CHOOSE_KEY), expected_value);
    assert_eq!(
        element_help(host, CHOOSE_KEY),
        None,
        "labelled default-directory button must not carry a tooltip"
    );
}

#[test]
fn default_directory_chooser_picks_abbreviates_cancels_errors_and_resets() {
    hosted(
        MODULE,
        "default_directory_chooser_picks_abbreviates_cancels_errors_and_resets",
        |mut host| {
            click(&mut host, "header-settings");

            assert_choose_button_state(&host, &tr("Home directory"));
            let tree = host.tree();
            let reset = find_by_key(&tree, RESET_KEY).expect("reset button");
            assert!(has_state(reset, "disabled"));

            // Picking a folder under $HOME saves it and shows ~/ abbreviation.
            let target = launch::home_directory().join("Projects");
            let target_clone = target.clone();
            host.app_mut().settings_dialog.folder_picker =
                Some(Rc::new(move |_| Ok(Some(target_clone.clone()))));
            click(&mut host, CHOOSE_KEY);
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::preferences(h.app()).default_directory.as_ref() == Some(&target)
                }),
                "picked path saved to preferences"
            );
            assert_choose_button_state(&host, "~/Projects");
            let tree = host.tree();
            let reset = find_by_key(&tree, RESET_KEY).expect("reset button");
            assert!(!has_state(reset, "disabled"));

            // Cancelling leaves the saved directory unchanged.
            host.app_mut().settings_dialog.folder_picker = Some(Rc::new(|_| Ok(None)));
            click(&mut host, CHOOSE_KEY);
            host.runtime().frame(0.05);
            assert_eq!(
                shell::preferences(host.app()).default_directory.as_ref(),
                Some(&target)
            );

            // Picker error surfaces error_dialog without clearing the saved directory.
            host.app_mut().settings_dialog.folder_picker =
                Some(Rc::new(|_| Err("portal unavailable".to_owned())));
            click(&mut host, CHOOSE_KEY);
            assert!(
                host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()),
                "error dialog opens on picker failure"
            );
            let (_, _, title, _, message) =
                error_dialog::shown_details(host.app()).expect("error details");
            assert_eq!(title, tr("Default directory"));
            assert_eq!(message, "portal unavailable");
            assert_eq!(
                shell::preferences(host.app()).default_directory.as_ref(),
                Some(&target)
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(error_dialog::shown_details(host.app()).is_none());

            // Picking a non-home path shows full path, and Reset clears back to Home directory.
            let external = PathBuf::from("/tmp/strata-default-dir");
            let external_clone = external.clone();
            host.app_mut().settings_dialog.folder_picker =
                Some(Rc::new(move |_| Ok(Some(external_clone.clone()))));
            click(&mut host, CHOOSE_KEY);
            assert!(host.run_until(PATIENCE, |h| {
                shell::preferences(h.app()).default_directory.as_ref() == Some(&external)
            }));
            assert_choose_button_state(&host, "/tmp/strata-default-dir");

            click(&mut host, RESET_KEY);
            assert!(shell::preferences(host.app()).default_directory.is_none());
            assert_choose_button_state(&host, &tr("Home directory"));
            let tree = host.tree();
            assert!(has_state(
                find_by_key(&tree, RESET_KEY).expect("reset"),
                "disabled"
            ));
        },
    );
}

#[test]
fn raising_thumbnail_workers_in_settings_wakes_queued_renders() {
    use strata_preview::sandbox::browser;

    use crate::thumbnails::{self, pool_counts, tests::RenderGate};

    hosted(
        MODULE,
        "raising_thumbnail_workers_in_settings_wakes_queued_renders",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|prefs| prefs.thumbnail_workers = 1);
                thumbnails::set_worker_limit(1);
            });
            while host.turn() {}
            assert_eq!(browser::worker_limit(), 1);

            click(&mut host, "header-settings");

            let gate = RenderGate::new();
            gate.submit_images(2);
            assert!(
                gate.drive_until(|| gate.started() == 1 && pool_counts() == (0, 0, 1, 1)),
                "one render running and one queued at limit 1; started={}, pool={:?}",
                gate.started(),
                pool_counts()
            );

            click(&mut host, "settings-thumbnail-workers-input");
            press(&mut host, Key::Up, Mods::default());
            assert_eq!(shell::preferences(host.app()).thumbnail_workers, 2);
            assert_eq!(browser::worker_limit(), 2);
            assert!(
                gate.drive_until(|| gate.started() == 2 && pool_counts() == (0, 0, 0, 2)),
                "raising thumbnail workers in Settings wakes queued render immediately; started={}, pool={:?}",
                gate.started(),
                pool_counts()
            );
            assert_eq!(
                gate.finished(),
                0,
                "second render started while first remained blocked"
            );

            assert!(
                gate.drain(2),
                "both renders complete cleanly; finished={}, pool={:?}",
                gate.finished(),
                pool_counts()
            );
        },
    );
}
