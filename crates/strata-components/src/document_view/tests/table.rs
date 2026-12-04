// SPDX-License-Identifier: MIT

use std::cmp::Ordering;
use std::sync::Arc;

use rune::{Cursor, Key, Mods, PhysicalInput, clipboard};

use super::super::table::selection::CellRange;
use super::super::table::sort::SortKey;
use super::*;

fn mid(r: [f32; 4]) -> (f32, f32) {
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}
fn click_el(rt: &mut Runtime<Host>, leaf: &str) {
    let at = mid(rect(rt, leaf));
    click(rt, at);
}
fn drag_els(rt: &mut Runtime<Host>, from: &str, to: &str) {
    let (a, b) = (mid(rect(rt, from)), mid(rect(rt, to)));
    drag(rt, a, b);
}
fn table_scroll_rect(rt: &Runtime<Host>, unit: usize) -> [f32; 4] {
    let (row, prefix) = (format!("doc-u{unit}"), format!("doc-u{unit}-tscroll-"));
    rt.elements()
        .into_iter()
        .find(|e| {
            e.path.split('/').any(|s| s == row)
                && e.path
                    .rsplit('/')
                    .next()
                    .is_some_and(|l| l.starts_with(&prefix))
        })
        .unwrap()
        .rect
}
fn table_with_cells(rows: Vec<Vec<Cell>>) -> Unit {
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
fn wide_table(tag: &str) -> Unit {
    let cols = [
        "Col1", "Col2", "Col3", "Col4", "Col5", "Col6", "Col7", "Col8",
    ];
    let row_a: Vec<String> = (0..8).map(|i| format!("{tag} zeta v{i}")).collect();
    let row_b: Vec<String> = (0..8).map(|i| format!("{tag} alpha v{i}")).collect();
    let (ra, rb): (Vec<&str>, Vec<&str>) = (
        row_a.iter().map(String::as_str).collect(),
        row_b.iter().map(String::as_str).collect(),
    );
    table(&[&cols, &ra, &rb])
}
fn header_click(rt: &mut Runtime<Host>, unit: usize, col: usize, shift: bool) {
    let r = rect(rt, &format!("doc-u{unit}/doc-u{unit}-th{col}"));
    if shift {
        rt.physical_input(PhysicalInput::Modifiers(Mods {
            shift: true,
            ..Mods::default()
        }));
    }
    click(rt, (r[0] + 12.0, r[1] + r[3] / 2.0));
    if shift {
        rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    }
    settle(rt);
}
fn has_sort_icon(rt: &Runtime<Host>, unit: usize, col: usize) -> bool {
    let header = format!("doc-u{unit}-th{col}");
    rt.elements()
        .into_iter()
        .any(|e| e.path.split('/').any(|s| s == header) && e.path.ends_with("/sort"))
}

#[test]
fn sort_order_secondary_sort_links_scroll_persistence_and_edge_cases() {
    // SortKey total order: finite < non-finite/text < empty; case-folding accents.
    let keys: Vec<SortKey> = [
        "-10", "-0", "0", "1", "10", "-inf", "inf", "NaN", "alpha", "é", "É", "", "   ",
    ]
    .iter()
    .map(|s| SortKey::new(s))
    .collect();
    assert!(
        matches!(SortKey::new("NaN"), SortKey::Text(_))
            && SortKey::new("é").compare(&SortKey::new("É")) == Ordering::Equal
    );
    assert!(
        SortKey::new("10").compare(&SortKey::new("NaN")) == Ordering::Less
            && SortKey::new("é").compare(&SortKey::new("")) == Ordering::Less
    );
    for a in &keys {
        for b in &keys {
            let ab = a.compare(b);
            assert_eq!(ab, b.compare(a).reverse());
            for c in &keys {
                if ab != Ordering::Greater && b.compare(c) != Ordering::Greater {
                    assert_ne!(a.compare(c), Ordering::Greater);
                }
            }
        }
    }

    // Opens sorted Asc on col 0, toggles 2-state Asc <-> Desc, preserves inline links.
    let unit = table_with_cells(vec![
        vec![Cell::header("Item"), Cell::header("Score")],
        vec![
            Cell::new("Beta").spans([Span::new(0..4, SpanStyle::Bold)]),
            Cell::new("10"),
        ],
        vec![
            Cell::new("alpha link").spans([Span::new(
                6..10,
                SpanStyle::Link("https://example.org/alpha".into()),
            )]),
            Cell::new("2"),
        ],
        vec![
            Cell::new("code_row").spans([Span::new(0..8, SpanStyle::Mono)]),
            Cell::new("-3"),
        ],
        vec![Cell::new("empty_score"), Cell::new("")],
        vec![Cell::new("Text score"), Cell::new("n/a")],
    ]);
    let mut rt = runtime(vec![unit]);
    assert_eq!(
        (rt.state.doc.table_sort(0), rt.state.doc.table_row_order(0)),
        (vec![(0, SortDir::Ascending)], Some(vec![2, 1, 3, 4, 5]))
    );
    assert!(has_sort_icon(&rt, 0, 0) && !has_sort_icon(&rt, 0, 1));
    header_click(&mut rt, 0, 1, false);
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![3, 2, 1, 5, 4]));
    assert!(!has_sort_icon(&rt, 0, 0) && has_sort_icon(&rt, 0, 1));
    let link = rt
        .elements()
        .into_iter()
        .find(|e| e.role == "link")
        .unwrap()
        .rect;
    click(&mut rt, mid(link));
    assert_eq!(
        rt.state.intents,
        [DocumentIntent::OpenLink("https://example.org/alpha".into())]
    );
    header_click(&mut rt, 0, 1, false);
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![4, 5, 1, 2, 3]));

    // Shift-click secondary sort cycles Asc -> Desc -> removed and survives scroll virtualization.
    let mut units = vec![table(&[
        &["name", "group", "score"],
        &["b", "1", "20"],
        &["a", "1", "10"],
        &["A", "1", "5"],
        &["a", "2", "15"],
        &["b", "2", "1"],
    ])];
    units.extend((0..80).map(|i| Unit::new(UnitKind::Paragraph, format!("Spacer {i}"))));
    let mut rt = runtime(units);
    header_click(&mut rt, 0, 1, false);
    header_click(&mut rt, 0, 0, true);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(1, SortDir::Ascending), (0, SortDir::Descending)]
    );
    header_click(&mut rt, 0, 0, true);
    assert_eq!(rt.state.doc.table_sort(0), [(1, SortDir::Ascending)]);
    let expected = (rt.state.doc.table_sort(0), rt.state.doc.table_row_order(0));
    rt.update(|h, tx| h.doc.scroll_to_edge(true, tx));
    settle(&mut rt);
    assert!(!rt.state.doc.visible.contains(&0));
    rt.update(|h, tx| h.doc.scroll_to_edge(false, tx));
    settle(&mut rt);
    assert_eq!(
        (rt.state.doc.table_sort(0), rt.state.doc.table_row_order(0)),
        expected
    );

    // Empty, header-only, headerless, and ragged tables sort cleanly alongside active find.
    let mut rt = runtime(vec![
        Unit::new(UnitKind::Paragraph, "First needle."),
        table_with_cells(Vec::new()),
        table(&[&["OnlyA", "OnlyB"]]),
        table_with_cells(vec![
            vec![Cell::new("b"), Cell::new("2")],
            vec![Cell::new("a"), Cell::new("1")],
        ]),
        table_with_cells(vec![
            vec![Cell::header("H1"), Cell::header("H2")],
            vec![Cell::new("r1"), Cell::new("20"), Cell::new("extra")],
            vec![Cell::new("r2")],
            vec![Cell::new("r3"), Cell::new("5"), Cell::new("alpha")],
        ]),
        Unit::new(UnitKind::Paragraph, "Second needle."),
    ]);
    rt.update(|h, tx| {
        h.doc.find("needle");
        h.doc.flush(tx);
    });
    settle(&mut rt);
    header_click(&mut rt, 2, 0, false);
    header_click(&mut rt, 3, 1, false);
    header_click(&mut rt, 4, 2, false);
    assert_eq!(
        (
            rt.state.doc.table_row_order(2),
            rt.state.doc.table_row_order(3),
            rt.state.doc.table_row_order(4)
        ),
        (Some(vec![]), Some(vec![1, 0]), Some(vec![3, 1, 2]))
    );
    rt.update(|h, tx| {
        h.doc.find_step(true);
        h.doc.flush(tx);
    });
    settle(&mut rt);
    assert_eq!(rt.selected_text().as_deref(), Some("needle"));
}

#[test]
fn sorted_copy_rectangular_selection_resize_handles_and_document_swap_reset() {
    let mut rt = runtime_sized(
        doc(vec![
            Unit::new(UnitKind::Paragraph, "Intro"),
            table(&[
                &["Name", "Role", "Score"],
                &["Zebra", "Lead", "30"],
                &["Alpha", "Dev", "10"],
                &["Middle", "", "20"],
                &["Beta", "QA", "15"],
            ]),
            Unit::new(UnitKind::Paragraph, "Outro"),
        ]),
        None,
        (700.0, 500.0),
        true,
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let intro = rect(&rt, "doc-u0/t");
    click(&mut rt, (intro[0] + 2.0, intro[1] + intro[3] / 2.0));
    command(&mut rt, 'a');
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some(
            "Intro\nName\tRole\tScore\nAlpha\tDev\t10\nBeta\tQA\t15\nMiddle\t\t20\nZebra\tLead\t30\nOutro\n"
        )
    );

    // Rectangular drag preserves empty-cell tabs; resort clears; Shift+click extends; Escape & outside drag clear.
    drag_els(&mut rt, "doc-u1/r1c1", "doc-u1/r2c2");
    assert_eq!(
        rt.state.doc.table_selected_range(1),
        Some(CellRange {
            top: 1,
            left: 1,
            bottom: 2,
            right: 2
        })
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("QA\t15\n\t20")
    );
    header_click(&mut rt, 1, 0, false);
    assert_eq!(rt.state.doc.table_selected_range(1), None);
    click_el(&mut rt, "doc-u1/r0c0");
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    click_el(&mut rt, "doc-u1/r2c1");
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    settle(&mut rt);
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("Zebra\tLead\nMiddle\t\nBeta\tQA")
    );
    send_key(&mut rt, Key::Escape, Mods::default());
    assert_eq!(rt.state.doc.table_selected_range(1), None);

    // Resize handle cursor, Escape cancel, floor clamp, persistence across sort, double-click autofit, and document swap reset.
    let mut rt = runtime(vec![
        wide_table("first"),
        table(&[&["A", "B"], &["1", "2"]]),
    ]);
    let initial = rt.state.doc.table_column_widths(0).unwrap();
    let h0 = mid(rect(&rt, "doc-u0/doc-u0-th0-resize"));
    rt.pointer_move(h0.0, h0.1);
    settle(&mut rt);
    assert_eq!(rt.cursor(), Cursor::ResizeColumn);
    rt.pointer_down(h0.0, h0.1);
    rt.pointer_move(h0.0 + 45.0, h0.1);
    send_key(&mut rt, Key::Escape, Mods::default());
    rt.pointer_up(h0.0 + 45.0, h0.1);
    settle(&mut rt);
    assert!(!rt.state.doc.table_is_manually_sized(0));

    let h_last = mid(rect(&rt, "doc-u0/doc-u0-th2-resize"));
    drag(&mut rt, h_last, (h_last.0 - 500.0, h_last.1));
    assert_eq!(
        rt.state.doc.table_column_widths(0).unwrap()[2],
        TABLE_MIN_WIDTH
    );
    let h0 = mid(rect(&rt, "doc-u0/doc-u0-th0-resize"));
    drag(&mut rt, h0, (h0.0 + 70.0, h0.1));
    let widened = rt.state.doc.table_column_widths(0).unwrap();
    assert_eq!(widened[0], initial[0] + 70.0);
    header_click(&mut rt, 0, 0, false);
    assert_eq!(rt.state.doc.table_column_widths(0).unwrap(), widened);
    let h0 = mid(rect(&rt, "doc-u0/doc-u0-th0-resize"));
    click(&mut rt, h0);
    click(&mut rt, h0);
    assert!(rt.state.doc.table_column_widths(0).unwrap()[0] < widened[0]);

    assert!(
        rt.state.doc.table_bar(0).unwrap().overflows()
            && !rt.state.doc.table_bar(1).unwrap().overflows()
    );
    let at = mid(table_scroll_rect(&rt, 0));
    rt.wheel_xy(at.0, at.1, -180.0, 0.0);
    settle(&mut rt);
    assert!(rt.state.doc.table_bar(0).unwrap().offset()[0] > 0.0);
    rt.update(|h, _| {
        h.doc
            .set_document(Arc::new(Document::new(vec![wide_table("second")])))
    });
    settle(&mut rt);
    assert_eq!(
        (
            rt.state.doc.table_sort(0),
            rt.state.doc.table_is_manually_sized(0),
            rt.state.doc.table_bar(0).unwrap().offset()[0]
        ),
        (vec![(0, SortDir::Ascending)], false, 0.0)
    );
}

#[test]
fn virtualized_table_sticky_headers_selection_resort_and_scrolled_drag_copy() {
    let mut rows = Vec::with_capacity(201);
    rows.push((0..6).map(|c| Cell::header(format!("Col{c}"))).collect());
    for i in (0..200).rev() {
        rows.push(
            (0..6)
                .map(|c| Cell::new(format!("c{c}-{i:03}-wide-val")))
                .collect(),
        );
    }
    let mut rt = runtime_sized(
        doc(vec![table_with_cells(rows)]),
        None,
        (700.0, 500.0),
        true,
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    let vp = table_scroll_rect(&rt, 0);
    assert!(vp[3] <= 401.0 && rt.state.doc.table_vbar(0).unwrap().overflows());
    let mounted = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.key.filter(|k| k.starts_with("doc-u0-tr")))
            .collect::<Vec<_>>()
    };
    assert!(mounted(&rt).len() < 80 && !mounted(&rt).iter().any(|k| k == "doc-u0-tr199"));

    // Ctrl+A selects whole 201-line table; vertical & horizontal scroll keep sticky header synced and drag-copy exact.
    rt.update(|_, tx| tx.focus("doc", true));
    settle(&mut rt);
    command(&mut rt, 'a');
    command(&mut rt, 'c');
    assert!(
        rt.state.doc.selects_whole(rt.selection().as_ref())
            && clip.text().unwrap().lines().count() == 201
    );

    let header_before = rect(&rt, "doc-u0/doc-u0-th0");
    let at = mid(vp);
    for _ in 0..8 {
        rt.wheel_xy(at.0, at.1, 0.0, -300.0);
        settle(&mut rt);
    }
    assert!(
        rt.state.doc.table_vbar(0).unwrap().offset()[1] > 100.0
            && !mounted(&rt).iter().any(|k| k == "doc-u0-tr0")
    );
    assert!((rect(&rt, "doc-u0/doc-u0-th0")[1] - header_before[1]).abs() <= 0.5);

    let dr_a = rt
        .elements()
        .into_iter()
        .find_map(|e| {
            let dr = e
                .key
                .as_deref()?
                .strip_prefix("doc-u0-tr")?
                .parse::<usize>()
                .ok()?;
            (e.rect[1] >= vp[1] + 20.0 && e.rect[1] + e.rect[3] <= vp[1] + vp[3] - 20.0)
                .then_some(dr)
        })
        .unwrap();
    let dr_b = dr_a + 1;
    drag_els(
        &mut rt,
        &format!("doc-u0/r{dr_a}c0"),
        &format!("doc-u0/r{dr_b}c1"),
    );
    command(&mut rt, 'c');
    assert_eq!(clip.text().as_deref().map(String::as_str), Some(format!("c0-{dr_a:03}-wide-val\tc1-{dr_a:03}-wide-val\nc0-{dr_b:03}-wide-val\tc1-{dr_b:03}-wide-val").as_str()));

    for _ in 0..4 {
        rt.wheel_xy(at.0, at.1, -240.0, 0.0);
        settle(&mut rt);
    }
    let sx = rt.state.doc.table_bar(0).unwrap().offset()[0];
    let header_after = rect(&rt, "doc-u0/doc-u0-th0");
    assert!(sx > 50.0 && (header_before[0] - header_after[0] - sx).abs() <= 2.0);
    drag_els(
        &mut rt,
        &format!("doc-u0/r{dr_a}c4"),
        &format!("doc-u0/r{dr_b}c5"),
    );
    command(&mut rt, 'c');
    assert_eq!(clip.text().as_deref().map(String::as_str), Some(format!("c4-{dr_a:03}-wide-val\tc5-{dr_a:03}-wide-val\nc4-{dr_b:03}-wide-val\tc5-{dr_b:03}-wide-val").as_str()));

    rt.wheel_xy(at.0, at.1, 1000.0, 0.0);
    settle(&mut rt);
    header_click(&mut rt, 0, 0, false);
    assert_eq!(
        (
            rt.state.doc.table_sort(0),
            rt.state.doc.table_row_order(0).unwrap()[0],
            rt.state.doc.table_vbar(0).unwrap().offset()[1]
        ),
        (vec![(0, SortDir::Descending)], 1, 0.0)
    );
}
