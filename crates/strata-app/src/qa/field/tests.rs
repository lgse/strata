// SPDX-License-Identifier: MIT

use super::{super::tree::Seen, state};

fn field(role: &str, text: &str, sel: Option<[u64; 4]>, edit_range: Option<[usize; 2]>) -> Seen {
    Seen {
        role: role.into(),
        name: "Rename".into(),
        value: Some(text.into()),
        selection: sel,
        edit_range,
        ..Seen::default()
    }
}

#[test]
fn field_state_counts_characters_filters_roles_and_handles_multiline_byte_ranges() {
    for (text, a, c, sel, at) in [
        ("todo.txt", 0, 4, Some([0, 4]), 4),
        ("todo.txt", 8, 8, None, 8),
        ("todo.txt", 8, 0, Some([0, 8]), 0),
        ("日本語.txt", 0, 3, Some([0, 3]), 3),
        ("re\u{301}sume\u{301}", 2, 6, Some([3, 8]), 8),
        ("", 0, 0, None, 0),
    ] {
        let r = state(&field("text-input", text, Some([1, a, 1, c]), None), true).unwrap();
        assert_eq!(
            (r.selection, r.caret, r.text.as_str(), r.focused),
            (sel, at, text, true)
        );
    }

    for (role, text, sel) in [
        ("label", "todo.txt", Some([1, 0, 1, 4])),
        ("multiline-text-input", "one\ntwo", Some([2, 0, 2, 3])),
        ("text-input", "todo.txt", None),
    ] {
        assert_eq!(state(&field(role, text, sel, None), true), None);
    }
    let empty = state(&field("text-input", "", None, None), false).unwrap();
    assert_eq!(
        (empty.caret, empty.selection, empty.focused),
        (0, None, false)
    );

    for (text, range, sel, caret) in [
        ("one\ntwo", [4, 7], Some([4, 7]), 7),
        ("one\ntwo", [7, 0], Some([0, 7]), 0),
        ("日本語\nテスト", [10, 19], Some([4, 7]), 7),
        ("re\u{301}sume\u{301}", [4, 10], Some([3, 8]), 8),
    ] {
        let m = field(
            "multiline-text-input",
            text,
            Some([2, 0, 2, 3]),
            Some(range),
        );
        let r = state(&m, true).unwrap();
        assert_eq!((r.selection, r.caret), (sel, caret), "{text:?}");
    }
}
