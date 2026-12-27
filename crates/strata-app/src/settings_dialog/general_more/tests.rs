// SPDX-License-Identifier: MIT

use std::{path::PathBuf, rc::Rc};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::i18n::tr;
use strata_fs::adapters::private_volumes;
use strata_preview::sandbox::browser;

use crate::{
    error_dialog,
    host::offscreen::Offscreen,
    launch,
    settings_dialog::tests::{
        assert_keyboard_stepped_aside, click, element_help, has_state, press,
    },
    shell,
    test_support::{PATIENCE, hosted, view},
    thumbnails::{
        self, pool_counts,
        tests::{RenderGate, cache_thumbnail, has_cached_thumbnail, pngs_in},
    },
};

const MODULE: &str = "settings_dialog::general_more::tests";
const CHOOSE_KEY: &str = "settings-default-dir-choose";
const RESET_KEY: &str = "settings-default-dir-reset";
const REMOVE_KEY: &str = "settings-encrypted-volume-thumbnails-remove";
const KEEP_ON_VOLUME_KEY: &str = "settings-switch-encrypted-volume-data";

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["key"] == key).into_iter().next()
}

fn assert_choose(host: &Offscreen, expected: &str) {
    let tree = host.tree();
    let btn = find_by_key(&tree, CHOOSE_KEY).unwrap();
    assert_eq!(
        (view::text(btn, "name"), view::text(btn, "description")),
        (tr("Default directory"), expected.to_owned())
    );
    assert_eq!(element_help(host, CHOOSE_KEY), None);
}

#[test]
fn default_directory_chooser_and_thumbnail_workers_live_wake() {
    hosted(
        MODULE,
        "default_directory_chooser_and_thumbnail_workers_live_wake",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|p| p.thumbnail_workers = 1);
                thumbnails::set_worker_limit(1);
            });
            while host.turn() {}
            click(&mut host, "header-settings");

            // Default directory: initial Home + disabled Reset, pick under $HOME, cancel, error, external, Reset.
            assert_choose(&host, &tr("Home directory"));
            assert!(has_state(
                find_by_key(&host.tree(), RESET_KEY).unwrap(),
                "disabled"
            ));

            let target = launch::home_directory().join("Projects");
            let t_clone = target.clone();
            host.app_mut().settings_dialog.folder_picker =
                Some(Rc::new(move |_| Ok(Some(t_clone.clone()))));
            click(&mut host, CHOOSE_KEY);
            assert!(host.run_until(PATIENCE, |h| {
                shell::preferences(h.app()).default_directory.as_ref() == Some(&target)
            }));
            assert_choose(&host, "~/Projects");
            assert!(!has_state(
                find_by_key(&host.tree(), RESET_KEY).unwrap(),
                "disabled"
            ));

            host.app_mut().settings_dialog.folder_picker = Some(Rc::new(|_| Ok(None)));
            click(&mut host, CHOOSE_KEY);
            host.runtime().frame(0.05);
            assert_eq!(
                shell::preferences(host.app()).default_directory.as_ref(),
                Some(&target)
            );

            host.app_mut().settings_dialog.folder_picker =
                Some(Rc::new(|_| Err("portal unavailable".into())));
            click(&mut host, CHOOSE_KEY);
            assert!(host.run_until(PATIENCE, |h| error_dialog::shown_details(h.app()).is_some()));
            assert_eq!(
                error_dialog::shown_details(host.app()).unwrap().4,
                "portal unavailable"
            );
            press(&mut host, Key::Escape, Mods::default());

            let ext = PathBuf::from("/tmp/strata-default-dir");
            let e_clone = ext.clone();
            host.app_mut().settings_dialog.folder_picker =
                Some(Rc::new(move |_| Ok(Some(e_clone.clone()))));
            click(&mut host, CHOOSE_KEY);
            assert!(host.run_until(PATIENCE, |h| {
                shell::preferences(h.app()).default_directory.as_ref() == Some(&ext)
            }));
            assert_choose(&host, "/tmp/strata-default-dir");

            click(&mut host, RESET_KEY);
            assert!(shell::preferences(host.app()).default_directory.is_none());
            assert_keyboard_stepped_aside(&host);
            assert!(has_state(
                find_by_key(&host.tree(), RESET_KEY).unwrap(),
                "disabled"
            ));

            // Raising thumbnail workers wakes queued renders immediately.
            let gate = RenderGate::new();
            gate.submit_images(2);
            assert!(gate.drive_until(|| gate.started() == 1 && pool_counts() == (0, 0, 1, 1)));
            click(&mut host, "settings-thumbnail-workers-input");
            press(&mut host, Key::Up, Mods::default());
            assert_eq!(
                (
                    shell::preferences(host.app()).thumbnail_workers,
                    browser::worker_limit()
                ),
                (2, 2)
            );
            assert!(gate.drive_until(|| gate.started() == 2 && pool_counts() == (0, 0, 0, 2)));
            assert_eq!(gate.finished(), 0);
            assert!(gate.drain(2));
        },
    );
}

fn can_remove(host: &Offscreen) -> bool {
    find_by_key(&host.tree(), REMOVE_KEY).is_some_and(|button| !has_state(button, "disabled"))
}

#[test]
fn encrypted_volume_switch_and_removal_of_system_disk_thumbnails() {
    hosted(
        MODULE,
        "encrypted_volume_switch_and_removal_of_system_disk_thumbnails",
        |mut host| {
            let system_cache =
                PathBuf::from(std::env::var_os("XDG_CACHE_HOME").unwrap()).join("thumbnails/large");
            let (volume, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            // Both saved before the volume kept its own.
            for folder in [&volume, &elsewhere] {
                let photo = folder.path().join("photo.png");
                std::fs::write(&photo, b"raw").unwrap();
                cache_thumbnail(&photo);
            }
            assert_eq!(pngs_in(&system_cache), 2);

            click(&mut host, "header-settings");
            assert!(host.run_until(PATIENCE, |h| find_by_key(&h.tree(), REMOVE_KEY).is_some()));
            assert!(!can_remove(&host), "no volume is unlocked");

            let _unlocked = private_volumes::declare_for_test(volume.path());
            assert!(host.run_until(PATIENCE, can_remove));
            click(&mut host, REMOVE_KEY);
            assert!(host.run_until(PATIENCE, |h| {
                pngs_in(&system_cache) == 1 && !can_remove(h)
            }));
            assert!(has_cached_thumbnail(&elsewhere.path().join("photo.png")));

            press(&mut host, Key::Escape, Mods::default());
            click(&mut host, "header-settings");
            assert!(
                host.run_until(PATIENCE, can_remove),
                "offered again the next time Settings opens"
            );

            click(&mut host, KEEP_ON_VOLUME_KEY);
            assert!(!shell::preferences(host.app()).encrypted_volume_data_on_volume);
            assert!(private_volumes::roots().is_empty());
            click(&mut host, KEEP_ON_VOLUME_KEY);
            assert!(shell::preferences(host.app()).encrypted_volume_data_on_volume);
            assert_eq!(private_volumes::roots(), [volume.path()]);
        },
    );
}
