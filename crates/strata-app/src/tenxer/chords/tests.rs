// SPDX-License-Identifier: MIT

use rune::Mods;
use strata_core::model::{SortDirection, SortKey};
use strata_desktop::keys::{Key as XkbKey, KeyPress, KeyPressParts, Modifiers, Typed};

use super::sort_choice;
use crate::{
    shell,
    tenxer::tests::{char_key, has_key, node_name, open_and_focus, tap},
    test_support::hosted,
};

const MODULE: &str = "tenxer::chords::tests";

fn press(key: XkbKey, shift: bool) -> KeyPress {
    let modifiers = if shift {
        Modifiers::SHIFT_MASK
    } else {
        Modifiers::empty()
    };
    KeyPress::from_parts(KeyPressParts {
        key,
        modifiers,
        held: modifiers,
        typed: Typed::Key(key),
        digit: None,
        fallback: false,
    })
}

#[test]
fn sort_choice_rejects_shifted_unsorted_while_reversing_reversible_keys() {
    hosted(
        MODULE,
        "sort_choice_rejects_shifted_unsorted_while_reversing_reversible_keys",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
                shell::live_keys(app).follow(shell::preferences(app));
            });
            while host.turn() {}

            for (plain, shifted, expected) in [
                (XkbKey::a, XkbKey::A, SortKey::Name),
                (XkbKey::m, XkbKey::M, SortKey::Modified),
                (XkbKey::s, XkbKey::S, SortKey::Size),
                (XkbKey::e, XkbKey::E, SortKey::Type),
                (XkbKey::x, XkbKey::X, SortKey::Extension),
                (XkbKey::b, XkbKey::B, SortKey::Created),
            ] {
                assert_eq!(
                    sort_choice(&press(plain, false)),
                    Some((expected, SortDirection::Ascending)),
                    "plain {plain:?} selects {expected:?} ascending"
                );
                assert_eq!(
                    sort_choice(&press(shifted, true)),
                    Some((expected, SortDirection::Descending)),
                    "shifted {shifted:?} selects {expected:?} descending"
                );
            }

            assert_eq!(
                sort_choice(&press(XkbKey::u, false)),
                Some((SortKey::Unsorted, SortDirection::Ascending))
            );
            assert_eq!(
                sort_choice(&press(XkbKey::U, true)),
                None,
                "Shift+u must not produce Unsorted descending"
            );
        },
    );
}

#[test]
fn sort_chord_applies_unsorted_on_u_and_rejects_shifted_u_without_changing_sort() {
    hosted(
        MODULE,
        "sort_chord_applies_unsorted_on_u_and_rejects_shifted_u_without_changing_sort",
        |mut host| {
            host.runtime().update(|app, _| {
                shell::saved(app).change(|s| s.tenxer_mode = true);
            });
            let _folder = open_and_focus(&mut host);

            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            let current_sort = |host: &crate::host::offscreen::Offscreen| {
                host.app()
                    .browser()
                    .requested_column_preferences(0)
                    .map(|prefs| (prefs.sort_key, prefs.sort_direction))
            };

            // Reversible sort chords toggle ascending and descending normally.
            tap(&mut host, char_key(","), Mods::default());
            tap(&mut host, char_key("s"), Mods::default());
            assert_eq!(
                current_sort(&host),
                Some((SortKey::Size, SortDirection::Ascending))
            );
            assert_eq!(node_name(&host, "footer-flash"), None);

            tap(&mut host, char_key(","), Mods::default());
            tap(&mut host, char_key("S"), shift);
            assert_eq!(
                current_sort(&host),
                Some((SortKey::Size, SortDirection::Descending))
            );
            assert_eq!(node_name(&host, "footer-flash"), None);

            // `, U` is refused as an unknown chord and leaves the current sort unchanged.
            tap(&mut host, char_key(","), Mods::default());
            tap(&mut host, char_key("U"), shift);
            assert!(!has_key(&host, "footer-chord-pill"));
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Unknown chord")
            );
            assert_eq!(
                current_sort(&host),
                Some((SortKey::Size, SortDirection::Descending))
            );

            // `, u` selects Unsorted without flashing an error.
            host.runtime().update(|app, _| app.tenxer.flash.clear());
            while host.turn() {}
            tap(&mut host, char_key(","), Mods::default());
            tap(&mut host, char_key("u"), Mods::default());
            assert_eq!(node_name(&host, "footer-flash"), None);
            assert_eq!(
                host.app()
                    .browser()
                    .requested_column_preferences(0)
                    .map(|prefs| prefs.sort_key),
                Some(SortKey::Unsorted)
            );

            // `, U` while already Unsorted is still rejected as an unknown chord.
            tap(&mut host, char_key(","), Mods::default());
            tap(&mut host, char_key("U"), shift);
            assert_eq!(
                node_name(&host, "footer-flash").as_deref(),
                Some("Unknown chord")
            );

            // `, m` / `, M` still switch to Modified ascending and descending afterwards.
            host.runtime().update(|app, _| app.tenxer.flash.clear());
            while host.turn() {}
            tap(&mut host, char_key(","), Mods::default());
            tap(&mut host, char_key("m"), Mods::default());
            assert_eq!(
                current_sort(&host),
                Some((SortKey::Modified, SortDirection::Ascending))
            );
            tap(&mut host, char_key(","), Mods::default());
            tap(&mut host, char_key("M"), shift);
            assert_eq!(
                current_sort(&host),
                Some((SortKey::Modified, SortDirection::Descending))
            );
            assert_eq!(node_name(&host, "footer-flash"), None);
        },
    );
}
