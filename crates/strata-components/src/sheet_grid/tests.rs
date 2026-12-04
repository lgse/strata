// SPDX-License-Identifier: MIT

use rune::{Cx, Env, Key, KeyEvent, Mods, PhysicalInput, Runtime, Tx, clipboard};
use strata_kit::look::Look;

use super::copy::range_text;
use super::sort::{self, ColumnKeys, SortKey};
use super::*;

const W: f32 = 800.0;
const H: f32 = 500.0;
fn cmd() -> Mods {
    Mods {
        cmd: true,
        ctrl: true,
        ..Mods::default()
    }
}
fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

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
fn sort_tie_breakers_sparse_group_flip_display_and_copy() {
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

    let mut lines: Vec<Vec<String>> = (0..30).map(|i| vec![format!("{i}")]).collect();
    for (i, v) in [(3, "b"), (17, "a"), (8, "10"), (25, "")] {
        lines[i].push(v.into());
    }
    let sparse = ColumnKeys::new(&lines, 1);
    let dense = ColumnKeys::Dense(
        lines
            .iter()
            .map(|r| r.get(1).map_or(SortKey::Empty, |t| SortKey::new(t)))
            .collect(),
    );
    assert!(matches!(sparse, ColumnKeys::Sparse(_)));
    for dir in [SortDir::Ascending, SortDir::Descending] {
        assert_eq!(
            sort::order(30, &[(&sparse, dir)]),
            sort::order(30, &[(&dense, dir)])
        );
    }

    let words = ["a", "A", "b", "", "3", "10", "x", "B"];
    for mut seed in 1u64..=2 {
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let rows: Vec<Vec<String>> = std::iter::once(vec!["p".into(), "q".into(), "r".into()])
            .chain((0..50).map(|_| {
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
        for _ in 0..5 {
            spec = sort::clicked(&spec, next(3) as usize);
            st.set_sort(spec.clone());
            let full: Vec<_> = spec.iter().map(|&(c, d)| (&keys[c], d)).collect();
            assert_eq!(st.order(), sort::order(data.body().len(), &full));
        }
    }

    assert_eq!(
        (
            model::shown(&"é".repeat(300))
                .0
                .chars()
                .filter(|&c| c == 'é')
                .count(),
            &*model::shown("one\r\ntwo").0,
            &*model::shown("one\r\n").0
        ),
        (256, "one…", "one")
    );
    let s = sheet(&[
        &["h1", "h2", "h3"],
        &["a", "b", "c"],
        &["d"],
        &["g", "h\tx", "i"],
    ]);
    assert_eq!(
        range_text(
            &s,
            &[2, 0, 1],
            CellRange::spanning(CellPos::new(0, 1), CellPos::new(2, 2))
        ),
        "h\tx\ti\nb\tc\n\t"
    );
}

struct Host {
    grid: SheetGridState,
    look: Look,
    intents: Vec<SheetIntent>,
    now: f64,
}

fn runtime(grid: SheetGridState) -> Runtime<Host> {
    let h = Host {
        grid,
        look: Look::fallback(false),
        intents: Vec::new(),
        now: 0.0,
    };
    let mut rt = Runtime::new(
        h,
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
fn key(rt: &mut Runtime<Host>, k: Key, mods: Mods) {
    rt.key(KeyEvent { key: k, mods });
    settle(rt);
}

#[test]
fn clipboard_selection_keyboard_autoscroll_headers_and_wide_a11y() {
    let mut rt = single(people(400));
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    drag(cell(&rt, 0, 1), cell(&rt, 2, 2), &mut rt);
    key(
        &mut rt,
        Key::Command('c'),
        Mods {
            shift: true,
            ..cmd()
        },
    );
    assert_eq!(clip.text(), None);
    key(&mut rt, Key::Command('c'), cmd());
    assert_eq!(
        clip.text().as_deref().map(String::as_str),
        Some("n399\ty\nn398\tx\nn397\ty")
    );
    tap(cell(&rt, 1, 1), &mut rt);
    key(&mut rt, Key::Command('c'), cmd());
    assert_eq!(clip.text().unwrap().lines().count(), 401);

    // Shift+arrows, Shift+click, plain arrow clear, Escape drag abort, autoscroll + stop().
    tap(cell(&rt, 2, 0), &mut rt);
    key(&mut rt, Key::Down, shift());
    key(&mut rt, Key::Right, shift());
    assert_eq!(
        rt.state.grid.range(),
        Some(CellRange::spanning(CellPos::new(2, 0), CellPos::new(3, 1)))
    );
    rt.physical_input(PhysicalInput::Modifiers(shift()));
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
    rt.key(KeyEvent::from(Key::Escape));
    step(&mut rt);
    rt.pointer_move(past.0, past.1);
    step(&mut rt);
    rt.pointer_up(past.0, past.1);
    settle(&mut rt);
    assert!(rt.state.grid.range().is_none() && !rt.state.grid.dragging());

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
    for _ in 0..10 {
        step(&mut rt);
    }
    assert!(rt.state.grid.feed.get().offset[1] == still && !rt.state.grid.dragging());
    rt.pointer_up(from.0, H - 4.0);

    // Header resize + double-click refit + sort resets scroll + a11y activeDescendant & AT Click.
    let fitted = rt.state.grid.column_width(1).unwrap();
    let d = mid(rect(&rt, "g-h1-resize"));
    drag(d, (d.0 - 30.0, d.1), &mut rt);
    assert_eq!(rt.state.grid.column_width(1), Some(fitted - 30.0));
    let d = mid(rect(&rt, "g-h1-resize"));
    tap(d, &mut rt);
    tap(d, &mut rt);
    assert_eq!(rt.state.grid.column_width(1), Some(fitted));
    tap(mid(rect(&rt, "g-h1")), &mut rt);
    assert!(
        rt.state.grid.sort() == [(1, SortDir::Ascending), (0, SortDir::Ascending)]
            && rt.state.grid.feed.get().offset[1] == 0.0
    );

    drag(cell(&rt, 1, 0), cell(&rt, 2, 1), &mut rt);
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains(r#""activeDescendant":"g-r2-c1""#)
            && rt
                .elements()
                .into_iter()
                .filter(|e| e.role == "gridcell" && e.item_selected)
                .count()
                == 4
    );
    key(&mut rt, Key::End, cmd());
    assert!(rt.accessibility_action("g-r399-c1", rune::accesskit::Action::Click, None));
    settle(&mut rt);
    assert!(
        rt.state.grid.cursor() == Some(CellPos::new(399, 1))
            && rt
                .elements()
                .iter()
                .any(|e| e.focused && e.key.as_deref() == Some("g"))
    );

    // Wide 256-col virtualization, gutter guard, sideways alignment, Home to col 0.
    let mut rows = vec![(0..256).map(|j| format!("col {j}")).collect::<Vec<_>>()];
    rows.extend((0..40).map(|i| (0..256).map(|j| format!("{i}.{j}")).collect()));
    let mut rt = single(Sheet::new("wide", rows));
    let titles = |rt: &Runtime<Host>| {
        rt.elements()
            .into_iter()
            .filter(|e| e.role == "columnheader" && e.key.as_deref() != Some("g-corner"))
            .count()
    };
    tap(mid(rect(&rt, "g-r1-n")), &mut rt);
    assert!((1..60).contains(&titles(&rt)) && rt.state.grid.cursor().is_none());
    for _ in 0..40 {
        rt.wheel_xy(W / 2.0, H / 2.0, -400.0, 0.0);
        step(&mut rt);
    }
    settle(&mut rt);
    let x = rt.state.grid.feed.get().offset[0];
    let j = rt.state.grid.laid.borrow().at(x + W / 2.0);
    assert!(
        x > 8000.0
            && titles(&rt) < 60
            && rect(&rt, &format!("g-h{j}"))[0] == rect(&rt, &format!("g-r0-c{j}"))[0]
    );
    tap(mid(rect(&rt, &format!("g-r1-c{j}"))), &mut rt);
    key(&mut rt, Key::Home, Mods::default());
    assert!(
        rt.state.grid.cursor() == Some(CellPos::new(1, 0))
            && rt.state.grid.feed.get().offset[0] == 0.0
    );
}

#[test]
fn workbook_tabs_lazy_load_failure_retry_and_range_reset() {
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
    tap(mid(rect(&rt, "g-sheet0")), &mut rt);
    for _ in 0..30 {
        step(&mut rt);
    }
    assert_eq!(rt.state.grid.feed.get().offset[1], kept);

    let mut rt = runtime(book());
    rt.update(|h, _| h.grid.set_sheet(1, people(5)));
    settle(&mut rt);
    drag(cell(&rt, 0, 0), cell(&rt, 2, 1), &mut rt);
    key(&mut rt, Key::PageDown, cmd());
    assert_eq!(rt.state.grid.active(), 1);
    key(&mut rt, Key::PageUp, cmd());
    assert!(
        rt.state.grid.active() == 0
            && rt.state.grid.range().is_none()
            && rt.state.grid.cursor() == Some(CellPos::new(2, 1))
    );

    rt.state.intents.clear();
    tap(mid(rect(&rt, "g-sheet2")), &mut rt);
    rt.update(|h, _| h.grid.set_sheet_failed(2, "renderer failed"));
    settle(&mut rt);
    assert!(
        !rt.state.grid.is_loading(2)
            && rt.state.grid.failure(2) == Some("renderer failed")
            && rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("g"))
                .unwrap()
                .role
                == "group"
    );
    tap(mid(rect(&rt, "g-retry")), &mut rt);
    assert!(
        rt.state.intents == [SheetIntent::Load(2), SheetIntent::Load(2)]
            && rt.state.grid.is_loading(2)
    );
    rt.update(|h, _| h.grid.set_sheet(2, people(3)));
    settle(&mut rt);
    assert!(rect(&rt, "g-h0")[2] > 0.0);
}
