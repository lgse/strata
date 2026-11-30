// SPDX-License-Identifier: MIT

use std::{ffi::OsString, path::PathBuf, rc::Rc};

use rune::Tx;
use strata_components::controls::settings_search::{
    Navigate, SearchIndex, SettingsSearch, SettingsSearchState,
};
use strata_core::model::ActionDefinition;
use strata_desktop::{
    keys::{
        Binding, Keymap, Map,
        bindings::{COPY, CUSTOM_ACTION_1, RENAME, SORT_BY},
    },
    settings::{KeymapOverrides, resolve_keymap},
};
use strata_fs::services::{
    ActionAvailability, ActionCatalog, ActionHandle, ActionLoadFailure, ActionProgram,
    ActionStoreError,
};

use super::{
    Availability, CUSTOM_ACTIONS, IndexInputs, IndexStamp, KEYBOARD_SHORTCUTS, TARGETS,
    build_index, build_index_in, section_heading,
};
use crate::settings_dialog::{actions, keyboard};

struct Harness {
    search: SettingsSearchState,
    index: SearchIndex,
    page: Option<String>,
    navigated: Option<Navigate>,
}

fn harness(index: SearchIndex) -> Harness {
    Harness {
        search: SettingsSearchState::new(),
        index,
        page: None,
        navigated: None,
    }
}

fn search_control() -> SettingsSearch<Harness> {
    SettingsSearch::new(
        "test-search",
        |h: &Harness| &h.search,
        |h: &mut Harness| &mut h.search,
        |h: &Harness| &h.index,
    )
    .on_navigate(|h: &mut Harness, to, _| {
        h.page = Some(to.page.clone());
        h.navigated = Some(to);
    })
}

fn query(index: &SearchIndex, text: &str) -> (Option<String>, Harness) {
    let mut h = harness(index.clone());
    let s = search_control();
    let mut tx = Tx::default();
    h.search.set_text(text);
    s.refresh(&mut h, &mut tx);
    let page = h.page.clone();
    (page, h)
}

fn jump(h: &mut Harness) -> bool {
    let s = search_control();
    let mut tx = Tx::default();
    s.jump(h, &mut tx)
}

fn sample_catalog(name: &str) -> ActionCatalog {
    let def = ActionDefinition::parse(&format!(
        "schema_version = 1\nid = \"resize\"\nname = \"{name}\"\nenabled = true\nmenu = \"top\"\n\n[when]\nextensions = [\"png\"]\n\n[run]\nruntime = \"command\"\nprogram = \"true\"\nargs = [\"{{paths}}\"]\n"
    ))
    .expect("valid test action");
    let handle = Rc::new(ActionHandle {
        definition: def,
        directory: PathBuf::from("/tmp/actions/resize"),
        availability: ActionAvailability::Available(ActionProgram::Command {
            program: OsString::from("/usr/bin/true"),
            arguments: Vec::new(),
        }),
    });
    ActionCatalog::new(vec![handle], Vec::new())
}

fn all_available() -> Availability {
    Availability {
        system: true,
        omarchy: true,
        udiskie: true,
        update_channel: true,
        update_release: true,
        update_notes: true,
    }
}

#[test]
fn keyboard_shortcuts_index_titles_live_bindings_and_custom_action_slots() {
    crate::startup::install_key_library().expect("key library");
    let catalog = sample_catalog("Resize images");
    let mut overrides = KeymapOverrides::default();
    overrides.set_bindings(
        Map::Default,
        RENAME,
        vec![
            Binding::parse("F2").expect("F2"),
            Binding::parse("<Control>r").expect("Ctrl+R"),
            Binding::parse("<Control>e").expect("Ctrl+E"),
        ],
    );
    let keymap = resolve_keymap(&overrides, None);
    let index = build_index(1, all_available(), &keymap, Some(&catalog));
    let s = search_control();

    let rename_id = keyboard::target_id(RENAME);
    let copy_id = keyboard::target_id(COPY);
    let sort_id = keyboard::target_id(SORT_BY);
    let slot_id = keyboard::target_id(CUSTOM_ACTION_1);

    for q in ["Rename", "F2", "Ctrl+R", "Ctrl+E"] {
        let (page, h) = query(&index, q);
        assert_eq!(page.as_deref(), Some("keyboard"), "{q}");
        assert!(s.shows_row(&h, KEYBOARD_SHORTCUTS), "{q}");
        assert!(s.shows_row(&h, &rename_id), "{q}");
        assert!(!s.shows_row(&h, &copy_id), "{q} hides unrelated Copy");
    }

    let (page, h) = query(&index, "Sort chord");
    assert_eq!(page.as_deref(), Some("keyboard"));
    assert!(s.shows_row(&h, KEYBOARD_SHORTCUTS));
    assert!(s.shows_row(&h, &sort_id));
    assert!(!s.shows_row(&h, &copy_id));

    let (page, h) = query(&index, "Resize images");
    assert_eq!(page.as_deref(), Some("actions"));
    assert!(s.shows_row(&h, CUSTOM_ACTIONS));
    assert!(s.shows_row(&h, &actions::action_target_id("resize")));
    assert!(s.shows_page(&h, "keyboard"));
    assert!(s.shows_row(&h, KEYBOARD_SHORTCUTS));
    assert!(s.shows_row(&h, &slot_id));
    assert!(!s.shows_row(&h, &copy_id));

    // "keybindings" keeps General's Shortcuts button row as best page while listing all Keyboard rows.
    let (page, h) = query(&index, "keybindings");
    assert_eq!(page.as_deref(), Some("general"));
    assert!(s.shows_row(&h, "hints"));
    assert!(s.shows_page(&h, "keyboard"));
    assert!(s.shows_row(&h, KEYBOARD_SHORTCUTS));
    assert!(s.shows_row(&h, &rename_id));
    assert!(s.shows_row(&h, &copy_id));
    assert!(s.shows_row(&h, &sort_id));
}

#[test]
fn shortcut_rows_never_take_a_query_from_a_setting() {
    crate::startup::install_key_library().expect("key library");
    let keymap = Keymap::defaults();
    let avail = all_available();
    let with_shortcuts = build_index(1, avail, &keymap, None);
    let mut settings_only = with_shortcuts.clone();
    settings_only.rows.retain(|row| row.group.is_none());

    let mut words: Vec<&str> = TARGETS
        .iter()
        .flat_map(|target| {
            let heading = target
                .section
                .and_then(section_heading)
                .into_iter()
                .flat_map(str::split_whitespace);
            target
                .title
                .split_whitespace()
                .chain(target.aliases.split_whitespace())
                .chain(heading)
        })
        .collect();
    words.sort_unstable();
    words.dedup();

    let mut taken = Vec::new();
    for word in words {
        let (setting_page, _) = query(&settings_only, word);
        let (combined_page, _) = query(&with_shortcuts, word);
        if setting_page.is_some() && combined_page != setting_page {
            taken.push(format!("{word}: {setting_page:?} became {combined_page:?}"));
        }
    }
    assert!(taken.is_empty(), "{taken:#?}");

    let (rename_page, _) = query(&with_shortcuts, "Rename");
    assert_eq!(rename_page.as_deref(), Some("keyboard"));
}

#[test]
fn updates_release_and_notes_targets_follow_availability() {
    crate::startup::install_key_library().expect("key library");
    let keymap = Keymap::defaults();
    let s = search_control();

    let unavailable = Availability {
        update_channel: false,
        update_release: false,
        update_notes: false,
        ..all_available()
    };
    let hidden_index = build_index(1, unavailable, &keymap, None);
    assert!(
        hidden_index.rows.iter().all(|row| row.key != "channel"),
        "channel target must be omitted from the search index when update_channel is false"
    );
    for q in [
        "Release channel",
        "rollback",
        "downgrade",
        "release notes",
        "changelog",
    ] {
        let (_, h) = query(&hidden_index, q);
        assert!(
            h.search.no_results(),
            "{q:?} should not match when release channel, release picker, and release notes are unavailable"
        );
    }

    let shown_index = build_index(2, all_available(), &keymap, None);
    for q in ["Release channel", "stable", "nightly"] {
        let (page, h) = query(&shown_index, q);
        assert_eq!(page.as_deref(), Some("updates"), "{q:?}");
        assert!(s.shows_row(&h, "channel"), "{q:?}");
        assert!(!s.shows_row(&h, "release"), "{q:?}");
    }
    for q in [
        "rollback",
        "downgrade",
        "previous version",
        "Install a specific release",
    ] {
        let (page, h) = query(&shown_index, q);
        assert_eq!(page.as_deref(), Some("updates"), "{q:?}");
        assert!(s.shows_row(&h, "release"), "{q:?}");
        assert!(!s.shows_row(&h, "notes"), "{q:?}");
    }
    for q in ["release notes", "changelog"] {
        let (page, h) = query(&shown_index, q);
        assert_eq!(page.as_deref(), Some("updates"), "{q:?}");
        assert!(s.shows_row(&h, "notes"), "{q:?}");
        assert!(!s.shows_row(&h, "release"), "{q:?}");
    }
}

#[test]
fn desktop_integration_and_traditional_chinese_aliases_match_their_rows() {
    crate::startup::install_key_library().expect("key library");
    let keymap = Keymap::defaults();
    let index = build_index(1, all_available(), &keymap, None);
    let s = search_control();

    let (page, h) = query(&index, "desktop integration");
    assert_eq!(page.as_deref(), Some("general"));
    assert!(s.shows_row(&h, "desktop"));
    assert!(s.shows_section(&h, "desktop-integration"));

    let (page, h) = query(&index, "luks");
    assert_eq!(page.as_deref(), Some("general"));
    assert!(s.shows_row(&h, "udiskie-unlock"));
    assert!(!s.shows_row(&h, "desktop"));

    let (page, h) = query(&index, "正體中文");
    assert_eq!(page.as_deref(), Some("general"));
    assert!(s.shows_row(&h, "language"));
}

#[test]
fn desktop_integration_search_matches_and_jumps_when_udiskie_unavailable() {
    crate::startup::install_key_library().expect("key library");
    let keymap = Keymap::defaults();
    let without_udiskie = Availability {
        udiskie: false,
        ..all_available()
    };
    let index = build_index_in("en", 1, without_udiskie, &keymap, None);
    assert!(
        index.rows.iter().all(|row| row.key != "udiskie-unlock"),
        "udiskie-unlock must be omitted from the search index when udiskie is unavailable"
    );
    let s = search_control();

    let (page, mut h) = query(&index, "desktop integration");
    assert!(!h.search.no_results());
    assert_eq!(page.as_deref(), Some("general"));
    assert!(s.shows_row(&h, "desktop"));
    assert!(s.shows_section(&h, "desktop-integration"));

    assert!(jump(&mut h));
    assert_eq!(
        h.navigated,
        Some(Navigate {
            page: "general".to_owned(),
            row: Some("desktop".to_owned()),
        })
    );
    assert_eq!(h.search.highlighted(), Some("desktop"));
}

#[test]
fn localized_section_headings_match_rows_including_desktop_integration_without_udiskie() {
    crate::startup::install_key_library().expect("key library");
    let keymap = Keymap::defaults();
    let without_udiskie = Availability {
        udiskie: false,
        ..all_available()
    };
    let s = search_control();

    let cases = [
        (
            "fr",
            "Intégration au bureau",
            "general",
            "desktop",
            "desktop-integration",
        ),
        (
            "fr",
            "desktop integration",
            "general",
            "desktop",
            "desktop-integration",
        ),
        (
            "de",
            "Desktop-Integration",
            "general",
            "desktop",
            "desktop-integration",
        ),
        (
            "ja",
            "デスクトップ統合",
            "general",
            "desktop",
            "desktop-integration",
        ),
        (
            "fr",
            "Boutons de fenêtre",
            "general",
            "window-minimize",
            "window-buttons",
        ),
        (
            "en",
            "Search & filtering",
            "general",
            "search-results",
            "search",
        ),
        ("en", "File icons", "theme", "show-thumbnails", "file-icons"),
    ];

    for (locale, text, expected_page, expected_row, expected_section) in cases {
        let index = build_index_in(locale, 1, without_udiskie, &keymap, None);
        let (page, mut h) = query(&index, text);
        assert!(!h.search.no_results(), "{locale}: {text:?}");
        assert_eq!(page.as_deref(), Some(expected_page), "{locale}: {text:?}");
        assert!(s.shows_row(&h, expected_row), "{locale}: {text:?}");
        assert!(s.shows_section(&h, expected_section), "{locale}: {text:?}");

        if expected_row == "desktop" {
            assert!(jump(&mut h), "{locale}: {text:?}");
            assert_eq!(
                h.navigated,
                Some(Navigate {
                    page: "general".to_owned(),
                    row: Some("desktop".to_owned()),
                }),
                "{locale}: {text:?}"
            );
            assert_eq!(
                h.search.highlighted(),
                Some("desktop"),
                "{locale}: {text:?}"
            );
        }
    }
}

fn action_handle(id: &str, name: &str, description: Option<&str>) -> Rc<ActionHandle> {
    let desc_line = description.map_or_else(String::new, |d| format!("description = \"{d}\"\n"));
    let def = ActionDefinition::parse(&format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\n{desc_line}enabled = true\nmenu = \"submenu\"\n\n[when]\n\n[run]\nruntime = \"command\"\nprogram = \"true\"\nargs = [\"{{paths}}\"]\n"
    ))
    .expect("valid test action");
    Rc::new(ActionHandle {
        definition: def,
        directory: PathBuf::from(format!("/tmp/actions/{id}")),
        availability: ActionAvailability::Available(ActionProgram::Command {
            program: OsString::from("/usr/bin/true"),
            arguments: Vec::new(),
        }),
    })
}

#[test]
fn custom_actions_and_load_failures_index_filter_and_jump() {
    crate::startup::install_key_library().expect("key library");
    let keymap = Keymap::defaults();
    let catalog = ActionCatalog::new(
        vec![
            action_handle(
                "printer-mark",
                "Printer Mark",
                Some("Stamp PDFs with crop marks"),
            ),
            action_handle("backup-zip", "Backup Zip", Some("Compress selected folder")),
        ],
        vec![
            ActionLoadFailure {
                directory: "missing-tool".to_owned(),
                error: ActionStoreError::MissingProgram("exiftool".to_owned()),
            },
            ActionLoadFailure {
                directory: "bad-id".to_owned(),
                error: ActionStoreError::IdMismatch {
                    declared: "other".to_owned(),
                    directory: "bad-id".to_owned(),
                },
            },
        ],
    );
    let index = build_index_in("en", 1, all_available(), &keymap, Some(&catalog));
    let s = search_control();

    let printer_target = actions::action_target_id("printer-mark");
    let backup_target = actions::action_target_id("backup-zip");
    let missing_target = actions::problem_target_id("missing-tool");
    let bad_id_target = actions::problem_target_id("bad-id");

    // Installed action matches by name, id, and description and jumps to its row on Actions.
    for q in ["Printer Mark", "printer-mark", "crop marks"] {
        let (page, mut h) = query(&index, q);
        assert_eq!(page.as_deref(), Some("actions"), "{q:?}");
        assert!(s.shows_row(&h, CUSTOM_ACTIONS), "{q:?}");
        assert!(s.shows_section(&h, "actions-group"), "{q:?}");
        assert!(s.shows_row(&h, &printer_target), "{q:?}");
        assert!(!s.shows_row(&h, &backup_target), "{q:?}");
        assert!(!s.shows_row(&h, &missing_target), "{q:?}");
        assert!(jump(&mut h), "{q:?}");
        assert_eq!(
            h.navigated,
            Some(Navigate {
                page: "actions".to_owned(),
                row: Some(printer_target.clone()),
            }),
            "{q:?}"
        );
        assert_eq!(
            h.search.highlighted(),
            Some(printer_target.as_str()),
            "{q:?}"
        );
    }

    // Broken action failure matches by directory name and error detail and jumps to its problem row.
    for q in ["missing-tool", "exiftool"] {
        let (page, mut h) = query(&index, q);
        assert_eq!(page.as_deref(), Some("actions"), "{q:?}");
        assert!(s.shows_row(&h, CUSTOM_ACTIONS), "{q:?}");
        assert!(s.shows_row(&h, &missing_target), "{q:?}");
        assert!(!s.shows_row(&h, &bad_id_target), "{q:?}");
        assert!(!s.shows_row(&h, &printer_target), "{q:?}");
        assert!(jump(&mut h), "{q:?}");
        assert_eq!(
            h.navigated,
            Some(Navigate {
                page: "actions".to_owned(),
                row: Some(missing_target.clone()),
            }),
            "{q:?}"
        );
        assert_eq!(
            h.search.highlighted(),
            Some(missing_target.as_str()),
            "{q:?}"
        );
    }

    // "problems" (and localized "PROBLÈMES") surfaces broken actions on Actions without valid actions.
    let (_, h) = query(&index, "problems");
    assert!(s.shows_page(&h, "actions"));
    assert!(s.shows_row(&h, &missing_target));
    assert!(s.shows_row(&h, &bad_id_target));
    assert!(!s.shows_row(&h, &printer_target));

    let fr_index = build_index_in("fr", 2, all_available(), &keymap, Some(&catalog));
    let (_, h_fr) = query(&fr_index, "PROBLÈMES");
    assert!(s.shows_page(&h_fr, "actions"));
    assert!(s.shows_row(&h_fr, &missing_target));
    assert!(!s.shows_row(&h_fr, &printer_target));

    let healthy_catalog = ActionCatalog::new(
        vec![action_handle("printer-mark", "Printer Mark", None)],
        Vec::new(),
    );
    let healthy_index = build_index_in("en", 3, all_available(), &keymap, Some(&healthy_catalog));
    let (_, h_healthy) = query(&healthy_index, "problems");
    assert!(!s.shows_page(&h_healthy, "actions"));

    // Broad "custom actions" shows every installed action and failure; "new custom action" hides both.
    let (page, h) = query(&index, "custom actions");
    assert_eq!(page.as_deref(), Some("actions"));
    assert!(s.shows_row(&h, &printer_target));
    assert!(s.shows_row(&h, &backup_target));
    assert!(s.shows_row(&h, &missing_target));

    let (page, h) = query(&index, "new custom action");
    assert_eq!(page.as_deref(), Some("actions"));
    assert!(!s.shows_row(&h, CUSTOM_ACTIONS));
    assert!(!s.shows_row(&h, &printer_target));
    assert!(!s.shows_row(&h, &missing_target));

    // IndexStamp invalidates whenever the Rc<ActionCatalog> is replaced.
    let rc_keymap = Rc::new(keymap);
    let rc_first = Rc::new(catalog);
    let rc_second = Rc::new(healthy_catalog);
    let stamp = IndexStamp::new(
        "en".to_owned(),
        all_available(),
        Some(Rc::clone(&rc_keymap)),
        Some(Rc::clone(&rc_first)),
    );
    assert!(stamp.matches(
        "en",
        &IndexInputs {
            avail: all_available(),
            keymap: &rc_keymap,
            catalog: Some(&rc_first),
        }
    ));
    assert!(!stamp.matches(
        "en",
        &IndexInputs {
            avail: all_available(),
            keymap: &rc_keymap,
            catalog: Some(&rc_second),
        }
    ));
}
