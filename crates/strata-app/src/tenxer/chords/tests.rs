// SPDX-License-Identifier: MIT

use rune::Mods;
use strata_core::model::{SortDirection, SortKey};
use strata_desktop::keys::{Key as XkbKey, KeyPress, KeyPressParts, Modifiers, Typed};

use super::sort_choice;
use crate::{
    shell,
    tenxer::tests::{char_key, flash, k, open_and_focus, pill, tap},
    test_support::hosted,
};

const MODULE: &str = "tenxer::chords::tests";

#[test]
fn sort_choice_and_chords_handle_reversible_keys_and_reject_shifted_unsorted() {
    hosted(
        MODULE,
        "sort_choice_and_chords_handle_reversible_keys_and_reject_shifted_unsorted",
        |mut h| {
            h.runtime().update(|a, _| {
                shell::saved(a).change(|s| s.tenxer_mode = true);
                shell::live_keys(a).follow(shell::preferences(a));
            });
            let _f = open_and_focus(&mut h);
            let kp = |key, shift| {
                let m = if shift {
                    Modifiers::SHIFT_MASK
                } else {
                    Modifiers::empty()
                };
                KeyPress::from_parts(KeyPressParts {
                    key,
                    modifiers: m,
                    held: m,
                    typed: Typed::Key(key),
                    digit: None,
                    fallback: false,
                })
            };
            for (plain, shifted, expected) in [
                (XkbKey::a, XkbKey::A, SortKey::Name),
                (XkbKey::m, XkbKey::M, SortKey::Modified),
                (XkbKey::s, XkbKey::S, SortKey::Size),
                (XkbKey::e, XkbKey::E, SortKey::Type),
                (XkbKey::x, XkbKey::X, SortKey::Extension),
                (XkbKey::b, XkbKey::B, SortKey::Created),
            ] {
                assert_eq!(
                    sort_choice(&kp(plain, false)),
                    Some((expected, SortDirection::Ascending))
                );
                assert_eq!(
                    sort_choice(&kp(shifted, true)),
                    Some((expected, SortDirection::Descending))
                );
            }
            assert_eq!(
                sort_choice(&kp(XkbKey::u, false)),
                Some((SortKey::Unsorted, SortDirection::Ascending))
            );
            assert_eq!(sort_choice(&kp(XkbKey::U, true)), None);

            let shift = Mods {
                shift: true,
                ..Default::default()
            };
            let sort = |h: &crate::host::offscreen::Offscreen| {
                h.app()
                    .browser()
                    .requested_column_preferences(0)
                    .map(|p| (p.sort_key, p.sort_direction))
            };
            k(&mut h, ",");
            k(&mut h, "s");
            assert_eq!(
                (sort(&h), flash(&h)),
                (Some((SortKey::Size, SortDirection::Ascending)), None)
            );
            k(&mut h, ",");
            tap(&mut h, char_key("S"), shift);
            assert_eq!(
                (sort(&h), flash(&h)),
                (Some((SortKey::Size, SortDirection::Descending)), None)
            );
            k(&mut h, ",");
            tap(&mut h, char_key("U"), shift);
            assert_eq!(
                (pill(&h), flash(&h).as_deref(), sort(&h)),
                (
                    None,
                    Some("Unknown chord"),
                    Some((SortKey::Size, SortDirection::Descending))
                )
            );
            h.runtime().update(|a, _| a.tenxer.flash.clear());
            while h.turn() {}
            k(&mut h, ",");
            k(&mut h, "u");
            assert_eq!(
                (sort(&h).map(|(sk, _)| sk), flash(&h)),
                (Some(SortKey::Unsorted), None)
            );
        },
    );
}
