// SPDX-License-Identifier: MIT

use super::{NO_KEY, name, parse};
use crate::{
    key_constants,
    keys::{Backend, Key, Modifiers, Xkb},
};

const SHIFT: Modifiers = Modifiers::SHIFT_MASK;
const CONTROL: Modifiers = Modifiers::CONTROL_MASK;
const ALT: Modifiers = Modifiers::ALT_MASK;
const SUPER: Modifiers = Modifiers::SUPER_MASK;
const HYPER: Modifiers = Modifiers::HYPER_MASK;
const META: Modifiers = Modifiers::META_MASK;

fn key(keysym: u32) -> Key {
    Key::from_keysym(keysym)
}

macro_rules! declared {
    ($($name:ident = $keysym:literal,)*) => { &[$($keysym),*] };
}
const DECLARED: &[u32] = key_constants!(declared);

#[test]
fn parse_format_and_declared_round_trip() {
    for (accel, expected) in [
        ("<sHIFT>a", Some((Key::a, SHIFT))),
        ("<Shft>a", Some((Key::a, SHIFT))),
        ("<cOnTrOl>a", Some((Key::a, CONTROL))),
        ("<Ctrl>a", Some((Key::a, CONTROL))),
        ("<Primary>a", Some((Key::a, CONTROL))),
        (
            "<Hyper><Super><Meta><Alt><Ctl><Shft>a",
            Some((Key::a, SHIFT | CONTROL | ALT | META | SUPER | HYPER)),
        ),
        ("<Control><Control>Z", Some((Key::z, CONTROL))),
        ("A", Some((Key::a, Modifiers::empty()))),
        ("<Control>Eacute", Some((key(0xe9), CONTROL))),
        ("<Control>Cyrillic_ES", Some((Key::Cyrillic_es, CONTROL))),
        ("<Control>Prior", Some((Key::Page_Up, CONTROL))),
        ("<Control>XF86AudioPlay", Some((key(0x1008_ff14), CONTROL))),
        ("<Control>ISO_Left_Tab", Some((Key::ISO_Left_Tab, CONTROL))),
        ("", Some((NO_KEY, Modifiers::empty()))),
        ("<Control><Shift>", Some((NO_KEY, SHIFT | CONTROL))),
        ("<Control>\0a", Some((NO_KEY, CONTROL))),
        ("<Control>a\0b", Some((Key::a, CONTROL))),
        ("<Con\0trol>a", None),
    ] {
        assert_eq!(parse(accel), expected, "{accel:?}");
    }

    for refused in [
        "<Cntrl>a",
        "<Mod1>a",
        "<Lock>a",
        "<Release>a",
        "<>a",
        "< Control>a",
        "<\u{17f}hift>a",
        "<SH\u{130}FT>a",
        "<Control>-",
        "<Control>return",
        "<Control>0x61",
        "<Control>U+0041",
        "<Control>VoidSymbol",
        "<Control> a",
        "<Control>a<Shift>",
        "<<Control>a",
        "<Control",
    ] {
        assert_eq!(parse(refused), None, "{refused:?}");
    }

    for (k, mods, written) in [
        (Key::a, Modifiers::empty(), "a"),
        (Key::A, SHIFT, "<Shift>a"),
        (
            Key::a,
            Modifiers::all(),
            "<Shift><Control><Alt><Meta><Super><Hyper>a",
        ),
        (Key::a, Modifiers::LOCK_MASK | ALT, "<Alt>a"),
        (Key::Cyrillic_ES, CONTROL, "<Control>Cyrillic_es"),
        (key(0xc9), CONTROL, "<Control>eacute"),
        (Key::KP_Page_Down, Modifiers::empty(), "KP_Next"),
        (key(0x0100_0100), CONTROL, "<Control>amacron"),
        (key(0x1a4), CONTROL, "<Control>0x1b4"),
        (key(0x0110_ffff), Modifiers::empty(), "U+10FFFF"),
        (Key::VoidSymbol, Modifiers::empty(), "0xffffff"),
        (NO_KEY, CONTROL | SHIFT, "<Shift><Control>"),
    ] {
        assert_eq!(name(k, mods), written, "{k:?} {mods:?}");
    }

    let six = [SHIFT, CONTROL, ALT, META, SUPER, HYPER];
    let mut read_back = 0;
    for keysym in DECLARED {
        for subset in 0..1_u32 << six.len() {
            let mods = six
                .iter()
                .enumerate()
                .filter(|(bit, _)| subset >> bit & 1 == 1)
                .fold(Modifiers::empty(), |all, (_, m)| all | *m);
            let written = name(key(*keysym), mods);
            let tail = written.rsplit('>').next().unwrap_or(&written);
            let numeric = tail.starts_with("0x") || tail.starts_with("U+");
            let expected = (!numeric).then(|| (Xkb.key_to_lower(key(*keysym)), mods));
            assert_eq!(parse(&written), expected, "{written:?}");
            read_back += usize::from(expected.is_some());
        }
    }
    assert_eq!(read_back, (DECLARED.len() - 1) * 64);
}
