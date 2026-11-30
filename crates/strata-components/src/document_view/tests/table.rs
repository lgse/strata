// SPDX-License-Identifier: MIT

use std::cmp::Ordering;
use std::sync::Arc;

use rune::{Cursor, Key, KeyEvent, Mods, PhysicalInput, Runtime, clipboard};

use super::super::table::selection::CellRange;
use super::super::table::sort::SortKey;
use super::*;

fn mid(r: [f32; 4]) -> (f32, f32) {
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}

fn table_scroll_rect(rt: &Runtime<Host>, unit: usize) -> [f32; 4] {
    let row = format!("doc-u{unit}");
    let prefix = format!("{row}-tscroll-");
    rt.elements()
        .into_iter()
        .find(|e| {
            e.path.split('/').any(|s| s == row)
                && e.path
                    .rsplit('/')
                    .next()
                    .is_some_and(|leaf| leaf.starts_with(&prefix))
        })
        .unwrap_or_else(|| panic!("no table scroll viewport for unit {unit}"))
        .rect
}

fn wide_table(tag: &str) -> Unit {
    let row_a = [
        format!("{tag} zeta alpha"),
        format!("{tag} value beta"),
        format!("{tag} value gamma"),
        format!("{tag} value delta"),
        format!("{tag} value epsilon"),
        format!("{tag} value zeta"),
        format!("{tag} value eta"),
        format!("{tag} value theta"),
    ];
    let row_b = [
        format!("{tag} alpha one"),
        format!("{tag} second two"),
        format!("{tag} third three"),
        format!("{tag} fourth four"),
        format!("{tag} fifth five"),
        format!("{tag} sixth six"),
        format!("{tag} seventh seven"),
        format!("{tag} eighth eight"),
    ];
    let refs_a: Vec<&str> = row_a.iter().map(String::as_str).collect();
    let refs_b: Vec<&str> = row_b.iter().map(String::as_str).collect();
    table(&[
        &[
            "Col1", "Col2", "Col3", "Col4", "Col5", "Col6", "Col7", "Col8",
        ],
        &refs_a,
        &refs_b,
    ])
}

fn header_click(rt: &mut Runtime<Host>, unit: usize, col: usize) {
    let r = rect(rt, &format!("doc-u{unit}/doc-u{unit}-th{col}"));
    // Click near the left-center of the header, clear of the trailing resize handle.
    click(rt, (r[0] + 12.0, r[1] + r[3] / 2.0));
    settle(rt);
}

fn shift_header_click(rt: &mut Runtime<Host>, unit: usize, col: usize) {
    let r = rect(rt, &format!("doc-u{unit}/doc-u{unit}-th{col}"));
    let at = (r[0] + 12.0, r[1] + r[3] / 2.0);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    click(rt, at);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    settle(rt);
}

fn has_sort_icon(rt: &Runtime<Host>, unit: usize, col: usize) -> bool {
    let header = format!("doc-u{unit}-th{col}");
    rt.elements()
        .into_iter()
        .any(|e| e.path.split('/').any(|s| s == header) && e.path.ends_with("/sort"))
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

#[test]
fn opens_sorted_ascending_on_column_zero_and_toggles_asc_desc() {
    let unit = table_with_cells(vec![
        vec![Cell::header("Item"), Cell::header("Score")],
        vec![
            Cell::new("Beta item").spans([Span::new(0..4, SpanStyle::Bold)]),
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
        vec![
            Cell::new("empty_score").spans([Span::new(0..5, SpanStyle::Strike)]),
            Cell::new(""),
        ],
        vec![
            Cell::new("Text score").spans([Span::new(0..4, SpanStyle::Italic)]),
            Cell::new("n/a"),
        ],
    ]);
    let mut rt = runtime(vec![unit]);

    // Embedded tables open sorted ascending on column 0 with a sort indicator on column 0.
    assert_eq!(rt.state.doc.table_sort(0), [(0, SortDir::Ascending)]);
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![2, 1, 3, 4, 5]));
    assert!(has_sort_icon(&rt, 0, 0));
    assert!(!has_sort_icon(&rt, 0, 1));

    // 1st click on Score -> ascending: numbers (-3, 2, 10) < text ("n/a") < empty ("").
    header_click(&mut rt, 0, 1);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(1, SortDir::Ascending), (0, SortDir::Ascending)]
    );
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![3, 2, 1, 5, 4]));
    assert!(!has_sort_icon(&rt, 0, 0));
    assert!(has_sort_icon(&rt, 0, 1));

    // Inline link inside a sorted row stays intact and clickable.
    let link = rt
        .elements()
        .into_iter()
        .find(|e| e.role == "link")
        .expect("inline link inside sorted table cell")
        .rect;
    click(&mut rt, mid(link));
    assert_eq!(
        rt.state.intents,
        [DocumentIntent::OpenLink("https://example.org/alpha".into())]
    );

    // 2nd click on Score -> descending: empty, text, 10, 2, -3.
    header_click(&mut rt, 0, 1);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(1, SortDir::Descending), (0, SortDir::Ascending)]
    );
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![4, 5, 1, 2, 3]));
    assert!(has_sort_icon(&rt, 0, 1));

    // 3rd click on Score -> toggles back to ascending (2-state Asc <-> Desc, never unsorted).
    header_click(&mut rt, 0, 1);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(1, SortDir::Ascending), (0, SortDir::Ascending)]
    );
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![3, 2, 1, 5, 4]));
    assert!(has_sort_icon(&rt, 0, 1));
}

#[test]
fn secondary_sort_preserves_ties_on_click_and_shift_click() {
    let unit = table(&[
        &["name", "group"],
        &["b", "1"],
        &["a", "1"],
        &["A", "1"],
        &["a", "2"],
        &["b", "2"],
    ]);
    let mut rt = runtime(vec![unit]);

    // Starts ascending on column 0 (name); clicking group makes group primary asc, name asc tie-breaker.
    assert_eq!(rt.state.doc.table_sort(0), [(0, SortDir::Ascending)]);
    header_click(&mut rt, 0, 1);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(1, SortDir::Ascending), (0, SortDir::Ascending)]
    );
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![2, 3, 1, 4, 5]));

    // Flip group to descending -> ties still ascending by name (a, A, b) and stable.
    header_click(&mut rt, 0, 1);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(1, SortDir::Descending), (0, SortDir::Ascending)]
    );
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![4, 5, 2, 3, 1]));

    // 3rd click on primary group -> toggles back to ascending, keeping secondary name asc.
    header_click(&mut rt, 0, 1);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(1, SortDir::Ascending), (0, SortDir::Ascending)]
    );
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![2, 3, 1, 4, 5]));

    // Shift-click on secondary column 0 cycles Asc -> Desc -> removed -> Asc.
    shift_header_click(&mut rt, 0, 0);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(1, SortDir::Ascending), (0, SortDir::Descending)]
    );
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![1, 2, 3, 5, 4]));

    shift_header_click(&mut rt, 0, 0);
    assert_eq!(rt.state.doc.table_sort(0), [(1, SortDir::Ascending)]);

    shift_header_click(&mut rt, 0, 0);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(1, SortDir::Ascending), (0, SortDir::Ascending)]
    );
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![2, 3, 1, 4, 5]));
}

#[test]
fn copy_outputs_sorted_rows_for_ctrl_a_cross_block_and_cell_selection() {
    let mut rt = runtime(vec![
        Unit::new(UnitKind::Paragraph, "Intro line"),
        table(&[
            &["Name", "Val"],
            &["zeta", "30"],
            &["alpha", "5"],
            &["mid", "12"],
        ]),
        Unit::new(UnitKind::Paragraph, "Outro line"),
    ]);
    rt.poll = Some(host_poll);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    // Sort by Val ascending: alpha (5), mid (12), zeta (30).
    header_click(&mut rt, 1, 1);
    let expected_asc = "Intro line\nName\tVal\nalpha\t5\nmid\t12\nzeta\t30\nOutro line\n";

    // Ctrl+A -> Ctrl+C copies the whole document with sorted table rows.
    let intro = rect(&rt, "doc-u0/t");
    click(&mut rt, (intro[0] + 2.0, intro[1] + intro[3] / 2.0));
    command(&mut rt, 'a');
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some(expected_asc)
    );

    // Cross-block drag from Intro to Outro also copies the sorted table rows.
    let intro = rect(&rt, "doc-u0/t");
    let outro = rect(&rt, "doc-u2/t");
    drag(
        &mut rt,
        (intro[0] + 1.0, intro[1] + intro[3] / 2.0),
        (outro[0] + outro[2] - 1.0, outro[1] + outro[3] / 2.0),
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some(expected_asc)
    );

    // Drag across the first two sorted body rows (alpha 5, mid 12) copies displayed order.
    let first_cell = rect(&rt, "doc-u1/r0c0");
    let second_row_val = rect(&rt, "doc-u1/r1c1");
    drag(
        &mut rt,
        (first_cell[0] + 1.0, first_cell[1] + first_cell[3] / 2.0),
        (
            second_row_val[0] + second_row_val[2] - 1.0,
            second_row_val[1] + second_row_val[3] / 2.0,
        ),
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("alpha\t5\nmid\t12")
    );

    // Re-sorting clears the active selection and updates copy_all to descending order.
    header_click(&mut rt, 1, 1);
    assert_eq!(rt.selected_text(), None);
    assert_eq!(
        rt.state.doc.copy_all(),
        "Intro line\nName\tVal\nzeta\t30\nmid\t12\nalpha\t5\nOutro line\n"
    );
}

#[test]
fn dragging_resize_handle_clamps_persists_across_sort_and_double_click_autofits() {
    let unit = table(&[
        &["Name", "Kind", "Notes"],
        &["zebra", "file", "short"],
        &["apple", "dir", "also short"],
    ]);
    let mut rt = runtime(vec![unit]);

    let initial = rt
        .state
        .doc
        .table_column_widths(0)
        .expect("initial column widths");
    assert_eq!(initial.len(), 3);

    // Hovering a resize handle switches cursor to ResizeColumn.
    let handle0 = mid(rect(&rt, "doc-u0/doc-u0-th0-resize"));
    rt.pointer_move(handle0.0, handle0.1);
    settle(&mut rt);
    assert_eq!(rt.cursor(), Cursor::ResizeColumn);

    // Zero-delta tap on the divider must not freeze responsive auto-fitting.
    click(&mut rt, handle0);
    settle(&mut rt);
    assert!(
        !rt.state.doc.table_is_manually_sized(0),
        "zero-delta tap on divider keeps responsive auto-fitting"
    );
    assert_eq!(rt.state.doc.table_column_widths(0).unwrap(), initial);

    // Dragging and cancelling with Escape restores auto-fitting without writing manual widths.
    rt.pointer_move(handle0.0, handle0.1);
    rt.pointer_down(handle0.0, handle0.1);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(handle0.0 + 45.0, handle0.1);
    rt.frame(1.0 / 60.0);
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    rt.pointer_up(handle0.0 + 45.0, handle0.1);
    settle(&mut rt);
    assert!(
        !rt.state.doc.table_is_manually_sized(0),
        "Escape-cancelled drag keeps responsive auto-fitting"
    );
    assert_eq!(rt.state.doc.table_column_widths(0).unwrap(), initial);

    // Drag the last column narrower past the floor -> clamps to TABLE_MIN_WIDTH.
    let handle_last = mid(rect(&rt, "doc-u0/doc-u0-th2-resize"));
    drag(&mut rt, handle_last, (handle_last.0 - 500.0, handle_last.1));
    let clamped = rt.state.doc.table_column_widths(0).unwrap();
    assert_eq!(clamped[2], TABLE_MIN_WIDTH);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(0, SortDir::Ascending)],
        "dragging last divider must not change sort"
    );

    // Drag column 0 wider without triggering a sort.
    let handle0 = mid(rect(&rt, "doc-u0/doc-u0-th0-resize"));
    drag(&mut rt, handle0, (handle0.0 + 70.0, handle0.1));
    let widened = rt.state.doc.table_column_widths(0).unwrap();
    assert_eq!(widened[0], initial[0] + 70.0);
    assert_eq!(widened[2], TABLE_MIN_WIDTH);
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(0, SortDir::Ascending)],
        "dragging divider must not change sort"
    );

    // Resized widths persist across sort toggles (Asc -> Desc -> Asc).
    header_click(&mut rt, 0, 0);
    assert_eq!(rt.state.doc.table_sort(0), [(0, SortDir::Descending)]);
    assert_eq!(rt.state.doc.table_column_widths(0).unwrap(), widened);
    header_click(&mut rt, 0, 0);
    assert_eq!(rt.state.doc.table_sort(0), [(0, SortDir::Ascending)]);
    assert_eq!(rt.state.doc.table_column_widths(0).unwrap(), widened);

    // Double-clicking a resized divider auto-fits that column to its content width.
    let handle0 = mid(rect(&rt, "doc-u0/doc-u0-th0-resize"));
    click(&mut rt, handle0);
    click(&mut rt, handle0);
    let fitted = rt.state.doc.table_column_widths(0).unwrap();
    assert!(
        fitted[0] < widened[0],
        "double-click auto-fit shrinks overly widened column back toward content"
    );
    assert_eq!(
        rt.state.doc.table_sort(0),
        [(0, SortDir::Ascending)],
        "double-clicking divider must not toggle sort"
    );
}

#[test]
fn set_document_resets_per_table_sort_widths_and_scroll_state() {
    let mut rt = runtime(vec![wide_table("first")]);

    // Mutate sort (Asc -> Desc), manual width, and horizontal scroll on Document A's wide table.
    header_click(&mut rt, 0, 0);
    let handle = mid(rect(&rt, "doc-u0/doc-u0-th0-resize"));
    drag(&mut rt, handle, (handle.0 + 80.0, handle.1));
    assert_eq!(rt.state.doc.table_sort(0), [(0, SortDir::Descending)]);
    let manual = rt.state.doc.table_column_widths(0).unwrap();

    let scroll_at = mid(table_scroll_rect(&rt, 0));
    rt.pointer_move(scroll_at.0, scroll_at.1);
    rt.wheel_xy(scroll_at.0, scroll_at.1, -180.0, 0.0);
    settle(&mut rt);
    assert!(
        rt.state.doc.table_bar(0).expect("first bar").offset()[0] > 0.0,
        "first table scrolled horizontally before swap"
    );

    // Swap document via set_document: sort resets to default col-0 Asc, widths and scroll reset.
    rt.update(|h, _| {
        h.doc
            .set_document(Arc::new(Document::new(vec![wide_table("second")])))
    });
    settle(&mut rt);

    assert_eq!(rt.state.doc.table_sort(0), [(0, SortDir::Ascending)]);
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![2, 1]));
    assert!(!rt.state.doc.table_is_manually_sized(0));
    let reset = rt.state.doc.table_column_widths(0).unwrap();
    assert_ne!(
        reset[0], manual[0],
        "manual width from previous document must not carry over"
    );
    assert_eq!(
        rt.state.doc.table_bar(0).expect("second bar").offset()[0],
        0.0,
        "horizontal scroll offset must reset after set_document"
    );

    let scroll_at = mid(table_scroll_rect(&rt, 0));
    rt.pointer_move(scroll_at.0, scroll_at.1);
    rt.wheel_xy(scroll_at.0, scroll_at.1, -180.0, 0.0);
    settle(&mut rt);
    assert!(
        rt.state.doc.table_bar(0).expect("second bar").offset()[0] > 0.0,
        "second table scrolled horizontally before fresh DocumentState swap"
    );

    rt.update(|h, _| {
        h.doc = DocumentState::new(Arc::new(Document::new(vec![wide_table("third")]))).key("doc");
    });
    settle(&mut rt);
    assert_eq!(
        rt.state.doc.table_bar(0).expect("third bar").offset()[0],
        0.0,
        "horizontal scroll offset must not leak across same-key DocumentState instances"
    );
}

#[test]
fn wide_table_overflows_horizontally_while_narrow_table_hides_scrollbar() {
    let narrow = table(&[&["A", "B"], &["1", "2"]]);
    let wide = wide_table("wide");
    let mut units = vec![narrow, wide];
    units.extend((0..30).map(|i| Unit::new(UnitKind::Paragraph, format!("Line {i}"))));
    let mut rt = runtime(units);

    assert!(
        !rt.state.doc.table_bar(0).expect("narrow bar").overflows(),
        "fitted narrow table does not show horizontal scrollbar"
    );
    assert!(
        rt.state.doc.table_bar(1).expect("wide bar").overflows(),
        "wide table overflows horizontally and activates C24 horizontal bar"
    );

    // Horizontal wheel over the wide table scrolls its viewport sideways.
    let wide_scroll = table_scroll_rect(&rt, 1);
    let at = mid(wide_scroll);
    rt.pointer_move(at.0, at.1);
    rt.wheel_xy(at.0, at.1, -120.0, 0.0);
    settle(&mut rt);
    let scrolled_x = rt.state.doc.table_bar(1).expect("wide bar").offset()[0];
    assert!(
        scrolled_x > 0.0,
        "wide table scrolled sideways: {scrolled_x}"
    );

    // Vertical wheel over the wide table passes through to the outer document scroll.
    rt.wheel_xy(at.0, at.1, 0.0, -120.0);
    settle(&mut rt);
    let doc_y = rt.state.doc.scroll_offset();
    assert!(
        doc_y > 0.0,
        "outer document still scrolls vertically over wide table: {doc_y}"
    );
}

#[test]
fn mixed_sort_keys_form_a_total_order() {
    let samples = [
        "-10", "-0", "0", "1", "10", "-inf", "inf", "NaN", "alpha", "é", "É", "", "   ",
    ];
    let keys: Vec<SortKey> = samples.iter().map(|s| SortKey::new(s)).collect();

    // Non-finite floats fall back to text; accented letters fold case-insensitively.
    assert!(matches!(SortKey::new("NaN"), SortKey::Text(_)));
    assert!(matches!(SortKey::new("inf"), SortKey::Text(_)));
    assert!(matches!(SortKey::new("-inf"), SortKey::Text(_)));
    assert_eq!(
        SortKey::new("é").compare(&SortKey::new("É")),
        Ordering::Equal
    );
    assert_eq!(
        SortKey::new("").compare(&SortKey::new("   ")),
        Ordering::Equal
    );

    // Reflexivity, antisymmetry, and transitivity across every triple.
    for (i, a) in keys.iter().enumerate() {
        assert_eq!(a.compare(a), Ordering::Equal, "reflexive: {}", samples[i]);
        for (j, b) in keys.iter().enumerate() {
            let forward = a.compare(b);
            let backward = b.compare(a);
            assert_eq!(
                forward,
                backward.reverse(),
                "antisymmetric: {} vs {}",
                samples[i],
                samples[j]
            );
            for (k, c) in keys.iter().enumerate() {
                if forward != Ordering::Greater && b.compare(c) != Ordering::Greater {
                    assert_ne!(
                        a.compare(c),
                        Ordering::Greater,
                        "transitive: {} <= {} <= {}",
                        samples[i],
                        samples[j],
                        samples[k]
                    );
                }
            }
        }
    }

    // Finite numbers sort strictly before non-finite/text, which sort strictly before empty.
    assert_eq!(
        SortKey::new("10").compare(&SortKey::new("-inf")),
        Ordering::Less
    );
    assert_eq!(
        SortKey::new("10").compare(&SortKey::new("NaN")),
        Ordering::Less
    );
    assert_eq!(SortKey::new("é").compare(&SortKey::new("")), Ordering::Less);
}

#[test]
fn empty_header_only_headerless_ragged_tables_and_active_find_never_panic() {
    let empty = table_with_cells(Vec::new());
    let zero_cols = table_with_cells(vec![Vec::new()]);
    let header_only = table(&[&["OnlyA", "OnlyB"]]);
    let headerless = table_with_cells(vec![
        vec![Cell::new("b"), Cell::new("2")],
        vec![Cell::new("a"), Cell::new("1")],
    ]);
    let ragged = table_with_cells(vec![
        vec![Cell::header("H1"), Cell::header("H2")],
        vec![Cell::new("r1"), Cell::new("20"), Cell::new("extra")],
        vec![Cell::new("r2")],
        vec![Cell::new("r3"), Cell::new("5"), Cell::new("alpha")],
    ]);
    let mut rt = runtime(vec![
        Unit::new(UnitKind::Paragraph, "First needle here."),
        empty,
        zero_cols,
        header_only,
        headerless,
        ragged,
        Unit::new(UnitKind::Paragraph, "Second needle below."),
    ]);

    // Start an active find on prose while sorting edge-case tables.
    rt.update(|h, tx| {
        h.doc.find("needle");
        h.doc.flush(tx);
    });
    settle(&mut rt);
    assert_eq!(rt.state.doc.matches().len(), 2);

    // Header-only table can toggle sort without panicking.
    header_click(&mut rt, 3, 0);
    assert_eq!(rt.state.doc.table_sort(3), [(0, SortDir::Ascending)]);
    assert_eq!(rt.state.doc.table_row_order(3), Some(vec![]));

    // Headerless table sorts all rows (including row 0) and uses fallback Column labels.
    header_click(&mut rt, 4, 1);
    assert_eq!(rt.state.doc.table_row_order(4), Some(vec![1, 0]));
    assert!(rt.state.doc.copy_all().contains("a\t1\nb\t2\n"));

    // Ragged table sorts sparse column 2 (with fallback "Column 3" header) cleanly.
    header_click(&mut rt, 5, 2);
    assert_eq!(
        rt.state.doc.table_sort(5),
        [(2, SortDir::Ascending), (0, SortDir::Ascending)]
    );
    // "alpha" (row 3) < "extra" (row 1) < missing/empty (row 2).
    assert_eq!(rt.state.doc.table_row_order(5), Some(vec![3, 1, 2]));

    // Stepping find after table sorts still navigates prose matches cleanly.
    rt.update(|h, tx| {
        h.doc.find_step(true);
        h.doc.flush(tx);
    });
    settle(&mut rt);
    assert_eq!(rt.selected_text().as_deref(), Some("needle"));
}

#[test]
fn embedded_table_opens_sorted_ascending_on_column_zero_with_indicator() {
    let unit = table(&[
        &["Name", "Kind"],
        &["Zebra", "animal"],
        &["Alpha", "letter"],
        &["Middle", "position"],
    ]);
    let rt = runtime(vec![unit]);

    assert_eq!(rt.state.doc.table_sort(0), [(0, SortDir::Ascending)]);
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![2, 3, 1]));
    assert!(has_sort_icon(&rt, 0, 0));
    assert!(!has_sort_icon(&rt, 0, 1));
    assert_eq!(
        rt.state.doc.copy_all(),
        "Name\tKind\nAlpha\tletter\nMiddle\tposition\nZebra\tanimal\n"
    );
}

#[test]
fn secondary_sort_persists_across_document_scroll_virtualization() {
    let mut units = vec![table(&[
        &["Name", "Group", "Score"],
        &["Zebra", "A", "20"],
        &["Alpha", "A", "10"],
        &["Middle", "B", "5"],
        &["Beta", "B", "15"],
    ])];
    units.extend((0..80).map(|i| Unit::new(UnitKind::Paragraph, format!("Spacer paragraph {i}"))));
    let mut rt = runtime(units);

    // Primary sort by Group ascending, Shift+click secondary sort by Score descending.
    header_click(&mut rt, 0, 1);
    shift_header_click(&mut rt, 0, 2);
    shift_header_click(&mut rt, 0, 2);
    let expected_spec = vec![
        (1, SortDir::Ascending),
        (0, SortDir::Ascending),
        (2, SortDir::Descending),
    ];
    let expected_order = rt.state.doc.table_row_order(0).unwrap();
    assert_eq!(rt.state.doc.table_sort(0), expected_spec);

    // Scroll to the bottom so unit 0 unmounts from DocumentView's outer virtual_rows.
    rt.update(|h, tx| h.doc.scroll_to_edge(true, tx));
    settle(&mut rt);
    assert!(
        !rt.state.doc.visible.contains(&0),
        "table unit must scroll out of the document viewport"
    );

    // Scroll back to the top and confirm primary + Shift+click secondary sort survived intact.
    rt.update(|h, tx| h.doc.scroll_to_edge(false, tx));
    settle(&mut rt);
    assert!(rt.state.doc.visible.contains(&0));
    assert_eq!(rt.state.doc.table_sort(0), expected_spec);
    assert_eq!(rt.state.doc.table_row_order(0), Some(expected_order));
    assert!(has_sort_icon(&rt, 0, 1));
}

#[test]
fn large_embedded_table_virtualizes_body_rows_and_keeps_header_sticky() {
    let mut rows = Vec::with_capacity(501);
    rows.push(vec![Cell::header("Key"), Cell::header("Value")]);
    for i in (0..500).rev() {
        rows.push(vec![
            Cell::new(format!("row-{i:03}")),
            Cell::new(format!("val-{i:03}")),
        ]);
    }
    let mut rt = runtime(vec![table_with_cells(rows)]);
    rt.poll = Some(host_poll);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    // Initial ascending sort puts row-000 first even though source rows were reversed.
    assert_eq!(rt.state.doc.table_sort(0), [(0, SortDir::Ascending)]);
    assert_eq!(rt.state.doc.table_row_order(0).unwrap()[0], 500);

    // Body viewport is capped at MAX_BODY_HEIGHT (400 px) and overflows vertically.
    let vp = table_scroll_rect(&rt, 0);
    assert!(
        vp[3] <= 401.0,
        "large embedded table viewport height must stay capped near 400 px, got {}",
        vp[3]
    );
    assert!(
        rt.state
            .doc
            .table_vbar(0)
            .expect("vertical bar")
            .overflows(),
        "500-row table must activate vertical scrolling"
    );

    // Only a small visible window + overscan of body rows is mounted, never all 500.
    let mounted_rows = |rt: &Runtime<Host>| -> Vec<String> {
        rt.elements()
            .into_iter()
            .filter_map(|e| e.key.filter(|k| k.starts_with("doc-u0-tr")))
            .collect()
    };
    let initial_mounted = mounted_rows(&rt);
    assert!(
        !initial_mounted.is_empty() && initial_mounted.len() < 80,
        "virtualized 500-row table should mount only visible window + overscan, mounted {}",
        initial_mounted.len()
    );
    assert!(initial_mounted.iter().any(|k| k == "doc-u0-tr0"));
    assert!(!initial_mounted.iter().any(|k| k == "doc-u0-tr499"));

    // Scroll vertically inside the table body: header stays pinned while later rows mount.
    let header_y_before = rect(&rt, "doc-u0/doc-u0-th0")[1];
    let at = mid(vp);
    rt.pointer_move(at.0, at.1);
    for _ in 0..8 {
        rt.wheel_xy(at.0, at.1, 0.0, -300.0);
        settle(&mut rt);
    }
    let scrolled_y = rt.state.doc.table_vbar(0).expect("vbar").offset()[1];
    assert!(
        scrolled_y > 100.0,
        "large table body should scroll vertically: {scrolled_y}"
    );
    let header_y_after = rect(&rt, "doc-u0/doc-u0-th0")[1];
    assert!(
        (header_y_after - header_y_before).abs() <= 0.5,
        "header must stay sticky while body scrolls ({header_y_before} -> {header_y_after})"
    );
    let after_scroll = mounted_rows(&rt);
    assert!(
        !after_scroll.iter().any(|k| k == "doc-u0-tr0"),
        "row 0 should unmount after scrolling far down"
    );

    // Flipping primary sort resets vertical scroll to top and puts row-499 first.
    header_click(&mut rt, 0, 0);
    assert_eq!(rt.state.doc.table_sort(0), [(0, SortDir::Descending)]);
    assert_eq!(rt.state.doc.table_row_order(0).unwrap()[0], 1);
    assert_eq!(
        rt.state.doc.table_vbar(0).expect("vbar").offset()[1],
        0.0,
        "re-sorting a virtualized table resets vertical scroll to top"
    );

    // Drag-selecting a 2x2 cell range inside the virtualized table copies exact sorted TSV.
    let c00 = mid(rect(&rt, "doc-u0/r0c0"));
    let c11 = mid(rect(&rt, "doc-u0/r1c1"));
    drag(&mut rt, c00, c11);
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("row-499\tval-499\nrow-498\tval-498")
    );

    // Ctrl+A -> Ctrl+C copies all 500 rows in current sorted order even while virtualized.
    rt.update(|_, tx| tx.focus("doc", true));
    settle(&mut rt);
    command(&mut rt, 'a');
    command(&mut rt, 'c');
    let copied = clip.text().expect("copied whole virtualized table");
    assert_eq!(copied.lines().count(), 501);
    assert!(copied.starts_with("Key\tValue\nrow-499\tval-499\n"));
    assert!(copied.ends_with("row-000\tval-000\n"));
}

#[test]
fn rectangular_cell_range_drag_shift_click_escape_and_tsv_copy() {
    let mut rt = runtime(vec![
        Unit::new(UnitKind::Paragraph, "Lead paragraph"),
        table(&[
            &["Name", "Role", "Score"],
            &["Zebra", "Lead", "30"],
            &["Alpha", "Dev", "10"],
            &["Middle", "", "20"],
            &["Beta", "QA", "15"],
        ]),
        Unit::new(UnitKind::Paragraph, "Tail paragraph"),
    ]);
    rt.poll = Some(host_poll);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    // Initial ascending sort by Name:
    // dr 0: Alpha | Dev | 10
    // dr 1: Beta  | QA  | 15
    // dr 2: Middle| ""  | 20
    // dr 3: Zebra | Lead| 30
    assert_eq!(rt.state.doc.table_row_order(1), Some(vec![2, 4, 3, 1]));

    // Drag a 2x2 rectangular range spanning columns 1..=2 across rows 0..=1 (excluding col 0).
    let r0c1 = mid(rect(&rt, "doc-u1/r0c1"));
    let r1c2 = mid(rect(&rt, "doc-u1/r1c2"));
    drag(&mut rt, r0c1, r1c2);
    assert_eq!(
        rt.state.doc.table_selected_range(1),
        Some(CellRange {
            top: 0,
            left: 1,
            bottom: 1,
            right: 2,
        })
    );
    // DocumentState::selected_text exposes the rectangular TSV (used by context-menu Copy).
    assert_eq!(
        rt.state.doc.selected_text(None).as_deref(),
        Some("Dev\t10\nQA\t15")
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("Dev\t10\nQA\t15")
    );

    // Drag a 2x2 range covering an empty cell (dr 1..=2, col 1..=2): preserves tab separator.
    let r1c1 = mid(rect(&rt, "doc-u1/r1c1"));
    let r2c2 = mid(rect(&rt, "doc-u1/r2c2"));
    drag(&mut rt, r1c1, r2c2);
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("QA\t15\n\t20")
    );

    // Flip sort to descending (Zebra, Middle, Beta, Alpha) and drag a 2x1 vertical slice in col 1.
    header_click(&mut rt, 1, 0);
    assert_eq!(rt.state.doc.table_selected_range(1), None);
    let r0c1 = mid(rect(&rt, "doc-u1/r0c1"));
    let r1c1 = mid(rect(&rt, "doc-u1/r1c1"));
    drag(&mut rt, r0c1, r1c1);
    command(&mut rt, 'c');
    assert_eq!(clip.text().as_deref().map(String::as_str), Some("Lead\n"));

    // Click cell (0, 0) then Shift+click cell (2, 1) -> rectangular 3x2 selection in sorted order.
    let r0c0 = mid(rect(&rt, "doc-u1/r0c0"));
    let r2c1 = mid(rect(&rt, "doc-u1/r2c1"));
    click(&mut rt, r0c0);
    settle(&mut rt);
    assert_eq!(rt.state.doc.table_selected_range(1), None);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    click(&mut rt, r2c1);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    settle(&mut rt);
    assert_eq!(
        rt.state.doc.table_selected_range(1),
        Some(CellRange {
            top: 0,
            left: 0,
            bottom: 2,
            right: 1,
        })
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("Zebra\tLead\nMiddle\t\nBeta\tQA")
    );

    // Escape clears the active table cell-range selection.
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    settle(&mut rt);
    assert_eq!(rt.state.doc.table_selected_range(1), None);

    // Clicking or dragging prose outside the table clears any active table cell selection.
    let from = mid(rect(&rt, "doc-u1/r0c0"));
    let to = mid(rect(&rt, "doc-u1/r1c1"));
    drag(&mut rt, from, to);
    assert!(rt.state.doc.table_selected_range(1).is_some());
    let lead = rect(&rt, "doc-u0/t");
    drag(
        &mut rt,
        (lead[0] + 1.0, lead[1] + lead[3] / 2.0),
        (lead[0] + lead[2] - 1.0, lead[1] + lead[3] / 2.0),
    );
    assert_eq!(rt.state.doc.table_selected_range(1), None);
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("Lead paragraph\n")
    );
}

#[test]
fn variable_height_rows_keep_exact_hit_testing_after_resort_and_resize() {
    let long_wrap = "Long wrapping multi-line description that spans several visual lines inside a narrow column to exercise variable row heights.";
    let mut rt = runtime(vec![table(&[
        &["Key", "Group", "Notes"],
        &["01-top", "0", "top"],
        &["02-mid", "1", long_wrap],
        &["03-mid", "1", "short"],
        &["04-end", "2", "end"],
    ])]);
    rt.poll = Some(host_poll);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    let r0_before = rect(&rt, "doc-u0/r0c0");
    let r3_before = rect(&rt, "doc-u0/r3c0");

    // Sort by Notes desc then Group asc -> swaps middle rows 1 & 2 while
    // row 0 ("01-top") and row 3 ("04-end") keep their exact geometry.
    header_click(&mut rt, 0, 2);
    header_click(&mut rt, 0, 2);
    header_click(&mut rt, 0, 1);
    assert_eq!(rt.state.doc.table_row_order(0), Some(vec![1, 3, 2, 4]));

    let r0_after = rect(&rt, "doc-u0/r0c0");
    let r3_after = rect(&rt, "doc-u0/r3c0");
    assert!((r0_after[1] - r0_before[1]).abs() <= 0.5);
    assert!((r3_after[1] - r3_before[1]).abs() <= 0.5);

    // Drag across unchanged row 0 -> unchanged row 3 must hit rows 0..=3, not snap to middle rows.
    let from = mid(rect(&rt, "doc-u0/r0c0"));
    let to = mid(rect(&rt, "doc-u0/r3c1"));
    drag(&mut rt, from, to);
    assert_eq!(
        rt.state.doc.table_selected_range(0),
        Some(CellRange {
            top: 0,
            left: 0,
            bottom: 3,
            right: 1,
        })
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("01-top\t0\n03-mid\t1\n02-mid\t1\n04-end\t2")
    );

    // Resize column 0 while keeping row 0 & row 3 bounds valid; drag on row 0 alone (col 0..=1).
    let handle0 = mid(rect(&rt, "doc-u0/doc-u0-th0-resize"));
    drag(&mut rt, handle0, (handle0.0 - 20.0, handle0.1));
    let from_top = mid(rect(&rt, "doc-u0/r0c0"));
    let to_top = mid(rect(&rt, "doc-u0/r0c1"));
    drag(&mut rt, from_top, to_top);
    assert_eq!(
        rt.state.doc.table_selected_range(0),
        Some(CellRange {
            top: 0,
            left: 0,
            bottom: 0,
            right: 1,
        })
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("01-top\t0")
    );
}

#[test]
fn virtualized_table_single_cell_selection_is_not_whole_document() {
    let mut rows = Vec::with_capacity(501);
    rows.push(vec![Cell::header("Key"), Cell::header("Value")]);
    for i in (0..500).rev() {
        rows.push(vec![
            Cell::new(format!("row-{i:03}")),
            Cell::new(format!("val-{i:03}")),
        ]);
    }
    let mut rt = runtime(vec![table_with_cells(rows)]);
    rt.poll = Some(host_poll);

    // Select a single cell in the virtualized-table-only document (as double-click or context menu does).
    let cell_selector: String = rt
        .elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some("r0c0"))
        .expect("mounted r0c0 cell")
        .path
        .split('/')
        .filter(|seg| !seg.starts_with('#'))
        .collect::<Vec<_>>()
        .join("/");
    rt.update(move |_, tx| {
        tx.clear_text_selection();
        tx.select_text(cell_selector, 0.."row-000".len());
    });
    settle(&mut rt);

    let sel = rt.selection();
    assert!(sel.is_some(), "single cell selection should be active");
    assert!(
        !rt.state.doc.selects_whole(sel.as_ref()),
        "single selected cell in a virtualized table must not be treated as whole document"
    );
    assert_eq!(
        rt.state.doc.selected_text(sel.as_ref()).as_deref(),
        Some("row-000")
    );

    // Ctrl+A selects the entire virtualized table.
    rt.update(|_, tx| tx.focus("doc", true));
    settle(&mut rt);
    command(&mut rt, 'a');
    let all_sel = rt.selection();
    assert!(
        rt.state.doc.selects_whole(all_sel.as_ref()),
        "Ctrl+A on a virtualized table must report selects_whole == true"
    );
    let copied = rt
        .state
        .doc
        .selected_text(all_sel.as_ref())
        .expect("whole virtualized table text");
    assert_eq!(copied.lines().count(), 501);
}

#[test]
fn scrolled_virtualized_table_supports_drag_shift_click_and_sticky_header_x_sync() {
    let mut rows = Vec::with_capacity(201);
    rows.push(vec![
        Cell::header("Col0"),
        Cell::header("Col1"),
        Cell::header("Col2"),
        Cell::header("Col3"),
        Cell::header("Col4"),
        Cell::header("Col5"),
    ]);
    for i in (0..200).rev() {
        rows.push(vec![
            Cell::new(format!("key-{i:03}-wide-label")),
            Cell::new(format!("c1-{i:03}-wide-value")),
            Cell::new(format!("c2-{i:03}-wide-value")),
            Cell::new(format!("c3-{i:03}-wide-value")),
            Cell::new(format!("c4-{i:03}-wide-value")),
            Cell::new(format!("c5-{i:03}-wide-value")),
        ]);
    }
    let mut rt = runtime(vec![table_with_cells(rows)]);
    rt.poll = Some(host_poll);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    let vp = table_scroll_rect(&rt, 0);
    let at = mid(vp);
    let header_before = rect(&rt, "doc-u0/doc-u0-th0");

    // Scroll vertically far enough that early rows unmount.
    rt.pointer_move(at.0, at.1);
    for _ in 0..8 {
        rt.wheel_xy(at.0, at.1, 0.0, -300.0);
        settle(&mut rt);
    }
    assert!(
        rt.state.doc.table_vbar(0).expect("vbar").offset()[1] > 100.0,
        "wide virtualized table scrolled vertically"
    );

    // Pick two consecutive mounted rows clearly inside the visible viewport.
    let visible_drs: Vec<usize> = rt
        .elements()
        .into_iter()
        .filter_map(|e| {
            let dr = e
                .key
                .as_deref()?
                .strip_prefix("doc-u0-tr")?
                .parse::<usize>()
                .ok()?;
            (e.rect[1] >= vp[1] + 20.0 && e.rect[1] + e.rect[3] <= vp[1] + vp[3] - 20.0)
                .then_some(dr)
        })
        .collect();
    let dr_a = visible_drs[0];
    let dr_b = dr_a + 1;
    assert!(
        dr_a > 0,
        "visible row after vertical scroll must be past row 0"
    );

    // Drag-select a 2x2 range while vertically scrolled and copy TSV.
    let c_a0 = mid(rect(&rt, &format!("doc-u0/r{dr_a}c0")));
    let c_b1 = mid(rect(&rt, &format!("doc-u0/r{dr_b}c1")));
    drag(&mut rt, c_a0, c_b1);
    assert_eq!(
        rt.state.doc.table_selected_range(0),
        Some(CellRange {
            top: dr_a,
            left: 0,
            bottom: dr_b,
            right: 1,
        })
    );
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some(
            format!(
                "key-{dr_a:03}-wide-label\tc1-{dr_a:03}-wide-value\n\
                 key-{dr_b:03}-wide-label\tc1-{dr_b:03}-wide-value"
            )
            .as_str()
        )
    );

    // Click + Shift+click while vertically scrolled selects rectangular range cleanly.
    let c_a1 = mid(rect(&rt, &format!("doc-u0/r{dr_a}c1")));
    let c_b2 = mid(rect(&rt, &format!("doc-u0/r{dr_b}c2")));
    click(&mut rt, c_a1);
    settle(&mut rt);
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: true,
        ..Mods::default()
    }));
    click(&mut rt, c_b2);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    settle(&mut rt);
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some(
            format!(
                "c1-{dr_a:03}-wide-value\tc2-{dr_a:03}-wide-value\n\
                 c1-{dr_b:03}-wide-value\tc2-{dr_b:03}-wide-value"
            )
            .as_str()
        )
    );

    // Scroll horizontally and confirm sticky header syncs X while staying pinned on Y.
    rt.pointer_move(at.0, at.1);
    for _ in 0..4 {
        rt.wheel_xy(at.0, at.1, -240.0, 0.0);
        settle(&mut rt);
    }
    let scroll_x = rt.state.doc.table_bar(0).expect("hbar").offset()[0];
    assert!(
        scroll_x > 50.0,
        "wide virtualized table scrolled horizontally: {scroll_x}"
    );
    let header_after = rect(&rt, "doc-u0/doc-u0-th0");
    assert!(
        (header_after[1] - header_before[1]).abs() <= 0.5,
        "header stayed pinned vertically while scrolled horizontally"
    );
    assert!(
        (header_before[0] - header_after[0] - scroll_x).abs() <= 2.0,
        "sticky header X must track horizontal scroll offset (before={}, after={}, scroll_x={scroll_x})",
        header_before[0],
        header_after[0]
    );

    // Drag-select visible trailing columns while both vertically and horizontally scrolled.
    let c_a4 = mid(rect(&rt, &format!("doc-u0/r{dr_a}c4")));
    let c_b5 = mid(rect(&rt, &format!("doc-u0/r{dr_b}c5")));
    drag(&mut rt, c_a4, c_b5);
    command(&mut rt, 'c');
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some(
            format!(
                "c4-{dr_a:03}-wide-value\tc5-{dr_a:03}-wide-value\n\
                 c4-{dr_b:03}-wide-value\tc5-{dr_b:03}-wide-value"
            )
            .as_str()
        )
    );
}
