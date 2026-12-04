// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::i18n::tr;

use super::{ADD_KEY, BROWSE_KEY, EMPTY_KEY, ERROR_KEY, INPUT_KEY, validate_exclusion_input};
use crate::{
    commands::Holds,
    launch,
    settings_dialog::{
        SettingsDialog,
        tests::{click, press, type_text},
    },
    shell,
    slots::Part,
    test_support::{
        PATIENCE, hosted,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::exclusions::tests";

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["key"] == key).into_iter().next()
}

#[test]
fn validation_rejects_invalid_entries_and_equivalent_duplicates() {
    let current = vec!["cache".into(), "~/Secret".into()];
    for bad in [
        "",
        " ",
        "/",
        "//",
        "~",
        "~/",
        "~/.",
        "/./",
        ".",
        "..",
        "project/build",
        "~user/dir",
        "/var/../log",
        "bad\0name",
    ] {
        assert!(validate_exclusion_input(bad, &current).is_err(), "{bad:?}");
    }
    let home_secret = glib::home_dir()
        .join("Secret")
        .to_string_lossy()
        .into_owned();
    for dup in [" CACHE/ ", "~/Secret/./", &home_secret] {
        assert_eq!(
            validate_exclusion_input(dup, &current),
            Err("This exclusion has already been added.")
        );
    }
    for ok in ["[build]", r"foo\bar", "/var/log"] {
        assert_eq!(validate_exclusion_input(ok, &current), Ok(ok.into()));
    }
    assert_eq!(
        validate_exclusion_input("~/secret", &current),
        Ok(glib::home_dir()
            .join("secret")
            .to_string_lossy()
            .into_owned())
    );
}

#[test]
fn exclusions_editor_adds_validates_browses_removes_and_filters_in_search() {
    hosted(
        MODULE,
        "exclusions_editor_adds_validates_browses_removes_and_filters_in_search",
        |mut host| {
            click(&mut host, "header-settings");
            assert!(find_by_key(&host.tree(), EMPTY_KEY).is_some());

            // Add via Enter; duplicate shows error cleared on edit.
            click(&mut host, INPUT_KEY);
            assert_eq!(
                SettingsDialog::keyboard(host.app()),
                Some(Holds::Modal { field: true })
            );
            type_text(&mut host, "private-build");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                shell::preferences(host.app()).search_exclusions,
                vec!["private-build"]
            );
            assert!(find_by_key(&host.tree(), "settings-search-exclusion-row-0").is_some());

            click(&mut host, INPUT_KEY);
            type_text(&mut host, "PRIVATE-BUILD");
            click(&mut host, ADD_KEY);
            assert_eq!(
                view::text(find_by_key(&host.tree(), ERROR_KEY).unwrap(), "name"),
                tr("This exclusion has already been added.")
            );
            click(&mut host, INPUT_KEY);
            press(&mut host, Key::Backspace, Mods::default());
            assert!(find_by_key(&host.tree(), ERROR_KEY).is_none());

            // Browse populates ~/ path, focuses input, Add saves, Remove restores empty state.
            let picked = launch::home_directory().join("Datasets/large");
            host.app_mut().settings_dialog.folder_picker =
                Some(Rc::new(move |_| Ok(Some(picked.clone()))));
            click(&mut host, BROWSE_KEY);
            assert!(
                host.run_until(PATIENCE, |h| h.app().settings_dialog.exclusions.input.text
                    == "~/Datasets/large")
            );
            idle(&mut host);
            assert!(host.app().settings_dialog.exclusions.focused());
            click(&mut host, ADD_KEY);
            assert_eq!(shell::preferences(host.app()).search_exclusions.len(), 2);

            click(&mut host, "settings-search-exclusion-remove-0");
            click(&mut host, "settings-search-exclusion-remove-0");
            assert!(
                shell::preferences(host.app()).search_exclusions.is_empty()
                    && find_by_key(&host.tree(), EMPTY_KEY).is_some()
            );

            // Search keeps editor visible; Escape clears draft input & error.
            click(&mut host, "settings-search-field");
            type_text(&mut host, "exclusions");
            assert!(find_by_key(&host.tree(), INPUT_KEY).is_some());
            click(&mut host, INPUT_KEY);
            type_text(&mut host, "..");
            click(&mut host, ADD_KEY);
            assert!(find_by_key(&host.tree(), ERROR_KEY).is_some());
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !host.app().settings_dialog.is_open()
                    && host.app().settings_dialog.exclusions.input.text.is_empty()
                    && host.app().settings_dialog.exclusions.error.is_none()
            );
        },
    );
}
