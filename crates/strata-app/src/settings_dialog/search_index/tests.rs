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

fn control() -> SettingsSearch<Harness> {
    SettingsSearch::new(
        "s",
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
    let mut h = Harness {
        search: SettingsSearchState::new(),
        index: index.clone(),
        page: None,
        navigated: None,
    };
    h.search.set_text(text);
    control().refresh(&mut h, &mut Tx::default());
    (h.page.clone(), h)
}

fn action(id: &str, name: &str, desc: Option<&str>) -> Rc<ActionHandle> {
    let d = desc.map_or_else(String::new, |d| format!("description = \"{d}\"\n"));
    let def = ActionDefinition::parse(&format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\n{d}enabled = true\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"true\"\nargs = [\"{{paths}}\"]\n"
    )).unwrap();
    Rc::new(ActionHandle {
        definition: def,
        directory: PathBuf::from(format!("/tmp/actions/{id}")),
        availability: ActionAvailability::Available(ActionProgram::Command {
            program: OsString::from("/usr/bin/true"),
            arguments: Vec::new(),
        }),
    })
}

fn all_avail() -> Availability {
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
fn shortcut_rows_never_take_a_query_from_a_setting() {
    crate::startup::install_key_library().unwrap();
    let with = build_index(1, all_avail(), &Keymap::defaults(), None, None);
    let mut only = with.clone();
    only.rows.retain(|r| r.group.is_none());

    let mut words: Vec<&str> = TARGETS
        .iter()
        .flat_map(|t| {
            t.title
                .split_whitespace()
                .chain(t.aliases.split_whitespace())
                .chain(
                    t.section
                        .and_then(section_heading)
                        .into_iter()
                        .flat_map(str::split_whitespace),
                )
        })
        .collect();
    words.sort_unstable();
    words.dedup();

    let taken: Vec<_> = words
        .into_iter()
        .filter_map(|w| {
            let (sp, cp) = (query(&only, w).0, query(&with, w).0);
            (sp.is_some() && cp != sp).then(|| format!("{w}: {sp:?} -> {cp:?}"))
        })
        .collect();
    assert!(taken.is_empty(), "{taken:#?}");
    assert_eq!(query(&with, "Rename").0.as_deref(), Some("keyboard"));
}

#[test]
fn shortcuts_availability_aliases_localized_headings_and_actions_index_match_and_jump() {
    crate::startup::install_key_library().unwrap();
    let catalog = ActionCatalog::new(
        vec![
            action(
                "printer-mark",
                "Printer Mark",
                Some("Stamp PDFs with crop marks"),
            ),
            action("backup-zip", "Backup Zip", None),
        ],
        vec![ActionLoadFailure {
            directory: "missing-tool".into(),
            error: ActionStoreError::MissingProgram("exiftool".into()),
        }],
    );
    let mut ov = KeymapOverrides::default();
    ov.set_bindings(
        Map::Default,
        RENAME,
        ["F2", "<Control>e"]
            .into_iter()
            .map(|a| Binding::parse(a).unwrap())
            .collect(),
    );
    let keymap = resolve_keymap(&ov, None);
    let idx = build_index_in("en", 1, all_avail(), &keymap, Some(&catalog), None);
    let s = control();

    let (ren, copy, sort, slot, prt, bak, miss) = (
        keyboard::target_id(RENAME),
        keyboard::target_id(COPY),
        keyboard::target_id(SORT_BY),
        keyboard::target_id(CUSTOM_ACTION_1),
        actions::action_target_id("printer-mark"),
        actions::action_target_id("backup-zip"),
        actions::problem_target_id("missing-tool"),
    );

    for (q, page, shown, hidden) in [
        ("Ctrl+E", "keyboard", ren.as_str(), copy.as_str()),
        ("Sort chord", "keyboard", sort.as_str(), copy.as_str()),
        ("keybindings", "general", "hints", ""),
        ("luks", "general", "udiskie-unlock", "desktop"),
        ("正體中文", "general", "language", ""),
        ("Release channel", "updates", "channel", "release"),
        ("rollback", "updates", "release", "notes"),
        ("release notes", "updates", "notes", "release"),
        ("crop marks", "actions", prt.as_str(), bak.as_str()),
        ("exiftool", "actions", miss.as_str(), prt.as_str()),
    ] {
        let (p, h) = query(&idx, q);
        assert_eq!(p.as_deref(), Some(page), "{q}");
        assert!(s.shows_row(&h, shown), "{q}");
        if !hidden.is_empty() {
            assert!(!s.shows_row(&h, hidden), "{q}");
        }
    }
    let (_, h_prt) = query(&idx, "Printer Mark");
    assert!(
        s.shows_page(&h_prt, "keyboard")
            && s.shows_row(&h_prt, &slot)
            && s.shows_row(&h_prt, KEYBOARD_SHORTCUTS)
    );

    // Availability flags gate updates & udiskie; localized headings match and jump even without udiskie.
    let gated = Availability {
        udiskie: false,
        update_channel: false,
        update_release: false,
        update_notes: false,
        ..all_avail()
    };
    let hidden_idx = build_index_in("en", 2, gated, &keymap, None, None);
    assert!(
        hidden_idx
            .rows
            .iter()
            .all(|r| r.key != "channel" && r.key != "udiskie-unlock")
    );
    for q in ["Release channel", "rollback", "release notes"] {
        assert!(query(&hidden_idx, q).1.search.no_results(), "{q}");
    }
    for (loc, text, page, row, sec) in [
        (
            "fr",
            "Intégration au bureau",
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
        ("en", "File icons", "theme", "show-thumbnails", "file-icons"),
    ] {
        let i = build_index_in(loc, 1, gated, &keymap, None, None);
        let (p, mut h) = query(&i, text);
        assert!(
            p.as_deref() == Some(page) && s.shows_row(&h, row) && s.shows_section(&h, sec),
            "{loc}:{text}"
        );
        if row == "desktop" {
            assert!(s.jump(&mut h, &mut Tx::default()));
            assert_eq!(
                h.navigated,
                Some(Navigate {
                    page: "general".into(),
                    row: Some("desktop".into())
                })
            );
        }
    }

    // "problems" / localized "PROBLÈMES" surface only failures; broad vs specific custom actions; IndexStamp invalidation.
    for (loc, q) in [("en", "problems"), ("fr", "PROBLÈMES")] {
        let (_, h) = query(
            &build_index_in(loc, 2, all_avail(), &keymap, Some(&catalog), None),
            q,
        );
        assert!(s.shows_row(&h, &miss) && !s.shows_row(&h, &prt));
    }
    let (_, h_new) = query(&idx, "new custom action");
    assert!(!s.shows_row(&h_new, CUSTOM_ACTIONS) && !s.shows_row(&h_new, &prt));

    let healthy = ActionCatalog::new(
        vec![action("printer-mark", "Printer Mark", None)],
        Vec::new(),
    );
    let (rc_km, rc_a, rc_b) = (Rc::new(keymap), Rc::new(catalog), Rc::new(healthy));
    let stamp = IndexStamp::new(
        "en".into(),
        all_avail(),
        Some(Rc::clone(&rc_km)),
        Some(Rc::clone(&rc_a)),
        1,
    );
    assert!(stamp.matches(
        "en",
        &IndexInputs {
            avail: all_avail(),
            keymap: &rc_km,
            catalog: Some(&rc_a),
            plugins: None,
            plugins_revision: 1,
        }
    ));
    assert!(!stamp.matches(
        "en",
        &IndexInputs {
            avail: all_avail(),
            keymap: &rc_km,
            catalog: Some(&rc_b),
            plugins: None,
            plugins_revision: 1,
        }
    ));
    assert!(!stamp.matches(
        "en",
        &IndexInputs {
            avail: all_avail(),
            keymap: &rc_km,
            catalog: Some(&rc_a),
            plugins: None,
            plugins_revision: 2,
        }
    ));
}
