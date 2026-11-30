// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, Tx, clipboard};
use strata_kit::look::Look;
use unicode_segmentation::UnicodeSegmentation;

use super::super::caret;
use super::super::{CodeState, CodeView};

struct Host {
    code: CodeState,
    look: Look,
}

fn view(h: &Host, cx: &mut Cx<Host>) -> El {
    CodeView::new(|h: &Host| &h.code, |h: &mut Host| &mut h.code).build(h, &h.look, cx)
}

fn make_rt(text: &str) -> Runtime<Host> {
    let mut rt = Runtime::new(
        Host {
            code: CodeState::new(text),
            look: Look::fallback(false),
        },
        view,
        (480.0, 240.0),
        Env::new(true, 1.0),
    );
    rt.poll = Some(|h, _, tx| h.code.poll(tx));
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    rt.update(|_, tx| tx.focus("code", true));
    rt.frame(1.0 / 60.0);
    rt
}

fn send(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(1.0 / 60.0);
}

fn copy_clip(rt: &mut Runtime<Host>, clip: &clipboard::MemoryClipboard) -> Option<String> {
    rt.key(KeyEvent {
        key: Key::Command('c'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    rt.frame(1.0 / 60.0);
    clip.text().map(|t| t.to_string())
}

fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn ctrl_shift() -> Mods {
    Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    }
}

fn grapheme_boundaries(text: &str) -> HashSet<usize> {
    text.grapheme_indices(true)
        .map(|(idx, _)| idx)
        .chain(std::iter::once(text.len()))
        .collect()
}

#[test]
fn shift_and_plain_horizontal_stepping_crosses_grapheme_clusters_atomically() {
    let mut rt = make_rt("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭🇯🇵 mate\u{0301}!\r\nnext");
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    send(&mut rt, Key::Home, ctrl());

    // 4 Shift+Right presses: H, i, ' ', ZWJ family emoji.
    for _ in 0..4 {
        send(&mut rt, Key::Right, shift());
    }
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("Hi 👨‍👩‍👧‍👦"),
        "a single Shift+Right must cross the entire ZWJ family emoji"
    );

    // 5 Shift+Right presses: ' ', skin-tone emoji, ' ', first flag, second flag.
    for _ in 0..5 {
        send(&mut rt, Key::Right, shift());
    }
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭🇯🇵"),
        "skin-tone and consecutive regional-indicator flags step one cluster per press"
    );

    // 5 Shift+Right presses: ' ', m, a, t, e+combining acute.
    for _ in 0..5 {
        send(&mut rt, Key::Right, shift());
    }
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭🇯🇵 mate\u{0301}"),
        "base + combining mark must be selected atomically"
    );

    // Shift+Left steps back over e\u{0301} in one press.
    send(&mut rt, Key::Left, shift());
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭🇯🇵 mat")
    );

    // Step back across t, a, m, ' ', 🇯🇵, 🇨🇭, ' ', 👍🏽, ' ', 👨‍👩‍👧‍👦 (10 presses -> "Hi ").
    for _ in 0..10 {
        send(&mut rt, Key::Left, shift());
    }
    assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some("Hi "));

    // Plain Right collapses to after "Hi ", then plain Right skips 👨‍👩‍👧‍👦, ' ', 👍🏽 in 3 presses.
    send(&mut rt, Key::Right, Mods::default());
    assert_eq!(rt.state.code.copy_keyboard(), None);
    for _ in 0..3 {
        send(&mut rt, Key::Right, Mods::default());
    }
    // Now right before " 🇨🇭": two Shift+Right presses select " 🇨🇭".
    send(&mut rt, Key::Right, shift());
    send(&mut rt, Key::Right, shift());
    assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some(" 🇨🇭"));

    // End + Shift+Right crosses CRLF (\r\n) in one press; Shift+Left collapses back cleanly.
    send(&mut rt, Key::End, Mods::default());
    send(&mut rt, Key::Right, shift());
    assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some("\r\n"));
    send(&mut rt, Key::Left, shift());
    assert_eq!(rt.state.code.copy_keyboard(), None);
}

#[test]
fn ctrl_shift_word_stepping_preserves_combining_marks_and_emoji_clusters() {
    let mut rt = make_rt("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}! next");
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    send(&mut rt, Key::Home, ctrl());

    send(&mut rt, Key::Right, ctrl_shift());
    assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some("Hi"));

    send(&mut rt, Key::Right, ctrl_shift());
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}"),
        "Ctrl+Shift+Right must include trailing combining mark in the word"
    );

    send(&mut rt, Key::Right, ctrl_shift());
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}! next")
    );

    send(&mut rt, Key::Left, ctrl_shift());
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}! ")
    );

    send(&mut rt, Key::Left, ctrl_shift());
    assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 "));

    send(&mut rt, Key::Left, ctrl_shift());
    assert_eq!(rt.state.code.copy_keyboard(), None);
}

#[test]
fn shift_vertical_stepping_counts_and_clamps_by_grapheme_column() {
    let mut rt = make_rt("ab\n👨‍👩‍👧‍👦x\ne\u{0301}y\n👍🏽🇨🇭z\nabcdefghi");
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    // Move to column 1 on line 0 ("a|b").
    send(&mut rt, Key::Home, ctrl());
    send(&mut rt, Key::Right, Mods::default());

    // Shift+Down to line 1 ("👨‍👩‍👧‍👦|x") must land after the whole ZWJ cluster, not mid-emoji.
    send(&mut rt, Key::Down, shift());
    assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some("b\n👨‍👩‍👧‍👦"));

    // Shift+Down to line 2 ("e\u{0301}|y") must land after e+combining acute, not split it.
    send(&mut rt, Key::Down, shift());
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("b\n👨‍👩‍👧‍👦x\ne\u{0301}")
    );

    // Shift+Down to line 3 ("👍🏽|🇨🇭z") lands cleanly between the two emoji clusters.
    send(&mut rt, Key::Down, shift());
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("b\n👨‍👩‍👧‍👦x\ne\u{0301}y\n👍🏽")
    );

    // Collapse at line 1 after "👨‍👩‍👧‍👦" (grapheme column 1, 7 Unicode scalars), then Shift+Down to
    // line 4 ("a|bcdefghi") via lines 2 and 3: must stay at column 1, not jump to column 7.
    send(&mut rt, Key::Home, ctrl());
    send(&mut rt, Key::Down, shift());
    send(&mut rt, Key::Right, Mods::default());
    // Caret is now at start of line 1; one plain Right moves past 👨‍👩‍👧‍👦 to column 1.
    send(&mut rt, Key::Home, Mods::default());
    send(&mut rt, Key::Right, Mods::default());
    send(&mut rt, Key::Down, shift());
    send(&mut rt, Key::Down, shift());
    send(&mut rt, Key::Down, shift());
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("x\ne\u{0301}y\n👍🏽🇨🇭z\na")
    );

    // Shift+Up back to line 3 must land between 👍🏽 and 🇨🇭.
    send(&mut rt, Key::Up, shift());
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("x\ne\u{0301}y\n👍🏽")
    );
}

#[test]
fn caret_helpers_never_panic_or_split_graphemes_for_any_byte_offset() {
    let text = "a👨‍👩‍👧‍👦 👍🏽 🇨🇭🇨🇭 mate\u{0301}\r\nfoo e\u{0301}";
    let valid = grapheme_boundaries(text);

    for at in 0..=text.len() + 4 {
        let clamped = caret::clamp_grapheme_boundary(text, at);
        let prev = caret::prev_grapheme(text, at);
        let next = caret::next_grapheme(text, at);
        let pword = caret::prev_word(text, at);
        let nword = caret::next_word(text, at);
        let (ls, le) = caret::line_bounds(text, at);
        let up = caret::step_line(text, at, false);
        let down = caret::step_line(text, at, true);

        for (label, out) in [
            ("clamp", clamped),
            ("prev_grapheme", prev),
            ("next_grapheme", next),
            ("prev_word", pword),
            ("next_word", nword),
            ("line_start", ls),
            ("line_end", le),
            ("step_up", up),
            ("step_down", down),
        ] {
            assert!(
                valid.contains(&out),
                "{label}({at}) returned non-grapheme byte offset {out}"
            );
        }
        assert!(prev <= at.min(text.len()));
        assert!(next >= at.min(text.len()));
        assert!(pword <= at.min(text.len()));
        assert!(nword >= at.min(text.len()));
    }
}

#[test]
fn word_stepping_and_restore_selection_from_mid_grapheme_offsets_keep_clusters_intact() {
    // Byte 4 lies between 'e' and '\u{0301}' inside "mate\u{0301}".
    let fwd = "mate\u{0301} next";
    assert_eq!(caret::next_word(fwd, 4), "mate\u{0301}".len());
    assert_eq!(caret::next_word(fwd, 5), "mate\u{0301}".len());

    // Byte 5 lies between 'e' and '\u{0301}' inside trailing single-grapheme word "e\u{0301}".
    let bwd = "foo e\u{0301}";
    assert_eq!(caret::prev_word(bwd, 5), "foo ".len());
    assert_eq!(caret::prev_word(bwd, 6), "foo ".len());

    // Restoring a char-boundary range that splits e\u{0301} snaps to a grapheme boundary.
    let mut code = CodeState::new("hi e\u{0301}x");
    let mut tx = Tx::default();
    code.restore_selection_range(0, 4, &mut tx);
    assert_eq!(code.copy_keyboard().as_deref(), Some("hi "));
    code.restore_selection_range(0, "hi e\u{0301}".len(), &mut tx);
    assert_eq!(code.copy_keyboard().as_deref(), Some("hi e\u{0301}"));
}
