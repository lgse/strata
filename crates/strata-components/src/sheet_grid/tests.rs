// SPDX-License-Identifier: MIT

use rune::{Cx, Env, Key, KeyEvent, Mods, PhysicalInput, Runtime, Tx, clipboard};
use strata_kit::look::Look;

use super::copy::{all_text, range_text};
use super::range::Columns;
use super::sort::{self, ColumnKeys, SortKey};
use super::*;
use crate::preview_drawer::HostedPreview;

fn sheet(lines: &[&[&str]]) -> Sheet {
    Sheet::new(
        "t",
        lines
            .iter()
            .map(|r| r.iter().map(|c| (*c).to_owned()).collect())
            .collect(),
    )
}

fn firsts(st: &SheetGridState) -> Vec<String> {
    let body = &st.sheet(st.active()).unwrap().rows[1..];
    st.order()
        .iter()
        .map(|&r| body[r as usize].join(" "))
        .collect()
}

#[test]
fn sort_keys_order_tie_breakers_sparse_and_group_flip() {
    for (raw, exp) in [
        (" 3 ", SortKey::Number(3.0)),
        ("1e3", SortKey::Number(1000.0)),
        ("-0.5", SortKey::Number(-0.5)),
        ("NaN", SortKey::Text("nan".into())),
        ("Émile", SortKey::Text("émile".into())),
        ("   ", SortKey::Empty),
    ] {
        assert_eq!(SortKey::new(raw), exp);
    }

    let mut st = SheetGridState::new("g");
    st.set_single(sheet(&[
        &["v"],
        &["beta"],
        &[""],
        &["10"],
        &["Alpha"],
        &["2"],
        &["alpha"],
    ]));
    assert_eq!(firsts(&st), ["2", "10", "Alpha", "alpha", "beta", ""]);
    st.set_sort(vec![(0, SortDir::Descending)]);
    assert_eq!(firsts(&st), ["", "beta", "Alpha", "alpha", "10", "2"]);

    let mut st = SheetGridState::new("g");
    st.set_single(sheet(&[
        &["name", "group"],
        &["b", "1"],
        &["a", "1"],
        &["A", "1"],
        &["a", "2"],
        &["b", "2"],
    ]));
    let click = |st: &mut SheetGridState, j| {
        let spec = sort::clicked(st.sort(), j);
        st.set_sort(spec);
        firsts(st)
    };
    assert_eq!(click(&mut st, 1), ["a 1", "A 1", "b 1", "a 2", "b 2"]);
    assert_eq!(click(&mut st, 1), ["a 2", "b 2", "a 1", "A 1", "b 1"]);
    assert_eq!(click(&mut st, 0), ["a 2", "a 1", "A 1", "b 2", "b 1"]);
    assert_eq!(click(&mut st, 0), ["b 2", "b 1", "a 2", "a 1", "A 1"]);

    // Sparse columns match dense sorting; group-reversal primary flip matches full re-sort.
    let mut lines: Vec<Vec<String>> = (0..30).map(|i| vec![format!("{i}")]).collect();
    for (i, v) in [(3, "b"), (17, "a"), (8, "10"), (25, "")] {
        lines[i].push(v.into());
    }
    let sparse = ColumnKeys::new(&lines, 1);
    assert!(matches!(sparse, ColumnKeys::Sparse(_)));
    let dense = ColumnKeys::Dense(
        lines
            .iter()
            .map(|r| r.get(1).map_or(SortKey::Empty, |t| SortKey::new(t)))
            .collect(),
    );
    for dir in [SortDir::Ascending, SortDir::Descending] {
        assert_eq!(
            sort::order(30, &[(&sparse, dir)]),
            sort::order(30, &[(&dense, dir)])
        );
    }

    let words = ["a", "A", "b", "", "3", "10", "x", "B"];
    for mut seed in 1u64..=4 {
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let rows: Vec<Vec<String>> = std::iter::once(vec!["p".into(), "q".into(), "r".into()])
            .chain((0..80).map(|_| {
                (0..1 + next(3) as usize)
                    .map(|_| words[next(words.len() as u64) as usize].into())
                    .collect()
            }))
            .collect();
        let data = Sheet::new("t", rows);
        let mut st = SheetGridState::new("g");
        st.set_single(data.clone());
        let keys: Vec<ColumnKeys> = (0..3).map(|c| ColumnKeys::new(data.body(), c)).collect();
        let mut spec = st.sort().to_vec();
        for _ in 0..6 {
            spec = sort::clicked(&spec, next(3) as usize);
            st.set_sort(spec.clone());
            let full: Vec<_> = spec.iter().map(|&(c, d)| (&keys[c], d)).collect();
            assert_eq!(st.order(), sort::order(data.body().len(), &full));
        }
    }
}

#[test]
fn display_headers_copy_and_column_hit_mapping() {
    let names: Vec<_> = [0, 25, 26, 51, 255, 701, 702]
        .into_iter()
        .map(column_letters)
        .collect();
    assert_eq!(names, ["A", "Z", "AA", "AZ", "IV", "ZZ", "AAA"]);

    let long_x = "x".repeat(600);
    let (s, cut) = model::shown(&long_x);
    assert!(cut && s.len() == CELL_DISPLAY_BYTES + "…".len());
    assert_eq!(
        model::shown(&"é".repeat(300))
            .0
            .chars()
            .filter(|&c| c == 'é')
            .count(),
        256
    );
    assert_eq!(model::shown("one\r\ntwo").0, "one…");
    assert_eq!(model::shown("one\n\n").0, "one…");
    for t in ["one\n", "one\r\n", "one\r"] {
        assert_eq!(model::shown(t), ("one".into(), false));
    }

    let s = Sheet::new("t", vec![vec![], vec!["b".into()], vec!["a".into()]]);
    assert!(!s.header && s.title(0).is_none());
    let mut st = SheetGridState::new("g");
    st.set_single(s);
    assert_eq!(st.order(), [2, 1, 0]);

    let s = sheet(&[
        &["h1", "h2", "h3"],
        &["a", "b", "c"],
        &["d"],
        &["g", "h\tx", "i"],
    ]);
    let r = CellRange::spanning(CellPos::new(0, 1), CellPos::new(2, 2));
    assert_eq!(range_text(&s, &[2, 0, 1], r), "h\tx\ti\nb\tc\n\t");
    assert_eq!(
        all_text(&s, &[2, 0, 1]),
        "h1\th2\th3\ng\th\tx\ti\na\tb\tc\nd\n"
    );
    assert_eq!(
        &all_text(&s.clone().header(false), &[3, 0, 1, 2])[..10],
        "g\th\tx\ti\nh1"
    );
    let long = "y".repeat(700);
    let ls = sheet(&[&["h"], &[&long]]);
    assert_eq!(
        range_text(
            &ls,
            &[0],
            CellRange::spanning(CellPos::new(0, 0), CellPos::new(0, 0))
        ),
        long
    );

    let c = Columns::new(40.0, &[100.0, 50.0, 80.0]);
    let at: Vec<_> = [0.0, 40.0, 139.9, 140.0, 190.0, 900.0]
        .into_iter()
        .map(|x| c.at(x))
        .collect();
    assert!(c.width() == 270.0 && at == [0, 0, 0, 1, 2, 2]);
}

const W: f32 = 800.0;
const H: f32 = 500.0;
const CMD: Mods = Mods {
    cmd: true,
    ctrl: true,
    shift: false,
    alt: false,
    logo: false,
};
const SHIFT: Mods = Mods {
    shift: true,
    cmd: false,
    ctrl: false,
    alt: false,
    logo: false,
};

struct Host {
    grid: SheetGridState,
    look: Look,
    intents: Vec<SheetIntent>,
    now: f64,
}

fn runtime(grid: SheetGridState) -> Runtime<Host> {
    let host = Host {
        grid,
        look: Look::fallback(false),
        intents: Vec::new(),
        now: 0.0,
    };
    let mut rt = Runtime::new(
        host,
        |h: &Host, cx: &mut Cx<Host>| {
            SheetGrid::new(|h: &Host| &h.grid, |h: &mut Host| &mut h.grid)
                .on_intent(|h: &mut Host, i, _: &mut Tx| h.intents.push(i))
                .build(h, &h.look, cx)
        },
        (W, H),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

fn single(s: Sheet) -> Runtime<Host> {
    let mut g = SheetGridState::new("g");
    g.set_single(s);
    runtime(g)
}

fn step(rt: &mut Runtime<Host>) -> bool {
    rt.update_if(|h, tx| {
        h.now += 1.0 / 60.0;
        let (now, look) = (h.now, h.look.clone());
        h.grid.tick(now, &look, tx)
    });
    rt.frame(1.0 / 60.0)
}

fn settle(rt: &mut Runtime<Host>) {
    for _ in 0..60 {
        if !step(rt) {
            break;
        }
    }
}

fn people(n: usize) -> Sheet {
    let mut rows = vec![vec!["id".into(), "name".into(), "group".into()]];
    for i in 0..n {
        rows.push(vec![
            format!("{}", n - i),
            format!("n{i:03}"),
            ["x", "y"][i % 2].into(),
        ]);
    }
    Sheet::new("people", rows)
}

fn wide(rows: usize) -> Sheet {
    let mut r = vec![(0..256).map(|j| format!("col {j}")).collect::<Vec<_>>()];
    for i in 0..rows {
        r.push((0..256).map(|j| format!("{i}.{j}")).collect());
    }
    Sheet::new("wide", r)
}

fn book() -> SheetGridState {
    let mut g = SheetGridState::new("g");
    g.set_workbook(["One".into(), "Two".into(), "Three".into()]);
    g.set_sheet(0, people(200));
    g
}

fn rect(rt: &Runtime<Host>, end: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| e.path.ends_with(end))
        .unwrap()
        .rect
}

fn mid(r: [f32; 4]) -> (f32, f32) {
    (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0)
}
fn cell(rt: &Runtime<Host>, i: usize, j: usize) -> (f32, f32) {
    mid(rect(rt, &format!("g-r{i}-c{j}")))
}

fn tap(at: (f32, f32), rt: &mut Runtime<Host>) {
    rt.pointer_move(at.0, at.1);
    rt.pointer_down(at.0, at.1);
    step(rt);
    rt.pointer_up(at.0, at.1);
    settle(rt);
}

fn drag(from: (f32, f32), to: (f32, f32), rt: &mut Runtime<Host>) {
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    step(rt);
    rt.pointer_move(to.0, to.1);
    step(rt);
    rt.pointer_up(to.0, to.1);
    settle(rt);
}

fn key(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt);
}

#[test]
fn clipboard_selection_keyboard_drag_and_autoscroll() {
    let mut rt = single(people(100));
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    drag(cell(&rt, 0, 1), cell(&rt, 2, 2), &mut rt);
    assert_eq!(
        rt.state.grid.range(),
        Some(CellRange::spanning(CellPos::new(0, 1), CellPos::new(2, 2)))
    );
    for extra in [
        Mods { shift: true, ..CMD },
        Mods { alt: true, ..CMD },
        Mods { logo: true, ..CMD },
    ] {
        key(&mut rt, Key::Command('c'), extra);
        assert_eq!(clip.text(), None);
    }
    key(&mut rt, Key::Command('c'), CMD);
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("n099\ty\nn098\tx\nn097\ty")
    );

    tap(cell(&rt, 1, 1), &mut rt);
    key(&mut rt, Key::Command('c'), CMD);
    let text = clip.text().unwrap().to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() == 101 && lines[0] == "id\tname\tgroup" && lines[100] == "100\tn000\tx");

    // Shift+arrows, Shift+click, plain arrow clear, Escape drag abort, empty-space clear.
    let mut rt = single(people(20));
    tap(cell(&rt, 2, 0), &mut rt);
    key(&mut rt, Key::Down, SHIFT);
    key(&mut rt, Key::Right, SHIFT);
    assert_eq!(
        rt.state.grid.range(),
        Some(CellRange::spanning(CellPos::new(2, 0), CellPos::new(3, 1)))
    );
    rt.physical_input(PhysicalInput::Modifiers(SHIFT));
    tap(cell(&rt, 5, 2), &mut rt);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    assert_eq!(
        rt.state.grid.range(),
        Some(CellRange::spanning(CellPos::new(2, 0), CellPos::new(5, 2)))
    );
    key(&mut rt, Key::Up, Mods::default());
    assert!(rt.state.grid.range().is_none() && rt.state.grid.cursor() == Some(CellPos::new(4, 2)));

    let (from, to, past) = (cell(&rt, 1, 0), cell(&rt, 3, 1), cell(&rt, 5, 2));
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    step(&mut rt);
    rt.pointer_move(to.0, to.1);
    step(&mut rt);
    assert!(rt.state.grid.range().is_some());
    rt.key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    step(&mut rt);
    rt.pointer_move(past.0, past.1);
    step(&mut rt);
    rt.pointer_up(past.0, past.1);
    settle(&mut rt);
    assert!(rt.state.grid.range().is_none() && !rt.state.grid.dragging());

    let mut rt = single(people(4));
    drag(cell(&rt, 0, 0), cell(&rt, 2, 1), &mut rt);
    tap((W / 2.0, H - 20.0), &mut rt);
    assert_eq!(rt.state.grid.range(), None);

    // Drag past bottom autoscrolls, and stop() halts it cleanly.
    let mut rt = single(people(400));
    let from = cell(&rt, 0, 0);
    rt.pointer_move(from.0, from.1);
    rt.pointer_down(from.0, from.1);
    step(&mut rt);
    rt.pointer_move(from.0, H - 4.0);
    for _ in 0..30 {
        step(&mut rt);
    }
    assert!(rt.state.grid.feed.get().offset[1] > 100.0 && rt.state.grid.cursor().unwrap().row > 15);
    rt.update(|h, _| h.grid.stop());
    for _ in 0..5 {
        step(&mut rt);
    }
    let still = rt.state.grid.feed.get().offset[1];
    for _ in 0..15 {
        step(&mut rt);
    }
    assert!(rt.state.grid.feed.get().offset[1] == still && !rt.state.grid.dragging());
    rt.pointer_up(from.0, H - 4.0);
}

#[test]
fn headers_sort_resize_wide_virtualization_and_a11y() {
    let rt = single(sheet(&[&[&"t".repeat(300), "b"], &["1", "2"]]));
    let name = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("g-h0"))
        .and_then(|e| e.label)
        .unwrap();
    assert_eq!(name, format!("{}…", "t".repeat(128)));

    // Header sort resets scroll & range, flips on 2nd click; divider drag resizes & double-click refits.
    let mut rt = single(people(200));
    drag(cell(&rt, 0, 0), cell(&rt, 1, 1), &mut rt);
    rt.wheel(W / 2.0, H / 2.0, -900.0);
    settle(&mut rt);
    tap(mid(rect(&rt, "g-h1")), &mut rt);
    assert_eq!(
        rt.state.grid.sort(),
        [(1, SortDir::Ascending), (0, SortDir::Ascending)]
    );
    assert!(rt.state.grid.range().is_none() && rt.state.grid.feed.get().offset[1] == 0.0);
    tap(mid(rect(&rt, "g-h1")), &mut rt);
    assert_eq!(rt.state.grid.sort()[0], (1, SortDir::Descending));

    let mut rt = single(people(10));
    let fitted = rt.state.grid.column_width(1).unwrap();
    let d = mid(rect(&rt, "g-h1-resize"));
    drag(d, (d.0 - 30.0, d.1), &mut rt);
    assert_eq!(rt.state.grid.column_width(1), Some(fitted - 30.0));
    let d = mid(rect(&rt, "g-h1-resize"));
    tap(d, &mut rt);
    tap(d, &mut rt);
    assert!(
        rt.state.grid.column_width(1) == Some(fitted)
            && rt.state.grid.sort() == [(0, SortDir::Ascending)]
    );

    // Wide sheet virtualization, row-number gutter press guard, sideways scroll alignment, Home to col 0.
    let mut rt = single(wide(40));
    let titles = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .filter(|e| e.role == "columnheader" && e.key.as_deref() != Some("g-corner"))
            .count()
    };
    assert!((1..60).contains(&titles(&rt)));
    let at = mid(rect(&rt, "g-r1-n"));
    rt.pointer_move(at.0, at.1);
    rt.pointer_down(at.0, at.1);
    for _ in 0..10 {
        step(&mut rt);
    }
    assert!(rt.state.grid.cursor().is_none() && !rt.state.grid.dragging());
    rt.pointer_up(at.0, at.1);
    settle(&mut rt);

    for _ in 0..40 {
        rt.wheel_xy(W / 2.0, H / 2.0, -400.0, 0.0);
        step(&mut rt);
    }
    settle(&mut rt);
    let x = rt.state.grid.feed.get().offset[0];
    assert!(x > 8000.0 && titles(&rt) < 60);
    let j = rt.state.grid.laid.borrow().at(x + W / 2.0);
    assert_eq!(
        rect(&rt, &format!("g-h{j}"))[0],
        rect(&rt, &format!("g-r0-c{j}"))[0]
    );
    tap(mid(rect(&rt, &format!("g-r1-c{j}"))), &mut rt);
    key(&mut rt, Key::Home, Mods::default());
    assert!(
        rt.state.grid.cursor() == Some(CellPos::new(1, 0))
            && rt.state.grid.feed.get().offset[0] == 0.0
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("g-r1-c0"))
    );

    // Accessibility: activeDescendant, item_selected, Ctrl+End validity, and AT Click focuses grid.
    let mut rt = single(people(30));
    drag(cell(&rt, 1, 0), cell(&rt, 2, 1), &mut rt);
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains(r#""activeDescendant":"g-r2-c1""#)
    );
    assert_eq!(
        rt.elements()
            .into_iter()
            .filter(|e| e.role == "gridcell" && e.item_selected)
            .count(),
        4
    );
    key(&mut rt, Key::End, CMD);
    let t = rt.accessibility_tree();
    assert!(
        t.nodes
            .iter()
            .filter_map(|(_, n)| n.active_descendant())
            .all(|a| t.nodes.iter().any(|(id, _)| *id == a))
    );
    assert_eq!(rt.state.grid.cursor(), Some(CellPos::new(29, 2)));

    let mut rt = single(people(6));
    assert!(rt.accessibility_action("g-r2-c1", rune::accesskit::Action::Click, None));
    settle(&mut rt);
    assert_eq!(rt.state.grid.cursor(), Some(CellPos::new(2, 1)));
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.focused && e.key.as_deref() == Some("g"))
    );
}

#[test]
fn workbook_tabs_lazy_loading_failure_retry_and_range_reset() {
    let mut rt = runtime(book());
    rt.wheel(W / 2.0, H / 2.0, -600.0);
    settle(&mut rt);
    let kept = rt.state.grid.feed.get().offset[1];

    tap(mid(rect(&rt, "g-sheet1")), &mut rt);
    assert!(
        rt.state.grid.active() == 1
            && rt.state.grid.is_loading(1)
            && rect(&rt, "g-loading")[2] > 0.0
    );
    tap(mid(rect(&rt, "g-sheet0")), &mut rt);
    tap(mid(rect(&rt, "g-sheet1")), &mut rt);
    assert_eq!(rt.state.intents, [SheetIntent::Load(1)]);
    rt.update(|h, _| h.grid.set_sheet(1, people(5)));
    settle(&mut rt);
    assert!(rect(&rt, "g-h0")[2] > 0.0);
    tap(mid(rect(&rt, "g-sheet0")), &mut rt);
    for _ in 0..30 {
        step(&mut rt);
    }
    assert_eq!(rt.state.grid.feed.get().offset[1], kept);

    // Tab switch & Ctrl+PageDown/Up drop range and keep cursor.
    let mut rt = runtime(book());
    drag(cell(&rt, 0, 0), cell(&rt, 2, 1), &mut rt);
    key(&mut rt, Key::PageDown, CMD);
    assert_eq!(rt.state.grid.active(), 1);
    key(&mut rt, Key::PageUp, CMD);
    assert!(
        rt.state.grid.active() == 0
            && rt.state.grid.range().is_none()
            && rt.state.grid.cursor() == Some(CellPos::new(2, 1))
    );

    // Failure displays error under role=group and retries only on Retry click.
    let mut rt = runtime(book());
    tap(mid(rect(&rt, "g-sheet2")), &mut rt);
    rt.update(|h, _| {
        h.grid
            .set_sheet_failed(2, "The sandboxed preview renderer failed")
    });
    settle(&mut rt);
    assert!(!rt.state.grid.is_loading(2) && rt.state.grid.busy().is_none());
    assert_eq!(
        rt.state.grid.failure(2),
        Some("The sandboxed preview renderer failed")
    );
    let t = rt.accessibility_json().to_string();
    assert!(
        t.contains("Preview unavailable") && t.contains("The sandboxed preview renderer failed")
    );
    assert_eq!(
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("g"))
            .unwrap()
            .role,
        "group"
    );
    tap(mid(rect(&rt, "g-sheet0")), &mut rt);
    tap(mid(rect(&rt, "g-sheet2")), &mut rt);
    assert_eq!(rt.state.intents, [SheetIntent::Load(2)]);
    tap(mid(rect(&rt, "g-retry")), &mut rt);
    assert_eq!(
        rt.state.intents,
        [SheetIntent::Load(2), SheetIntent::Load(2)]
    );
    assert!(rt.state.grid.is_loading(2) && rt.state.grid.failure(2).is_none());
    rt.update(|h, _| h.grid.set_sheet(2, people(3)));
    settle(&mut rt);
    assert!(rect(&rt, "g-h0")[2] > 0.0);
}
