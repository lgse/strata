// SPDX-License-Identifier: MIT

use crate::keys::{
    Binding, Command, Key, KeyPress, KeyPressParts, Keymap, Map, Matcher, Modifiers,
    SHORTCUT_MODIFIERS, Table, Typed,
    bindings::{COPY, HISTORY_BACK, HISTORY_FORWARD, HOME_FOLDER, PARENT_FOLDER, REFRESH, RENAME},
    install, use_keymap,
};

const SHIFT: Modifiers = Modifiers::SHIFT_MASK;

fn every_binding_fires(_: Map, _: Command, _: Binding, _: bool) -> bool {
    false
}

/// A press of `binding`'s key with `held`.
fn pressed(binding: Binding, held: Modifiers) -> KeyPress {
    KeyPress::from_parts(KeyPressParts {
        key: binding.key(),
        modifiers: held,
        held,
        typed: Typed::Key(binding.key()),
        digit: None,
        fallback: false,
    })
}

#[test]
fn a_matcher_matches_its_commands_binding_in_its_map_with_what_it_ignores_held() {
    // The first install decides for the process; another test's is the same backend.
    install(&Table, every_binding_fires);
    let cases = [
        ("copy, as the active map binds it", Matcher::from(COPY)),
        ("rename in the 10xer table", RENAME.in_map(Map::Tenxer)),
        (
            "history back with Shift let through",
            HISTORY_BACK.in_map(Map::Default).ignoring(SHIFT),
        ),
        (
            "refresh with anything held",
            REFRESH.ignoring(SHORTCUT_MODIFIERS),
        ),
    ];
    for (case, matcher) in cases {
        let map = matcher.map().unwrap_or_else(Map::active);
        let binding = matcher.command().defaults(map)[0];
        let own = binding.modifiers();

        let with_ignored = pressed(binding, own | matcher.ignored());
        assert!(with_ignored.is(matcher), "{case}: {with_ignored:?}");

        let beyond = SHORTCUT_MODIFIERS.difference(own | matcher.ignored());
        if !beyond.is_empty() {
            let with_more = pressed(binding, own | matcher.ignored() | beyond);
            assert!(!with_more.is(matcher), "{case}: {with_more:?}");
        }
    }
    // A matcher of one map does not read the other map's key: **r** renames in 10xer only.
    let r = RENAME.defaults(Map::Tenxer)[0];
    assert!(pressed(r, r.modifiers()).is(RENAME.in_map(Map::Tenxer)));
    assert!(!pressed(r, r.modifiers()).is(RENAME.in_map(Map::Default)));
}

#[test]
fn ignoring_defaults_tolerates_modifiers_only_on_shipped_bindings() {
    install(&Table, every_binding_fires);

    // Default bindings keep Shift tolerance, while extra modifiers beyond Shift still fail.
    let nav_matchers = [
        HISTORY_BACK.in_map(Map::Default).ignoring_defaults(SHIFT),
        HISTORY_FORWARD
            .in_map(Map::Default)
            .ignoring_defaults(SHIFT),
        PARENT_FOLDER.ignoring_defaults(SHIFT),
        HOME_FOLDER.ignoring_defaults(SHIFT),
    ];
    for matcher in nav_matchers {
        assert_eq!(matcher.ignored(), Modifiers::empty());
        assert_eq!(matcher.ignored_defaults(), SHIFT);
        let default = matcher.command().defaults(Map::Default)[0];
        assert!(pressed(default, default.modifiers()).is(matcher));
        assert!(pressed(default, default.modifiers() | SHIFT).is(matcher));
        assert!(!pressed(default, default.modifiers() | Modifiers::CONTROL_MASK).is(matcher));
    }

    // Rebound non-default chords require exact modifiers so shifted variants do not match.
    let rebound = Keymap::defaults()
        .with(Map::Default, PARENT_FOLDER, vec![Binding::ctrl(Key::e)])
        .with(Map::Default, HISTORY_BACK, vec![Binding::ctrl(Key::b)])
        .with(Map::Default, HISTORY_FORWARD, vec![Binding::ctrl(Key::f)])
        .with(Map::Default, HOME_FOLDER, vec![Binding::ctrl(Key::h)]);
    {
        let _guard = use_keymap(rebound);
        let cases = [
            (PARENT_FOLDER.ignoring_defaults(SHIFT), Key::e),
            (
                HISTORY_BACK.in_map(Map::Default).ignoring_defaults(SHIFT),
                Key::b,
            ),
            (
                HISTORY_FORWARD
                    .in_map(Map::Default)
                    .ignoring_defaults(SHIFT),
                Key::f,
            ),
            (HOME_FOLDER.ignoring_defaults(SHIFT), Key::h),
        ];
        for (matcher, key) in cases {
            let binding = Binding::ctrl(key);
            assert!(pressed(binding, Modifiers::CONTROL_MASK).is(matcher));
            assert!(
                !pressed(binding, Modifiers::CONTROL_MASK | SHIFT).is(matcher),
                "rebound {:?} must not ignore Shift",
                matcher.command()
            );
            let old_default = matcher.command().defaults(Map::Default)[0];
            assert!(!pressed(old_default, old_default.modifiers()).is(matcher));
            assert!(!pressed(old_default, old_default.modifiers() | SHIFT).is(matcher));
        }
    }

    // Adding a custom chord alongside the default keeps Shift tolerance only on the default.
    let mixed = Keymap::defaults().with(
        Map::Default,
        PARENT_FOLDER,
        vec![Binding::alt(Key::Up), Binding::ctrl(Key::e)],
    );
    let _guard = use_keymap(mixed);
    let matcher = PARENT_FOLDER.ignoring_defaults(SHIFT);
    let default = Binding::alt(Key::Up);
    let custom = Binding::ctrl(Key::e);
    assert!(pressed(default, Modifiers::ALT_MASK).is(matcher));
    assert!(pressed(default, Modifiers::ALT_MASK | SHIFT).is(matcher));
    assert!(pressed(custom, Modifiers::CONTROL_MASK).is(matcher));
    assert!(!pressed(custom, Modifiers::CONTROL_MASK | SHIFT).is(matcher));
}
