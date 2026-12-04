// SPDX-License-Identifier: MIT

use rune::{Env, Runtime, col, text};
use strata_kit::look::Look;

use super::*;

fn sized(units: Vec<Unit>, size: (f32, f32)) -> Runtime<Host> {
    runtime_sized(doc(units), None, size, false)
}
fn find_el(rt: &Runtime<Host>, row_leaf: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| is(&e.path, row_leaf))
        .unwrap()
}
fn find_role(rt: &Runtime<Host>, row_key: &str, role: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.role == role && e.path.split('/').any(|s| s == row_key))
        .unwrap()
}
fn find_key(rt: &Runtime<Host>, key: &str) -> Option<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}

#[test]
fn wrapped_overlong_tokens_word_boundaries_and_unwrapped_shared_horizontal_scroll() {
    // Overlong code & URL tokens break within container bounds; normal prose matches word-boundary `.wrap()`.
    let rt = sized(
        vec![
            code_unit(Some("rust"), format!("fn {}() {{}}", "a".repeat(100))),
            Unit::new(
                UnitKind::Paragraph,
                format!("https://example.com/{}", "segment".repeat(18)),
            ),
            code_unit(None, "short"),
            Unit::new(UnitKind::Paragraph, "short"),
        ],
        (350.0, 600.0),
    );
    let panel = find_role(&rt, "doc-u0", "code");
    let code_t = find_el(&rt, "doc-u0/t");
    let [cw, ch] = code_t.text_size.unwrap();
    assert!(
        panel.clips
            && panel.rect[0] + panel.rect[2] <= 350.5
            && cw <= panel.rect[2] + 0.5
            && ch > find_el(&rt, "doc-u2/t").text_size.unwrap()[1] * 1.5
    );
    let para = find_role(&rt, "doc-u1", "paragraph");
    let [pw, ph] = find_el(&rt, "doc-u1/t").text_size.unwrap();
    assert!(pw <= para.rect[2] + 0.5 && ph > find_el(&rt, "doc-u3/t").text_size.unwrap()[1] * 1.5);

    let prose = "hello world acknowledgements";
    let rt = sized(vec![Unit::new(UnitKind::Paragraph, prose)], (200.0, 400.0));
    let width = find_role(&rt, "doc-u0", "paragraph").rect[2];
    let doc_size = find_el(&rt, "doc-u0/t").text_size.unwrap();
    let font = Look::fallback(false).kit.ty.body;
    let mut ref_rt = Runtime::new(
        (width, prose, font),
        |&(w, p, f), _| col().w(w).child(text(p).key("ref").font(f).wrap().w_full()),
        (width, 400.0),
        Env::new(false, 1.0),
    );
    ref_rt.frame(0.0);
    let ref_size = ref_rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("ref"))
        .unwrap()
        .text_size
        .unwrap();
    assert!((doc_size[0] - ref_size[0]).abs() <= 0.5 && (doc_size[1] - ref_size[1]).abs() <= 0.5);

    // Wide viewport centers wrapped prose and left-aligns all row kinds when unwrapped.
    let mut rt = sized(
        vec![
            Unit::new(UnitKind::Heading(1), "Wide heading"),
            Unit::new(UnitKind::Paragraph, "Prose paragraph."),
            Unit::new(UnitKind::Quote, "Quoted line."),
            code_unit(Some("rust"), "let left_aligned = true;"),
            table(&[&["Col A", "Col B"], &["val 1", "val 2"]]),
        ],
        (1600.0, 700.0),
    );
    let wrapped_x = find_el(&rt, "doc-u1/t").rect[0];
    assert!(wrapped_x > 150.0 && find_key(&rt, "doc-sideways").is_none());
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);
    let px = find_el(&rt, "doc-u1/t").rect[0];
    assert!(
        px < wrapped_x - 100.0
            && (find_role(&rt, "doc-u3", "code").rect[0] - px).abs() <= 0.5
            && (find_key(&rt, "doc-u4-table").unwrap().rect[0] - px).abs() <= 0.5
    );

    // Shared xy scroll across prose/code/quote; wheel + scrollbar pan together; re-wrapping resets horizontal offset.
    let mut rt = sized(
        vec![
            code_unit(Some("rust"), format!("fn {}() {{}}", "a".repeat(100))),
            Unit::new(
                UnitKind::Paragraph,
                format!("https://example.com/{}", "segment".repeat(18)),
            ),
            Unit::new(UnitKind::Quote, format!("Quote: {}", "word ".repeat(35))),
        ],
        (400.0, 400.0),
    );
    assert_eq!(
        find_key(&rt, "doc-scroll").unwrap().scroll_axes,
        [false, true]
    );
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);
    let vp = find_key(&rt, "doc-scroll").unwrap();
    assert!(
        vp.scroll_axes == [true, true]
            && find_key(&rt, "doc-sideways").is_some()
            && rt.state.doc.sideways_bar().overflows()
    );
    let (ct0, pt0) = (find_el(&rt, "doc-u0/t"), find_el(&rt, "doc-u1/t"));
    assert!(!ct0.wrap && !pt0.wrap);
    let mid = (vp.rect[0] + vp.rect[2] / 2.0, vp.rect[1] + vp.rect[3] / 2.0);
    rt.wheel_xy(mid.0, mid.1, -150.0, 0.0);
    settle(&mut rt);
    let (dx0, dx1) = (
        ct0.rect[0] - find_el(&rt, "doc-u0/t").rect[0],
        pt0.rect[0] - find_el(&rt, "doc-u1/t").rect[0],
    );
    assert!(dx0 > 10.0 && (dx0 - dx1).abs() <= 0.5);
    rt.update(|h, _| h.doc.set_wrap(Some(true)));
    settle(&mut rt);
    assert!(
        find_key(&rt, "doc-scroll").unwrap().scroll_axes == [false, true]
            && rt.state.doc.scroll_pos().offset[0] == 0.0
    );

    // Off-screen wide virtualized row still triggers horizontal scrollbar before scrolling down.
    let mut far: Vec<Unit> = (0..40)
        .map(|i| Unit::new(UnitKind::Paragraph, format!("Short {i}")))
        .collect();
    far.push(code_unit(
        None,
        format!("const FAR: &str = \"{}\";", "w".repeat(120)),
    ));
    let mut rt = sized(far, (360.0, 260.0));
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);
    assert!(rt.state.doc.sideways_bar().overflows() && rt.state.doc.scroll_pos().max[0] > 100.0);
}
