// SPDX-License-Identifier: MIT

use super::{Xkb, tables};
use crate::{
    key_constants,
    keys::{Backend, Key, Table},
};

macro_rules! declared {
    ($($name:ident = $keysym:literal,)*) => { &[$($keysym),*] };
}
const DECLARED: &[u32] = key_constants!(declared);

fn key(keysym: u32) -> Key {
    Key::from_keysym(keysym)
}

#[test]
fn xkb_names_vendor_keys_unicode_case_library_and_sorted_tables() {
    let name = |ks| Xkb.key_name(key(ks));
    let read = |n| Xkb.key_from_name(n).map(Key::keysym);
    assert!(DECLARED.len() > 200);
    for keysym in DECLARED {
        let k = key(*keysym);
        let Some(written) = Table.key_name(k) else {
            assert_eq!(k, Key::VoidSymbol);
            continue;
        };
        assert_eq!(Xkb.key_name(k), Some(written.clone()), "{keysym:#x}");
        assert_eq!(Xkb.key_from_name(&written), Some(k), "{written}");
    }
    assert_eq!(
        (
            name(Key::KP_Page_Down.keysym()).as_deref(),
            read("KP_Page_Down")
        ),
        (Some("KP_Next"), Some(Key::KP_Page_Down.keysym()))
    );

    for (ks, written) in [
        (0x1a4, "0x1a4"),
        (0x0100_0041, "U+0041"),
        (0x0110_ffff, "U+10FFFF"),
        (0x1234_5678, "0x12345678"),
        (Key::VoidSymbol.keysym(), "0xffffff"),
    ] {
        assert_eq!(
            (name(ks).as_deref(), read(written)),
            (Some(written), None),
            "{written}"
        );
    }
    assert_eq!(name(0), None);

    for refused in [
        "a\0b",
        "U20AC",
        "0x61",
        "XF86XF86AudioPlay",
        "XF86_AudioPlay",
        "VoidSymbol",
        "dead_lowline",
        "osfCopy",
        "XF86Assistant",
        "",
    ] {
        assert_eq!(read(refused), None, "{refused:?}");
    }

    let play = read("AudioPlay").expect("ok");
    assert_eq!(
        (read("XF86AudioPlay"), name(play).as_deref()),
        (Some(play), Some("AudioPlay"))
    );
    assert_eq!(
        (
            read("SelectButton"),
            read("SelectButton").and_then(name).as_deref()
        ),
        (read("XF86SelectButton"), Some("SelectButton"))
    );
    assert_ne!(read("Select"), read("SelectButton"));

    assert_eq!(
        (
            Xkb.key_to_unicode(Key::Cyrillic_es),
            Xkb.key_from_unicode('с')
        ),
        (Some('с'), Key::Cyrillic_es)
    );
    assert_eq!(
        (Xkb.key_to_unicode(Key::KP_5), Xkb.key_from_unicode('5')),
        (Some('5'), Key::_5)
    );
    assert_eq!(
        (
            Xkb.key_to_unicode(Key::Return),
            Xkb.key_from_unicode('\r').keysym()
        ),
        (Some('\r'), 0x0100_000d)
    );
    assert_eq!(
        (
            Xkb.key_to_unicode(key(0x20ac)),
            Xkb.key_from_unicode('€').keysym()
        ),
        (Some('€'), 0x20ac)
    );
    assert_eq!(
        (
            Xkb.key_to_unicode(key(0x0100_0000)),
            Xkb.key_to_unicode(Key::VoidSymbol)
        ),
        (None, None)
    );

    for (lower, upper) in [
        (Key::c, Key::C),
        (Key::Cyrillic_es, Key::Cyrillic_ES),
        (Key::agrave, key(0xc0)),
        (key(0x1b4), key(0x1a4)),
    ] {
        assert_eq!(
            (
                Xkb.key_to_upper(lower),
                Xkb.key_to_lower(upper),
                Xkb.key_to_lower(lower)
            ),
            (upper, lower, lower)
        );
    }
    assert_eq!(
        (
            Xkb.key_to_lower(key(0x0100_0041)),
            Xkb.key_to_upper(key(0x0100_0041))
        ),
        (Key::a, Key::A)
    );
    assert_eq!(
        (
            Xkb.key_to_lower(key(0x0100_0130)),
            Xkb.key_to_lower(key(0x0100_2160)).keysym()
        ),
        (Key::i, 0x0100_2160)
    );
    for unchanged in [Key::_1, Key::Return, Key::VoidSymbol] {
        assert_eq!(
            (Xkb.key_to_lower(unchanged), Xkb.key_to_upper(unchanged)),
            (unchanged, unchanged)
        );
    }

    let lib = super::library_in_use().expect("links libxkbcommon");
    assert!(
        lib.is_absolute()
            && lib.exists()
            && lib
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("libxkbcommon.so"))
    );

    fn sorted<K: Ord, V>(t: &[(K, V)]) -> bool {
        t.windows(2).all(|p| p[0].0 < p[1].0)
    }
    assert!(
        sorted(tables::WRITTEN)
            && sorted(tables::READ)
            && sorted(tables::TYPES)
            && sorted(tables::TYPED_BY)
            && sorted(tables::LOWER)
            && sorted(tables::UPPER)
            && tables::WRITTEN_AS_A_NUMBER.is_sorted_by(|a, b| a < b)
            && tables::REFUSED.is_sorted_by(|a, b| a < b)
    );
}
