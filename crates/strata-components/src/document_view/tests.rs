// SPDX-License-Identifier: MIT

mod find;
mod keyboard;
mod perf;
mod table;
mod wrap;

use std::cell::Cell as StdCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use rune::accesskit::{
    Action as AkAction, ActionData, Orientation as AkOrientation, Role as AkRole,
};
use rune::{Cx, El, Env, Key, KeyEvent, Mods, PhysicalInput, Pixels, Runtime, Tx, clipboard};
use strata_kit::look::Look;
use strata_kit::theme::syntax::syntect_theme;

use super::find::{Point, match_ranges};
use super::shown::{Insert, Shown, math_inserts};
use super::*;
use crate::code_view::highlight::{CodeBlocks, Highlighter};
use crate::preview_drawer::{FindStatus, HostedPreview};

pub(super) struct Host {
    pub(super) doc: DocumentState,
    pub(super) look: Look,
    pub(super) blocks: Option<CodeBlocks>,
    pub(super) intents: Vec<DocumentIntent>,
    pub(super) document_home_end: bool,
    pub(super) attach_intent: bool,
    pub(super) views: Rc<StdCell<usize>>,
}

pub(super) fn host_view(h: &Host, cx: &mut Cx<Host>) -> El {
    h.views.set(h.views.get() + 1);
    let mut v = DocumentView::new(|h: &Host| &h.doc, |h: &mut Host| &mut h.doc)
        .document_home_end(h.document_home_end);
    if h.attach_intent {
        v = v.on_intent(|h: &mut Host, i, _tx: &mut Tx| h.intents.push(i));
    }
    if let Some(b) = &h.blocks {
        v = v.blocks(b);
    }
    v.build(h, &h.look, cx)
}

pub(super) fn host_poll(h: &mut Host, t: f64, tx: &mut Tx) -> bool {
    h.doc.tick(t) | h.doc.flush(tx)
}
pub(super) fn doc(units: Vec<Unit>) -> DocumentState {
    DocumentState::new(Arc::new(Document::new(units)))
}
pub(super) fn code_unit(lang: Option<&str>, text: impl Into<String>) -> Unit {
    Unit::new(
        UnitKind::Code {
            list_depth: None,
            language: lang.map(str::to_owned),
        },
        text,
    )
}

pub(super) fn table(rows: &[&[&str]]) -> Unit {
    let rows: Vec<Vec<Cell>> = rows
        .iter()
        .enumerate()
        .map(|(r, cs)| {
            cs.iter()
                .map(|c| {
                    if r == 0 {
                        Cell::header(*c)
                    } else {
                        Cell::new(*c)
                    }
                })
                .collect()
        })
        .collect();
    let copy: String = rows
        .iter()
        .map(|r| {
            r.iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join("\t")
                + "\n"
        })
        .collect();
    Unit::new(
        UnitKind::Table {
            list_depth: None,
            rows,
        },
        "",
    )
    .copy_text(copy)
}

pub(super) fn runtime_sized(
    doc: DocumentState,
    blocks: Option<CodeBlocks>,
    size: (f32, f32),
    poll: bool,
) -> Runtime<Host> {
    let mut rt = Runtime::new(
        Host {
            doc,
            look: Look::fallback(false),
            blocks,
            intents: Vec::new(),
            document_home_end: false,
            attach_intent: true,
            views: Rc::new(StdCell::new(0)),
        },
        host_view,
        size,
        Env::new(false, 1.0),
    );
    if poll {
        rt.poll = Some(host_poll);
    }
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

pub(super) fn runtime(units: Vec<Unit>) -> Runtime<Host> {
    runtime_sized(doc(units), None, (700.0, 500.0), false)
}

pub(super) fn settle(rt: &mut Runtime<Host>) {
    let mut idle = 0;
    for _ in 0..60 {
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

pub(super) fn is(path: &str, row_leaf: &str) -> bool {
    let (row, leaf) = row_leaf.split_once('/').unwrap();
    path.split('/').any(|s| s == row) && path.ends_with(&format!("/{leaf}"))
}

pub(super) fn rect(rt: &Runtime<Host>, row_leaf: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| is(&e.path, row_leaf))
        .unwrap_or_else(|| panic!("no {row_leaf}"))
        .rect
}

pub(super) fn command(rt: &mut Runtime<Host>, c: char) {
    rt.key(KeyEvent {
        key: Key::Command(c),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    settle(rt);
}
pub(super) fn send_key(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}
pub(super) fn click(rt: &mut Runtime<Host>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}
pub(super) fn drag(rt: &mut Runtime<Host>, from: (f32, f32), to: (f32, f32)) {
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(to.0, to.1);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(to.0, to.1);
    settle(rt);
}

fn image(px: u32) -> Pixels {
    let p = Pixels::new();
    p.set(px, px, vec![128; (px * px * 4) as usize]);
    p
}
fn long_units(sections: usize) -> Vec<Unit> {
    (0..sections)
        .flat_map(|i| {
            [
                Unit::new(UnitKind::Heading(2), format!("Section {i}")),
                Unit::new(
                    UnitKind::Paragraph,
                    format!("Paragraph {i} with enough body prose to scroll cleanly."),
                ),
                if i % 5 == 4 {
                    Unit::new(UnitKind::Gap, "")
                } else {
                    code_unit(None, format!("let s_{i} = {i};\nlet d = s_{i} * 2;"))
                },
            ]
        })
        .collect()
}
fn rest(rt: &mut Runtime<Host>) {
    for _ in 0..10 {
        let Some(due) = rt.wake_deadline() else {
            return;
        };
        rt.frame((due - rt.clock).max(1.0 / 60.0));
        settle(rt);
    }
}
fn drain_wakes(rt: &mut Runtime<Host>) {
    for _ in 0..4 {
        if rt.wake_deadline().is_some_and(|d| d <= rt.clock + 1e-3) {
            rt.frame(1.0 / 60.0);
            settle(rt);
        } else {
            break;
        }
    }
}

#[test]
fn model_spans_math_find_folding_and_language_grammars() {
    let u = Unit::new(UnitKind::Paragraph, "café au lait")
        .from_char_spans([(5..7, SpanStyle::Bold), (8..99, SpanStyle::Italic)]);
    assert_eq!(
        (&u.text[u.spans[0].range.clone()], u.spans[1].range.clone()),
        ("au", 9..u.text.len())
    );

    let text = "Area \u{fffc} m.";
    let at = text.find('\u{fffc}').unwrap();
    let spans = vec![
        Span::new(0..4, SpanStyle::Bold),
        Span::new(at..at + 3, SpanStyle::Math("\\pi r^2".into())),
    ];
    let shown = Shown::with(text, &spans, math_inserts(text, &spans));
    assert_eq!(
        (
            shown.text.as_str(),
            shown.copy(0..shown.text.len()),
            shown.copy(7..9)
        ),
        (
            "Area \\pi r^2 m.",
            "Area $\\pi r^2$ m.".into(),
            "$\\pi r^2$".into()
        )
    );

    let code = "fn main() {\n}";
    let shown = Shown::with(
        code,
        &[],
        vec![Insert {
            old: 11..11,
            new: "\u{2007}\u{2007}".into(),
            copy: String::new(),
        }],
    );
    assert_eq!(
        (
            shown.copy(0..shown.text.len()),
            shown.map(11),
            shown.map(12)
        ),
        (code.into(), 11, 18)
    );

    let set = two_face::syntax::extra_newlines();
    let missing: Vec<&str> = lang::STRATA_IDS
        .iter()
        .copied()
        .filter(|id| set.find_syntax_by_token(grammar_token(id)).is_none())
        .collect();
    assert_eq!(missing, ["vala"]);

    // Case-folding find (including İ/ẞ), skipping tables/media/rules, wrapping, and code-reach boundary.
    let r = match_ranges("Un ÉCLAIR", "éclair");
    assert!(r.len() == 1 && r[0] == (3..10) && match_ranges("aaa", "aa").len() == 1);
    let fold = "aİb ẞtraße x";
    for (q, want) in [("ßtraße", "ẞtraße"), ("ai", "aİ")] {
        assert_eq!(
            match_ranges(fold, q)
                .into_iter()
                .map(|r| &fold[r])
                .collect::<Vec<_>>(),
            [want]
        );
    }
    assert!(!doc(vec![table(&[&["a"], &["b"]])]).searchable());
    let mut d = doc(vec![
        Unit::new(UnitKind::Paragraph, "the end of one"),
        table(&[&["one two"], &["one"]]),
        Unit::new(
            UnitKind::Media {
                list_depth: None,
                media: Media::Image,
            },
            "one",
        ),
        Unit::new(UnitKind::Rule { list_depth: None }, "one"),
        Unit::new(UnitKind::Paragraph, "two starts here"),
    ]);
    d.find("one\ntwo");
    assert_eq!(
        d.matches()
            .iter()
            .map(|m| (m.start, m.end))
            .collect::<Vec<_>>(),
        [(
            Point {
                unit: 0,
                offset: 11
            },
            Point { unit: 4, offset: 3 }
        )]
    );
    d.find("one");
    assert_eq!(d.find_status().map(|s| s.total), Some(1));

    let mut d = doc(vec![Unit::new(UnitKind::Paragraph, "a b a b a")]);
    d.find("a");
    d.find_step(false);
    assert_eq!(
        d.find_status(),
        Some(FindStatus {
            current: Some(3),
            total: 3
        })
    );
    d.find("zzz");
    assert!(
        d.find_status()
            == Some(FindStatus {
                current: None,
                total: 0
            })
            && d.pending().last() == Some(&state::Request::Clear)
    );

    let units: Vec<Unit> = (0..200)
        .map(|i| {
            if i == 100 {
                code_unit(Some("rust"), "let x = 1;")
            } else {
                Unit::new(UnitKind::Paragraph, format!("p {i}"))
            }
        })
        .collect();
    let mut d = doc(units);
    assert!(
        !d.set_visible(0..10)
            && d.set_visible(80..90)
            && !d.set_visible(81..91)
            && d.set_visible(150..160)
    );
}

#[test]
fn drag_partial_shift_click_select_all_and_offscreen_zero_view_commits() {
    let mut d = doc(vec![
        Unit::new(UnitKind::Heading(1), "Title"),
        Unit::new(UnitKind::Paragraph, "Alpha beta."),
        Unit::new(
            UnitKind::Media {
                list_depth: None,
                media: Media::Image,
            },
            "pic",
        )
        .copy_text("[Image: pic]\n"),
        code_unit(None, "x = 1\ny = 2"),
        Unit::new(UnitKind::Paragraph, "Omega end."),
    ]);
    d.set_media(2, MediaState::Ready(image(40)));
    let mut rt = runtime_sized(d, None, (700.0, 500.0), false);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let (first, last) = (rect(&rt, "doc-u0/t"), rect(&rt, "doc-u4/t"));
    drag(
        &mut rt,
        (first[0] + 1.0, first[1] + first[3] / 2.0),
        (last[0] + last[2] - 1.0, last[1] + last[3] / 2.0),
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("Title\nAlpha beta.\n[Image: pic]\nx = 1\ny = 2\nOmega end.\n")
    );

    // Shift-click extends across blocks; Ctrl+A then Shift-click narrows cleanly.
    let mut rt = runtime_sized(
        doc(vec![
            Unit::new(UnitKind::Paragraph, "Alpha beta"),
            Unit::new(UnitKind::Paragraph, "Gamma delta"),
        ]),
        None,
        (700.0, 500.0),
        true,
    );
    rt.use_clipboard(&clip);
    let (a, b) = (rect(&rt, "doc-u0/t"), rect(&rt, "doc-u1/t"));
    click(&mut rt, (a[0] + 1.0, a[1] + a[3] / 2.0));
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    click(&mut rt, (b[0] + b[2] - 1.0, b[1] + b[3] / 2.0));
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    settle(&mut rt);
    assert_eq!(
        rt.selected_text().as_deref(),
        Some("Alpha beta\nGamma delta")
    );
    command(&mut rt, 'a');
    rt.frame(1.0);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    click(&mut rt, (b[0] + 20.0, b[1] + b[3] / 2.0));
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    settle(&mut rt);
    let narrowed = rt.selected_text().unwrap();
    command(&mut rt, 'c');
    assert!(
        narrowed.len() < "Alpha beta\nGamma delta".len()
            && clip.text().as_deref() == Some(&narrowed)
    );

    // Past 10k row cap: offscreen drag commits zero views, Ctrl+A copies all 12k, find_step clears select-all.
    let units: Vec<Unit> = (0..12_000)
        .map(|i| Unit::new(UnitKind::Paragraph, format!("unit {i} needle")))
        .collect();
    let want: String = units.iter().map(|u| u.copy_text.as_str()).collect();
    let mut rt = runtime_sized(doc(units), None, (640.0, 320.0), true);
    rt.use_clipboard(&clip);
    let u0 = rect(&rt, "doc-u0/t");
    rt.pointer_move(u0[0] + 2.0, u0[1] + 6.0);
    rt.pointer_down(u0[0] + 2.0, u0[1] + 6.0);
    rt.frame(1.0 / 60.0);
    for _ in 0..12 {
        rt.wheel(300.0, 160.0, -160.0);
        rt.frame(1.0 / 60.0);
    }
    rt.state.views.set(0);
    for step in 0..6 {
        rt.pointer_move(
            u0[0] + 40.0 + step as f32 * 10.0,
            140.0 + step as f32 * 10.0,
        );
        rt.frame(1.0 / 60.0);
    }
    assert_eq!(rt.state.views.get(), 0);
    rt.pointer_up(u0[0] + 90.0, 190.0);
    settle(&mut rt);
    command(&mut rt, 'c');
    let dragged = clip.text().unwrap().to_string();
    assert!(dragged.starts_with("unit 0 ") && dragged.lines().count() > 10);
    command(&mut rt, 'a');
    command(&mut rt, 'c');
    assert!(rt.state.doc.all_selected() && clip.text().unwrap().as_str() == want);
    rt.update(|h, _| h.doc.find("needle"));
    settle(&mut rt);
    command(&mut rt, 'a');
    rt.update(|h, _| h.doc.find_step(true));
    settle(&mut rt);
    assert!(!rt.state.doc.all_selected() && rt.selected_text().as_deref() == Some("needle"));
}

#[test]
fn links_find_swap_copy_buttons_media_a11y_and_code_block_viewport_scoping() {
    let make_link_rt = || {
        let text = "Read the guide online.";
        let at = text.find("guide").unwrap();
        let rt = runtime_sized(
            doc(vec![
                Unit::new(UnitKind::Paragraph, "Before."),
                Unit::new(UnitKind::Paragraph, text).spans([Span::new(
                    at..at + 5,
                    SpanStyle::Link("https://example.org/guide".into()),
                )]),
            ]),
            None,
            (700.0, 500.0),
            true,
        );
        let lr = rt
            .elements()
            .into_iter()
            .find(|e| e.role == "link")
            .unwrap()
            .rect;
        (rt, (lr[0] + lr[2] / 2.0, lr[1] + lr[3] / 2.0))
    };
    let (mut rt, at) = make_link_rt();
    let before = rect(&rt, "doc-u0/t");
    click(&mut rt, (before[0] + 1.0, before[1] + before[3] / 2.0));
    rt.frame(1.0);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    click(&mut rt, at);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    settle(&mut rt);
    assert!(rt.state.intents.is_empty());
    click(&mut rt, (before[0] + 2.0, before[1] + 4.0));
    settle(&mut rt);
    send_key(&mut rt, Key::Left, Mods::default());
    assert_eq!(rt.state.intents, [DocumentIntent::Leave]);

    for (interval, gap, opens) in [(0.2, 0.3, 2), (1.0, 0.6, 1)] {
        let (mut rt, at) = make_link_rt();
        rt.double_click_interval = interval;
        rt.update(|h, _| h.doc.set_double_click_interval(interval));
        click(&mut rt, at);
        rt.frame(gap);
        click(&mut rt, at);
        settle(&mut rt);
        assert_eq!(rt.state.intents.len(), opens);
    }

    // Find reveals offscreen match 300 rows down; find_end keeps selection; doc swap clears queued find.
    let mut units: Vec<Unit> = (0..300)
        .map(|i| Unit::new(UnitKind::Paragraph, format!("filler {i}")))
        .collect();
    units.push(Unit::new(UnitKind::Paragraph, "The NEEDLE is here."));
    let mut rt = runtime(units);
    rt.update(|h, tx| {
        h.doc.find("needle");
        h.doc.flush(tx);
    });
    settle(&mut rt);
    assert!(
        rt.selected_text().as_deref() == Some("NEEDLE")
            && rt.elements().iter().any(|e| is(&e.path, "doc-u300/t"))
    );
    rt.update(|h, tx| {
        h.doc.find_end();
        h.doc.flush(tx);
    });
    settle(&mut rt);
    assert_eq!(rt.selected_text().as_deref(), Some("NEEDLE"));
    rt.update(|h, _| h.doc.find("filler"));
    rt.update(|h, tx| {
        h.doc.set_document(Arc::new(Document::new(vec![Unit::new(
            UnitKind::Paragraph,
            "ÉÉÉÉÉÉÉÉÉ",
        )])));
        h.doc.flush(tx);
    });
    settle(&mut rt);
    assert_eq!(
        (rt.selected_text(), rt.state.doc.find_status()),
        (
            None,
            Some(FindStatus {
                current: None,
                total: 0
            })
        )
    );

    // Code/equation copy buttons, 2s timer extension, keyboard activation, and diagram/failed-image a11y.
    let mut d = doc(vec![
        code_unit(None, "let a = 1;"),
        Unit::new(
            UnitKind::Media {
                list_depth: None,
                media: Media::Equation {
                    source: "e^{i\\pi} + 1 = 0".into(),
                    display: true,
                },
            },
            "",
        ),
        Unit::new(
            UnitKind::Media {
                list_depth: None,
                media: Media::Diagram {
                    source: "flowchart LR\nA --> B".into(),
                },
            },
            "",
        ),
        Unit::new(
            UnitKind::Media {
                list_depth: None,
                media: Media::Image,
            },
            "Missing fixture",
        ),
    ]);
    d.set_media(1, MediaState::Ready(image(40)));
    d.set_media(2, MediaState::Ready(image(32)));
    d.set_media_failed(3, "Image: Missing fixture\nImage is missing");
    let mut rt = runtime_sized(d, None, (700.0, 500.0), true);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let label = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .find(|e| is(&e.path, "doc-u0/doc-u0-copy"))
            .and_then(|e| e.label)
    };
    let b = rect(&rt, "doc-u0/doc-u0-copy");
    let at = (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
    click(&mut rt, at);
    settle(&mut rt);
    assert_eq!(
        (
            clip.text().as_deref().map(String::as_str),
            label(&rt).as_deref()
        ),
        (Some("let a = 1;"), Some("Code copied"))
    );
    rt.frame(1.5);
    click(&mut rt, at);
    let second = rt.clock;
    rest(&mut rt);
    assert!(label(&rt).as_deref() == Some("Copy code") && rt.clock - second >= 1.95);
    let eq = rect(&rt, "doc-u1/doc-u1-copy");
    click(&mut rt, (eq[0] + eq[2] / 2.0, eq[1] + eq[3] / 2.0));
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("e^{i\\pi} + 1 = 0")
    );
    rt.update(|_, tx| tx.focus("doc-u0-copy", true));
    settle(&mut rt);
    send_key(&mut rt, Key::Enter, Mods::default());
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("let a = 1;")
    );
    let tree = rt.accessibility_json().to_string();
    assert!(tree.contains("Mermaid diagram") && tree.contains("Image: Missing fixture"));

    // Highlighting only touches near-viewport blocks; split code stays plain with copy button only on first part.
    let units: Vec<Unit> = (0..3000)
        .map(|i| {
            if i % 30 == 0 {
                code_unit(Some("rust"), format!("let b_{i} = {i};"))
            } else {
                Unit::new(UnitKind::Paragraph, format!("p {i}"))
            }
        })
        .collect();
    let hl = Highlighter::new(Arc::new(syntect_theme(&Look::fallback(false))));
    let blocks = hl.blocks();
    let mut rt = runtime_sized(doc(units), Some(blocks.clone()), (700.0, 500.0), false);
    let asked = blocks.entry_count();
    assert!((1..=10).contains(&asked));
    rt.use_clipboard(&clip);
    let t = rect(&rt, "doc-u1/t");
    click(&mut rt, (t[0] + 2.0, t[1] + 4.0));
    command(&mut rt, 'a');
    rt.update(|h, _| h.doc.select_all_off_for_test());
    command(&mut rt, 'c');
    assert!(clip.text().is_some_and(|t| t.len() > 10_000) && blocks.entry_count() == asked);

    let mut split_blocks = hl.blocks();
    split_blocks.wait_on_miss(Some(Duration::from_secs(30)));
    let rt = runtime_sized(
        doc(vec![
            code_unit(Some("rust"), "let a = 1;").part(true, false, true),
            code_unit(Some("rust"), "let b = 2;").part(false, true, true),
        ]),
        Some(split_blocks.clone()),
        (700.0, 500.0),
        false,
    );
    let copies: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| e.path.ends_with("-copy"))
        .map(|e| e.path)
        .collect();
    assert!(
        split_blocks.entry_count() == 0
            && copies.len() == 1
            && is(&copies[0], "doc-u0/doc-u0-copy")
    );
}

#[test]
fn document_position_scrollbar_a11y_keyboard_set_value_drag_and_tall_unit() {
    let mut rt = runtime_sized(doc(long_units(50)), None, (700.0, 500.0), true);
    let bar_info = |rt: &Runtime<Host>| {
        let tree = rt.accessibility_tree();
        let sid = tree
            .nodes
            .iter()
            .find_map(|(id, n)| (n.role() == AkRole::ScrollView).then_some(*id))
            .unwrap();
        let (_, bar) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == AkRole::ScrollBar && n.label() == Some("Document position"))
            .unwrap();
        (
            sid,
            bar.orientation(),
            bar.controls().to_vec(),
            bar.supports_action(AkAction::Focus),
            bar.value().map(str::to_owned),
            bar.numeric_value(),
            bar.max_numeric_value(),
        )
    };
    let (sid, orient, ctrls, foc, val, now, max) = bar_info(&rt);
    assert_eq!(
        (orient, ctrls, foc, val.as_deref(), now),
        (
            Some(AkOrientation::Vertical),
            vec![sid],
            true,
            Some("0%"),
            Some(0.0)
        )
    );
    assert!(max.is_some_and(|m| m > 20.0));

    // Keyboard navigation, AccessKit SetValue, track drag, short-doc visibility toggle, tall single-unit step.
    rt.update(|_, tx| tx.focus("doc-position", true));
    settle(&mut rt);
    let step_bar = |rt: &mut Runtime<Host>, k: Key| {
        send_key(rt, k, Mods::default());
        drain_wakes(rt);
        rt.state.doc.scroll_offset()
    };
    let (d1, pd, u1, end) = (
        step_bar(&mut rt, Key::Down),
        step_bar(&mut rt, Key::PageDown),
        step_bar(&mut rt, Key::Up),
        step_bar(&mut rt, Key::End),
    );
    assert!(
        d1 > 0.0 && pd > d1 && u1 < pd && end > pd && bar_info(&rt).4.as_deref() == Some("100%")
    );
    assert_eq!(
        (step_bar(&mut rt, Key::Home), bar_info(&rt).4.as_deref()),
        (0.0, Some("0%"))
    );

    assert!(rt.accessibility_action(
        "doc-position",
        AkAction::SetValue,
        Some(ActionData::NumericValue((max.unwrap() * 0.5).round()))
    ));
    settle(&mut rt);
    drain_wakes(&mut rt);
    assert!(
        rt.state.doc.scroll_offset() > 0.0
            && bar_info(&rt).4.as_deref() != Some("0%")
            && bar_info(&rt).4.as_deref() != Some("100%")
    );

    let br = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("doc-position"))
        .unwrap()
        .rect;
    let x = br[0] + br[2] / 2.0;
    rt.pointer_move(x, br[1] + br[3] * 0.5);
    rt.pointer_down(x, br[1] + br[3] * 0.5);
    settle(&mut rt);
    for s in 1..=10 {
        rt.pointer_move(x, br[1] + br[3] * (0.5 + 0.49 * (s as f32 / 10.0)));
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x, br[1] + br[3] - 1.0);
    settle(&mut rt);
    rest(&mut rt);
    assert!((rt.state.doc.position.progress() - 1.0).abs() < 1e-2);

    rt.update(|h, _| {
        h.doc.set_document(Arc::new(Document::new(vec![Unit::new(
            UnitKind::Paragraph,
            "Short.",
        )])))
    });
    settle(&mut rt);
    assert!(
        !rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == AkRole::ScrollBar)
    );

    let body: String = (0..180).map(|i| format!("let line_{i} = {i};\n")).collect();
    let mut rt = runtime_sized(doc(vec![code_unit(None, body)]), None, (700.0, 500.0), true);
    assert!(rt.state.doc.position.span() > 0.0 && rt.state.doc.position.span() < 0.5);
    rt.update(|_, tx| tx.focus("doc-position", true));
    settle(&mut rt);
    let end = step_bar(&mut rt, Key::End);
    let up = step_bar(&mut rt, Key::Up);
    assert!(end >= rt.state.doc.scroll_pos().max[1] - 1.0 && up < end - 1.0);
}
