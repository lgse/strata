// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use rune::{Key, KeyEvent, Mods};
use strata_core::{i18n::file_size, model::Location};
use strata_desktop::keys::{Map, bindings::ACTIONS_SIZE, conflicts};

use super::{DriveSpace, ItemStatus};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, hosted, send_key,
        view::{all, idle, text},
    },
};

const MODULE: &str = "size_calculator::tests";

fn char_key(s: &str) -> Key {
    Key::Text(s.to_owned())
}

fn k(h: &mut Offscreen, s: &str) {
    press_key(h, char_key(s), Mods::default());
}

fn flash(h: &Offscreen) -> Option<String> {
    all(&h.tree(), &|n| n["key"] == "footer-flash")
        .first()
        .map(|n| text(n, "name"))
}

fn open_and_focus(h: &mut Offscreen, root: &Path) {
    h.app().open(Location::local(root));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(h);
    h.runtime().update(|a, tx| {
        if let Some(view) = shell::view_focus(a) {
            tx.focus(view, true);
        }
    });
    idle(h);
}

fn enable_tenxer(h: &mut Offscreen) {
    h.runtime().update(|a, _| {
        shell::saved(a).change(|s| s.tenxer_mode = true);
        shell::live_keys(a).follow(shell::preferences(a));
    });
    idle(h);
}

fn wait_measured(h: &mut Offscreen) {
    assert!(h.run_until(PATIENCE, |h| {
        h.app().size_calculator.open
            && h.app()
                .size_calculator
                .dialog
                .as_ref()
                .is_some_and(|d| !d.spinning)
    }));
    idle(h);
}

fn press_key(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    idle(h);
}

#[test]
fn tenxer_chord_calculates_current_folder_single_item_and_multi_selection_with_free_space() {
    hosted(
        MODULE,
        "tenxer_chord_calculates_current_folder_single_item_and_multi_selection_with_free_space",
        |mut h| {
            let root = tempfile::tempdir().unwrap();
            let alpha = root.path().join("alpha");
            let beta = root.path().join("beta");
            fs::create_dir(&alpha).unwrap();
            fs::create_dir(&beta).unwrap();
            fs::write(alpha.join("a.bin"), vec![1u8; 400]).unwrap();
            fs::write(beta.join("b.bin"), vec![2u8; 600]).unwrap();
            fs::write(root.path().join("notes.txt"), vec![3u8; 250]).unwrap();

            enable_tenxer(&mut h);
            open_and_focus(&mut h, root.path());

            // 1. No files selected -> current folder size + free space.
            k(&mut h, ";");
            k(&mut h, "s");
            wait_measured(&mut h);
            {
                let dialog = h.app().size_calculator.dialog.as_ref().unwrap();
                assert_eq!(dialog.subtitle, "Current folder");
                assert_eq!(dialog.size, file_size(1250));
                assert!(dialog.items.is_empty());
                assert!(matches!(
                    dialog.drive_space,
                    DriveSpace::Known { total, available } if total > 0 && available > 0
                ));
            }
            // Escape dismisses the popup cleanly.
            press_key(&mut h, Key::Escape, Mods::default());
            assert!(!h.app().size_calculator.open);

            // 2. Select first folder (`alpha`) with Space -> Selected folder size.
            k(&mut h, " ");
            k(&mut h, ";");
            k(&mut h, "s");
            wait_measured(&mut h);
            {
                let dialog = h.app().size_calculator.dialog.as_ref().unwrap();
                assert_eq!(dialog.title, "alpha");
                assert_eq!(dialog.subtitle, "Selected folder");
                assert_eq!(dialog.size, file_size(400));
                assert!(dialog.items.is_empty());
            }
            press_key(&mut h, Key::Escape, Mods::default());

            // 3. Space moved cursor to `beta`; Space again selects `beta` too -> multi-selection with per-item sizes.
            k(&mut h, " ");
            // Cursor is now on `notes.txt`; Space selects it as well (2 folders + 1 file).
            k(&mut h, " ");
            k(&mut h, ";");
            k(&mut h, "s");
            wait_measured(&mut h);
            {
                let dialog = h.app().size_calculator.dialog.as_ref().unwrap();
                assert_eq!(dialog.subtitle, "Selected items");
                assert_eq!(dialog.size, file_size(1250));
                assert_eq!(dialog.items.len(), 3);
                assert_eq!(dialog.items[0].name, "alpha");
                assert_eq!(
                    dialog.items[0].status,
                    ItemStatus::Known {
                        bytes: 400,
                        truncated: false,
                    }
                );
                assert_eq!(dialog.items[1].name, "beta");
                assert_eq!(
                    dialog.items[1].status,
                    ItemStatus::Known {
                        bytes: 600,
                        truncated: false,
                    }
                );
                assert_eq!(dialog.items[2].name, "notes.txt");
                assert_eq!(
                    dialog.items[2].status,
                    ItemStatus::Known {
                        bytes: 250,
                        truncated: false,
                    }
                );
            }
            press_key(&mut h, Key::Escape, Mods::default());

            // 4. Deselect `alpha` and `beta`, leaving only `notes.txt` -> Selected file.
            k(&mut h, "k");
            k(&mut h, "k");
            k(&mut h, " ");
            k(&mut h, " ");
            k(&mut h, ";");
            k(&mut h, "s");
            wait_measured(&mut h);
            {
                let dialog = h.app().size_calculator.dialog.as_ref().unwrap();
                assert_eq!(dialog.title, "notes.txt");
                assert_eq!(dialog.subtitle, "Selected file");
                assert_eq!(dialog.size, file_size(250));
                assert!(dialog.contains.is_none());
            }
        },
    );
}

#[test]
fn default_mode_ships_empty_keybind_and_runs_when_bound_in_settings() {
    assert!(ACTIONS_SIZE.defaults(Map::Default).is_empty());
    assert!(!ACTIONS_SIZE.defaults(Map::Tenxer).is_empty());
    assert!(!conflicts::no_path(ACTIONS_SIZE, Map::Default));

    hosted(
        MODULE,
        "default_mode_ships_empty_keybind_and_runs_when_bound_in_settings",
        |mut h| {
            let root = tempfile::tempdir().unwrap();
            fs::write(root.path().join("only.bin"), vec![7u8; 512]).unwrap();
            open_and_focus(&mut h, root.path());

            h.runtime().update(|a, _| {
                shell::saved(a).change(|s| {
                    s.keymap.default.insert(
                        ACTIONS_SIZE.id().into(),
                        toml::Value::Array(vec![toml::Value::String("<Control><Alt>s".into())]),
                    );
                });
                shell::live_keys(a).follow(shell::preferences(a));
            });
            idle(&mut h);

            // Nothing selected yet (load cursor only) -> current folder size.
            press_key(
                &mut h,
                char_key("s"),
                Mods {
                    ctrl: true,
                    alt: true,
                    ..Default::default()
                },
            );
            wait_measured(&mut h);
            let dialog = h.app().size_calculator.dialog.as_ref().unwrap();
            assert_eq!(dialog.subtitle, "Current folder");
            assert_eq!(dialog.size, file_size(512));
        },
    );
}

#[test]
fn tenxer_recent_folder_flashes_unavailable() {
    hosted(
        MODULE,
        "tenxer_recent_folder_flashes_unavailable",
        |mut h| {
            let recent = Location::uri("recent:///");
            enable_tenxer(&mut h);
            h.app().open(recent.clone());
            assert!(h.run_until(PATIENCE, |h| {
                h.app().browser().location_at(0) == Some(recent.clone())
            }));
            idle(&mut h);
            h.runtime().update(|a, tx| {
                if let Some(view) = shell::view_focus(a) {
                    tx.focus(view, true);
                }
            });
            idle(&mut h);

            k(&mut h, ";");
            k(&mut h, "s");
            assert!(!h.app().size_calculator.open);
            assert_eq!(flash(&h).as_deref(), Some("Can’t calculate size here"));
        },
    );
}
