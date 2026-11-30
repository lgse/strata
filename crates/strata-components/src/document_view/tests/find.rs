// SPDX-License-Identifier: MIT

use std::sync::Arc;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, clipboard};
use strata_kit::look::Look;

use super::super::*;
use crate::preview_drawer::HostedPreview;

struct Host {
    doc: DocumentState,
    look: Look,
}

fn view(h: &Host, cx: &mut Cx<Host>) -> El {
    DocumentView::new(|h: &Host| &h.doc, |h: &mut Host| &mut h.doc).build(h, &h.look, cx)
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

#[test]
fn find_selects_and_copies_match_spanning_split_units_steps_and_extends() {
    let prefix = "alpha ".repeat(340); // > 2 KiB
    let chunk0 = format!("{prefix}CROSS_CHUNK_");
    let chunk1 = "TARGET_PHRASE! trailing words.".to_owned();
    let phrase = "CROSS_CHUNK_TARGET_PHRASE";
    let start_offset = prefix.len();
    let end_offset = "TARGET_PHRASE".len();

    let mut rt = make_rt(
        vec![
            split_chunk(chunk0, true, false),
            split_chunk(chunk1, false, true),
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

    // 1. Find matches both the cross-chunk phrase (match 1) and the single-unit phrase (match 2).
    rt.update(|h, _| h.doc.find(phrase));
    settle(&mut rt);
    assert_eq!(rt.state.doc.matches().len(), 2);
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((DocPos::new(0, start_offset), DocPos::new(1, end_offset))),
        "match 1 must select across both split units"
    );
    assert_eq!(
        rt.state.doc.unit_highlight(0),
        None,
        "start unit uses native Rune selection to avoid double-blending"
    );
    assert_eq!(
        rt.state.doc.unit_highlight(1),
        Some(0..end_offset),
        "continuation unit must carry a paint highlight for the tail of the match"
    );
    assert_eq!(rt.state.doc.unit_highlight(2), None);

    // selected_text reports the full match across units (not truncated to chunk 0).
    let mut selected_during_find = None;
    rt.update(|h, tx| {
        selected_during_find = h.doc.selected_text(tx.text_selection());
    });
    assert_eq!(selected_during_find.as_deref(), Some(phrase));

    // 2. Stepping to match 2 (single unit) clears the previous multi-unit highlight cleanly.
    rt.update(|h, _| h.doc.find_step(true));
    settle(&mut rt);
    assert_eq!(rt.state.doc.unit_highlight(1), None);
    assert_eq!(rt.state.doc.unit_highlight(2), None);
    assert_eq!(rt.selected_text().as_deref(), Some(phrase));
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some(phrase));

    // 3. Stepping back to match 1 restores the multi-unit selection and highlight.
    rt.update(|h, _| h.doc.find_step(false));
    settle(&mut rt);
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((DocPos::new(0, start_offset), DocPos::new(1, end_offset)))
    );
    assert_eq!(rt.state.doc.unit_highlight(1), Some(0..end_offset));

    // 4. Closing Find keeps the full multi-unit match selected so Ctrl+C copies the whole phrase.
    rt.update(|h, _| h.doc.find_end());
    settle(&mut rt);
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((DocPos::new(0, start_offset), DocPos::new(1, end_offset)))
    );
    send_cmd(&mut rt, 'c');
    assert_eq!(
        copied().as_deref(),
        Some(phrase),
        "Ctrl+C after closing Find must copy the complete cross-chunk phrase"
    );

    // 5. Shift+Right extends and Shift+Left shrinks from the end of the Find selection.
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    send(&mut rt, Key::Right, shift);
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some("CROSS_CHUNK_TARGET_PHRASE!"));

    send(&mut rt, Key::Left, shift);
    send_cmd(&mut rt, 'c');
    assert_eq!(copied().as_deref(), Some(phrase));
}

#[test]
fn find_selects_and_copies_match_spanning_three_plus_virtualized_units() {
    let mut units: Vec<Unit> = (0..40)
        .map(|i| Unit::new(UnitKind::Paragraph, format!("filler paragraph {i}")))
        .collect();

    let mut full_phrase = String::from("START_");
    units.push(split_chunk("lead-in text START_".to_owned(), true, false));
    for i in 0..28 {
        let piece = format!("SEG{i:02}_");
        full_phrase.push_str(&piece);
        units.push(split_chunk(piece, false, false));
    }
    full_phrase.push_str("FINISH");
    units.push(split_chunk("FINISH tail text.".to_owned(), false, true));

    let mut rt = make_rt(units, (480.0, 140.0));
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    rt.update(|h, _| h.doc.find(&full_phrase));
    settle(&mut rt);

    let start_unit = 40;
    let end_unit = 40 + 29;
    assert_eq!(
        rt.state.doc.keyboard_selection(),
        Some((
            DocPos::new(start_unit, "lead-in text ".len()),
            DocPos::new(end_unit, "FINISH".len())
        ))
    );
    assert!(
        rt.state.doc.visible.contains(&start_unit),
        "Find must scroll the match's start unit into view"
    );
    assert!(
        !rt.state.doc.visible.contains(&end_unit),
        "tail unit should remain virtualized outside the small viewport"
    );
    assert_eq!(rt.state.doc.unit_highlight(start_unit), None);
    assert_eq!(
        rt.state.doc.unit_highlight(start_unit + 1),
        Some(0.."SEG00_".len())
    );
    assert_eq!(
        rt.state.doc.unit_highlight(end_unit),
        Some(0.."FINISH".len())
    );

    rt.update(|h, _| h.doc.find_end());
    settle(&mut rt);
    send_cmd(&mut rt, 'c');
    assert_eq!(
        clip.text().map(|t| t.to_string()).as_deref(),
        Some(full_phrase.as_str()),
        "Ctrl+C must copy the full match spanning 30 units including virtualized rows"
    );
}

#[test]
fn find_selects_and_copies_multi_unit_match_when_unwrapped() {
    let phrase = "UNWRAPPED_SPLIT_MATCH";
    let mut rt = make_rt(
        vec![
            split_chunk("before UNWRAPPED_".to_owned(), true, false),
            split_chunk("SPLIT_MATCH after".to_owned(), false, true),
        ],
        (480.0, 220.0),
    );
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);

    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    rt.update(|h, _| h.doc.find(phrase));
    settle(&mut rt);
    assert_eq!(
        rt.selected_text().as_deref(),
        Some("UNWRAPPED_"),
        "native Rune selection must resolve through the unwrapped `wide` container"
    );
    assert_eq!(rt.state.doc.unit_highlight(1), Some(0.."SPLIT_MATCH".len()));

    rt.update(|h, _| h.doc.find_end());
    settle(&mut rt);
    send_cmd(&mut rt, 'c');
    assert_eq!(clip.text().map(|t| t.to_string()).as_deref(), Some(phrase));
}
