// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use rune::rune_a11y::{Action as AkAction, Orientation as AkOrientation, Role as AkRole};
use rune::{Cx, Env, Key, KeyEvent, Mods, Runtime, Span, TextEdit, Tx, clipboard};
use strata_kit::look::Look;

use super::copy::locate;
use super::editor::{indent, newline, outdent};
use super::find::Found;
use super::highlight::{Highlighter, Theme};
use super::rows::{CHUNK, Rows, columns_of};
use super::state::{CodeState, Request};
use super::{CodeEditor, CodeIntent, CodeView, EditorState};
use crate::document_view::Folded;
use crate::preview_drawer::HostedPreview;

mod caret;
pub(super) mod fixtures;
mod gutter;
mod perf;
mod selection_perf;

const DT: f64 = 1.0 / 60.0;

fn rows(text: &str) -> Rows {
    Rows::new(Arc::from(text))
}
fn settle<S>(rt: &mut Runtime<S>) {
    for _ in 0..16 {
        if !rt.frame(DT) {
            break;
        }
    }
}
fn send<S>(rt: &mut Runtime<S>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    rt.frame(DT);
}

struct CodeHost {
    code: CodeState,
    look: Look,
    left_count: Rc<Cell<usize>>,
}

fn code_runtime(
    code: CodeState,
    size: (f32, f32),
    env: Env,
    poll: bool,
) -> (Runtime<CodeHost>, Rc<Cell<usize>>) {
    let left_count = Rc::new(Cell::new(0));
    let mut rt = Runtime::new(
        CodeHost {
            code,
            look: Look::fallback(false),
            left_count: left_count.clone(),
        },
        |h: &CodeHost, cx: &mut Cx<CodeHost>| {
            let sink = h.left_count.clone();
            CodeView::new(|s: &CodeHost| &s.code, |s: &mut CodeHost| &mut s.code)
                .on_intent(move |_, intent, _| {
                    if intent == CodeIntent::Leave {
                        sink.set(sink.get() + 1);
                    }
                })
                .build(h, &h.look, cx)
        },
        size,
        env,
    );
    if poll {
        rt.poll = Some(|h, _, tx| h.code.poll(tx));
    }
    rt.frame(0.0);
    settle(&mut rt);
    (rt, left_count)
}
fn row_cell(rt: &Runtime<CodeHost>, row: usize, suffix: &str) -> rune::ElementInfo {
    let needle = format!("/code-l{row}/");
    rt.elements()
        .into_iter()
        .find(|el| el.path.contains(&needle) && el.path.ends_with(suffix))
        .unwrap()
}

#[test]
fn rows_find_editor_indent_caret_and_restore_safety() {
    // Chunking, UTF-8 boundaries, row_spans splitting, CRLF, tabs, fallback-face ranking, floor width.
    let r = rows(&format!("a\n{}\nb\n", "0123456789".repeat(500)));
    assert_eq!(
        (0..r.len()).map(|i| r.source(i).len()).collect::<Vec<_>>(),
        [1, CHUNK, 1476, 1476, 1]
    );
    assert_eq!(
        (
            (0..r.len()).map(|i| r.row(i).cont).collect::<Vec<_>>(),
            r.lines()
        ),
        (vec![false, false, true, true, false], 3)
    );
    for ch in ['€', '😀'] {
        let text = ch.to_string().repeat(1500);
        let r = rows(&text);
        let joined: String = (0..r.len())
            .map(|i| {
                assert!(r.source(i).len() <= CHUNK);
                r.source(i)
            })
            .collect();
        assert_eq!(joined, text);
    }

    let (red, blue) = (rune::Color::BLACK, rune::Color::WHITE);
    let line = vec![
        Span::new(0, 10).color(red),
        Span::new(2040, 2060).color(blue),
        Span::new(3000, 3010).color(red),
    ];
    let ends = |v: &[Span]| v.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>();
    let second = super::render::row_spans(line.clone(), CHUNK..2 * CHUNK);
    assert_eq!(
        (
            ends(&super::render::row_spans(line, 0..CHUNK)),
            ends(&second),
            second[0].color
        ),
        (
            vec![(0, 10), (2040, 2048)],
            vec![(0, 12), (952, 962)],
            Some(blue)
        )
    );

    let r = rows("one\r\ntwo\n\nthree");
    assert_eq!(
        (0..r.len()).map(|i| r.source(i)).collect::<Vec<_>>(),
        ["one", "two", "", "three"]
    );
    assert_eq!(
        (rows("").len(), columns_of("\tx"), columns_of("abcd\tx")),
        (1, 5, 9)
    );
    assert_eq!(
        (
            rows("abcdefghij\n漢漢漢漢漢漢\n").widest.first(),
            rows("abcdefghij\néλжéλж\n").widest.first()
        ),
        (Some(&1), Some(&0))
    );
    assert_eq!(
        (
            rows("e\u{301}e\u{301}e\u{301}").columns,
            rows("x = \"سلام\"").columns
        ),
        (3, 6)
    );

    // Cross-split find, path locate, CodeState::find wrap + set_text re-find, restore_selection_range safety.
    let text = format!("{}needle{}", "x".repeat(CHUNK - 3), "y".repeat(3000));
    let r = rows(&text);
    let found = Found::new(&Folded::new(&text), "NEEDLE");
    assert_eq!(
        (
            found.in_row(&r, 0).collect::<Vec<_>>(),
            found.in_row(&r, 1).collect::<Vec<_>>()
        ),
        (vec![(0, CHUNK - 3..CHUNK)], vec![(0, 0..3)])
    );
    let path = "gallery/preview-body/code/#0/code-scroll/code-rows/code-l42/#1/t";
    assert_eq!(
        (
            locate("code", path),
            locate("code", "a/code-l42/#1/n"),
            locate("other", path)
        ),
        (Some(42), None, None)
    );

    let mut st = CodeState::new(format!("ab\n{}NEEDLE\nneedle", "x".repeat(3000)));
    st.find("needle");
    assert_eq!(
        st.pending(),
        [
            Request::Clear,
            Request::Reveal("code-l2".into()),
            Request::Select("code-l2/t".into(), 1497..1503)
        ]
    );
    st.find_step(true);
    st.find_step(true);
    assert_eq!(st.current_match(), Some(0));
    st.set_text("needle, needle and needle");
    assert_eq!((st.matches().len(), st.current_match()), (3, None));
    st.find("");
    assert!(st.matches().is_empty());

    let mut code = CodeState::new("héllo\nworld\n");
    let mut tx = Tx::default();
    code.restore_selection_range(0, 2, &mut tx);
    code.restore_selection_range(0, 999, &mut tx);
    assert_eq!(code.copy_keyboard(), None);
    code.restore_selection_range(0, "héllo".len(), &mut tx);
    assert_eq!(code.copy_keyboard().as_deref(), Some("héllo"));

    // Editor newline/indent/outdent & caret::on_key.
    let mut e = TextEdit::new("    let x = 1;");
    e.set_caret(e.text.len());
    newline(&mut e);
    assert_eq!(e.text, "    let x = 1;\n    ");
    let mut e = TextEdit::new("a\nb\nc");
    e.set_selection(0, 4);
    indent(&mut e);
    assert_eq!(e.text, "    a\n    b\nc");
    outdent(&mut e);
    assert_eq!(e.text, "a\nb\nc");
    let mut e = TextEdit::new("    abc");
    e.set_caret(6);
    outdent(&mut e);
    assert_eq!((e.text.as_str(), e.range()), ("abc", (2, 2)));

    let mut st = CodeState::new("the quick brown fox\nsecond line\n");
    let (ctrl, shift) = (
        Mods {
            ctrl: true,
            ..Mods::default()
        },
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    let on = |st: &mut CodeState, key, mods, tx: &mut Tx| {
        super::caret::on_key(st, &KeyEvent { key, mods }, tx)
    };
    assert_eq!(on(&mut st, Key::Home, ctrl, &mut tx), Some(true));
    for _ in 0..3 {
        on(&mut st, Key::Right, shift, &mut tx);
    }
    assert_eq!(st.copy_keyboard().as_deref(), Some("the"));
    assert_eq!(
        (
            on(&mut st, Key::Left, Mods::default(), &mut tx),
            on(&mut st, Key::Left, Mods::default(), &mut tx)
        ),
        (Some(true), None)
    );
}

#[test]
fn code_view_selection_leave_divider_scrollbar_a11y_sticky_gutter_and_editor() {
    let (ctrl, shift, cmd) = (
        Mods {
            ctrl: true,
            ..Mods::default()
        },
        Mods {
            shift: true,
            ..Mods::default()
        },
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );

    // Blank-line Shift selection survives frames & hosted Left emits Leave.
    let (mut rt, left_seen) = code_runtime(
        CodeState::new("\ndef\nghi\njkl\n"),
        (320.0, 200.0),
        Env::new(false, 1.0),
        false,
    );
    rt.update(|_, tx| tx.focus("code", true));
    rt.frame(DT);
    send(&mut rt, Key::Home, ctrl);
    send(&mut rt, Key::Down, shift);
    assert_eq!(rt.state.code.copy_keyboard().as_deref(), Some("\n"));
    send(&mut rt, Key::End, shift);
    assert_eq!(rt.state.code.copy_keyboard().as_deref(), Some("\ndef"));
    send(&mut rt, Key::Left, Mods::default());
    assert_eq!(left_seen.get(), 1);

    // Gutter divider toggles with line numbers; position scrollbar exposes ScrollBar a11y, End/Home, and hides when short.
    let long: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let (mut rt, _) = code_runtime(
        CodeState::new(long).key("preview-code"),
        (480.0, 240.0),
        Env::new(true, 1.0),
        true,
    );
    let has_div = |rt: &Runtime<CodeHost>| {
        rt.elements()
            .into_iter()
            .any(|el| el.key.as_deref() == Some("preview-code-gutter-divider") && !el.exiting)
    };
    assert!(has_div(&rt));
    rt.update(|h, _| h.code.set_line_numbers(false));
    rt.frame(DT);
    assert!(!has_div(&rt));
    rt.update(|h, _| h.code.set_line_numbers(true));
    settle(&mut rt);

    let tree = rt.accessibility_tree();
    let (sid, _) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == AkRole::ScrollView)
        .unwrap();
    let (_, bar) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == AkRole::ScrollBar && n.label() == Some("Document position"))
        .unwrap();
    assert_eq!(
        (
            bar.orientation(),
            bar.controls(),
            bar.value(),
            bar.numeric_value()
        ),
        (
            Some(AkOrientation::Vertical),
            &[*sid][..],
            Some("Line 1 of 200"),
            Some(0.0)
        )
    );
    assert!(
        bar.supports_action(AkAction::Focus) && bar.max_numeric_value().is_some_and(|m| m > 100.0)
    );
    rt.update(|_, tx| tx.focus("preview-code-position", true));
    settle(&mut rt);
    send(&mut rt, Key::End, Mods::default());
    settle(&mut rt);
    assert!(rt.state.code.scroll_offset() > 0.0);
    send(&mut rt, Key::Home, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.code.scroll_offset(), 0.0);

    // Position scrollbar expands to configured hover_width on hover and stays rest-width when disabled.
    rt.update(|h, _| {
        h.look.animations = false;
        h.look.slots.scroll.hover_width = Some(16.0);
    });
    settle(&mut rt);
    let br = rt
        .elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some("preview-code-position"))
        .unwrap()
        .rect;
    assert_eq!(rt.state.code.position.trough_live().get()[2], 4.0);
    rt.pointer_move(br[0] + 2.0, br[1] + 20.0);
    rt.frame(DT);
    assert_eq!(
        (
            rt.state.code.position.trough_live().get()[2],
            rt.state.code.position.thumb_live().get()[2],
        ),
        (16.0, 16.0)
    );
    rt.update(|h, _| h.look.slots.scroll.hover_width = None);
    settle(&mut rt);
    rt.pointer_move(br[0] + br[2] - 2.0, br[1] + 20.0);
    rt.frame(DT);
    assert_eq!(
        (
            rt.state.code.position.trough_live().get()[2],
            rt.state.code.position.thumb_live().get()[2],
        ),
        (4.0, 4.0)
    );

    rt.update(|h, _| h.code.set_text("short\n"));
    settle(&mut rt);
    assert!(
        !rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == AkRole::ScrollBar)
    );

    // Continuation rows use icon marker without U+21B3, keep copy clean, and sticky unwrapped gutter masks scrolled code.
    let doc = format!("first\n{}\nlast\n", "0123456789".repeat(500));
    let mut unwrapped = CodeState::new(doc.clone());
    unwrapped.set_wrap(false);
    let (mut rt, _) = code_runtime(unwrapped, (360.0, 200.0), Env::new(false, 1.0), false);
    let els = rt.elements();
    assert!(
        !els.iter()
            .any(|el| el.text.as_deref().is_some_and(|t| t.contains('\u{21b3}')))
    );
    let r2 = row_cell(&rt, 2, "/n");
    let prefix = format!("{}/", r2.path);
    assert!(
        r2.text.is_none()
            && els
                .iter()
                .any(|el| el.path.starts_with(&prefix) && el.rect[2] > 0.0)
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    rt.update(|_, tx| tx.focus("code", true));
    rt.frame(DT);
    for ch in ['a', 'c'] {
        send(&mut rt, Key::Command(ch), cmd);
    }
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some(doc.as_str())
    );

    let surface = rt.state.look.kit.c.bg_base;
    rt.update(|_, tx| tx.scroll_to_instant("code-scroll", 120.0, 0.0));
    rt.frame(DT);
    for row in [1, 2] {
        let (g, t) = (row_cell(&rt, row, "/n"), row_cell(&rt, row, "/t"));
        assert!(g.stuck > 0.0 && g.rect[0] == 0.0 && g.fill == surface && t.rect[0] < 0.0);
        assert!(
            rt.presented_pose(&format!("code-l{row}/n"))
                .unwrap()
                .shadows()
                .is_empty()
        );
    }

    // CodeEditor mounts scrollbars, scrolls on wheel, and preserves Tab indent + undo.
    struct EdHost {
        editor: EditorState,
        look: Look,
    }
    let look = Look::fallback(true);
    let hl = Highlighter::new(Theme::new(look.syntax, look.syntax_extra.preprocessor));
    let mut script = format!("#!/usr/bin/env bash\necho \"{}\"", "x".repeat(120));
    for i in 0..40 {
        script.push_str(&format!("\necho line_{i}"));
    }
    let mut editor = EditorState::new(script, &hl, Some("run.sh"), Some("bash")).key("script");
    editor.settle(Duration::from_secs(2));
    let mut rt = Runtime::new(
        EdHost { editor, look },
        |s: &EdHost, _| {
            CodeEditor::new(|s: &EdHost| &s.editor, |s: &mut EdHost| &mut s.editor)
                .rows(6)
                .build(s, &s.look)
        },
        (260.0, 140.0),
        Env::default(),
    );
    for _ in 0..3 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.editor.bars_overflow(), (true, true));
    let top0 = rt.state.editor.shown_lines().start;
    rt.wheel(120.0, 70.0, -240.0);
    rt.frame(DT);
    assert!(rt.state.editor.shown_lines().start > top0);
    rt.update(|_, tx| tx.focus("field", true));
    rt.frame(DT);
    let before = rt.state.editor.text().to_owned();
    send(&mut rt, Key::Tab, Mods::default());
    assert_ne!(rt.state.editor.text(), before);
    rt.update(|s, _| {
        s.editor.edit.undo();
        s.editor.edited();
    });
    rt.frame(DT);
    assert_eq!(rt.state.editor.text(), before);
}

#[test]
fn a_filled_pane_card_shows_through_and_the_stuck_numbers_still_mask_the_code() {
    let mut unwrapped = CodeState::new(format!("{}\n", "wide ".repeat(200)));
    unwrapped.set_wrap(false);
    let (mut rt, _) = code_runtime(unwrapped, (360.0, 200.0), Env::new(false, 1.0), false);
    let card = rune::Color::srgb(0x101820);
    rt.update(move |h, tx| {
        h.look.slots.pane.card.fill = Some(card);
        tx.scroll_to_instant("code-scroll", 120.0, 0.0);
        tx.instant();
    });
    rt.frame(DT);
    let view = rt
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some("code-scroll"));
    assert_eq!(view.unwrap().fill, rune::Color::TRANSPARENT);
    let numbers = row_cell(&rt, 0, "/n");
    assert!(numbers.stuck > 0.0);
    assert_eq!(numbers.fill, card);
}

#[test]
fn appended_text_keeps_the_view_and_find_and_trims_whole_lines() {
    let long: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let (mut rt, _) = code_runtime(
        CodeState::new(long.clone()).key("preview-code"),
        (480.0, 240.0),
        Env::new(false, 1.0),
        true,
    );
    assert!(!rt.state.code.at_end());
    rt.update(|h, tx| h.code.scroll_to_edge(true, tx));
    settle(&mut rt);
    assert!(rt.state.code.at_end());

    rt.update(|h, _| {
        h.code.find("line 19");
        h.code.find_step(true);
    });
    // Revealing the match scrolls for longer than one settle.
    for _ in 0..4 {
        settle(&mut rt);
    }
    let (shown, current) = (rt.state.code.scroll_offset(), rt.state.code.current_match());
    rt.update(|h, _| assert!(!h.code.append_text("line 200\nline 19x\n", 1 << 20)));
    settle(&mut rt);
    let code = &rt.state.code;
    assert_eq!(code.text().as_ref(), format!("{long}line 200\nline 19x\n"));
    assert_eq!(
        (code.scroll_offset(), code.at_end(), code.current_match()),
        (shown, false, current)
    );
    assert_eq!(code.matches().len(), 12);

    rt.update(|h, tx| h.code.scroll_to_edge(true, tx));
    settle(&mut rt);
    assert!(rt.state.code.at_end());

    rt.update(|h, _| assert!(h.code.append_text("tail\n", 64)));
    let kept = rt.state.code.text().clone();
    assert!(kept.len() <= 48 && kept.starts_with("line ") && kept.ends_with("line 19x\ntail\n"));
    assert!(!rt.state.code.append_text("", 64));
}

#[test]
fn reveal_line_reveals_and_selects_the_right_line() {
    let mut st = CodeState::new("one\ntwo\nthree\nfour");
    let mut tx = Tx::default();
    assert!(!st.reveal_line(0, None, &mut tx));
    assert!(!st.reveal_line(5, None, &mut tx));
    assert!(st.pending().is_empty());

    assert!(st.reveal_line(2, Some(2), &mut tx));
    assert_eq!(
        (
            st.pending().first().cloned(),
            st.pending().get(1).cloned(),
            st.pending().get(2).cloned()
        ),
        (
            Some(Request::Clear),
            Some(Request::Reveal("code-l1".into())),
            Some(Request::Select("code-l1/t".into(), 0..3))
        )
    );

    // CRLF lines select their content without the line ending.
    let mut crlf = CodeState::new("alpha\r\nbeta\r\n");
    crlf.reveal_line(2, None, &mut tx);
    assert_eq!(
        crlf.pending().last(),
        Some(&Request::Select("code-l1/t".into(), 0..4))
    );
}
