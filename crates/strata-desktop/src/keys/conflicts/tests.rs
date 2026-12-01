// SPDX-License-Identifier: MIT

use super::{Kind, Policy, check};
use crate::keys::{
    Binding, Key, Keymap, Map,
    bindings::{HISTORY_BACK, HISTORY_FORWARD, HOME_FOLDER, PARENT_FOLDER, RENAME, SETTINGS},
};

const OFF: Policy = Policy {
    type_to_search: false,
};

#[test]
fn nav_jump_shift_overlap_applies_only_to_shipped_defaults() {
    let defaults = Keymap::defaults();
    let default_cases = [
        (Map::Default, HISTORY_BACK, Binding::alt(Key::Left)),
        (Map::Default, HISTORY_FORWARD, Binding::alt(Key::Right)),
        (Map::Default, PARENT_FOLDER, Binding::alt(Key::Up)),
        (Map::Default, HOME_FOLDER, Binding::alt(Key::Home)),
        (Map::Tenxer, PARENT_FOLDER, Binding::alt(Key::Up)),
        (Map::Tenxer, HOME_FOLDER, Binding::alt(Key::Home)),
    ];
    for (map, command, shipped) in default_cases {
        let shifted = Binding::new(shipped.key(), shipped.modifiers() | super::SHIFT);
        let findings = check(&defaults, map, RENAME, shifted, OFF);
        assert!(
            findings
                .iter()
                .any(|finding| finding.kind == Kind::ContextOverlap(command)),
            "default {command:?} in {map:?} should report overlap with {shifted:?}: {findings:?}"
        );
    }

    // Rebinding nav jumps to non-default chords must not falsely conflict with shifted chords.
    let rebound = Keymap::defaults()
        .with(Map::Default, PARENT_FOLDER, vec![Binding::ctrl(Key::e)])
        .with(Map::Default, HISTORY_BACK, vec![Binding::ctrl(Key::g)])
        .with(Map::Default, HISTORY_FORWARD, vec![Binding::ctrl(Key::j)])
        .with(Map::Default, HOME_FOLDER, vec![Binding::ctrl(Key::o)])
        .with(Map::Default, SETTINGS, vec![Binding::ctrl_shift(Key::e)])
        .with(Map::Tenxer, PARENT_FOLDER, vec![Binding::ctrl(Key::e)])
        .with(Map::Tenxer, HOME_FOLDER, vec![Binding::ctrl(Key::o)]);

    let clean_pairs = [
        (Map::Default, SETTINGS, Binding::ctrl_shift(Key::e)),
        (Map::Default, PARENT_FOLDER, Binding::ctrl(Key::e)),
        (Map::Default, RENAME, Binding::ctrl_shift(Key::g)),
        (Map::Default, RENAME, Binding::ctrl_shift(Key::j)),
        (Map::Default, RENAME, Binding::ctrl_shift(Key::o)),
        (Map::Tenxer, RENAME, Binding::ctrl_shift(Key::e)),
        (Map::Tenxer, RENAME, Binding::ctrl_shift(Key::o)),
    ];
    for (map, command, binding) in clean_pairs {
        let findings = check(&rebound, map, command, binding, OFF);
        assert!(
            findings.is_empty(),
            "rebound {command:?} on {binding:?} in {map:?} had unexpected findings: {findings:?}"
        );
    }

    // Keeping the default alongside a custom chord reports overlap only for the default's Shift variant.
    let mixed = Keymap::defaults().with(
        Map::Default,
        PARENT_FOLDER,
        vec![Binding::alt(Key::Up), Binding::ctrl(Key::e)],
    );
    let default_shifted = Binding::new(Key::Up, super::Modifiers::ALT_MASK | super::SHIFT);
    assert!(
        check(&mixed, Map::Default, RENAME, default_shifted, OFF)
            .iter()
            .any(|finding| finding.kind == Kind::ContextOverlap(PARENT_FOLDER))
    );
    assert!(
        check(
            &mixed,
            Map::Default,
            SETTINGS,
            Binding::ctrl_shift(Key::e),
            OFF
        )
        .is_empty(),
        "custom Ctrl+E on parent_folder must not conflict with Ctrl+Shift+E"
    );
}
