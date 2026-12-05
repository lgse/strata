// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use rune::{Cx, Env, Key, KeyEvent, Mods, Runtime, Tx, clipboard};
use strata_kit::look::Look;
use unicode_segmentation::UnicodeSegmentation;

use super::super::caret;
use super::super::{CodeState, CodeView};

struct Host {
    code: CodeState,
    look: Look,
}

fn make_rt(text: &str) -> Runtime<Host> {
    let mut rt = Runtime::new(
        Host {
            code: CodeState::new(text),
            look: Look::fallback(false),
        },
        |h: &Host, cx: &mut Cx<Host>| {
            CodeView::new(|h: &Host| &h.code, |h: &mut Host| &mut h.code).build(h, &h.look, cx)
        },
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
    send(
        rt,
        Key::Command('c'),
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
    clip.text().map(|t| t.to_string())
}

#[test]
fn horizontal_word_and_vertical_stepping_respect_grapheme_clusters() {
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let ctrl_shift = Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    };
    let clip = clipboard::memory();

    // Horizontal Shift+arrows, plain collapse/advance, and CRLF cluster stepping.
    let mut rt = make_rt("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭🇯🇵 mate\u{0301}!\r\nnext");
    rt.use_clipboard(&clip);
    send(&mut rt, Key::Home, ctrl);
    for (n, want) in [
        (4, "Hi 👨‍👩‍👧‍👦"),
        (5, "Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭🇯🇵"),
        (5, "Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭🇯🇵 mate\u{0301}"),
    ] {
        for _ in 0..n {
            send(&mut rt, Key::Right, shift);
        }
        assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some(want));
    }
    send(&mut rt, Key::Left, shift);
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭🇯🇵 mat")
    );
    for _ in 0..10 {
        send(&mut rt, Key::Left, shift);
    }
    assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some("Hi "));
    send(&mut rt, Key::Right, Mods::default());
    assert_eq!(rt.state.code.copy_keyboard(), None);
    for _ in 0..3 {
        send(&mut rt, Key::Right, Mods::default());
    }
    send(&mut rt, Key::Right, shift);
    send(&mut rt, Key::Right, shift);
    assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some(" 🇨🇭"));
    send(&mut rt, Key::End, Mods::default());
    send(&mut rt, Key::Right, shift);
    assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some("\r\n"));
    send(&mut rt, Key::Left, shift);
    assert_eq!(rt.state.code.copy_keyboard(), None);

    // Ctrl+Shift word stepping preserves combining marks and emoji clusters.
    let mut rt = make_rt("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}! next");
    rt.use_clipboard(&clip);
    send(&mut rt, Key::Home, ctrl);
    for want in [
        "Hi",
        "Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}",
        "Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}! next",
    ] {
        send(&mut rt, Key::Right, ctrl_shift);
        assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some(want));
    }
    for want in [
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}! "),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 "),
        None,
    ] {
        send(&mut rt, Key::Left, ctrl_shift);
        if let Some(w) = want {
            assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some(w));
        } else {
            assert_eq!(rt.state.code.copy_keyboard(), None);
        }
    }

    // Vertical stepping counts and clamps by grapheme column rather than Unicode scalar count.
    let mut rt = make_rt("ab\n👨‍👩‍👧‍👦x\ne\u{0301}y\n👍🏽🇨🇭z\nabcdefghi");
    rt.use_clipboard(&clip);
    send(&mut rt, Key::Home, ctrl);
    send(&mut rt, Key::Right, Mods::default());
    for want in ["b\n👨‍👩‍👧‍👦", "b\n👨‍👩‍👧‍👦x\ne\u{0301}", "b\n👨‍👩‍👧‍👦x\ne\u{0301}y\n👍🏽"]
    {
        send(&mut rt, Key::Down, shift);
        assert_eq!(copy_clip(&mut rt, &clip).as_deref(), Some(want));
    }
    send(&mut rt, Key::Home, ctrl);
    send(&mut rt, Key::Down, shift);
    send(&mut rt, Key::Right, Mods::default());
    send(&mut rt, Key::Home, Mods::default());
    send(&mut rt, Key::Right, Mods::default());
    for _ in 0..3 {
        send(&mut rt, Key::Down, shift);
    }
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("x\ne\u{0301}y\n👍🏽🇨🇭z\na")
    );
    send(&mut rt, Key::Up, shift);
    assert_eq!(
        copy_clip(&mut rt, &clip).as_deref(),
        Some("x\ne\u{0301}y\n👍🏽")
    );
}

#[test]
fn caret_helpers_and_restore_never_panic_or_split_graphemes_for_any_byte_offset() {
    let text = "a👨‍👩‍👧‍👦 👍🏽 🇨🇭🇨🇭 mate\u{0301}\r\nfoo e\u{0301}";
    let valid: HashSet<usize> = text
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain([text.len()])
        .collect();
    for at in 0..=text.len() + 4 {
        let (ls, le) = caret::line_bounds(text, at);
        let (prev, next) = (
            caret::prev_grapheme(text, at),
            caret::next_grapheme(text, at),
        );
        let (pw, nw) = (caret::prev_word(text, at), caret::next_word(text, at));
        for out in [
            caret::clamp_grapheme_boundary(text, at),
            prev,
            next,
            pw,
            nw,
            ls,
            le,
            caret::step_line(text, at, false),
            caret::step_line(text, at, true),
        ] {
            assert!(valid.contains(&out), "offset {at} -> {out}");
        }
        assert!(prev <= at.min(text.len()) && next >= at.min(text.len()));
        assert!(pw <= at.min(text.len()) && nw >= at.min(text.len()));
    }

    assert_eq!(
        (
            caret::next_word("mate\u{0301} next", 4),
            caret::next_word("mate\u{0301} next", 5)
        ),
        (6, 6)
    );
    assert_eq!(
        (
            caret::prev_word("foo e\u{0301}", 5),
            caret::prev_word("foo e\u{0301}", 6)
        ),
        (4, 4)
    );
    let mut code = CodeState::new("hi e\u{0301}x");
    let mut tx = Tx::default();
    code.restore_selection_range(0, 4, &mut tx);
    assert_eq!(code.copy_keyboard().as_deref(), Some("hi "));
    code.restore_selection_range(0, "hi e\u{0301}".len(), &mut tx);
    assert_eq!(code.copy_keyboard().as_deref(), Some("hi e\u{0301}"));
}
