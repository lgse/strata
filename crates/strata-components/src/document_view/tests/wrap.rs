// SPDX-License-Identifier: MIT

use rune::Runtime;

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
fn find_key(rt: &Runtime<Host>, key: &str) -> Option<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}

#[test]
fn unwrapped_rows_share_horizontal_scroll_and_virtualized_rows_overflow() {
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
