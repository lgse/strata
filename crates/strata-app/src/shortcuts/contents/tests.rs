// SPDX-License-Identifier: MIT

use strata_desktop::keys::{
    Binding, CUSTOM_ACTIONS, CommandKind as Kind, Digits, Key, Keymap, Keys, Letters, Map,
    Modifiers, Shown,
    bindings::{self, Entry, Listed},
    registry, use_keymap,
};

use super::{Mention, Mode, Shortcut, default_sections};
use crate::shortcuts::tenxer::tenxer_sections;

#[derive(PartialEq)]
enum Wanted {
    Keys(Vec<Binding>, Option<Binding>),
    Digits(Digits),
    Letters(Letters),
}

fn wanted(constant: &Listed, map: Map) -> Wanted {
    match constant.entry {
        Entry::Binding(b) => Wanted::Keys(vec![b], None),
        Entry::Digits(d) => Wanted::Digits(d),
        Entry::Letters(l) => Wanted::Letters(l),
        Entry::Command(command) => {
            let after = match command.kind() {
                Kind::Step(group) => registry().find(|t| t.kind() == Kind::Trigger(group)),
                Kind::Single | Kind::Trigger(_) | Kind::Structural => constant.after,
            };
            Wanted::Keys(
                command.bindings_in(map),
                after.and_then(|a| a.bindings_in(map).first().copied()),
            )
        }
    }
}

fn shows(keys: &Keys, wanted: &Wanted, map: Map) -> bool {
    let primary = |s: &Shown| s.bindings(map).first().copied();
    match (keys, wanted) {
        (Keys::Mixed(alts), _) => alts.iter().any(|k| shows(k, wanted, map)),
        (Keys::Digits(d), Wanted::Digits(w)) => d == w,
        (Keys::Letters(l), Wanted::Letters(w)) => l == w,
        (Keys::Letters(l), Wanted::Keys(bs, None)) => l
            .prefix()
            .as_ref()
            .and_then(primary)
            .is_some_and(|p| bs.contains(&p)),
        (Keys::Digits(d), Wanted::Keys(bs, Some(first))) => {
            d.prefix().as_ref().and_then(primary) == Some(*first)
                && d.then()
                    .as_ref()
                    .and_then(primary)
                    .is_some_and(|t| bs.contains(&t))
        }
        (Keys::Chord(steps), Wanted::Keys(bs, Some(first))) => {
            let steps: Vec<_> = steps.iter().map(primary).collect();
            bs.iter()
                .any(|b| steps.windows(2).any(|p| p == [Some(*first), Some(*b)]))
        }
        (Keys::Chord(steps), Wanted::Keys(bs, None)) => steps
            .first()
            .and_then(primary)
            .is_some_and(|s| bs.contains(&s)),
        (Keys::One(s), Wanted::Keys(bs, None)) => s.bindings(map).iter().any(|b| bs.contains(b)),
        (Keys::Any(ss), Wanted::Keys(bs, None)) => ss
            .iter()
            .flat_map(|s| s.bindings(map))
            .any(|b| bs.contains(&b)),
        _ => false,
    }
}

fn rows(map: Map) -> Vec<Vec<Keys>> {
    let mut seen: Vec<Shortcut> = Vec::new();
    for mode in [Mode::Columns, Mode::Icons, Mode::List] {
        let sections = match map {
            Map::Tenxer => tenxer_sections(mode, None),
            Map::Default => default_sections(mode),
        };
        for shortcut in sections.into_iter().flat_map(|s| s.rows) {
            if !seen.contains(&shortcut) {
                seen.push(shortcut);
            }
        }
    }
    seen.into_iter()
        .map(|s| {
            let extra = match s.mention {
                Some(Mention::Keys(k)) => Some(k),
                Some(Mention::Held(_)) | None => None,
            };
            std::iter::once(s.keys).chain(extra).collect()
        })
        .collect()
}

#[test]
fn every_listed_binding_has_its_own_row_in_its_maps() {
    crate::startup::install_key_library().expect("the key library");
    let mods = Modifiers::ALT_MASK | Modifiers::SUPER_MASK;
    let slot_keys = [
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
    ];
    let keymap = CUSTOM_ACTIONS
        .iter()
        .zip(slot_keys)
        .fold(Keymap::defaults(), |km, (s, k)| {
            km.with(Map::Default, *s, vec![Binding::new(k, mods)])
        });
    let _keymap = use_keymap(keymap);

    for map in [Map::Default, Map::Tenxer] {
        let tenxer = map == Map::Tenxer;
        let rows = rows(map);
        let wanted: Vec<(Listed, Wanted)> = bindings::listed()
            .filter(|c| c.maps.include(tenxer) && !(tenxer && c.name == "CHOOSE_FOLDER"))
            .map(|c| {
                let w = wanted(&c, map);
                (c, w)
            })
            .collect();
        assert!(!wanted.is_empty());
        for (constant, keys) in &wanted {
            let sharing: Vec<&str> = wanted
                .iter()
                .filter(|(_, other)| other == keys)
                .map(|(other, _)| other.name)
                .collect();
            let shown = rows
                .iter()
                .filter(|r| r.iter().any(|k| shows(k, keys, map)))
                .count();
            assert!(
                shown >= sharing.len(),
                "{sharing:?} in {map:?}: {shown} ({})",
                constant.name
            );
        }
    }
}

#[test]
fn every_views_navigation_lists_the_thumbnail_size_keys() {
    crate::startup::install_key_library().expect("the key library");
    let actions = |sections: Vec<super::Section>| -> Vec<&str> {
        let navigation = sections.into_iter().next().expect("navigation");
        let rows = navigation.rows.into_iter();
        rows.map(|row| row.action)
            .filter(|action| action.ends_with("thumbnail size"))
            .collect()
    };
    for mode in [Mode::Columns, Mode::Icons, Mode::List] {
        assert_eq!(
            actions(default_sections(mode)),
            ["Increase / decrease / reset thumbnail size"]
        );
        assert_eq!(
            actions(tenxer_sections(mode, None)),
            ["Increase / decrease thumbnail size", "Reset thumbnail size"]
        );
    }
}
