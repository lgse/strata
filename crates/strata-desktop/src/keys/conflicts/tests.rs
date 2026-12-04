// SPDX-License-Identifier: MIT

use super::{Kind, Policy, check};
use crate::keys::{
    Binding, Key, Keymap, Map,
    bindings::{HISTORY_BACK, PARENT_FOLDER, RENAME, SETTINGS},
};

const OFF: Policy = Policy {
    type_to_search: false,
};

#[test]
fn nav_jump_shift_overlap_applies_only_to_shipped_defaults() {
    crate::keys::install(&crate::keys::Table, super::never_fires);
    let defaults = Keymap::defaults();
    for (map, cmd, shipped) in [
        (Map::Default, HISTORY_BACK, Binding::alt(Key::Left)),
        (Map::Default, PARENT_FOLDER, Binding::alt(Key::Up)),
        (Map::Tenxer, PARENT_FOLDER, Binding::alt(Key::Up)),
    ] {
        let shifted = Binding::new(shipped.key(), shipped.modifiers() | super::SHIFT);
        assert!(
            check(&defaults, map, RENAME, shifted, OFF)
                .iter()
                .any(|f| f.kind == Kind::ContextOverlap(cmd))
        );
    }

    let rebound = Keymap::defaults()
        .with(Map::Default, PARENT_FOLDER, vec![Binding::ctrl(Key::e)])
        .with(Map::Default, HISTORY_BACK, vec![Binding::ctrl(Key::g)])
        .with(Map::Default, SETTINGS, vec![Binding::ctrl_shift(Key::e)])
        .with(Map::Tenxer, PARENT_FOLDER, vec![Binding::ctrl(Key::e)]);
    for (map, cmd, binding) in [
        (Map::Default, SETTINGS, Binding::ctrl_shift(Key::e)),
        (Map::Default, PARENT_FOLDER, Binding::ctrl(Key::e)),
        (Map::Default, RENAME, Binding::ctrl_shift(Key::g)),
        (Map::Tenxer, RENAME, Binding::ctrl_shift(Key::e)),
    ] {
        assert!(check(&rebound, map, cmd, binding, OFF).is_empty());
    }

    let mixed = Keymap::defaults().with(
        Map::Default,
        PARENT_FOLDER,
        vec![Binding::alt(Key::Up), Binding::ctrl(Key::e)],
    );
    let default_shifted = Binding::new(Key::Up, super::Modifiers::ALT_MASK | super::SHIFT);
    assert!(
        check(&mixed, Map::Default, RENAME, default_shifted, OFF)
            .iter()
            .any(|f| f.kind == Kind::ContextOverlap(PARENT_FOLDER))
    );
    assert!(
        check(
            &mixed,
            Map::Default,
            SETTINGS,
            Binding::ctrl_shift(Key::e),
            OFF
        )
        .is_empty()
    );
}
