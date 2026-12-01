// SPDX-License-Identifier: MIT

use crate::keys::{
    Binding, Command, Key, KeyPress, KeyPressParts, Keymap, Map, Matcher, Modifiers,
    SHORTCUT_MODIFIERS, Table, Typed,
    bindings::{COPY, HISTORY_BACK, PARENT_FOLDER, REFRESH, RENAME},
    install, use_keymap,
};

const SHIFT: Modifiers = Modifiers::SHIFT_MASK;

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
fn matcher_respects_map_ignored_modifiers_and_shipped_only_default_tolerance() {
    let never = |_: Map, _: Command, _: Binding, _: bool| false;
    install(&Table, never);
    for matcher in [
        Matcher::from(COPY),
        RENAME.in_map(Map::Tenxer),
        HISTORY_BACK.in_map(Map::Default).ignoring(SHIFT),
        REFRESH.ignoring(SHORTCUT_MODIFIERS),
    ] {
        let map = matcher.map().unwrap_or_else(Map::active);
        let binding = matcher.command().defaults(map)[0];
        let own = binding.modifiers();
        assert!(pressed(binding, own | matcher.ignored()).is(matcher));
        let beyond = SHORTCUT_MODIFIERS.difference(own | matcher.ignored());
        if !beyond.is_empty() {
            assert!(!pressed(binding, own | matcher.ignored() | beyond).is(matcher));
        }
    }
    let r = RENAME.defaults(Map::Tenxer)[0];
    assert!(
        pressed(r, r.modifiers()).is(RENAME.in_map(Map::Tenxer))
            && !pressed(r, r.modifiers()).is(RENAME.in_map(Map::Default))
    );

    // ignoring_defaults tolerates Shift only on shipped chords, not rebound chords.
    let nav = [
        (
            HISTORY_BACK.in_map(Map::Default).ignoring_defaults(SHIFT),
            Key::b,
        ),
        (PARENT_FOLDER.ignoring_defaults(SHIFT), Key::e),
    ];
    for (matcher, _) in nav {
        let def = matcher.command().defaults(Map::Default)[0];
        assert!(
            pressed(def, def.modifiers()).is(matcher)
                && pressed(def, def.modifiers() | SHIFT).is(matcher)
                && !pressed(def, def.modifiers() | Modifiers::CONTROL_MASK).is(matcher)
        );
    }
    let rebound = Keymap::defaults()
        .with(Map::Default, PARENT_FOLDER, vec![Binding::ctrl(Key::e)])
        .with(Map::Default, HISTORY_BACK, vec![Binding::ctrl(Key::b)]);
    {
        let _guard = use_keymap(rebound);
        for (matcher, key) in nav {
            let b = Binding::ctrl(key);
            let old = matcher.command().defaults(Map::Default)[0];
            assert!(
                pressed(b, Modifiers::CONTROL_MASK).is(matcher)
                    && !pressed(b, Modifiers::CONTROL_MASK | SHIFT).is(matcher)
            );
            assert!(
                !pressed(old, old.modifiers()).is(matcher)
                    && !pressed(old, old.modifiers() | SHIFT).is(matcher)
            );
        }
    }

    let _guard = use_keymap(Keymap::defaults().with(
        Map::Default,
        PARENT_FOLDER,
        vec![Binding::alt(Key::Up), Binding::ctrl(Key::e)],
    ));
    let m = PARENT_FOLDER.ignoring_defaults(SHIFT);
    assert!(
        pressed(Binding::alt(Key::Up), Modifiers::ALT_MASK | SHIFT).is(m)
            && pressed(Binding::ctrl(Key::e), Modifiers::CONTROL_MASK).is(m)
            && !pressed(Binding::ctrl(Key::e), Modifiers::CONTROL_MASK | SHIFT).is(m)
    );
}
