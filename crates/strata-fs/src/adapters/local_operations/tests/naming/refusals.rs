// SPDX-License-Identifier: MIT

use super::super::super::names::{
    fix::{Refusal, refusal},
    stricter_names,
};
use super::*;
use crate::adapters::volume::{StrictRule, Strictness};

#[test]
fn typed_name_refusals_and_stricter_name_progression() {
    use super::super::super::typed_names::refused;
    use Refusal::{
        Characters as Ch, LeadingSpace as Lead, Reserved as Dev, TooLong as Long,
        TrailingDotOrSpace as Trail,
    };
    let (posix, bmp, ascii) = (
        NameProfile::posix(Some(255)),
        NameProfile::windows(Reserved::Full, NameEncoding::Utf8Bmp),
        NameProfile::windows(Reserved::Bare, NameEncoding::Ascii),
    );
    let (smb, mtp, d214) = (sfm_smb(), gvfs_profile("mtp"), "f".repeat(214));
    for (p, n, dir, want) in [
        (posix, "a:b.", false, None),
        (posix, &"a".repeat(256), false, Some(Long)),
        (fat(), "a:b:c?d.", false, Some(Ch(vec![':', '?']))),
        (fat(), "CON ", false, Some(Trail)),
        (fat(), "nul.txt", false, Some(Dev("nul".into()))),
        (fat(), "aux.c", false, None),
        (bmp, "a\u{1f600}b", false, Some(Ch(vec!['\u{1f600}']))),
        (ascii, "caf\u{e9}", false, Some(Ch(vec!['\u{e9}']))),
        (smb, "x\u{f022}y", false, Some(Ch(vec!['\u{f022}']))),
        (smb, &d214, true, Some(Long)),
        (mtp, " x", false, Some(Lead)),
    ] {
        assert_eq!(refusal(n, &p, dir), want, "{n:?}");
    }
    for (p, n, shown) in [
        (fat(), "a:b?", &[":", "?"][..]),
        (fat(), "tab\tx", &["U+0009"]),
        (smb, "x\u{f022}y", &["U+F022"]),
    ] {
        let want = rust_i18n::t!(
            "Names in this location can’t contain %{characters}",
            characters = crate::i18n::list(shown.iter().map(|c| crate::i18n::quoted(c)))
        );
        assert_eq!(refused(n, &p, false).as_deref(), Some(want.as_ref()));
    }

    use RenameCause::{Invalid as Inv, TooLong as TL};
    use StrictRule::{
        Characters as C, DeviceNames as D, Length as L, TrailingDots as T, Utf8 as U,
    };
    let p_none = NameProfile::posix(None);
    let win = NameProfile::windows(Reserved::Bare, NameEncoding::Utf8).learning();
    let (long, cut) = ("a".repeat(300), "a".repeat(255));
    type Row<'a> = (
        &'a [u8],
        NameProfile,
        Vec<(&'a [StrictRule], &'a str, RenameCause)>,
    );
    let rows: [Row<'_>; 6] = [
        (b"plain", p_none, vec![]),
        (b"x\xffy", p_none, vec![(&[U], "x_y", Inv)]),
        (b"con.txt", p_none, vec![(&[D], "con_.txt", Inv)]),
        (long.as_bytes(), p_none, vec![(&[L], &cut, TL)]),
        (
            b"a:b.",
            p_none,
            vec![
                (&[C], "a_b.", Inv),
                (&[T], "a:b", Inv),
                (&[C, T], "a_b", Inv),
            ],
        ),
        (
            b"aux.c.",
            win,
            vec![(&[], "aux.c", Inv), (&[D], "aux_.c", Inv)],
        ),
    ];
    for (raw, rules, want) in rows {
        let name = OsString::from_vec(raw.to_vec());
        let want: Vec<_> = want
            .into_iter()
            .map(|(s, out, c)| (Strictness::of(s.iter().copied()), OsString::from(out), c))
            .collect();
        assert_eq!(stricter_names(&name, &rules, false), want);
    }
}
