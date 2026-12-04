// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Color, Env, Runtime, Tx};
use strata_kit::look::Look;

use super::PdfView;
use super::find::{Find, SearchSource};
use super::layer::Layer;
use super::model::{PageReply, PdfDocument, RenderCaps, RenderKind, Shared, TextLayer, Ticket};
use super::page_row_identity;
use super::queue::{Landed, Queue, Want};
use super::render::Paint;
use super::selection::{Selection, Unit};
use super::state::PdfState;
use crate::preview_drawer::{FindStatus, HostedPreview};

mod page_nav;
mod perf;

pub(super) fn layer_of(lines: &[&str]) -> TextLayer {
    let (mut text, mut glyphs) = (String::new(), Vec::new());
    for (n, line) in lines.iter().enumerate() {
        let top = 10.0 + n as f32 * 20.0;
        for (c, ch) in line.chars().enumerate() {
            let x = 10.0 + c as f32 * 10.0;
            text.push(ch);
            glyphs.push([x, top, x + 10.0, top + 16.0]);
        }
        let end = 10.0 + line.chars().count() as f32 * 10.0;
        text.push('\n');
        glyphs.push([end, top, end, top]);
    }
    TextLayer::new(400.0, 600.0, text, glyphs)
}

fn layers(n: usize) -> Vec<Shared> {
    (0..n)
        .map(|p| {
            Rc::new(Layer::new(layer_of(&[
                &format!("page {p} first line"),
                &format!("page {p} last line"),
            ])))
        })
        .collect()
}
fn doc(n: usize) -> PdfDocument {
    PdfDocument::new(n, [600.0, 800.0])
}
fn want(visible: std::ops::Range<usize>, centre: usize) -> Want {
    Want {
        visible,
        centre,
        forward: true,
        width_px: 500.0,
        settled: true,
        text_lane: false,
        search: 0,
    }
}
fn reply(w: u32, text: Option<&str>) -> PageReply {
    let h = w * 4 / 3;
    PageReply::Rendered {
        width: w,
        height: h,
        rgba: vec![255; (w * h * 4) as usize],
        text: text.map(|t| layer_of(&[t])),
    }
}
fn queue(n: usize) -> Queue {
    let mut q = Queue::default();
    q.reset(n);
    q
}
fn drain(q: &mut Queue, d: &PdfDocument, w: &Want) -> Vec<(usize, RenderKind)> {
    std::iter::from_fn(|| q.pop(d, w))
        .map(|r| (r.page, r.kind))
        .collect()
}
fn rendered(n: usize, d: &mut PdfDocument) -> Queue {
    let mut q = queue(n);
    for p in 0..n {
        let r = q.pop(d, &want(p..p + 1, p)).unwrap();
        q.complete(d, r.ticket, reply(500, Some("text")));
    }
    q
}
fn state(n: usize) -> PdfState {
    let mut st = PdfState::new("pdf");
    st.open(doc(n));
    st.viewport = Some([0.0, 0.0, 500.0, 800.0]);
    st.visible = 0..1;
    st
}
fn rendered_prefix(pages: usize, text: &str) -> PdfState {
    let mut st = state(pages);
    st.set_searchable(true);
    for _ in 0..2 {
        let r = st.pop().unwrap();
        st.complete(r.ticket, reply(500, Some(text)));
    }
    st
}

#[test]
fn layer_geometry_find_and_cross_page_selection() {
    let empty = Layer::new(layer_of(&["one", "", "two"]));
    assert!(empty.lines().len() == 3 && empty.lines()[1].top == empty.lines()[0].bottom);
    let l = Layer::new(layer_of(&["hello world"]));
    assert!(l.hit_text(30.0, 18.0) && !l.hit_text(300.0, 18.0) && !l.hit_text(30.0, 80.0));
    let l = Layer::new(layer_of(&["abc", "def"]));
    assert_eq!(
        (
            l.caret_at(12.0, 18.0),
            l.caret_at(18.0, 18.0),
            l.caret_at(300.0, 38.0)
        ),
        (0, 1, 7)
    );
    let l = Layer::new(layer_of(&["copy the text", "next"]));
    assert_eq!(
        (l.word_range(6), l.word_range(4), l.line_range(6)),
        ((5, 8), (4, 4), (0, 13))
    );
    let l = Layer::new(layer_of(&["éclair ÉCLAIR", "aaa"]));
    assert_eq!(
        (l.find("éclair"), l.find("aa")),
        (vec![(0, 6), (7, 13)], vec![(14, 16)])
    );

    let ls = layers(4);
    let get = |p: usize| ls.get(p);
    let mut s = Selection::default();
    s.press(&ls[0], 0, 7, Unit::Char);
    assert!(s.extend(get, 3, 4) && s.ranges[&1] == (0, ls[1].len()));
    assert!(
        s.text(get)
            .starts_with("first line\npage 0 last line\npage 1")
    );

    // Backward word extend skips scanned pages without text; triple-click excludes trailing break; select-all preserves anchor.
    let get_gap = |p: usize| if p == 1 { None } else { ls.get(p) };
    let mut s = Selection::default();
    s.press(&ls[2], 2, 26, Unit::Word);
    s.extend(get_gap, 0, 9);
    let txt = s.text(get_gap);
    assert!(
        !s.ranges.contains_key(&1) && txt.starts_with("first line") && txt.ends_with("page 2 last")
    );

    s.press(&ls[0], 0, 3, Unit::Line);
    assert_eq!(s.text(get), "page 0 first line");

    let mut s = Selection::default();
    s.press(&ls[1], 1, 5, Unit::Char);
    s.all(ls[..3].iter().enumerate());
    s.unit = Unit::Char;
    s.extend(get, 2, 4);
    assert!(
        s.ranges.keys().copied().collect::<Vec<_>>() == [1, 2]
            && s.text(get).starts_with("1 first line")
    );

    let bare = |t: &str| {
        let g = (0..t.chars().count())
            .map(|i| [i as f32 * 10.0, 0.0, i as f32 * 10.0 + 10.0, 16.0])
            .collect();
        Rc::new(Layer::new(TextLayer::new(400.0, 600.0, t, g)))
    };
    let bare_ls = [bare("one"), bare("two")];
    let mut s = Selection::default();
    s.all(bare_ls.iter().enumerate());
    assert_eq!(s.text(|p| bare_ls.get(p)), "one\ntwo");
}

#[test]
fn queue_priority_caps_cancellation_stale_replies_zoom_and_budgets() {
    let d = doc(20);
    let mut q = queue(20);
    let w = want(4..8, 6);
    assert_eq!(q.pop(&d, &w).unwrap().page, 6);
    assert_eq!(
        drain(&mut q, &d, &w)
            .into_iter()
            .map(|r| r.0)
            .collect::<Vec<_>>(),
        [5, 7, 4, 8]
    );
    let caps = RenderCaps::default();
    let r = queue(1)
        .pop(
            &doc(1),
            &Want {
                width_px: 5000.0,
                ..want(0..1, 0)
            },
        )
        .unwrap();
    assert!(
        r.box_px[0] == caps.width_for(5000.0, 800.0 / 600.0)
            && (r.box_px[0] as u64) * (r.box_px[0] as u64 * 4 / 3) <= caps.max_pixels
    );

    // Off-screen cancel + cancelled failure dropped + failed page retries once on re-entry.
    let (mut d100, mut q) = (doc(100), queue(100));
    let started = q.pop(&d100, &want(0..3, 1)).unwrap();
    let far = want(60..63, 61);
    assert!(q.reconcile(&d100, &far) && q.take_cancelled() == [started.ticket]);
    assert_eq!(
        q.complete(&mut d100, started.ticket, PageReply::Failed),
        Landed::Dropped
    );
    assert!(!q.slots[started.page].failed);

    let (mut qf, mut d20, w0) = (queue(20), doc(20), want(0..1, 0));
    let r = qf.pop(&d20, &w0).unwrap();
    assert_eq!(
        qf.complete(&mut d20, r.ticket, PageReply::Failed),
        Landed::Shown
    );
    assert!(drain(&mut qf, &d20, &w0).iter().all(|r| r.0 != 0));
    qf.reconcile(&d20, &want(10..11, 10));
    qf.take_cancelled();
    assert!(qf.reconcile(&d20, &w0) && qf.pop(&d20, &w0).unwrap().page == 0);

    // Stale doc/zoom replies dropped; sharper image replaces; TextOnly never replaces image; rested zoom asks visible only.
    let (mut d3, mut q) = (doc(3), queue(3));
    let old = q.pop(&d3, &w0).unwrap();
    q.reset(3);
    assert_eq!(
        q.complete(&mut d3, old.ticket, reply(500, Some("x"))),
        Landed::Dropped
    );
    let a = q.pop(&d3, &w0).unwrap();
    let wider = Want {
        width_px: 900.0,
        ..w0.clone()
    };
    assert!(q.reconcile(&d3, &wider));
    let b = q.pop(&d3, &wider).unwrap();
    assert_eq!(
        q.complete(&mut d3, b.ticket, reply(900, Some("x"))),
        Landed::Shown
    );
    assert_eq!(
        q.complete(&mut d3, a.ticket, reply(500, Some("x"))),
        Landed::Dropped
    );
    q.complete(
        &mut d3,
        Ticket {
            kind: RenderKind::TextOnly,
            serial: b.ticket.serial + 1,
            ..b.ticket
        },
        reply(64, Some("x")),
    );
    assert_eq!(q.slots[0].held.map(|h| h.width), Some(900));

    let (mut d10, mut q, wv) = (doc(10), queue(10), want(2..5, 3));
    while let Some(r) = q.pop(&d10, &wv) {
        q.complete(&mut d10, r.ticket, reply(500, None));
    }
    let zooming = Want {
        width_px: 1000.0,
        settled: false,
        ..wv
    };
    assert!(q.pop(&d10, &zooming).is_none());
    let mut asked: Vec<_> = drain(
        &mut q,
        &d10,
        &Want {
            settled: true,
            ..zooming
        },
    )
    .into_iter()
    .map(|r| r.0)
    .collect();
    asked.sort();
    assert_eq!(asked, [2, 3, 4]);

    let asked = drain(
        &mut queue(6),
        &doc(6),
        &Want {
            text_lane: true,
            search: 1,
            ..want(2..3, 2)
        },
    );
    assert!(
        asked[..2] == [(2, RenderKind::Page), (3, RenderKind::Page)]
            && asked[2..].iter().all(|r| r.1 == RenderKind::TextOnly)
    );

    // Budgets drop far pages first, keep selected/visible/margin layers, and re-ask stripped layers.
    let mut q = rendered(10, &mut d10);
    (q.image_budget, q.text_budget) = (4 * 500 * 666 * 4, 0);
    assert!(
        q.enforce(&want(8..9, 8), |p| p == 0)
            && q.image_bytes() <= q.image_budget
            && q.slots[8].held.is_some()
            && q.slots[0].held.is_none()
            && q.slots[0].layer.is_some()
            && q.slots[1].layer.is_none()
    );
    assert_eq!(
        drain(&mut q, &d10, &want(2..4, 2))
            .into_iter()
            .map(|r| r.0)
            .collect::<Vec<_>>(),
        [2, 3, 4]
    );
}

#[test]
fn find_text_only_single_pass_index_state_and_active_hit_dedup() {
    let ls = layers(3);
    let mut f = Find::default();
    f.run("last", [(2, SearchSource::Layer(&ls[2]))].into_iter());
    assert!(
        !f.add(0, Some(SearchSource::Layer(&ls[0]))) && f.current_hit().map(|h| h.page) == Some(2)
    );
    assert_eq!(f.step(true).map(|h| h.page), Some(0));

    // TextOnly feeds find without storing image, upgrades on Page render, drops stale replies.
    let mut st = rendered_prefix(4, "no match here");
    st.find("needle");
    let r2 = st.pop().unwrap();
    assert_eq!((r2.page, r2.kind), (2, RenderKind::TextOnly));
    assert_eq!(
        st.complete(
            r2.ticket,
            PageReply::Text(Some(layer_of(&["found NEEDLE"])))
        ),
        Landed::Shown
    );
    assert!(
        st.held(2).is_none()
            && st.find_status()
                == Some(FindStatus {
                    current: Some(1),
                    total: 1
                })
            && st.selected_text() == "NEEDLE"
    );
    let r3 = st.pop().unwrap();
    assert_eq!(
        st.complete(r3.ticket, PageReply::Text(None)),
        Landed::Dropped
    );
    for (p, txt) in [(2, Some("found NEEDLE")), (3, None)] {
        st.set_visible(p..p + 1);
        let r = st.pop().unwrap();
        assert_eq!(st.complete(r.ticket, reply(500, txt)), Landed::Shown);
    }
    assert!(st.held(2).is_some());
    assert_eq!(
        st.complete(
            r3.ticket,
            PageReply::Text(Some(layer_of(&["stale NEEDLE"])))
        ),
        Landed::Dropped
    );
    assert_eq!(st.find_status().map(|s| s.total), Some(1));

    // Single-pass page_texts index finds unrendered pages, refines reveal on render, and handles failed/truncated indexes.
    let mut st = rendered_prefix(5, "intro text");
    st.find("treasure");
    assert!(st.needs_text_index());
    st.set_text_index_loading(Some("Loading…".into()));
    assert!(st.busy() == Some("Loading…") && st.pop().is_none());
    assert!(st.set_page_texts(
        vec![
            Some("intro text\n".into()),
            Some("intro text\n".into()),
            None,
            Some("line one\nline two\nfound TREASURE here\n".into()),
            Some("second treasure\n".into()),
        ],
        false
    ));
    assert!(
        !st.find_partial()
            && st.find_status()
                == Some(FindStatus {
                    current: Some(1),
                    total: 2
                })
            && st.reveal.map(|r| r.page) == Some(3)
            && st.flush(&mut Tx::default())
    );
    st.set_visible(3..4);
    let p3 = st.pop().unwrap();
    let p3_reply = PageReply::Rendered {
        width: 500,
        height: 666,
        rgba: vec![255; 500 * 666 * 4],
        text: Some(layer_of(&["line one", "line two", "found TREASURE here"])),
    };
    assert_eq!(st.complete(p3.ticket, p3_reply), Landed::Shown);
    assert!(
        st.selected_text() == "TREASURE" && st.reveal.is_some_and(|r| r.page == 3 && r.at[1] > 0.0)
    );

    let mut failed = rendered_prefix(4, "alpha");
    failed.find("alpha");
    failed.set_text_index_loading(Some("Loading…".into()));
    assert!(failed.set_text_index_failed() && failed.find_partial() && failed.pop().is_none());
    failed.set_visible(2..4);
    for _ in 0..2 {
        let r = failed.pop().unwrap();
        failed.complete(r.ticket, reply(500, Some("alpha")));
    }
    assert!(!failed.find_partial());

    let mut trunc = rendered_prefix(4, "intro");
    trunc.find("needle");
    trunc.set_text_index_loading(Some("Loading…".into()));
    assert!(
        trunc.set_page_texts(vec![Some("intro".into()), Some("needle".into())], true)
            && trunc.find_partial()
    );
    trunc.find_end();
    assert!(!trunc.find_partial());

    // Waking after idle, reopen zoom reset, row identity across zoom_gen, paint translucency, active hit dedup.
    let mut st = state(20);
    while let Some(r) = st.pop() {
        st.complete(r.ticket, reply(r.box_px[0], None));
    }
    let w = st.wake;
    assert!(st.set_visible(10..11) && st.wake == w + 1 && st.pop().is_some());
    st.set_level(2.0);
    st.open(doc(3));
    assert!(!st.apply_level_request(&mut Tx::default()) && st.level() == 1.0);

    let mut id_st = PdfState::new("preview-pdf");
    id_st.open(doc(3));
    let before = id_st.row_key(2);
    id_st.zoom_gen = id_st.zoom_gen.wrapping_add(5);
    assert!(
        before != id_st.row_key(2)
            && page_row_identity(&before).as_deref() == Some("preview-pdf-p2")
            && page_row_identity(&id_st.row_key(2)) == page_row_identity(&before)
            && page_row_identity("preview-pdf-pages").is_none()
    );

    let mut dark = Look::fallback(true);
    dark.fill.highlight = Color {
        r: 0.14,
        g: 0.30,
        b: 0.41,
        a: 1.0,
    };
    for look in [Look::fallback(false), dark] {
        let p = Paint::from_look(&look);
        assert!(p.hit.a > 0.0 && p.hit.a < 0.6 && p.selection.a > 0.0 && p.selection.a < 0.6);
    }

    struct Host {
        pdf: PdfState,
        look: Look,
    }
    let mut pdf = PdfState::new("pdf");
    pdf.set_searchable(true);
    pdf.open_with(
        PdfDocument::new(1, [400.0, 600.0]),
        0,
        reply(400, Some("alpha beta alpha")),
    );
    pdf.find("alpha");
    let mut rt = Runtime::new(
        Host {
            pdf,
            look: Look::fallback(false),
        },
        |s: &Host, cx| {
            PdfView::new(|h: &Host| &h.pdf, |h: &mut Host| &mut h.pdf).build(s, &s.look, cx)
        },
        (500.0, 700.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    rt.frame(0.016);
    let has = |suffix: &str| {
        rt.elements().into_iter().any(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|k| k == suffix || k.ends_with(&format!("/{suffix}")))
        })
    };
    assert!(has("sel-0") && !has("hit-0-0") && has("hit-1-0"));
}
