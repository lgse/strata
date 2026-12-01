// SPDX-License-Identifier: MIT

use std::sync::Arc;

use rune::{Key, Mods, Tx, clipboard};

use super::*;

fn make_rt(units: Vec<Unit>, size: (f32, f32), attach_intent: bool) -> Runtime<Host> {
    let mut rt = runtime_sized(doc(units), None, size, true);
    rt.state.attach_intent = attach_intent;
    rt.update(|_, tx| tx.focus("doc", true));
    settle(&mut rt);
    rt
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

#[test]
fn shift_arrows_graphemes_words_virtualized_home_end_and_leave() {
    let mut rt = make_rt(
        vec![
            Unit::new(UnitKind::Paragraph, "Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!"),
            Unit::new(UnitKind::Gap, "").copy_text(""),
            Unit::new(UnitKind::Paragraph, "second line\nthird line"),
        ],
        (600.0, 320.0),
        false,
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let copied = || clip.text().map(|t| t.to_string());

    send_key(&mut rt, Key::Home, ctrl());
    for _ in 0..13 {
        send_key(&mut rt, Key::Right, shift());
    }
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}"));
    send_key(&mut rt, Key::Left, shift());
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mat"));
    send_key(&mut rt, Key::End, shift());
    send_key(&mut rt, Key::Right, shift());
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!\ns"));

    send_key(&mut rt, Key::Home, ctrl());
    for want in [
        "Hi",
        "Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}",
        "Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!\n",
        "Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!\nsecond",
    ] {
        send_key(&mut rt, Key::Right, ctrl_shift());
        command(&mut rt, 'c');
        assert_eq!(copied().as_deref(), Some(want));
    }
    send_key(&mut rt, Key::Left, ctrl_shift());
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("Hi 👨‍👩‍👧‍👦 👍🏽 🇨🇭 mate\u{0301}!\n"));

    // Virtualized Shift+Down across scrolled-out rows + Home/End modes (default vs document_home_end).
    let units: Vec<Unit> = (0..80)
        .map(|i| Unit::new(UnitKind::Paragraph, format!("row {i} alpha beta")))
        .collect();
    let mut rt = make_rt(units, (480.0, 180.0), false);
    rt.use_clipboard(&clip);
    send_key(&mut rt, Key::Home, ctrl());
    for _ in 0..25 {
        send_key(&mut rt, Key::Down, shift());
    }
    send_key(&mut rt, Key::End, shift());
    assert!(
        rt.state.doc.scroll_offset() > 0.0
            && !rt.state.doc.visible.contains(&0)
            && rt.state.doc.visible.contains(&25)
    );
    assert_eq!(
        (
            rt.state.doc.unit_highlight(0),
            rt.state.doc.unit_highlight(25)
        ),
        (None, Some(0.."row 25 alpha beta".len()))
    );
    command(&mut rt, 'c');
    let want26: String = (0..=25).map(|i| format!("row {i} alpha beta\n")).collect();
    assert_eq!(copied().as_deref(), Some(want26.as_str()));

    send_key(&mut rt, Key::End, ctrl());
    send_key(&mut rt, Key::Home, ctrl_shift());
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some(rt.state.doc.copy_all().as_str()));
    rt.update(|h, _| h.document_home_end = true);
    settle(&mut rt);
    send_key(&mut rt, Key::End, Mods::default());
    assert!(rt.state.doc.scroll_offset() > 0.0);
    send_key(&mut rt, Key::Home, Mods::default());
    assert_eq!(rt.state.doc.scroll_offset(), 0.0);

    // Right collapses pointer & keyboard selection; external clear resets Ctrl+A; hosted Left emits Leave.
    let mut rt = make_rt(
        vec![
            Unit::new(UnitKind::Paragraph, "Alpha beta"),
            Unit::new(UnitKind::Paragraph, "Gamma delta"),
        ],
        (480.0, 240.0),
        false,
    );
    rt.use_clipboard(&clip);
    let u0 = rect(&rt, "doc-u0/t");
    drag(
        &mut rt,
        (u0[0] + 1.0, u0[1] + 6.0),
        (u0[0] + u0[2] - 1.0, u0[1] + 6.0),
    );
    send_key(&mut rt, Key::Right, Mods::default());
    assert_eq!(rt.selected_text(), None);
    command(&mut rt, 'a');
    rt.update(|_, tx: &mut Tx| tx.clear_text_selection());
    settle(&mut rt);
    assert!(!rt.state.doc.all_selected());
    send_key(&mut rt, Key::Left, shift());
    assert_eq!(rt.state.doc.keyboard_selection(), None);
    rt.update(|h, _| h.attach_intent = true);
    settle(&mut rt);
    send_key(&mut rt, Key::Down, shift());
    send_key(&mut rt, Key::Left, Mods::default());
    assert_eq!(rt.state.intents, [DocumentIntent::Leave]);
}

#[test]
fn keyboard_selection_math_tables_unwrapped_button_room_and_mid_utf8_safety() {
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
            code_unit(Some("rust"), "let x = 1;"),
            math_unit,
            table(&[&["Name", "Val"], &["B", "2"], &["A", "1"]]),
            Unit::new(UnitKind::Paragraph, "After table"),
        ],
        (600.0, 360.0),
        false,
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let copied = || clip.text().map(|t| t.to_string());

    send_key(&mut rt, Key::Home, ctrl());
    send_key(&mut rt, Key::End, shift());
    for _ in 0..6 {
        send_key(&mut rt, Key::Right, shift());
    }
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("let x = 1;\nArea $r^2$"));
    send_key(&mut rt, Key::Down, shift());
    send_key(&mut rt, Key::Down, shift());
    send_key(&mut rt, Key::End, shift());
    assert!(rt.state.doc.cell_highlight(2, (0, 0), 1).is_some());
    command(&mut rt, 'c');
    assert_eq!(
        copied().as_deref(),
        Some("let x = 1;\nArea $r^2$ m.\nName\tVal\nA\t1\nB\t2\nAfter table\n")
    );
    rt.update(|_, tx: &mut Tx| tx.clear_text_selection());
    settle(&mut rt);
    assert_eq!(
        (
            rt.state.doc.keyboard_selection(),
            rt.state.doc.cell_highlight(2, (0, 0), 1)
        ),
        (None, None)
    );

    // Table-anchored and unwrapped keyboard selections extend cleanly.
    let mut rt = make_rt(
        vec![
            table(&[&["Name", "Val"], &["B", "2"], &["A", "1"]]),
            Unit::new(UnitKind::Paragraph, "Trailing"),
        ],
        (600.0, 320.0),
        false,
    );
    rt.use_clipboard(&clip);
    send_key(&mut rt, Key::Home, ctrl());
    send_key(&mut rt, Key::Right, shift());
    send_key(&mut rt, Key::Down, shift());
    send_key(&mut rt, Key::End, shift());
    command(&mut rt, 'c');
    assert_eq!(
        copied().as_deref(),
        Some("Name\tVal\nA\t1\nB\t2\nTrailing\n")
    );

    let mut rt = make_rt(
        vec![
            Unit::new(UnitKind::Paragraph, "Unwrapped line"),
            code_unit(Some("rust"), "let unwrapped = true;"),
        ],
        (480.0, 260.0),
        false,
    );
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);
    rt.use_clipboard(&clip);
    send_key(&mut rt, Key::Home, ctrl());
    send_key(&mut rt, Key::Down, shift());
    send_key(&mut rt, Key::End, shift());
    command(&mut rt, 'c');
    assert_eq!(
        copied().as_deref(),
        Some("Unwrapped line\nlet unwrapped = true;")
    );

    // Vertical clamping before code BUTTON_ROOM and trailing single-line code safety.
    let mut rt = make_rt(
        vec![
            Unit::new(
                UnitKind::Paragraph,
                "A very long heading line above the code",
            ),
            code_unit(Some("rust"), "let x = 1;\nlet longer_second_line = 42;"),
            code_unit(Some("rust"), "fn end() {}"),
        ],
        (600.0, 320.0),
        false,
    );
    rt.use_clipboard(&clip);
    send_key(&mut rt, Key::Home, ctrl());
    send_key(&mut rt, Key::End, Mods::default());
    send_key(&mut rt, Key::Down, shift());
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((DocPos::new(0, 39), DocPos::new(1, 10)))
    );
    send_key(&mut rt, Key::End, ctrl());
    send_key(&mut rt, Key::Down, shift());
    send_key(&mut rt, Key::End, shift());
    assert_eq!(rt.state.doc.keyboard_selection(), None);

    // Mid-UTF-8 byte offset clamps safely without panicking.
    let mut utf8_doc = DocumentState::new(Arc::new(Document::new(vec![Unit::new(
        UnitKind::Paragraph,
        "héllo",
    )])));
    let content = utf8_doc.content();
    assert_eq!(
        (
            copy::copy_range(&content, DocPos::new(0, 0), DocPos::new(0, 2)),
            caret::unit_local_range(&content, DocPos::new(0, 0), DocPos::new(0, 2), 0)
        ),
        ("h".into(), Some(0..1))
    );
    utf8_doc.restore_selection_range(DocPos::new(0, 0), DocPos::new(0, 2), &mut Tx::default());
    assert_eq!(utf8_doc.copy_keyboard().as_deref(), Some("h"));
}
