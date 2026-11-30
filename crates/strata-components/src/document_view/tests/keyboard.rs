// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, Tx, clipboard};
use strata_kit::look::Look;

use super::super::*;
use super::table as make_table;

struct Host {
    doc: DocumentState,
    look: Look,
    document_home_end: bool,
    leaves: Option<Rc<Cell<usize>>>,
}

fn view(h: &Host, cx: &mut Cx<Host>) -> El {
    let mut v = DocumentView::new(|h: &Host| &h.doc, |h: &mut Host| &mut h.doc)
        .document_home_end(h.document_home_end);
    if let Some(leaves) = h.leaves.clone() {
        v = v.on_intent(move |_, intent, _| {
            if intent == DocumentIntent::Leave {
                leaves.set(leaves.get() + 1);
            }
        });
    }
    v.build(h, &h.look, cx)
}

fn settle(rt: &mut Runtime<Host>) {
    let mut idle = 0;
    for _ in 0..32 {
        if rt.frame(1.0 / 60.0) {
            idle = 0;
        } else {
            idle += 1;
            if idle >= 2 {
                break;
            }
        }
    }
}

fn make_rt(units: Vec<Unit>, size: (f32, f32)) -> Runtime<Host> {
    let mut rt = Runtime::new(
        Host {
            doc: DocumentState::new(Arc::new(Document::new(units))),
            look: Look::fallback(false),
            document_home_end: false,
            leaves: None,
        },
        view,
        size,
        Env::new(true, 1.0),
    );
    rt.poll = Some(|h, t, tx| h.doc.tick(t) | h.doc.flush(tx));
    rt.frame(0.0);
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("doc", true));
    settle(&mut rt);
    rt
}

fn send(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

fn send_cmd(rt: &mut Runtime<Host>, ch: char) {
    rt.key(KeyEvent {
        key: Key::Command(ch),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    settle(rt);
}

fn mods_shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn mods_ctrl() -> Mods {
    Mods {
        ctrl: true,
        ..Mods::default()
    }
}

fn mods_ctrl_shift() -> Mods {
    Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    }
}

fn unit_rect(rt: &Runtime<Host>, unit: usize) -> [f32; 4] {
    let needle = format!("/doc-u{unit}/");
    rt.elements()
        .into_iter()
        .find(|e| e.path.contains(&needle) && e.path.ends_with("/t"))
        .unwrap_or_else(|| panic!("unit {unit} text not mounted"))
        .rect
}

#[test]
fn shift_arrows_and_word_steps_respect_grapheme_clusters_and_unit_boundaries() {
    let mut rt = make_rt(
        vec![
            Unit::new(UnitKind::Paragraph, "Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!"),
            Unit::new(UnitKind::Gap, "").copy_text(""),
            Unit::new(UnitKind::Paragraph, "second line\nthird line"),
        ],
        (600.0, 320.0),
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let copied = || clip.text().map(|t| t.to_string());

    send(&mut rt, Key::Home, mods_ctrl());
    for _ in 0..4 {
        send(&mut rt, Key::Right, mods_shift());
    }
    send_cmd(&mut rt, 'c');
    assert_eq!(
        copied().as_deref(),
        Some("Hi 👨‍👩‍👧‍👦"),
        "a single Shift+Right must cross the entire ZWJ family emoji"
    );

    // Cross space + skin-tone emoji + space + flag emoji in 4 presses.
    for _ in 0..4 {
        send(&mut rt, Key::Right, mods_shift());
    }
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭"));

    // Cross " mate\u{0301}" in 5 presses: space, m, a, t, e+combining acute.
    for _ in 0..5 {
        send(&mut rt, Key::Right, mods_shift());
    }
    send_cmd(&mut rt, 'c');
    assert_eq!(
        copied().as_deref(),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}"),
        "a single Shift+Right must cross base + combining mark atomically"
    );

    // Shift+Left steps back over the entire e\u{0301} cluster in one press.
    send(&mut rt, Key::Left, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mat"));

    // Shift+End reaches the end of unit 0, and one more Shift+Right skips Gap into unit 2.
    send(&mut rt, Key::End, mods_shift());
    send(&mut rt, Key::Right, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!\ns"));

    // Ctrl+Shift+Right / Ctrl+Shift+Left step by word cleanly across combining marks and units.
    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::Right, mods_ctrl_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi"));

    send(&mut rt, Key::Right, mods_ctrl_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}"));

    send(&mut rt, Key::Right, mods_ctrl_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!\n"));

    // Next Ctrl+Shift+Right crosses Gap into "second".
    send(&mut rt, Key::Right, mods_ctrl_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(
        copied().as_deref(),
        Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!\nsecond")
    );

    // Ctrl+Shift+Left shrinks back past "second" across the unit boundary.
    send(&mut rt, Key::Left, mods_ctrl_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!\n"));
}

#[test]
fn shift_selection_extends_across_virtualized_scrolled_out_rows_and_copies() {
    let units: Vec<Unit> = (0..80)
        .map(|i| Unit::new(UnitKind::Paragraph, format!("row {i} alpha beta")))
        .collect();
    let mut rt = make_rt(units, (480.0, 180.0));
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    send(&mut rt, Key::Home, mods_ctrl());
    for _ in 0..25 {
        send(&mut rt, Key::Down, mods_shift());
    }
    send(&mut rt, Key::End, mods_shift());

    assert!(
        rt.state.doc.scroll_offset() > 0.0,
        "extending selection downward must scroll the head into view"
    );
    assert!(
        !rt.state.doc.visible.contains(&0),
        "unit 0 should have scrolled out of the virtual viewport"
    );
    assert!(
        rt.state.doc.visible.contains(&25),
        "the moving head unit 25 must be visible in the viewport"
    );

    // Anchor unit 0 uses Rune's native selection (no duplicate TextHighlight);
    // visible non-anchor units in the range carry paint highlights; unselected units do not.
    assert_eq!(rt.state.doc.unit_highlight(0), None);
    assert_eq!(
        rt.state.doc.unit_highlight(25),
        Some(0.."row 25 alpha beta".len())
    );
    assert_eq!(rt.state.doc.unit_highlight(26), None);

    send_cmd(&mut rt, 'c');
    let expected: String = (0..=25).map(|i| format!("row {i} alpha beta\n")).collect();
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some(expected.as_str()),
        "Ctrl+C must copy all 26 units including scrolled-out rows"
    );

    // Shift+Up shrinks back to row 24.
    send(&mut rt, Key::Up, mods_shift());
    send_cmd(&mut rt, 'c');
    let expected_up: String = (0..=24).map(|i| format!("row {i} alpha beta\n")).collect();
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some(expected_up.as_str())
    );
}

#[test]
fn home_end_line_edge_vs_ctrl_home_end_and_document_home_end_mode() {
    let mut units = vec![Unit::new(UnitKind::Paragraph, "first line\nsecond line")];
    for i in 1..50 {
        units.push(Unit::new(UnitKind::Paragraph, format!("paragraph {i}")));
    }
    let mut rt = make_rt(units, (480.0, 180.0));
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    // Default mode (document_home_end == false): Home/End move to line edges, not document edges.
    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::Down, mods_shift());
    send(&mut rt, Key::End, Mods::default());
    assert_eq!(
        rt.state.doc.scroll_offset(),
        0.0,
        "plain End in default mode must move to line end, not scroll to document bottom"
    );
    assert_eq!(rt.state.doc.keyboard_selection(), None);

    send(&mut rt, Key::Home, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some("second line")
    );

    // Ctrl+End jumps to document end and scrolls viewport down.
    send(&mut rt, Key::End, mods_ctrl());
    assert!(
        rt.state.doc.scroll_offset() > 0.0,
        "Ctrl+End must scroll to document bottom"
    );
    assert_eq!(rt.state.doc.keyboard_selection(), None);

    // Ctrl+Shift+Home extends from document end back to document start.
    send(&mut rt, Key::Home, mods_ctrl_shift());
    assert_eq!(rt.state.doc.scroll_offset(), 0.0);
    send_cmd(&mut rt, 'c');
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some(rt.state.doc.copy_all().as_str())
    );

    // 10xer mode (document_home_end == true): plain End/Home scroll document edges,
    // while Shift+End still selects to line edge.
    rt.update(|h, _| h.document_home_end = true);
    settle(&mut rt);

    send(&mut rt, Key::End, Mods::default());
    assert!(
        rt.state.doc.scroll_offset() > 0.0,
        "plain End in document_home_end mode must scroll to document bottom"
    );
    send(&mut rt, Key::Home, Mods::default());
    assert_eq!(
        rt.state.doc.scroll_offset(),
        0.0,
        "plain Home in document_home_end mode must scroll to document top"
    );

    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::End, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some("first line")
    );
}

#[test]
fn right_collapses_keyboard_pointer_and_select_all_selections_and_left_behaviour() {
    let mut rt = make_rt(
        vec![
            Unit::new(UnitKind::Paragraph, "Alpha beta"),
            Unit::new(UnitKind::Paragraph, "Gamma delta"),
            Unit::new(UnitKind::Paragraph, "Epsilon zeta"),
        ],
        (480.0, 240.0),
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    // 1. Keyboard selection -> Right collapses to end; another Right advances caret into next unit.
    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::End, mods_shift());
    assert!(rt.state.doc.keyboard_selection().is_some());
    send(&mut rt, Key::Right, Mods::default());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    assert_eq!(rt.selected_text(), None);

    send(&mut rt, Key::Right, Mods::default());
    send(&mut rt, Key::End, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some("amma delta")
    );

    // 2. Pointer drag selection -> Right collapses it, and Shift+Left extends back from its end.
    let u0 = unit_rect(&rt, 0);
    rt.pointer_move(u0[0] + 1.0, u0[1] + 6.0);
    rt.pointer_down(u0[0] + 1.0, u0[1] + 6.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(u0[0] + u0[2] - 1.0, u0[1] + 6.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(u0[0] + u0[2] - 1.0, u0[1] + 6.0);
    settle(&mut rt);
    assert!(
        rt.selected_text()
            .as_deref()
            .is_some_and(|s| s.contains("Alpha")),
        "drag selection should be active before pressing Right"
    );
    send(&mut rt, Key::Right, Mods::default());
    assert_eq!(
        rt.selected_text(),
        None,
        "Right must collapse an active pointer drag selection"
    );
    send(&mut rt, Key::Left, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(clip.text().map(|t| t.to_string()).as_deref(), Some("a"));

    // 3. Ctrl+A -> Right collapses whole-document selection.
    send_cmd(&mut rt, 'a');
    assert!(rt.state.doc.all_selected());
    send(&mut rt, Key::Right, Mods::default());
    assert!(!rt.state.doc.all_selected());
    assert_eq!(rt.selected_text(), None);

    // 4. Standalone Left (no on_intent): collapses selection, then does nothing once collapsed.
    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::Right, mods_shift());
    assert!(rt.state.doc.keyboard_selection().is_some());
    send(&mut rt, Key::Left, Mods::default());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    assert_eq!(rt.selected_text(), None);

    // 5. Hosted Left (on_intent attached): emits DocumentIntent::Leave.
    let leaves = Rc::new(Cell::new(0usize));
    rt.update(|h, _| h.leaves = Some(leaves.clone()));
    settle(&mut rt);
    send(&mut rt, Key::Down, mods_shift());
    assert!(rt.state.doc.keyboard_selection().is_some());
    send(&mut rt, Key::Left, Mods::default());
    assert_eq!(leaves.get(), 1);
}

#[test]
fn keyboard_selection_handles_code_button_room_inline_math_tables_and_external_clear() {
    let math_text = "Area \u{fffc} m.";
    let math_at = math_text.find('\u{fffc}').unwrap();
    let math_unit = Unit::new(UnitKind::Paragraph, math_text)
        .copy_text("Area $r^2$ m.\n")
        .spans([Span::new(
            math_at..math_at + 3,
            SpanStyle::Math("r^2".into()),
        )]);
    let mut rt = make_rt(
        vec![
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                "let x = 1;",
            ),
            math_unit,
            make_table(&[&["Name", "Val"], &["B", "2"], &["A", "1"]]),
            Unit::new(UnitKind::Paragraph, "After table"),
        ],
        (600.0, 360.0),
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    // Shift+End on code block skips hidden BUTTON_ROOM; one Shift+Right crosses straight to unit 1.
    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::End, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some("let x = 1;")
    );

    send(&mut rt, Key::Right, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some("let x = 1;\nA")
    );

    // Partial keyboard selection ending inside the inline math copies its `$...$` delimiters.
    for _ in 0..5 {
        send(&mut rt, Key::Right, mods_shift());
    }
    send_cmd(&mut rt, 'c');
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some("let x = 1;\nArea $r^2$")
    );

    // Extend across inline math unit + table unit + into "After table".
    send(&mut rt, Key::Down, mods_shift());
    send(&mut rt, Key::Down, mods_shift());
    send(&mut rt, Key::End, mods_shift());
    assert!(
        rt.state.doc.cell_highlight(2, (0, 0), 1).is_some(),
        "selected table cells must carry highlight ranges"
    );
    send_cmd(&mut rt, 'c');
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some("let x = 1;\nArea $r^2$ m.\nName\tVal\nB\t2\nA\t1\nAfter table\n")
    );

    // External selection clear invalidates keyboard selection and clears unit/cell highlights.
    rt.update(|_, tx: &mut Tx| tx.clear_text_selection());
    settle(&mut rt);
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    assert_eq!(rt.state.doc.unit_highlight(1), None);
    assert_eq!(rt.state.doc.cell_highlight(2, (0, 0), 1), None);
}

#[test]
fn table_anchored_keyboard_selection_survives_extension_and_copies() {
    let mut rt = make_rt(
        vec![
            make_table(&[&["Name", "Val"], &["B", "2"], &["A", "1"]]),
            Unit::new(UnitKind::Paragraph, "Trailing paragraph"),
        ],
        (600.0, 320.0),
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let copied = || clip.text().map(|t| t.to_string());

    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::Right, mods_shift());
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((DocPos::new(0, 0), DocPos::new(0, 1)))
    );
    assert!(
        rt.selected_text().is_some(),
        "table-anchored keyboard selection must select the first table cell in Rune"
    );

    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Name\tVal\nB\t2\nA\t1\n"));

    // Extending from the table into the following paragraph must stay anchored and copy both.
    send(&mut rt, Key::Down, mods_shift());
    send(&mut rt, Key::End, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(
        copied().as_deref(),
        Some("Name\tVal\nB\t2\nA\t1\nTrailing paragraph\n")
    );

    send(&mut rt, Key::Right, Mods::default());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    assert_eq!(rt.selected_text(), None);
}

#[test]
fn unwrapped_document_keyboard_selection_selects_extends_and_copies() {
    let mut rt = make_rt(
        vec![
            Unit::new(UnitKind::Paragraph, "Unwrapped paragraph line"),
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                "let unwrapped = true;",
            ),
            Unit::new(UnitKind::Paragraph, "Closing line"),
        ],
        (480.0, 260.0),
    );
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);

    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let copied = || clip.text().map(|t| t.to_string());

    send(&mut rt, Key::Home, mods_ctrl());
    for _ in 0..9 {
        send(&mut rt, Key::Right, mods_shift());
    }
    assert!(
        rt.selected_text().is_some(),
        "unwrapped text selection must resolve through the `wide` wrapper in Rune"
    );
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Unwrapped"));

    send(&mut rt, Key::Down, mods_shift());
    send(&mut rt, Key::End, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(
        copied().as_deref(),
        Some("Unwrapped paragraph line\nlet unwrapped = true;")
    );
}

#[test]
fn external_clear_after_ctrl_a_resets_caret_so_shift_left_and_right_do_not_reselect_all() {
    let mut rt = make_rt(
        vec![
            Unit::new(UnitKind::Paragraph, "Alpha"),
            Unit::new(UnitKind::Paragraph, "Beta"),
            Unit::new(UnitKind::Paragraph, "Gamma"),
        ],
        (480.0, 240.0),
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    // 1. Ctrl+A -> external clear -> plain Right must not jump to document end.
    send_cmd(&mut rt, 'a');
    assert!(rt.state.doc.all_selected());
    rt.update(|_, tx: &mut Tx| tx.clear_text_selection());
    settle(&mut rt);
    assert!(!rt.state.doc.all_selected());
    assert_eq!(rt.selected_text(), None);

    send(&mut rt, Key::Right, Mods::default());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    send(&mut rt, Key::Right, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(clip.text().map(|t| t.to_string()).as_deref(), Some("A"));

    // 2. Ctrl+A -> external clear -> Shift+Left must not re-select the document from stale end caret.
    send_cmd(&mut rt, 'a');
    assert!(rt.state.doc.all_selected());
    rt.update(|_, tx: &mut Tx| tx.clear_text_selection());
    settle(&mut rt);
    assert!(!rt.state.doc.all_selected());

    send(&mut rt, Key::Left, mods_shift());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    assert_eq!(rt.selected_text(), None);
}

#[test]
fn vertical_navigation_skips_code_button_room_and_stale_utf8_offsets_never_panic() {
    let mut rt = make_rt(
        vec![
            Unit::new(
                UnitKind::Paragraph,
                "A very long heading line above the code",
            ),
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                "let x = 1;\nlet longer_second_line = 42;",
            ),
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                "fn end() {}",
            ),
        ],
        (600.0, 320.0),
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let copied = || clip.text().map(|t| t.to_string());

    // Shift+Down from a long preceding line onto a code block's first line must clamp before
    // BUTTON_ROOM (byte 10), so one Shift+Left immediately removes `;`.
    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::End, Mods::default());
    send(&mut rt, Key::Down, mods_shift());
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((
            DocPos::new(0, "A very long heading line above the code".len()),
            DocPos::new(1, "let x = 1;".len()),
        ))
    );
    send(&mut rt, Key::Left, mods_shift());
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("let x = 1"));

    // Shift+Up from a longer second code line onto the first line must also clamp before BUTTON_ROOM.
    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::Down, mods_shift());
    send(&mut rt, Key::Down, mods_shift());
    send(&mut rt, Key::End, Mods::default());
    send(&mut rt, Key::Up, mods_shift());
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((
            DocPos::new(1, "let x = 1;".len()),
            DocPos::new(
                1,
                "let x = 1;".len()
                    + state::BUTTON_ROOM.len()
                    + "\nlet longer_second_line = 42;".len(),
            ),
        ))
    );

    // Shift+Down at the bottom edge of a trailing single-line code block clamps before BUTTON_ROOM.
    send(&mut rt, Key::End, mods_ctrl());
    send(&mut rt, Key::Home, Mods::default());
    send(&mut rt, Key::Down, mods_shift());
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((DocPos::new(2, 0), DocPos::new(2, "fn end() {}".len())))
    );
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("fn end() {}"));

    // Ctrl+End followed by Shift+Down or Shift+End on a trailing single-line code block must not
    // create a phantom BUTTON_ROOM-only selection.
    send(&mut rt, Key::End, mods_ctrl());
    send(&mut rt, Key::Down, mods_shift());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    send(&mut rt, Key::End, mods_shift());
    assert_eq!(rt.state.doc.keyboard_selection(), None);

    // Ctrl+Shift+Right to the end of a single-line code block lands before BUTTON_ROOM.
    send(&mut rt, Key::Home, Mods::default());
    for _ in 0..3 {
        send(&mut rt, Key::Right, mods_ctrl_shift());
    }
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((DocPos::new(2, 0), DocPos::new(2, "fn end() {}".len())))
    );

    // On a multi-line code block, End on line 1 -> Shift+Right -> Shift+Left collapses back cleanly.
    send(&mut rt, Key::Home, mods_ctrl());
    send(&mut rt, Key::Down, mods_shift());
    send(&mut rt, Key::End, Mods::default());
    send(&mut rt, Key::Right, mods_shift());
    assert!(rt.state.doc.keyboard_selection().is_some());
    send(&mut rt, Key::Left, mods_shift());
    assert_eq!(rt.state.doc.keyboard_selection(), None);

    // Collapsing a pointer selection ending past BUTTON_ROOM on a trailing single-line code block
    // via Right must normalize the caret before BUTTON_ROOM.
    let full_len = rt.state.doc.content().shown(2).0.len();
    let sel_key = format!("{}/t", rt.state.doc.row_key(2));
    rt.update(|_, tx| tx.select_text(sel_key, 0..full_len));
    settle(&mut rt);
    send(&mut rt, Key::Right, Mods::default());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    send(&mut rt, Key::End, mods_shift());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    send(&mut rt, Key::Down, mods_shift());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    send(&mut rt, Key::Left, mods_shift());
    assert!(rt.state.doc.keyboard_selection().is_some());
    send(&mut rt, Key::Right, mods_shift());
    assert_eq!(rt.state.doc.keyboard_selection(), None);

    // End on a single-line code block followed by a paragraph -> Shift+Right must anchor selection
    // on the following paragraph (not on invisible BUTTON_ROOM) and still copy the inter-unit newline.
    let mut rt2 = make_rt(
        vec![
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                "fn mid() {}",
            ),
            Unit::new(UnitKind::Paragraph, "After"),
        ],
        (600.0, 240.0),
    );
    let clip2 = clipboard::memory();
    rt2.use_clipboard(&clip2);
    let copied2 = || clip2.text().map(|t| t.to_string());

    send(&mut rt2, Key::Home, mods_ctrl());
    send(&mut rt2, Key::End, Mods::default());
    send(&mut rt2, Key::Right, mods_shift());
    let lo = DocPos::new(0, "fn mid() {}".len());
    let hi = DocPos::new(1, 1);
    assert_eq!(rt2.state.doc.keyboard_selection(), Some((lo, hi)));
    assert_eq!(
        caret::unit_local_range(&rt2.state.doc.content(), lo, hi, 0),
        None
    );
    assert_eq!(rt2.selected_text().as_deref(), Some("A"));
    send_cmd(&mut rt2, 'c');
    assert_eq!(copied2().as_deref(), Some("\nA"));

    // Mid-character UTF-8 offsets (byte 2 inside 'é' bytes 1..3) must clamp without panicking.
    let mut utf8_doc = DocumentState::new(Arc::new(Document::new(vec![Unit::new(
        UnitKind::Paragraph,
        "héllo",
    )])));
    let content = utf8_doc.content();
    assert_eq!(
        copy::copy_range(&content, DocPos::new(0, 0), DocPos::new(0, 2)),
        "h"
    );
    assert_eq!(
        caret::unit_local_range(&content, DocPos::new(0, 0), DocPos::new(0, 2), 0),
        Some(0..1)
    );
    let mut tx = Tx::default();
    utf8_doc.restore_selection_range(DocPos::new(0, 0), DocPos::new(0, 2), &mut tx);
    assert_eq!(utf8_doc.copy_keyboard().as_deref(), Some("h"));
}
