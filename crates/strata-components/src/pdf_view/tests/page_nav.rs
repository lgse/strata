// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, Tx};
use strata_kit::look::Look;

use super::super::{PdfDocument, PdfIntent, PdfState, PdfView};

struct Host {
    pdf: PdfState,
    look: Look,
    intents: Vec<PdfIntent>,
}

fn mount(pdf: PdfState) -> Runtime<Host> {
    let mut rt = Runtime::new(
        Host {
            pdf,
            look: Look::fallback(false),
            intents: Vec::new(),
        },
        |h: &Host, cx: &mut Cx<Host>| -> El {
            PdfView::new(|h: &Host| &h.pdf, |h: &mut Host| &mut h.pdf)
                .on_intent(|h: &mut Host, intent, _| h.intents.push(intent))
                .build(h, &h.look, cx)
        },
        (500.0, 700.0),
        Env::new(false, 1.0),
    );
    rt.poll = Some(|h: &mut Host, t: f64, tx: &mut Tx| h.pdf.tick(t) | h.pdf.flush(tx));
    settle(&mut rt);
    rt
}

fn runtime(pages: usize) -> Runtime<Host> {
    let mut pdf = PdfState::new("pdf");
    pdf.open(PdfDocument::new(pages, [600.0, 800.0]));
    mount(pdf)
}
fn settle(rt: &mut Runtime<Host>) {
    for _ in 0..8 {
        rt.frame(0.016);
    }
}
fn el_by_key(rt: &Runtime<Host>, key: &str) -> Option<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}
fn focused_key(rt: &Runtime<Host>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key)
}
fn center(rt: &Runtime<Host>, key: &str) -> (f32, f32) {
    let [x, y, w, h] = el_by_key(rt, key).unwrap().visible;
    (x + w / 2.0, y + h / 2.0)
}
fn click_key(rt: &mut Runtime<Host>, key: &str) {
    let (x, y) = center(rt, key);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}
fn press(rt: &mut Runtime<Host>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    settle(rt);
}
fn type_str(rt: &mut Runtime<Host>, text: &str) {
    for ch in text.chars() {
        rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    settle(rt);
}

fn drag_y(rt: &mut Runtime<Host>, x: f32, y: f32, dy: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x, y + dy);
    rt.pointer_up(x, y + dy);
    settle(rt);
}
fn focus(rt: &mut Runtime<Host>, key: &'static str, kb: bool) {
    rt.update(|_, tx| tx.focus(key, kb));
    settle(rt);
}

#[test]
fn page_nav_visibility_buttons_input_jumps_hold_and_pill_isolation() {
    // Hidden on 1-page PDF; prev/next boundary disable states on 3-page PDF.
    assert!(el_by_key(&runtime(1), "pdf-page-nav").is_none());
    let mut rt3 = runtime(3);
    assert!(
        !el_by_key(&rt3, "pdf-page-prev").unwrap().focusable
            && el_by_key(&rt3, "pdf-page-next").unwrap().focusable
    );
    click_key(&mut rt3, "pdf-page-next");
    assert_eq!(
        (
            rt3.state.pdf.current_page(),
            rt3.state.pdf.page_input_text()
        ),
        (1, "2")
    );
    click_key(&mut rt3, "pdf-page-next");
    assert!(!el_by_key(&rt3, "pdf-page-next").unwrap().focusable);
    click_key(&mut rt3, "pdf-page-prev");
    assert_eq!(rt3.state.pdf.current_page(), 1);

    // Input jumps, clamping, invalid/Escape revert without Leave, and pre-layout jump.
    let mut rt = runtime(10);
    for (via_click, input, want_page, want_text) in [
        (false, "6", 5, "6"),
        (true, "999", 9, "10"),
        (false, "0", 0, "1"),
    ] {
        if via_click {
            click_key(&mut rt, "pdf-page-input");
        } else {
            focus(&mut rt, "pdf-page-input", true);
        }
        type_str(&mut rt, input);
        press(&mut rt, Key::Enter);
        assert!(
            rt.state.pdf.current_page() == want_page
                && rt.state.pdf.page_input_text() == want_text
                && focused_key(&rt).as_deref() == Some("pdf")
                && rt.state.pdf.visible().contains(&want_page)
        );
    }
    rt.update(|h, tx| {
        h.pdf.jump_to_page(3, tx);
    });
    settle(&mut rt);
    focus(&mut rt, "pdf-page-input", true);
    type_str(&mut rt, "abc");
    press(&mut rt, Key::Left);
    press(&mut rt, Key::Escape);
    assert!(
        rt.state.pdf.current_page() == 3
            && rt.state.pdf.page_input_text() == "4"
            && focused_key(&rt).as_deref() == Some("pdf")
            && rt.state.intents.is_empty()
    );

    // Scroll sync, held field preserves uncommitted text/selection across blur, pill isolates drag & right-click, ContextMenu works.
    rt.update(|_, tx| tx.scroll_to_y("pdf-scroll", f32::MAX));
    settle(&mut rt);
    assert_eq!(
        (rt.state.pdf.current_page(), rt.state.pdf.page_input_text()),
        (9, "10")
    );
    focus(&mut rt, "pdf-page-input", true);
    type_str(&mut rt, "12");
    rt.update(|h, tx| {
        h.pdf.page_nav.edit.set_selection(0, 1);
        h.pdf.hold_page_input(true);
        tx.focus("pdf", false);
    });
    settle(&mut rt);
    assert_eq!(rt.state.pdf.page_input_text(), "12");
    focus(&mut rt, "pdf-page-input", false);
    assert_eq!(rt.state.pdf.page_nav.edit.range(), (0, 1));
    rt.update(|h, tx| {
        h.pdf.hold_page_input(false);
        tx.focus("pdf", false);
    });
    settle(&mut rt);
    assert_eq!(rt.state.pdf.page_input_text(), "10");

    let offset = rt.state.pdf.scroll_offset();
    let (px, py) = center(&rt, "pdf-page-total");
    drag_y(&mut rt, px, py, 120.0);
    rt.secondary_down(px, py);
    rt.secondary_up(px, py);
    settle(&mut rt);
    assert!((rt.state.pdf.scroll_offset() - offset).abs() < 0.5 && rt.state.intents.is_empty());

    let nav = el_by_key(&rt, "pdf-page-nav").unwrap().visible;
    drag_y(
        &mut rt,
        (nav[0] / 2.0).max(10.0),
        nav[1] + nav[3] / 2.0,
        120.0,
    );
    assert!(rt.state.pdf.scroll_offset() < offset - 50.0);
    focus(&mut rt, "pdf", true);
    press(&mut rt, Key::ContextMenu);
    assert!(
        rt.state
            .intents
            .iter()
            .any(|i| matches!(i, PdfIntent::ContextMenu(_)))
    );

    let mut pre = PdfState::new("pdf");
    pre.open(PdfDocument::new(10, [600.0, 800.0]));
    assert!(pre.jump_to_page(6, &mut Tx::default()));
    let rt_pre = mount(pre);
    assert!(rt_pre.state.pdf.visible().contains(&6) && rt_pre.state.pdf.current_page() == 6);
}
