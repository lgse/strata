// SPDX-License-Identifier: MIT

use rune::{Key, Mods, clipboard};

use super::*;

fn split_chunk(text: String, first: bool, last: bool) -> Unit {
    let copy_text = if last {
        format!("{text}\n")
    } else {
        text.clone()
    };
    Unit::new(UnitKind::Paragraph, text)
        .copy_text(copy_text)
        .part(first, last, false)
}

fn focused_rt(units: Vec<Unit>, size: (f32, f32)) -> Runtime<Host> {
    let mut rt = runtime_sized(doc(units), None, size, true);
    rt.update(|_, tx| tx.focus("doc", true));
    settle(&mut rt);
    rt
}

#[test]
fn find_selects_steps_extends_and_copies_matches_spanning_split_virtualized_and_unwrapped_units() {
    let prefix = "alpha ".repeat(340);
    let phrase = "CROSS_CHUNK_TARGET_PHRASE";
    let start_off = prefix.len();
    let end_off = "TARGET_PHRASE".len();
    let mut rt = focused_rt(
        vec![
            split_chunk(format!("{prefix}CROSS_CHUNK_"), true, false),
            split_chunk("TARGET_PHRASE! trailing.".into(), false, true),
            Unit::new(
                UnitKind::Paragraph,
                format!("Single-unit {phrase} occurrence."),
            ),
        ],
        (600.0, 320.0),
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let copied = || clip.text().map(|t| t.to_string());

    // 1. Multi-unit match sets keyboard_selection, native selection on start unit, highlight on tail.
    rt.update(|h, _| h.doc.find(phrase));
    settle(&mut rt);
    assert_eq!(rt.state.doc.matches().len(), 2);
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((DocPos::new(0, start_off), DocPos::new(1, end_off)))
    );
    assert_eq!(
        (
            rt.state.doc.unit_highlight(0),
            rt.state.doc.unit_highlight(1),
            rt.state.doc.unit_highlight(2)
        ),
        (None, Some(0..end_off), None)
    );
    let mut sel_text = None;
    rt.update(|h, tx| sel_text = h.doc.selected_text(tx.text_selection()));
    assert_eq!(sel_text.as_deref(), Some(phrase));

    // Step forward to single-unit match (clears highlight) and back to multi-unit match.
    rt.update(|h, _| h.doc.find_step(true));
    settle(&mut rt);
    assert_eq!(
        (
            rt.state.doc.unit_highlight(1),
            rt.selected_text().as_deref()
        ),
        (None, Some(phrase))
    );
    rt.update(|h, _| h.doc.find_step(false));
    settle(&mut rt);
    assert_eq!(rt.state.doc.unit_highlight(1), Some(0..end_off));

    // Closing Find keeps full match selected for Ctrl+C and Shift+Right/Left extension.
    rt.update(|h, _| h.doc.find_end());
    settle(&mut rt);
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some(phrase));
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    send_key(&mut rt, Key::Right, shift);
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("CROSS_CHUNK_TARGET_PHRASE!"));
    send_key(&mut rt, Key::Left, shift);
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some(phrase));

    // 2. Match spanning 30 virtualized units scrolls start into view and copies all chunks.
    let mut units: Vec<Unit> = (0..40)
        .map(|i| Unit::new(UnitKind::Paragraph, format!("filler {i}")))
        .collect();
    let mut full = String::from("START_");
    units.push(split_chunk("lead START_".into(), true, false));
    for i in 0..28 {
        let piece = format!("SEG{i:02}_");
        full.push_str(&piece);
        units.push(split_chunk(piece, false, false));
    }
    full.push_str("FINISH");
    units.push(split_chunk("FINISH tail.".into(), false, true));
    let mut rt = focused_rt(units, (480.0, 140.0));
    rt.use_clipboard(&clip);
    rt.update(|h, _| h.doc.find(&full));
    settle(&mut rt);
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((
            DocPos::new(40, "lead ".len()),
            DocPos::new(69, "FINISH".len())
        ))
    );
    assert!(rt.state.doc.visible.contains(&40) && !rt.state.doc.visible.contains(&69));
    assert_eq!(
        (
            rt.state.doc.unit_highlight(40),
            rt.state.doc.unit_highlight(41),
            rt.state.doc.unit_highlight(69)
        ),
        (None, Some(0..6), Some(0..6))
    );
    rt.update(|h, _| h.doc.find_end());
    settle(&mut rt);
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some(full.as_str()));

    // 3. Unwrapped multi-unit match selects and copies cleanly.
    let mut rt = focused_rt(
        vec![
            split_chunk("before UNWRAPPED_".into(), true, false),
            split_chunk("SPLIT_MATCH after".into(), false, true),
        ],
        (480.0, 220.0),
    );
    rt.use_clipboard(&clip);
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);
    rt.update(|h, _| h.doc.find("UNWRAPPED_SPLIT_MATCH"));
    settle(&mut rt);
    assert_eq!(
        (
            rt.selected_text().as_deref(),
            rt.state.doc.unit_highlight(1)
        ),
        (Some("UNWRAPPED_"), Some(0..11))
    );
    rt.update(|h, _| h.doc.find_end());
    settle(&mut rt);
    command(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("UNWRAPPED_SPLIT_MATCH"));
}
