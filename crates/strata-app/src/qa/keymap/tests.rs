// SPDX-License-Identifier: MIT

use strata_qa::Keymap;

use super::{Layout, Typed, is_plain_us};
use crate::qa::keys::{self, Named};

fn km(layouts: &str, variants: &str, group: u8, caps_lock: bool) -> Keymap {
    Keymap {
        layouts: layouts.into(),
        variants: variants.into(),
        group,
        caps_lock,
    }
}

fn layout(layouts: &str, variants: &str, group: u8, caps_lock: bool) -> Layout {
    Layout::compile(&km(layouts, variants, group, caps_lock)).unwrap()
}

fn ch(typed: Option<Typed>) -> Option<char> {
    match typed?.key {
        Named::Character(c) => Some(c),
        _ => None,
    }
}

#[test]
fn layouts_groups_caps_lock_altgr_and_us_table_parity() {
    assert!(is_plain_us(&km("us", "", 0, false)));
    assert!(!is_plain_us(&km("us", "", 0, true)));
    assert!(!is_plain_us(&km("us,ru", "", 1, false)));
    assert!(!is_plain_us(&km("us", "intl", 0, false)));

    let ru = layout("us,ru", "", 1, false);
    let t = ru.typed("j", false, false).unwrap();
    assert_eq!(
        (t.key, t.us, t.shift),
        (Named::Character('о'), Some('j'), false)
    );
    assert!(
        ru.typed("J", false, false)
            .is_some_and(|x| x.key == Named::Character('О') && x.shift)
    );
    assert_eq!(
        ch(layout("us,ru", "", 0, false).typed("j", false, false)),
        Some('j')
    );
    assert_eq!(
        ch(layout("fr", "", 0, false).typed("q", false, false)),
        Some('a')
    );
    assert_eq!(
        ru.typed("Return", false, false).map(|x| x.key),
        Some(Named::Enter)
    );
    assert_eq!(
        ru.typed("KP_Left", false, false).map(|x| x.key),
        Some(Named::Left)
    );

    let caps = layout("us", "", 0, true);
    assert_eq!(ch(caps.typed("a", false, false)), Some('A'));
    assert_eq!(ch(caps.typed("1", false, false)), Some('1'));
    assert!(!caps.has_altgr());

    let de = layout("de", "", 0, false);
    assert!(de.has_altgr());
    assert_eq!(ch(de.typed("q", false, true)), Some('@'));
    assert_eq!(ch(de.typed("q", false, false)), Some('q'));
    assert_eq!(ch(de.typed("y", false, false)), Some('z'));

    // Compiled US layout matches built-in keys table; unknown keys/layouts/groups rejected.
    let us = layout("us", "", 0, false);
    for name in keys::NAMES
        .iter()
        .map(|(n, _)| (*n).to_owned())
        .chain("abz09ABZ-=[];',./\\`".chars().map(String::from))
    {
        let built_in = keys::named(&name).unwrap();
        let shift = matches!(built_in, Named::Character(c) if keys::needs_shift(c));
        assert_eq!(
            us.typed(&name, false, false).map(|x| (x.key, x.shift)),
            Some((built_in, shift)),
            "{name}"
        );
    }
    assert_eq!(us.typed("é", false, false), None);
    assert_eq!(us.typed("NoSuchKey", false, false), None);
    assert!(Layout::compile(&km("no-such-layout", "", 0, false)).is_err());
    assert!(Layout::compile(&km("us", "", 1, false)).is_err());
}
