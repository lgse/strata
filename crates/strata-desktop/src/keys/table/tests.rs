// SPDX-License-Identifier: MIT

use super::{DECLARED, Table, UNICODE, WRITTEN_AS, name_of};
use crate::keys::{
    Backend, Binding, Command, Context, Key, KeyPress, KeyPressParts, Keys, Map, Modifiers, Typed,
    bindings::{COPY, FOCUS_PREVIOUS, HIDDEN_FILES},
    install, label_in_map, rewrite,
};

const NONE: Modifiers = Modifiers::empty();
const CTRL: Modifiers = Modifiers::CONTROL_MASK;
const SHIFT: Modifiers = Modifiers::SHIFT_MASK;

#[test]
fn table_names_unicode_case_and_accelerators() {
    assert!(DECLARED.len() > 200);
    for (id, keysym) in DECLARED {
        let key = Key::from_keysym(*keysym);
        if key == Key::VoidSymbol {
            assert_eq!(
                (Table.key_name(key), Table.key_from_name(name_of(id))),
                (None, None)
            );
            continue;
        }
        let written = Table.key_name(key).expect(id);
        assert_eq!(
            (
                Table.key_from_name(&written),
                Table.key_from_name(name_of(id))
            ),
            (Some(key), Some(key)),
            "{id}"
        );
        assert_eq!(
            written != name_of(id),
            WRITTEN_AS.iter().any(|(o, _)| *o == key),
            "{id}"
        );
    }
    assert_eq!(
        Table.key_name(Key::KP_Page_Down).as_deref(),
        Some("KP_Next")
    );
    assert_eq!(
        (
            Table.key_from_name("1"),
            Table.key_name(Key::KP_1).as_deref()
        ),
        (Some(Key::_1), Some("KP_1"))
    );
    assert!(
        Table.key_from_name("_1").is_none()
            && Table.key_from_name("NoSuchKey").is_none()
            && Table.key_name(Key::from_keysym(0x1008_ff14)).is_none()
    );

    for code in (0x20..=0x7e).chain(0xa0..=0xff) {
        let ch = char::from_u32(code).expect("ok");
        let key = Table.key_from_unicode(ch);
        assert_eq!((key.keysym(), Table.key_to_unicode(key)), (code, Some(ch)));
    }
    for ch in ['я', '€', '\u{1f600}'] {
        let key = Table.key_from_unicode(ch);
        assert_eq!(
            (key.keysym(), Table.key_to_unicode(key)),
            (UNICODE + u32::from(ch), Some(ch))
        );
    }
    for (kp, ch) in [
        (Key::KP_5, '5'),
        (Key::KP_Add, '+'),
        (Key::KP_Space, ' '),
        (Key::KP_Decimal, '.'),
    ] {
        assert!(Table.key_to_unicode(kp) == Some(ch) && Table.key_from_unicode(ch) != kp);
    }
    for named in [
        Key::Return,
        Key::KP_Enter,
        Key::Cyrillic_es,
        Key::VoidSymbol,
        Key::from_keysym(UNICODE),
    ] {
        assert_eq!(Table.key_to_unicode(named), None);
    }
    assert_eq!(
        (Table.key_to_lower(Key::C), Table.key_to_upper(Key::c)),
        (Key::c, Key::C)
    );
    for key in [Key::_1, Key::Return, Key::agrave, Key::Cyrillic_ES] {
        assert_eq!(
            (Table.key_to_lower(key), Table.key_to_upper(key)),
            (key, key)
        );
    }
    assert!(
        Table.accelerator_parse("<Control>c").is_none() && Table.accelerator_parse("F2").is_none()
    );
}

fn pressed(key: Key, modifiers: Modifiers, typed: Typed) -> KeyPress {
    rewrite(
        KeyPress::from_parts(KeyPressParts {
            key,
            modifiers,
            held: modifiers,
            typed,
            digit: None,
            fallback: false,
        }),
        Context { typing: false },
    )
}

#[test]
fn first_install_decides_and_catalog_works_without_library() {
    crate::test_support::in_own_process(
        "keys::table::tests::first_install_decides_and_catalog_works_without_library",
        || {
            let never = |_: Map, _: Command, _: Binding, _: bool| false;
            assert!(install(&Table, never) && !install(&Table, never));
            assert_eq!(Key::Return.name().as_deref(), Some("Return"));

            assert!(pressed(Key::C, CTRL, Typed::Character('c')).is(COPY));
            assert!(!pressed(Key::c, NONE, Typed::Character('c')).is(COPY));
            assert!(
                pressed(Key::ISO_Left_Tab, SHIFT, Typed::Key(Key::ISO_Left_Tab)).is(FOCUS_PREVIOUS)
            );
            assert_eq!(
                pressed(Key::c, NONE, Typed::Character('c')).text(),
                Some('c')
            );
            assert_eq!(
                pressed(Key::KP_5, NONE, Typed::Key(Key::KP_5)).text(),
                Some('5')
            );
            assert!(
                !pressed(Key::KP_Decimal, CTRL, Typed::Key(Key::KP_Decimal))
                    .is(HIDDEN_FILES.in_map(Map::Default))
            );
            assert!(
                pressed(Key::period, CTRL, Typed::Character('.'))
                    .is(HIDDEN_FILES.in_map(Map::Default))
            );
            assert_eq!(
                pressed(Key::KP_Decimal, NONE, Typed::Key(Key::KP_Decimal)).text(),
                Some('.')
            );

            assert_eq!(
                label_in_map("en", &Keys::One(COPY.shown()), Map::Default),
                "Ctrl+C"
            );
            assert_eq!(
                label_in_map(
                    "de",
                    &Keys::One(Binding::ctrl_shift(Key::Page_Up).shown()),
                    Map::Default
                ),
                "Strg+Umschalt+Bild auf"
            );

            for m in [
                Key::ISO_Level3_Shift,
                Key::Mode_switch,
                Key::ISO_Next_Group,
                Key::Caps_Lock,
                Key::Num_Lock,
            ] {
                let (p, s) = (
                    pressed(m, NONE, Typed::Key(m)),
                    KeyPress::from_signal(m, 0, NONE),
                );
                assert!(
                    p.is_modifier() && !p.is_void() && s.is_modifier() && !s.is_void(),
                    "{m:?}"
                );
            }

            let void = pressed(Key::VoidSymbol, NONE, Typed::Nothing);
            assert!(
                void.is_void()
                    && !void.is_modifier()
                    && void.text().is_none()
                    && void.binding().is_none()
            );
            let ch = pressed(Key::VoidSymbol, NONE, Typed::Character('é'));
            assert!(!ch.is_void() && !ch.is_modifier() && ch.text() == Some('é'));
            let comp = pressed(Key::VoidSymbol, NONE, Typed::Text);
            assert!(
                !comp.is_void()
                    && !comp.is_modifier()
                    && comp.text().is_none()
                    && comp.binding().is_none()
            );
            let unmapped = KeyPress::unmapped_modifier(SHIFT);
            assert!(
                unmapped.is_modifier()
                    && unmapped.is_void()
                    && unmapped.modifiers() == SHIFT
                    && unmapped.modifier_key() == NONE
            );
        },
    );
}
