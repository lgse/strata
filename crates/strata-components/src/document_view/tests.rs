// SPDX-License-Identifier: MIT

mod find;
mod keyboard;
mod perf;
mod table;
mod wrap;

use std::cell::Cell as StdCell;
use std::rc::Rc;
use std::sync::Arc;

use rune::accesskit::{
    Action as AkAction, ActionData, Orientation as AkOrientation, Role as AkRole,
};
use rune::{Cx, El, Env, Key, KeyEvent, Mods, PhysicalInput, Pixels, Runtime, Tx, clipboard};
use strata_kit::look::Look;
use strata_kit::theme::syntax::syntect_theme;

use super::find::match_ranges;
use super::shown::{Shown, math_inserts};
use super::*;
use crate::code_view::highlight::{CodeBlocks, Highlighter};
use crate::preview_drawer::{FindStatus, HostedPreview};

const DT: f64 = 1.0 / 60.0;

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
    let h = Host {
        doc,
        look: Look::fallback(false),
        blocks,
        intents: Vec::new(),
        document_home_end: false,
        attach_intent: true,
        views: Rc::new(StdCell::new(0)),
    };
    let mut rt = Runtime::new(h, host_view, size, Env::new(false, 1.0));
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
        if rt.frame(DT) {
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
    send_key(
        rt,
        Key::Command(c),
        Mods {
            cmd: true,
            ..Mods::default()
        },
    );
}
pub(super) fn send_key(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}
pub(super) fn click(rt: &mut Runtime<Host>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
}
pub(super) fn drag(rt: &mut Runtime<Host>, from: (f32, f32), to: (f32, f32)) {
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    rt.frame(DT);
    rt.pointer_move(to.0, to.1);
    rt.frame(DT);
    rt.pointer_up(to.0, to.1);
    settle(rt);
}

fn para(t: impl Into<String>) -> Unit {
    Unit::new(UnitKind::Paragraph, t)
}
fn media(m: Media, t: &str) -> Unit {
    Unit::new(
        UnitKind::Media {
            list_depth: None,
            media: m,
        },
        t,
    )
}
fn mid(r: [f32; 4]) -> (f32, f32) {
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}
fn shift_click(rt: &mut Runtime<Host>, at: (f32, f32)) {
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    click(rt, at);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    settle(rt);
}
fn img(px: u32) -> Pixels {
    let p = Pixels::new();
    p.set(px, px, vec![128; (px * px * 4) as usize]);
    p
}
fn drain_wakes(rt: &mut Runtime<Host>) {
    for _ in 0..4 {
        if rt.wake_deadline().is_some_and(|d| d <= rt.clock + 1e-3) {
            rt.frame(DT);
            settle(rt);
        } else {
            break;
        }
    }
}

#[test]
fn spans_math_grammars_find_folding_and_selection() {
    let text = "Area \u{fffc} m.";
    let at = text.find('\u{fffc}').unwrap();
    let spans = vec![Span::new(at..at + 3, SpanStyle::Math("\\pi r^2".into()))];
    let sh = Shown::with(text, &spans, math_inserts(text, &spans));
    assert_eq!(
        (sh.text.as_str(), sh.copy(7..9)),
        ("Area \\pi r^2 m.", "$\\pi r^2$".into())
    );

    let set = crate::code_view::highlight::syntaxes().expect("grammars");
    assert_eq!(
        lang::STRATA_IDS
            .iter()
            .copied()
            .filter(|id| set.find_syntax_by_token(grammar_token(id)).is_none())
            .collect::<Vec<_>>(),
        ["vala"]
    );
    let fold = "aİb ẞtraße ÉCLAT kapalı";
    for (q, want) in [
        ("ßtraße", "ẞtraße"),
        ("ai", "aİ"),
        ("aİ", "aİ"),
        ("ib", "İb"),
        ("éclat", "ÉCLAT"),
        ("kapalı", "kapalı"),
        ("KAPALI", "kapalı"),
        ("kapali", "kapalı"),
    ] {
        assert_eq!(
            match_ranges(fold, q)
                .into_iter()
                .map(|r| &fold[r])
                .collect::<Vec<_>>(),
            [want]
        );
    }
    let mut vd = doc((0..200)
        .map(|i| {
            if i == 100 {
                code_unit(Some("rust"), "let x = 1;")
            } else {
                para(format!("p {i}"))
            }
        })
        .collect());
    assert!(
        !vd.set_visible(0..10)
            && vd.set_visible(80..90)
            && vd.pending().is_empty()
            && !vd.set_visible(81..91)
            && vd.set_visible(150..160)
    );

    // Drag copy across blocks, Shift-click, 12k-row 0-view offscreen drag, Ctrl+A + find_step clear.
    let mut d = doc(vec![
        Unit::new(UnitKind::Heading(1), "Title"),
        para("Alpha beta."),
        media(Media::Image, "pic").copy_text("[Image: pic]\n"),
        code_unit(None, "x = 1\ny = 2"),
        para("Omega end."),
    ]);
    d.set_media(2, MediaState::Ready(img(40)));
    let mut rt = runtime_sized(d, None, (700.0, 500.0), true);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let (f, a, l) = (
        rect(&rt, "doc-u0/t"),
        rect(&rt, "doc-u1/t"),
        rect(&rt, "doc-u4/t"),
    );
    drag(
        &mut rt,
        (f[0] + 1.0, f[1] + f[3] / 2.0),
        (l[0] + l[2] - 1.0, l[1] + l[3] / 2.0),
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("Title\nAlpha beta.\n[Image: pic]\nx = 1\ny = 2\nOmega end.\n")
    );
    click(&mut rt, (f[0] + 1.0, f[1] + f[3] / 2.0));
    shift_click(&mut rt, (a[0] + a[2] - 1.0, a[1] + a[3] / 2.0));
    assert_eq!(rt.selected_text().as_deref(), Some("Title\nAlpha beta."));

    let units: Vec<Unit> = (0..12_000)
        .map(|i| para(format!("unit {i} needle")))
        .collect();
    let want: String = units.iter().map(|u| u.copy_text.as_str()).collect();
    let mut rt = runtime_sized(doc(units), None, (640.0, 320.0), true);
    rt.use_clipboard(&clip);
    let u0 = rect(&rt, "doc-u0/t");
    rt.pointer_move(u0[0] + 2.0, u0[1] + 6.0);
    rt.pointer_down(u0[0] + 2.0, u0[1] + 6.0);
    rt.frame(DT);
    for _ in 0..12 {
        rt.wheel(300.0, 160.0, -160.0);
        rt.frame(DT);
    }
    rt.state.views.set(0);
    for s in 0..6 {
        rt.pointer_move(u0[0] + 40.0 + s as f32 * 10.0, 140.0 + s as f32 * 10.0);
        rt.frame(DT);
    }
    assert_eq!(rt.state.views.get(), 0);
    rt.pointer_up(u0[0] + 90.0, 190.0);
    settle(&mut rt);
    command(&mut rt, 'c');
    assert!(clip.text().unwrap().starts_with("unit 0 "));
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
fn links_find_copy_buttons_viewport_highlighting_and_position_scrollbar() {
    let text = "Read the guide online.";
    let at = text.find("guide").unwrap();
    let mut rt = runtime_sized(
        doc(vec![
            para("Before."),
            para(text).spans([Span::new(
                at..at + 5,
                SpanStyle::Link("https://example.org/guide".into()),
            )]),
        ]),
        None,
        (700.0, 500.0),
        true,
    );
    let lat = mid(rt
        .elements()
        .into_iter()
        .find(|e| e.role == "link")
        .unwrap()
        .rect);
    let bef = rect(&rt, "doc-u0/t");
    click(&mut rt, (bef[0] + 1.0, bef[1] + bef[3] / 2.0));
    rt.frame(1.0);
    shift_click(&mut rt, lat);
    assert!(rt.state.intents.is_empty());
    click(&mut rt, (bef[0] + 2.0, bef[1] + 4.0));
    settle(&mut rt);
    send_key(&mut rt, Key::Left, Mods::default());
    assert_eq!(rt.state.intents, [DocumentIntent::Leave]);
    rt.frame(2.0);
    rt.state.intents.clear();
    click(&mut rt, lat);
    settle(&mut rt);
    assert_eq!(rt.state.intents.len(), 1);

    // Offscreen find reveal + doc swap; copy button + diagram/failed-image a11y.
    let mut units: Vec<Unit> = (0..300).map(|i| para(format!("filler {i}"))).collect();
    units.push(para("The NEEDLE is here."));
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
        h.doc.set_document(Arc::new(Document::new(vec![para("É")])));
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

    let mut d = doc(vec![
        code_unit(None, "let a = 1;"),
        media(
            Media::Diagram {
                source: "flowchart LR\nA --> B".into(),
            },
            "",
        ),
        media(Media::Image, "Missing fixture"),
    ]);
    d.set_media(1, MediaState::Ready(img(32)));
    d.set_media_failed(2, "Image: Missing fixture\nImage is missing");
    let mut rt = runtime_sized(d, None, (700.0, 500.0), true);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let at = mid(rect(&rt, "doc-u0/doc-u0-copy"));
    click(&mut rt, at);
    settle(&mut rt);
    let tree = rt.accessibility_json().to_string();
    assert!(
        clip.text().as_deref().map(String::as_str) == Some("let a = 1;")
            && tree.contains("Mermaid diagram")
            && tree.contains("Image: Missing fixture")
    );

    // Viewport-scoped highlighting.
    let units: Vec<Unit> = (0..3000)
        .map(|i| {
            if i % 30 == 0 {
                code_unit(Some("rust"), format!("let b_{i} = {i};"))
            } else {
                para(format!("p {i}"))
            }
        })
        .collect();
    let hl = Highlighter::new(Arc::new(syntect_theme(&Look::fallback(false))));
    let blocks = hl.blocks();
    let mut rt = runtime_sized(doc(units), Some(blocks.clone()), (700.0, 500.0), false);
    let asked = blocks.entry_count();
    rt.use_clipboard(&clip);
    let t = rect(&rt, "doc-u1/t");
    click(&mut rt, (t[0] + 2.0, t[1] + 4.0));
    command(&mut rt, 'a');
    rt.update(|h, _| h.doc.select_all_off_for_test());
    command(&mut rt, 'c');
    assert!(
        (1..=10).contains(&asked)
            && clip.text().is_some_and(|t| t.len() > 10_000)
            && blocks.entry_count() == asked
    );

    // Document position scrollbar a11y, SetValue, drag, short-doc hide.
    let long: Vec<Unit> = (0..50)
        .flat_map(|i| {
            [
                Unit::new(UnitKind::Heading(2), format!("Section {i}")),
                para(format!("Paragraph {i} body prose.")),
            ]
        })
        .collect();
    let mut rt = runtime_sized(doc(long), None, (700.0, 500.0), true);
    let bar = |rt: &Runtime<Host>| {
        let t = rt.accessibility_tree();
        let sid = t
            .nodes
            .iter()
            .find_map(|(id, n)| (n.role() == AkRole::ScrollView).then_some(*id))
            .unwrap();
        let (_, b) = t
            .nodes
            .iter()
            .find(|(_, n)| n.role() == AkRole::ScrollBar && n.label() == Some("Document position"))
            .unwrap();
        (
            sid,
            b.orientation(),
            b.controls().to_vec(),
            b.value().map(str::to_owned),
            b.max_numeric_value(),
        )
    };
    let (sid, orient, ctrls, val, max) = bar(&rt);
    assert!(
        orient == Some(AkOrientation::Vertical)
            && ctrls == [sid]
            && val.as_deref() == Some("0%")
            && max.is_some_and(|m| m > 20.0)
    );
    assert!(rt.accessibility_action(
        "doc-position",
        AkAction::SetValue,
        Some(ActionData::NumericValue((max.unwrap() * 0.5).round()))
    ));
    settle(&mut rt);
    drain_wakes(&mut rt);
    assert!(
        rt.state.doc.scroll_offset() > 0.0 && !matches!(bar(&rt).3.as_deref(), Some("0%" | "100%"))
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
    rt.pointer_move(x, br[1] + br[3] - 1.0);
    rt.frame(DT);
    rt.pointer_up(x, br[1] + br[3] - 1.0);
    settle(&mut rt);
    assert!((rt.state.doc.position.progress() - 1.0).abs() < 0.05);

    // Position scrollbar expands to configured hover_width on hover and stays rest-width when disabled.
    rt.pointer_move(10.0, 10.0);
    rt.update(|h, _| {
        h.look.animations = false;
        h.look.slots.scroll.hover_width = Some(16.0);
    });
    settle(&mut rt);
    let expanded_bar = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("doc-position"))
        .unwrap()
        .rect;
    assert_eq!(rt.state.doc.position.trough_live().get()[2], 4.0);
    rt.pointer_move(expanded_bar[0] + 2.0, expanded_bar[1] + 20.0);
    rt.frame(DT);
    assert_eq!(
        (
            rt.state.doc.position.trough_live().get()[2],
            rt.state.doc.position.thumb_live().get()[2],
        ),
        (16.0, 16.0)
    );
    rt.update(|h, _| h.look.slots.scroll.hover_width = None);
    settle(&mut rt);
    rt.pointer_move(
        expanded_bar[0] + expanded_bar[2] - 2.0,
        expanded_bar[1] + 20.0,
    );
    rt.frame(DT);
    assert_eq!(
        (
            rt.state.doc.position.trough_live().get()[2],
            rt.state.doc.position.thumb_live().get()[2],
        ),
        (4.0, 4.0)
    );

    rt.update(|h, _| {
        h.doc
            .set_document(Arc::new(Document::new(vec![para("Short.")])))
    });
    settle(&mut rt);
    assert!(
        !rt.accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == AkRole::ScrollBar)
    );
}
