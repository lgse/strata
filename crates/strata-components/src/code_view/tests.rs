// SPDX-License-Identifier: MIT

use std::sync::Arc;

use rune::{TextEdit, Tx};

use super::copy::locate;
use super::editor::{indent, newline, outdent};
use super::find::Found;
use super::rows::{CHUNK, Rows, columns_of};
use super::state::{CodeState, Request};
use crate::document_view::Folded;

mod caret;
pub(super) mod fixtures;
mod gutter;
mod perf;
mod selection_perf;

fn rows(text: &str) -> Rows {
    Rows::new(Arc::from(text))
}

#[test]
fn a_long_line_splits_as_strata_s_source_preview_does() {
    let text = format!("a\n{}\nb\n", "0123456789".repeat(500));
    let r = rows(&text);
    let lens: Vec<usize> = (0..r.len()).map(|i| r.source(i).len()).collect();
    // 5,000 bytes: one 2 KiB row, then the last 2,952 split evenly.
    assert_eq!(lens, [1, CHUNK, 1476, 1476, 1]);
    let conts: Vec<bool> = (0..r.len()).map(|i| r.row(i).cont).collect();
    assert_eq!(conts, [false, false, true, true, false]);
    let lines: Vec<usize> = (0..r.len()).map(|i| r.row(i).line).collect();
    assert_eq!(lines, [0, 1, 1, 1, 2]);
    assert_eq!(r.lines(), 3, "a final line break adds no empty line");
}

#[test]
fn a_split_never_cuts_a_character() {
    // 2,048 is a multiple of neither 3 nor 4, so a cut at the byte count lands inside one.
    for ch in ['€', '😀'] {
        let text = ch.to_string().repeat(1500);
        let r = rows(&text);
        assert!(r.len() > 1);
        let mut joined = String::new();
        for i in 0..r.len() {
            assert!(r.source(i).len() <= CHUNK);
            assert!(r.source(i).chars().all(|c| c == ch));
            joined.push_str(r.source(i));
        }
        assert_eq!(joined, text);
    }
}

#[test]
fn a_split_line_s_colours_move_to_each_row() {
    use rune::Span;
    let red = rune::Color::BLACK;
    let blue = rune::Color::WHITE;
    // A line's spans, with one in its second 2 KiB row and one across the cut.
    let line = vec![
        Span::new(0, 10).color(red),
        Span::new(2040, 2060).color(blue),
        Span::new(3000, 3010).color(red),
    ];
    let first = super::render::row_spans(line.clone(), 0..CHUNK);
    let second = super::render::row_spans(line, CHUNK..2 * CHUNK);
    let ends = |v: &[Span]| v.iter().map(|s| (s.start, s.end)).collect::<Vec<_>>();
    assert_eq!(ends(&first), [(0, 10), (2040, 2048)]);
    assert_eq!(ends(&second), [(0, 12), (952, 962)], "relative to the row");
    assert_eq!(second[0].color, Some(blue));
}

#[test]
fn rows_leave_out_line_breaks_and_carriage_returns() {
    let r = rows("one\r\ntwo\n\nthree");
    let shown: Vec<&str> = (0..r.len()).map(|i| r.source(i)).collect();
    assert_eq!(shown, ["one", "two", "", "three"]);
    assert_eq!(rows("").len(), 1, "an empty text is one empty line");
    assert_eq!(r.row_at(r.line_start(1)), 1);
    assert_eq!(r.lines_of(1..3), 1..3);
}

#[test]
fn columns_count_tabs_to_four_column_stops() {
    assert_eq!(columns_of("\tx"), 5);
    assert_eq!(columns_of("ab\tx"), 5);
    assert_eq!(columns_of("abcd\tx"), 9);
    let r = rows("short\n\tlonger line\n");
    assert_eq!(r.columns, 15);
    assert_eq!(r.widest.first(), Some(&1));
}

#[test]
fn rows_drawn_by_a_fallback_face_rank_widest() {
    for wide in ["❤❤❤❤❤❤", "कककककक", "漢漢漢漢漢漢", "😀😀😀😀😀😀"]
    {
        let r = rows(&format!("abcdefghij\n{wide}\n"));
        assert_eq!(r.widest.first(), Some(&1), "{wide}");
    }
    // Latin, Greek and Cyrillic draw in the mono face: a column each.
    let r = rows("abcdefghij\néλжéλж\n");
    assert_eq!(r.widest.first(), Some(&0));
}

#[test]
fn the_floor_width_leaves_out_combining_marks_and_arabic_letters() {
    assert_eq!(rows("e\u{301}e\u{301}e\u{301}").columns, 3);
    assert_eq!(rows("x = \"سلام\"").columns, 6);
}

#[test]
fn a_match_across_a_split_is_cut_to_each_row() {
    let text = format!("{}needle{}", "x".repeat(CHUNK - 3), "y".repeat(3000));
    let r = rows(&text);
    let found = Found::new(&Folded::new(&text), "NEEDLE");
    assert_eq!(found.ranges, vec![(CHUNK - 3)..(CHUNK + 3)]);
    let first: Vec<_> = found.in_row(&r, 0).collect();
    let second: Vec<_> = found.in_row(&r, 1).collect();
    assert_eq!(first, [(0, CHUNK - 3..CHUNK)]);
    assert_eq!(second, [(0, 0..3)]);
}

#[test]
fn a_selected_text_s_row_comes_from_its_path() {
    let path = "gallery/preview-body/code/#0/code-scroll/code-rows/code-l42/#1/t";
    assert_eq!(locate("code", path), Some(42));
    assert_eq!(
        locate("code", "a/code-l42/#1/n"),
        None,
        "the gutter isn't text"
    );
    assert_eq!(locate("other", path), None);
}

#[test]
fn find_clears_then_selects_and_centres_each_match() {
    use crate::preview_drawer::HostedPreview;
    let text = format!("ab\n{}NEEDLE\nneedle", "x".repeat(3000));
    let mut st = CodeState::new(text);
    st.find("needle");
    // The 3,006-byte line splits into two rows of 1,503: the match is 1,497 bytes into row 2.
    assert_eq!(
        st.pending(),
        [
            Request::Clear,
            Request::Reveal("code-l2".into()),
            Request::Select("code-l2/t".into(), 1497..1503),
        ]
    );
    st.find_step(true);
    assert_eq!(st.current_match(), Some(1));
    st.find_step(true);
    assert_eq!(st.current_match(), Some(0), "wraps at the end");
    st.find("");
    assert!(st.matches().is_empty());
}

#[test]
fn new_text_runs_find_again_with_no_match_selected() {
    use crate::preview_drawer::HostedPreview;
    let mut st = CodeState::new("one needle");
    st.find("needle");
    assert_eq!(st.current_match(), Some(0));
    st.set_text("needle, needle and needle");
    assert_eq!(st.matches().len(), 3);
    assert_eq!(st.current_match(), None, "the next step selects one");
    let status = st.find_status().expect("a status");
    assert_eq!((status.current, status.total), (None, 3));
    st.find_step(true);
    assert_eq!(st.current_match(), Some(0));
}

#[test]
fn return_keeps_the_indent_up_to_the_caret() {
    let mut e = TextEdit::new("    let x = 1;");
    e.set_caret(e.text.len());
    newline(&mut e);
    assert_eq!(e.text, "    let x = 1;\n    ");
    let mut e = TextEdit::new("\tif x {");
    e.set_caret(1);
    newline(&mut e);
    assert_eq!(e.text, "\t\n\tif x {");
}

#[test]
fn tab_and_shift_tab_follow_gtksourceview() {
    // Spaces to the next stop, counting a tab as reaching one.
    let mut e = TextEdit::new("\tab");
    e.set_caret(3);
    indent(&mut e);
    assert_eq!(e.text, "\tab  ");
    // A selection ending at a line's start leaves that line alone.
    let mut e = TextEdit::new("a\nb\nc");
    e.set_selection(0, 4);
    indent(&mut e);
    assert_eq!(e.text, "    a\n    b\nc");
    outdent(&mut e);
    assert_eq!(e.text, "a\nb\nc");
    // Shift+Tab takes a tab, or up to four spaces, and the caret keeps its place in the text.
    let mut e = TextEdit::new("\tx\n      y");
    e.set_caret(e.text.len());
    outdent(&mut e);
    assert_eq!(e.text, "\tx\n  y");
    assert_eq!(e.range(), (e.text.len(), e.text.len()));
    let mut e = TextEdit::new("\tx");
    e.set_caret(2);
    outdent(&mut e);
    assert_eq!((e.text.as_str(), e.range()), ("x", (1, 1)));
    // A caret inside the line moves back with its text.
    let mut e = TextEdit::new("    abc");
    e.set_caret(6);
    outdent(&mut e);
    assert_eq!((e.text.as_str(), e.range()), ("abc", (2, 2)));
}

#[test]
fn keyboard_caret_and_shift_arrows_copy_ranges() {
    use super::caret;
    use rune::{Key, KeyEvent, Mods};

    let mut st = CodeState::new("the quick brown fox\nsecond line\n");
    let press = |key: Key, mods: Mods| KeyEvent { key, mods };
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let mut tx = Tx::default();
    assert_eq!(
        caret::on_key(&mut st, &press(Key::Home, ctrl), &mut tx),
        Some(true)
    );
    for _ in 0..3 {
        assert_eq!(
            caret::on_key(&mut st, &press(Key::Right, shift), &mut tx),
            Some(true)
        );
    }
    assert_eq!(st.copy_keyboard().as_deref(), Some("the"));

    assert_eq!(
        caret::on_key(&mut st, &press(Key::Left, Mods::default()), &mut tx),
        Some(true)
    );
    assert_eq!(st.copy_keyboard(), None);
    assert_eq!(
        caret::on_key(&mut st, &press(Key::Left, Mods::default()), &mut tx),
        None
    );
}

#[test]
fn gutter_drag_selects_into_line() {
    use rune::{Cx, El, Env, Runtime};
    use strata_kit::look::Look;

    use super::CodeView;

    struct Host {
        code: CodeState,
        look: Look,
    }
    fn view(s: &Host, cx: &mut Cx<Host>) -> El {
        CodeView::new(|h: &Host| &h.code, |h: &mut Host| &mut h.code).build(s, &s.look, cx)
    }

    let mut rt = Runtime::new(
        Host {
            code: CodeState::new("the quick brown fox\nsecond line\n"),
            look: Look::fallback(false),
        },
        view,
        (320.0, 200.0),
        Env::new(false, 1.0),
    );
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }

    rt.pointer_move(34.0, 14.0);
    rt.pointer_down(34.0, 14.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(140.0, 14.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(140.0, 14.0);
    rt.frame(1.0 / 60.0);
    let copied = rt
        .state
        .code
        .copy_keyboard()
        .expect("gutter drag selects whole line");
    assert_eq!(copied, "the quick brown fox\n");
}

#[test]
fn line_break_and_blank_line_shift_selection_survive_frames_and_hosted_left_leaves() {
    use std::cell::Cell;
    use std::rc::Rc;

    use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime};
    use strata_kit::look::Look;

    use super::{CodeIntent, CodeView};

    struct Host {
        code: CodeState,
        look: Look,
        left_count: Rc<Cell<usize>>,
    }
    fn view(s: &Host, cx: &mut Cx<Host>) -> El {
        let sink = s.left_count.clone();
        CodeView::new(|h: &Host| &h.code, |h: &mut Host| &mut h.code)
            .on_intent(move |_, intent, _| {
                if intent == CodeIntent::Leave {
                    sink.set(sink.get() + 1);
                }
            })
            .build(s, &s.look, cx)
    }

    let left_seen = Rc::new(Cell::new(0usize));
    let mut rt = Runtime::new(
        Host {
            code: CodeState::new("\ndef\nghi\njkl\n"),
            look: Look::fallback(false),
            left_count: left_seen.clone(),
        },
        view,
        (320.0, 200.0),
        Env::new(false, 1.0),
    );
    for _ in 0..4 {
        rt.frame(1.0 / 60.0);
    }
    rt.update(|_, tx| {
        tx.focus("code", true);
    });
    rt.frame(1.0 / 60.0);

    let send = |rt: &mut Runtime<Host>, key: Key, mods: Mods| {
        rt.key(KeyEvent { key, mods });
        rt.frame(1.0 / 60.0);
    };
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    send(&mut rt, Key::Home, ctrl);
    send(&mut rt, Key::Down, shift);
    assert_eq!(rt.state.code.copy_keyboard().as_deref(), Some("\n"));
    send(&mut rt, Key::End, shift);
    assert_eq!(rt.state.code.copy_keyboard().as_deref(), Some("\ndef"));

    send(&mut rt, Key::End, Mods::default());
    send(&mut rt, Key::Down, shift);
    assert_eq!(rt.state.code.copy_keyboard().as_deref(), Some("\nghi"));
    send(&mut rt, Key::End, Mods::default());
    send(&mut rt, Key::Right, shift);
    assert_eq!(rt.state.code.copy_keyboard().as_deref(), Some("\n"));
    send(&mut rt, Key::Down, shift);
    assert_eq!(rt.state.code.copy_keyboard().as_deref(), Some("\njkl\n"));

    send(&mut rt, Key::Left, Mods::default());
    assert_eq!(left_seen.get(), 1);
}

#[test]
fn gutter_divider_renders_only_when_line_numbers_are_shown() {
    use rune::{Env, Runtime};
    use strata_kit::look::Look;

    use super::CodeView;

    struct Host {
        code: CodeState,
        look: Look,
    }

    let host = Host {
        code: CodeState::new("alpha\nbeta\ngamma\n").key("code"),
        look: Look::fallback(true),
    };
    let mut rt = Runtime::new(
        host,
        |s: &Host, cx| {
            CodeView::new(|s: &Host| &s.code, |s: &mut Host| &mut s.code).build(s, &s.look, cx)
        },
        (480.0, 240.0),
        Env::default(),
    );
    rt.frame(0.0);
    let has_divider = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .any(|el| el.key.as_deref() == Some("code-gutter-divider") && !el.exiting)
    };
    assert!(
        has_divider(&rt),
        "gutter divider renders when line numbers are enabled"
    );

    rt.update(|s: &mut Host, _| s.code.set_line_numbers(false));
    rt.frame(1.0 / 60.0);
    assert!(
        !has_divider(&rt),
        "gutter divider is omitted when line numbers are hidden"
    );
}

#[test]
fn restore_selection_range_ignores_invalid_utf8_and_out_of_bounds_offsets() {
    let mut code = CodeState::new("héllo\nworld\n");
    let mut tx = Tx::default();
    // Byte 2 lies inside the two-byte UTF-8 character 'é' (bytes 1..3).
    code.restore_selection_range(0, 2, &mut tx);
    assert_eq!(code.copy_keyboard(), None);
    // Out-of-bounds offset past text length is ignored.
    code.restore_selection_range(0, 999, &mut tx);
    assert_eq!(code.copy_keyboard(), None);
    // Valid char-boundary range succeeds.
    code.restore_selection_range(0, "héllo".len(), &mut tx);
    assert_eq!(code.copy_keyboard().as_deref(), Some("héllo"));
}

#[test]
fn code_editor_mounts_scrollbars_and_tracks_scroll_without_breaking_editing() {
    use std::{sync::Arc, time::Duration};

    use rune::{Env, Key, KeyEvent, Mods, Runtime};
    use strata_kit::{look::Look, theme::syntax::syntect_theme};

    use super::{CodeEditor, EditorState, highlight::Highlighter};

    struct Host {
        editor: EditorState,
        look: Look,
    }

    let look = Look::fallback(true);
    let hl = Highlighter::new(Arc::new(syntect_theme(&look)));
    let long_line = format!("echo \"{}\"", "x".repeat(120));
    let mut script = String::from("#!/usr/bin/env bash\n");
    script.push_str(&long_line);
    for i in 0..40 {
        script.push_str(&format!("\necho line_{i}"));
    }
    let mut editor = EditorState::new(script, &hl, Some("run.sh"), Some("bash")).key("script");
    editor.settle(Duration::from_secs(2));
    let host = Host { editor, look };
    let mut rt = Runtime::new(
        host,
        |s: &Host, _| {
            CodeEditor::new(|s: &Host| &s.editor, |s: &mut Host| &mut s.editor)
                .rows(6)
                .build(s, &s.look)
        },
        (260.0, 140.0),
        Env::default(),
    );
    for _ in 0..3 {
        rt.frame(1.0 / 60.0);
    }
    let mounted = |rt: &Runtime<Host>, key: &str| {
        rt.elements()
            .into_iter()
            .any(|el| !el.exiting && el.key.as_deref() == Some(key))
    };
    assert!(mounted(&rt, "script-bar"), "vertical scrollbar mounts");
    assert!(
        mounted(&rt, "script-sideways"),
        "horizontal scrollbar mounts"
    );
    assert_eq!(
        rt.state.editor.bars_overflow(),
        (true, true),
        "both bars detect overflow on a long multi-line script"
    );

    let before_top = rt.state.editor.shown_lines().start;
    rt.wheel(120.0, 70.0, -240.0);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.editor.shown_lines().start > before_top,
        "wheel scrolling advances visible lines"
    );

    // Focus the field and verify Tab indent and undo keep working.
    rt.update(|_, tx| tx.focus("field", true));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.editor.edit.focused);
    let before_text = rt.state.editor.text().to_owned();
    rt.key(KeyEvent {
        key: Key::Tab,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
    assert_ne!(rt.state.editor.text(), before_text);
    rt.update(|s: &mut Host, _| {
        s.editor.edit.undo();
        s.editor.edited();
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.editor.text(), before_text);
}

#[test]
fn code_view_position_scrollbar_exposes_scrollbar_role_and_hides_when_short() {
    use rune::accesskit::{Action as AkAction, Orientation as AkOrientation, Role as AkRole};
    use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime};
    use strata_kit::look::Look;

    struct Host {
        code: CodeState,
        look: Look,
    }
    fn build(h: &Host, cx: &mut Cx<Host>) -> El {
        super::CodeView::new(|h: &Host| &h.code, |h: &mut Host| &mut h.code).build(h, &h.look, cx)
    }
    let settle = |rt: &mut Runtime<Host>| {
        for _ in 0..16 {
            if !rt.frame(1.0 / 60.0) {
                break;
            }
        }
    };

    let long_text: String = (0..200).map(|i| format!("line {i}\n")).collect();
    let mut rt = Runtime::new(
        Host {
            code: CodeState::new(long_text).key("preview-code"),
            look: Look::fallback(false),
        },
        build,
        (480.0, 240.0),
        Env::new(true, 1.0),
    );
    rt.poll = Some(|h, _, tx| h.code.poll(tx));
    rt.frame(0.0);
    settle(&mut rt);

    let tree = rt.accessibility_tree();
    let (scroll_id, _) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == AkRole::ScrollView)
        .expect("code scroll view in accessibility tree");
    let (_, bar) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == AkRole::ScrollBar && n.label() == Some("Document position"))
        .expect("code position scrollbar exposes Role::ScrollBar");
    assert_eq!(bar.orientation(), Some(AkOrientation::Vertical));
    assert_eq!(bar.controls(), &[*scroll_id]);
    assert!(bar.supports_action(AkAction::Focus));
    assert_eq!(bar.value(), Some("Line 1 of 200"));
    assert_eq!(bar.numeric_value(), Some(0.0));
    assert!(bar.max_numeric_value().is_some_and(|m| m > 100.0));

    // Focusing the scrollbar and pressing End/Home moves the viewport and updates its value.
    rt.update(|_, tx| tx.focus("preview-code-position", true));
    settle(&mut rt);
    rt.key(KeyEvent {
        key: Key::End,
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert!(rt.state.code.scroll_offset() > 0.0);
    let at_end = rt
        .accessibility_tree()
        .nodes
        .iter()
        .find_map(|(_, n)| {
            (n.role() == AkRole::ScrollBar && n.label() == Some("Document position"))
                .then(|| n.value().unwrap_or_default().to_owned())
        })
        .expect("scrollbar at end");
    assert_ne!(at_end, "Line 1 of 200");

    rt.key(KeyEvent {
        key: Key::Home,
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert_eq!(rt.state.code.scroll_offset(), 0.0);

    // Replacing with short content that fits in the viewport hides the scrollbar.
    rt.update(|h, _| h.code.set_text("short\n"));
    settle(&mut rt);
    assert!(
        !rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == AkRole::ScrollBar),
        "short code view must hide position scrollbar"
    );
}

struct CodeViewHost {
    code: CodeState,
    look: strata_kit::look::Look,
}

fn code_view_runtime(doc: String, wrap: bool, size: (f32, f32)) -> rune::Runtime<CodeViewHost> {
    use rune::{Cx, El, Env, Runtime};
    use strata_kit::look::Look;

    fn build(h: &CodeViewHost, cx: &mut Cx<CodeViewHost>) -> El {
        super::CodeView::new(
            |h: &CodeViewHost| &h.code,
            |h: &mut CodeViewHost| &mut h.code,
        )
        .build(h, &h.look, cx)
    }

    let mut code = CodeState::new(doc);
    code.set_wrap(wrap);
    let mut rt = Runtime::new(
        CodeViewHost {
            code,
            look: Look::fallback(false),
        },
        build,
        size,
        Env::new(false, 1.0),
    );
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

fn gutter_cell(rt: &rune::Runtime<CodeViewHost>, row: usize) -> rune::ElementInfo {
    let needle = format!("/code-l{row}/");
    rt.elements()
        .into_iter()
        .find(|el| el.path.contains(&needle) && el.path.ends_with("/n"))
        .unwrap_or_else(|| panic!("missing gutter cell for row {row}"))
}

#[test]
fn unwrapped_continuation_rows_render_icon_marker_without_unicode_glyph_and_keep_copy_clean() {
    use rune::{Key, KeyEvent, Mods, clipboard};

    let doc = format!("first\n{}\nlast\n", "0123456789".repeat(500));
    for wrap in [false, true] {
        let mut rt = code_view_runtime(doc.clone(), wrap, (480.0, 240.0));
        if wrap {
            rt.update(|_, tx| tx.scroll_into_view("code-l2"));
            for _ in 0..8 {
                rt.frame(1.0 / 60.0);
            }
        }

        let elements = rt.elements();
        assert!(
            !elements
                .iter()
                .any(|el| el.text.as_deref().is_some_and(|t| t.contains('\u{21b3}'))),
            "wrap={wrap}: continuation rows must not render U+21B3 text glyphs"
        );
        let r2 = gutter_cell(&rt, 2);
        assert_eq!(r2.text, None, "continuation row uses icon, not text");
        let has_icon_child = |parent_path: &str| {
            let prefix = format!("{parent_path}/");
            elements
                .iter()
                .any(|el| el.path.starts_with(&prefix) && el.rect[2] > 0.0 && el.rect[3] > 0.0)
        };
        assert!(has_icon_child(&r2.path), "row 2 paints continuation icon");
        if !wrap {
            let r1 = gutter_cell(&rt, 1);
            let r3 = gutter_cell(&rt, 3);
            assert_eq!(r1.text.as_deref(), Some("2"));
            assert_eq!(r3.text, None, "continuation row uses icon, not text");
            assert!(has_icon_child(&r3.path), "row 3 paints continuation icon");
            assert_eq!(r2.rect[0], r1.rect[0], "continuation aligns horizontally");
            assert_eq!(r2.rect[2], r1.rect[2], "continuation matches gutter width");
            assert_eq!(r2.rect[3], r1.rect[3], "continuation matches row height");
        }

        let clip = clipboard::memory();
        rt.use_clipboard(&clip);
        rt.update(|_, tx| tx.focus("code", true));
        rt.frame(1.0 / 60.0);
        let cmd = Mods {
            cmd: true,
            ..Mods::default()
        };
        for ch in ['a', 'c'] {
            rt.key(KeyEvent {
                key: Key::Command(ch),
                mods: cmd,
            });
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(
            clip.text().map(|t| t.to_string()).as_deref(),
            Some(doc.as_str()),
            "wrap={wrap}: copying must exclude continuation markers"
        );
    }
}

#[test]
fn unwrapped_sticky_gutter_masks_horizontally_scrolled_code_past_divider() {
    let doc = format!("first\n{}\nlast\n", "0123456789".repeat(500));
    let mut rt = code_view_runtime(doc, false, (360.0, 200.0));
    let pad = rt.state.look.space.md;
    let surface = rt.state.look.kit.c.bg_base;
    let divider = rt
        .elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some("code-gutter-divider"))
        .expect("gutter divider mounted");
    let divider_right = divider.rect[0] + divider.rect[2];
    let text_cell = |rt: &rune::Runtime<CodeViewHost>, row: usize| {
        let needle = format!("/code-l{row}/");
        rt.elements()
            .into_iter()
            .find(|el| el.path.contains(&needle) && el.path.ends_with("/t"))
            .unwrap_or_else(|| panic!("missing text cell for row {row}"))
    };

    // At rest (scroll_x = 0), both numbered and continuation gutters extend `pad` past the divider.
    for row in [1, 2] {
        let g = gutter_cell(&rt, row);
        let t = text_cell(&rt, row);
        let key = format!("code-l{row}/n");
        assert_eq!(g.stuck, 0.0);
        assert_eq!(g.rect[0], 0.0);
        assert_eq!(g.rect[2], divider.rect[0] + pad);
        assert_eq!(g.fill, surface);
        assert_eq!(t.rect[0], g.rect[0] + g.rect[2]);
        assert!(t.rect[0] - divider_right >= pad - 1.0);
        assert!(
            rt.presented_pose(&key)
                .expect("gutter pose")
                .shadows()
                .is_empty(),
            "row {row}: gutter relies on the single full-height divider without extra hairlines"
        );
    }

    // Horizontally scrolling keeps both gutter cells stuck with opaque clearance past the divider.
    rt.update(|_, tx| tx.scroll_to_instant("code-scroll", 120.0, 0.0));
    rt.frame(1.0 / 60.0);
    for row in [1, 2] {
        let g = gutter_cell(&rt, row);
        let t = text_cell(&rt, row);
        let key = format!("code-l{row}/n");
        assert!(g.stuck > 0.0, "row {row} must stick on horizontal scroll");
        assert_eq!(
            g.rect[0], 0.0,
            "row {row} stays pinned to left viewport edge"
        );
        assert_eq!(g.rect[2], divider.rect[0] + pad);
        assert_eq!(
            g.fill, surface,
            "row {row} masks scrolled code behind gutter"
        );
        assert!(t.rect[0] < 0.0, "row {row} code text scrolled under gutter");
        assert!(
            (g.rect[0] + g.rect[2]) - divider_right >= pad - 1.0,
            "row {row} keeps `pad - 1` clearance past the divider while scrolled"
        );
        assert!(
            rt.presented_pose(&key)
                .expect("scrolled gutter pose")
                .shadows()
                .is_empty(),
            "row {row}: scrolled gutter must not paint a duplicate vertical hairline"
        );
    }
}
