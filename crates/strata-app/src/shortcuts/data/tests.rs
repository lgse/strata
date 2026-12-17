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

#[test]
fn shortcuts_data_keycaps_placeholders_chooser_scope_and_keymap_rebinds() {
    crate::startup::install_key_library().expect("key library");
    let no_ph = |ctx: &str, text: &str| assert!(!text.contains("%{"), "{ctx}: {text:?}");

    // 1. Keycaps & context interpolation.
    let seek = Keys::Any(shown![MEDIA_SEEK_BACK, MEDIA_SEEK_FORWARD]);
    let seek_caps = caps(&seek);
    assert_eq!(seek_caps.0, [vec!["Ctrl+Alt+←"], vec!["→"]]);
    assert_eq!(seek_caps.text(), strata_desktop::keys::label(&seek));
    for (raw, suffix) in [
        ("%{keys} at first pane", " at first pane"),
        (
            "%{keys} in %{go} / %{move_to} / %{copy_to}",
            " in go \u{203a} / move to \u{203a} / copy to \u{203a}",
        ),
        (
            "%{keys} in %{jump} / %{recent}",
            " in jump \u{203a} / recent \u{203a}",
        ),
    ] {
        assert_eq!(around_keys(raw), (String::new(), suffix.to_owned()));
    }

    // 2. Labels, counts, custom keymap propagation, and placeholder-free rows across all modes & chooser scopes.
    {
        let _g = use_keymap(
            Keymap::defaults()
                .with(
                    Map::Default,
                    CUSTOM_ACTIONS[0],
                    vec![Binding::ctrl_alt(Key::k)],
                )
                .with(Map::Default, RENAME, vec![Binding::ctrl(Key::e)]),
        );
        let p = labels();
        assert_eq!(
            ((p.count)(1), (p.count)(4)),
            ("1 shortcut".into(), "4 shortcuts".into())
        );
        assert_eq!(
            ((p.matches)(1), (p.matches)(2)),
            ("1 matching shortcut".into(), "2 matching shortcuts".into())
        );
        for text in [
            &p.title,
            &p.search,
            &p.categories,
            &p.all,
            &p.results,
            &p.no_match,
        ]
        .into_iter()
        .chain(&p.note)
        {
            assert!(!text.is_empty());
            no_ph("label", text);
        }
        assert!(
            rows(Mode::Columns, false, None, 1)
                .sections
                .iter()
                .flat_map(|s| &s.rows)
                .any(|r| r.action == "Rename" && r.key_text() == "Ctrl+E")
        );

        let check = |mode, tenxer, chooser| {
            let data = rows(mode, tenxer, chooser, 1);
            assert!(!data.sections.is_empty());
            for s in &data.sections {
                no_ph("section", &s.title);
                for r in &s.rows {
                    no_ph("action", &r.action);
                    no_ph("keys", &r.key_text());
                    for t in &r.search {
                        no_ph("search", t);
                    }
                }
            }
        };
        for tenxer in [false, true] {
            for mode in [Mode::Columns, Mode::Icons, Mode::List] {
                check(mode, tenxer, None);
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
                    check(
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

    // 3. Chooser reference lists global search only when unconfined and hides unavailable commands.
    let collect = |request, confined| -> Vec<(String, String)> {
        rows(
            Mode::List,
            true,
            Some(ChooserScope {
                request,
                multiple: false,
                confined,
            }),
            1,
        )
        .sections
        .into_iter()
        .flat_map(|s| s.rows)
        .map(|r| {
            let k = r.key_text();
            (r.action, k)
        })
        .collect()
    };
    let open = collect(ChooserRequest::Files, false);
    assert!(
        open.iter()
            .any(|(a, k)| a == "Open global search" && k == "Ctrl+K")
    );
    assert!(open.iter().any(|(a, _)| a == "Choose the file"));
    for hidden in [
        "Yank / cut the selection, or the focused item",
        "Close the current window",
        "Toggle folder peek for the focused directory",
        "Toggle the focused item and move down",
        "Make the focused pane the first pane",
    ] {
        assert!(!open.iter().any(|(a, _)| a == hidden), "{hidden}");
    }
    assert!(
        !collect(ChooserRequest::Folders, true)
            .iter()
            .any(|(a, _)| a == "Open global search")
    );
    let has_make_first = |mode, chooser| {
        rows(mode, true, chooser, 1)
            .sections
            .iter()
            .flat_map(|s| &s.rows)
            .any(|r| r.action == "Make the focused pane the first pane")
    };
    let chooser = Some(ChooserScope {
        request: ChooserRequest::Files,
        multiple: false,
        confined: false,
    });
    assert!(has_make_first(Mode::Columns, None));
    assert!(!has_make_first(Mode::Columns, chooser));

    // 4. Panel keys & footer note follow rebinds and unbinds.
    let ck = Chord::new;
    {
        let _g = use_keymap(Keymap::defaults().with(
            Map::Default,
            REFERENCE_CATEGORIES,
            vec![Binding::ctrl(Key::g)],
        ));
        let keys = panel_keys(false);
        assert_eq!(keys.toggle, [ck(ChordKey::Function(1))]);
        assert_eq!(
            keys.categories,
            [ck(ChordKey::Char('g')).with(ChordMod::Ctrl)]
        );
        assert_eq!(
            chord(REFERENCE.bindings_in(Map::Default)[0]),
            Some(ck(ChordKey::Function(1)))
        );
    }
    let ch = |c| ck(ChordKey::Char(c));
    for (km, expected) in [
        (
            Keymap::defaults(),
            vec![
                ck(ChordKey::Function(1)),
                ch('~'),
                strata_components::footer::reference::tilde(),
            ],
        ),
        (
            Keymap::defaults().with(Map::Tenxer, REFERENCE, vec![]),
            vec![],
        ),
        (
            Keymap::defaults().with(Map::Tenxer, REFERENCE, vec![Binding::ctrl_shift(Key::h)]),
            vec![ch('h').with(ChordMod::Ctrl).with(ChordMod::Shift)],
        ),
    ] {
        let _g = use_keymap(km);
        assert_eq!(panel_keys(true).toggle, expected);
    }
    let tail = ["j / k / ↑ / ↓ move", "Tab cycle", "Escape close"];
    let cleared = [
        REFERENCE_CATEGORIES,
        REFERENCE_SEARCH,
        REFERENCE_LIST,
        UP,
        DOWN,
        FOCUS_NEXT,
        ESCAPE,
    ]
    .into_iter()
    .fold(Keymap::defaults(), |k, c| k.with(Map::Default, c, vec![]));
    let rebound = Keymap::defaults()
        .with(
            Map::Default,
            REFERENCE_CATEGORIES,
            vec![Binding::ctrl(Key::g)],
        )
        .with(Map::Default, REFERENCE_SEARCH, vec![])
        .with(Map::Default, REFERENCE_LIST, vec![]);
    for (km, head) in [
        (
            Keymap::defaults(),
            &["Ctrl+B categories", "Ctrl+F search", "Ctrl+L list"][..],
        ),
        (rebound, &["Ctrl+G categories"][..]),
        (cleared, &[][..]),
    ] {
        let _g = use_keymap(km);
        let note = labels().note;
        let want: Vec<&str> = if head.is_empty() {
            vec![]
        } else {
            [head, &tail].concat()
        };
        assert_eq!(note, want);
        assert!(note.iter().all(|h| !h.starts_with(' ')));
    }
}
