// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use strata_qa::Modifier;

use super::{NAMES, Named, event, mods, named, needs_shift};

#[test]
fn named_keys_shift_modifiers_and_uniqueness() {
    let plain = |n: &str| event(named(n).unwrap(), None, Mods::default()).key.clone();
    for (name, exp) in [
        ("Return", Key::Enter),
        ("BackSpace", Key::Backspace),
        ("F2", Key::Function(2)),
        ("KP_Left", Key::Left),
        ("Menu", Key::ContextMenu),
        ("space", Key::Text(" ".into())),
    ] {
        assert_eq!(plain(name), exp, "{name}");
    }
    assert!(
        "1a\\z"
            .chars()
            .all(|c| !needs_shift(c) && plain(&c.to_string()) == Key::Text(c.into()))
    );
    assert!("AZ?{~".chars().all(needs_shift));
    for bad in ["", "F0", "F25", "Hyper_L", "return"] {
        assert!(named(bad).is_err(), "{bad:?}");
    }

    let ctrl = mods(&[Modifier::Ctrl], false);
    assert!(ctrl.ctrl && ctrl.cmd);
    assert_eq!(
        event(Named::Character('A'), None, ctrl).key,
        Key::Command('a')
    );
    assert_eq!(
        event(Named::Character(' '), None, ctrl).key,
        Key::Text(" ".into())
    );
    assert_eq!(event(Named::Enter, None, ctrl).key, Key::Enter);
    assert_eq!(
        event(Named::Character('м'), Some('v'), ctrl).key,
        Key::Command('v')
    );
    assert_eq!(
        event(Named::Character('м'), Some('v'), Mods::default()).key,
        Key::Text("м".into())
    );
    assert!(mods(&[Modifier::AltGr], false).alt && !mods(&[Modifier::AltGr], true).alt);
    assert!(mods(&[Modifier::Alt], true).alt && mods(&[Modifier::Shift], false).shift);

    let mut names: Vec<_> = NAMES.iter().map(|(n, _)| *n).collect();
    names.sort_unstable();
    let len = names.len();
    names.dedup();
    assert_eq!(names.len(), len);
}
