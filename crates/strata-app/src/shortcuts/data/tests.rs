// SPDX-License-Identifier: MIT

use rune::{Chord, ChordKey, ChordMod};
use strata_desktop::keys::{
    Binding, CUSTOM_ACTIONS, Key, Keymap, Keys, Map,
    bindings::{
        DOWN, ESCAPE, FOCUS_NEXT, MEDIA_SEEK_BACK, MEDIA_SEEK_FORWARD, REFERENCE,
        REFERENCE_CATEGORIES, REFERENCE_LIST, REFERENCE_SEARCH, RENAME, UP,
    },
    shown, use_keymap,
};

use super::{around_keys, caps, chord, labels, panel_keys, rows};
use crate::shortcuts::contents::{ChooserRequest, ChooserScope, Mode};

fn library() {
    crate::startup::install_key_library().expect("the key library");
}

#[test]
fn keycaps_read_as_gtk_labels_the_keys() {
    library();
    let seek = Keys::Any(shown![MEDIA_SEEK_BACK, MEDIA_SEEK_FORWARD]);
    let caps = caps(&seek);
    assert_eq!(caps.0, [vec!["Ctrl+Alt+←"], vec!["→"]]);
    assert_eq!(caps.text(), strata_desktop::keys::label(&seek));
}

#[test]
fn a_context_puts_its_words_around_the_keys() {
    assert_eq!(
        around_keys("%{keys} at first pane"),
        (String::new(), " at first pane".to_owned())
    );
    assert_eq!(
        around_keys("%{keys} in %{go} / %{move_to} / %{copy_to}"),
        (
            String::new(),
            " in go \u{203a} / move to \u{203a} / copy to \u{203a}".to_owned()
        )
    );
    assert_eq!(
        around_keys("%{keys} in %{jump} / %{recent}"),
        (
            String::new(),
            " in jump \u{203a} / recent \u{203a}".to_owned()
        )
    );
}

fn assert_no_placeholder(context: &str, text: &str) {
    assert!(!text.contains("%{"), "uninterpolated {context}: {text:?}");
}

fn assert_rows_have_no_placeholders(mode: Mode, tenxer: bool, chooser: Option<ChooserScope>) {
    let data = rows(mode, tenxer, chooser, 1);
    assert!(!data.sections.is_empty());
    for section in &data.sections {
        assert_no_placeholder("section title", &section.title);
        for shortcut in &section.rows {
            let tag = format!("{mode:?} (tenxer={tenxer}, chooser={chooser:?})");
            assert_no_placeholder(&format!("action in {tag}"), &shortcut.action);
            assert_no_placeholder(&format!("key_text in {tag}"), &shortcut.key_text());
            for term in &shortcut.search {
                assert_no_placeholder(&format!("search term in {tag}"), term);
            }
        }
    }
}

#[test]
fn no_reference_text_leaves_uninterpolated_placeholders() {
    library();
    let keymap = Keymap::defaults().with(
        Map::Default,
        CUSTOM_ACTIONS[0],
        vec![Binding::ctrl_alt(Key::k)],
    );
    let _keymap = use_keymap(keymap);

    let panel_labels = labels();
    for text in [
        &panel_labels.title,
        &panel_labels.search,
        &panel_labels.categories,
        &panel_labels.all,
        &panel_labels.results,
        &panel_labels.no_match,
    ]
    .into_iter()
    .chain(&panel_labels.note)
    {
        assert!(!text.is_empty(), "reference label must not be empty");
        assert_no_placeholder("label", text);
    }
    for n in [1, 2, 5] {
        let count_text = (panel_labels.count)(n);
        let match_text = (panel_labels.matches)(n);
        assert!(!count_text.is_empty());
        assert!(!match_text.is_empty());
        assert_no_placeholder("count", &count_text);
        assert_no_placeholder("matches", &match_text);
    }

    for tenxer in [false, true] {
        for mode in [Mode::Columns, Mode::Icons, Mode::List] {
            assert_rows_have_no_placeholders(mode, tenxer, None);
        }
    }
    for request in [
        ChooserRequest::Files,
        ChooserRequest::Folders,
        ChooserRequest::SaveFile,
        ChooserRequest::SaveFiles,
    ] {
        for multiple in [false, true] {
            for confined in [false, true] {
                assert_rows_have_no_placeholders(
                    Mode::List,
                    true,
                    Some(ChooserScope {
                        request,
                        multiple,
                        confined,
                    }),
                );
            }
        }
    }
}

#[test]
fn a_saved_keymap_moves_a_rows_keys() {
    library();
    let keymap = Keymap::defaults().with(Map::Default, RENAME, vec![Binding::ctrl(Key::e)]);
    let _keymap = use_keymap(keymap);
    let data = rows(Mode::Columns, false, None, 1);
    let rename = data
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.action == "Rename")
        .expect("a Rename row");
    assert_eq!(rename.key_text(), "Ctrl+E");
}

#[test]
fn chooser_reference_lists_global_search_only_when_unconfined() {
    library();
    let open = rows(
        Mode::List,
        true,
        Some(ChooserScope {
            request: ChooserRequest::Files,
            multiple: false,
            confined: false,
        }),
        1,
    );
    let open_rows: Vec<(&str, String)> = open
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .map(|row| (row.action.as_str(), row.key_text()))
        .collect();
    assert!(
        open_rows
            .iter()
            .any(|(action, keys)| *action == "Open global search" && keys == "Ctrl+K"),
        "unconfined chooser reference lists Ctrl+K global search"
    );
    assert!(
        open_rows
            .iter()
            .any(|(action, _)| *action == "Choose the file"),
        "chooser reference includes chooser request rows"
    );
    for unavailable in [
        "Yank / cut the selection, or the focused item",
        "Close the current window",
        "Toggle folder peek for the focused directory",
        "Toggle the focused item and move down",
    ] {
        assert!(
            !open_rows.iter().any(|(action, _)| *action == unavailable),
            "chooser reference omits unavailable row {unavailable:?}"
        );
    }

    let confined = rows(
        Mode::List,
        true,
        Some(ChooserScope {
            request: ChooserRequest::Folders,
            multiple: false,
            confined: true,
        }),
        1,
    );
    assert!(
        !confined
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .any(|row| row.action == "Open global search"),
        "device-confined chooser reference omits global search"
    );
}

#[test]
fn the_panel_answers_the_keymaps_keys() {
    library();
    let keymap = Keymap::defaults().with(
        Map::Default,
        REFERENCE_CATEGORIES,
        vec![Binding::ctrl(Key::g)],
    );
    let _keymap = use_keymap(keymap);
    let keys = panel_keys(false);
    assert_eq!(keys.toggle, [Chord::new(ChordKey::Function(1))]);
    assert_eq!(
        keys.categories,
        [Chord::new(ChordKey::Char('g')).with(ChordMod::Ctrl)]
    );
    assert_eq!(
        chord(REFERENCE.bindings_in(Map::Default)[0]),
        Some(Chord::new(ChordKey::Function(1)))
    );
}

#[test]
fn tenxer_panel_keys_follow_reference_unbinds_and_rebinds() {
    library();

    // Default 10xer keymap keeps F1, ~, and the US Shift+` layout fallback.
    let _defaults = use_keymap(Keymap::defaults());
    let default_tenxer = panel_keys(true);
    assert_eq!(
        default_tenxer.toggle,
        [
            Chord::new(ChordKey::Function(1)),
            Chord::new(ChordKey::Char('~')),
            strata_components::footer::reference::tilde(),
        ]
    );
    drop(_defaults);

    // Unbinding ~ in 10xer mode removes both ~ and its Shift+` fallback.
    let no_tilde = Keymap::defaults().with(Map::Tenxer, REFERENCE, vec![Binding::plain(Key::F1)]);
    let _no_tilde = use_keymap(no_tilde);
    assert_eq!(panel_keys(true).toggle, [Chord::new(ChordKey::Function(1))]);
    drop(_no_tilde);

    // Unbinding REFERENCE completely leaves no hardcoded F1 or ~ toggle.
    let unbound = Keymap::defaults().with(Map::Tenxer, REFERENCE, vec![]);
    let _unbound = use_keymap(unbound);
    assert!(panel_keys(true).toggle.is_empty());
    drop(_unbound);

    // Rebinding REFERENCE in 10xer mode carries only the rebound chord.
    let rebound =
        Keymap::defaults().with(Map::Tenxer, REFERENCE, vec![Binding::ctrl_shift(Key::h)]);
    let _rebound = use_keymap(rebound);
    assert_eq!(
        panel_keys(true).toggle,
        [Chord::new(ChordKey::Char('h'))
            .with(ChordMod::Ctrl)
            .with(ChordMod::Shift)]
    );
}

#[test]
fn reference_note_omits_unbound_commands_without_blank_prefixes() {
    library();

    let _defaults = use_keymap(Keymap::defaults());
    let full = labels().note;
    assert_eq!(
        full,
        [
            "Ctrl+B categories",
            "Ctrl+F search",
            "Ctrl+L list",
            "j / k / ↑ / ↓ move",
            "Tab cycle",
            "Escape close",
        ]
    );
    drop(_defaults);

    // Unbinding REFERENCE_CATEGORIES drops the leading hint instead of leaving " categories".
    let without_categories = Keymap::defaults().with(Map::Default, REFERENCE_CATEGORIES, vec![]);
    let _guard = use_keymap(without_categories);
    let note = labels().note;
    assert_eq!(
        note,
        [
            "Ctrl+F search",
            "Ctrl+L list",
            "j / k / ↑ / ↓ move",
            "Tab cycle",
            "Escape close",
        ]
    );
    assert!(note.iter().all(|hint| !hint.starts_with(' ')));
    drop(_guard);

    // Unbinding multiple commands omits each unbound segment and keeps rebound labels.
    let mixed = Keymap::defaults()
        .with(
            Map::Default,
            REFERENCE_CATEGORIES,
            vec![Binding::ctrl(Key::g)],
        )
        .with(Map::Default, REFERENCE_SEARCH, vec![])
        .with(Map::Default, REFERENCE_LIST, vec![]);
    let _guard = use_keymap(mixed);
    assert_eq!(
        labels().note,
        [
            "Ctrl+G categories",
            "j / k / ↑ / ↓ move",
            "Tab cycle",
            "Escape close",
        ]
    );
    drop(_guard);

    // Unbinding every command in the note yields an empty note list.
    let empty = Keymap::defaults()
        .with(Map::Default, REFERENCE_CATEGORIES, vec![])
        .with(Map::Default, REFERENCE_SEARCH, vec![])
        .with(Map::Default, REFERENCE_LIST, vec![])
        .with(Map::Default, UP, vec![])
        .with(Map::Default, DOWN, vec![])
        .with(Map::Default, FOCUS_NEXT, vec![])
        .with(Map::Default, ESCAPE, vec![]);
    let _guard = use_keymap(empty);
    assert!(labels().note.is_empty());
}

#[test]
fn reference_labels_format_descriptive_shortcut_and_match_counts() {
    let panel_labels = labels();
    assert_eq!((panel_labels.count)(1), "1 shortcut");
    assert_eq!((panel_labels.count)(4), "4 shortcuts");
    assert_eq!((panel_labels.matches)(1), "1 matching shortcut");
    assert_eq!((panel_labels.matches)(2), "2 matching shortcuts");
}
