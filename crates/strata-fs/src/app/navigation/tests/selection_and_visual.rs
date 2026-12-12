// SPDX-License-Identifier: MIT

use super::*;
use DirectoryChange::{Move, Remove, Upsert};

const GRP: [usize; 5] = [3, 4, 0, 1, 2];

fn sorted_at(s: &NavigationState, d: usize, pos: &[usize]) -> Vec<String> {
    let mut out: Vec<_> = pos
        .iter()
        .map(|p| s.columns[d].entries[*p].display_name.clone())
        .collect();
    out.sort();
    out
}
fn sfill(s: &NavigationState, d: usize) -> Vec<String> {
    sorted_at(s, d, &s.selected_positions(d))
}
fn tracked(s: &NavigationState, pos: &[usize], exp: &[&str], ctx: &str) {
    assert_eq!(s.selected_positions(0), pos, "{ctx}");
    assert_eq!(scanned(s, 0), pos, "{ctx}");
    assert_eq!(sel_names(s), owned(exp), "{ctx}");
}
fn five() -> NavigationState {
    loaded(
        "/fixture",
        children("/fixture", &["alpha", "bravo", "charlie", "delta", "echo"]),
    )
}

#[test]
fn selection_ranges_paging_and_fill_commands() {
    let mut s = abc(false);
    s.select(0, 1);
    assert_eq!(s.clear_active_selection(), Some((0, 1)));
    for (f, dir, mv) in [(None, 1, (0, 2)), (Some(1), -1, (0, 0))] {
        assert!(s.set_selection(0, &[], f));
        assert_eq!(fill_focus(&s, 0), (vec![], Some((0, Some(1)))));
        assert_eq!(s.move_selection(dir), Some(mv));
    }

    let mut m = five();
    for (pos, exp) in [
        (
            &[0, 1, 2, 3][..],
            &["alpha", "bravo", "charlie", "delta"][..],
        ),
        (&[0, 4], &["alpha", "echo"]),
        (&[], &[]),
    ] {
        m.commit_selection();
        assert!(m.set_selection(0, pos, pos.last().copied()));
        assert_eq!(m.selected_positions(0), pos);
        assert_eq!(m.selected_count(), pos.len());
        assert_eq!(sel_names(&m), owned(exp));
    }

    let mut lc = abc(true);
    assert!(lc.command_entries(0).len() == 1 && lc.filled_entries(0).is_empty());
    assert!(lc.select(0, 1) && names(&lc.filled_entries(0)) == ["bravo"]);
    assert!(lc.clear_active_selection().is_some() && lc.filled_entries(0).is_empty());
    assert_eq!(lc.command_entries(0).len(), 1);

    // Staged descent keeps load cursor until commit; cleared vs filled cursor reports.
    let mut st = NavigationState::default();
    st.navigate(loc("/home"), RequestId(1));
    st.select_first_on_load(0);
    st.install_snapshot(
        RequestId(1),
        vec![hidden("/home/.h", ".h"), named("/home/v", "v")],
    );
    assert_eq!(foc_pos(&st), Some(1));
    for (p, f) in [(&[1][..], Some(1)), (&[], None), (&[0], Some(0))] {
        assert!(st.set_selection(0, p, f) && st.selection_is_load_cursor());
    }
    st.commit_selection();
    assert!(st.set_selection(0, &[1], Some(1)) && !st.selection_is_load_cursor());

    let mut rep = abc(false);
    assert!(rep.set_selection(0, &[0, 1], Some(0)) && rep.place_cursor(0, 2).is_some());
    assert!(rep.set_selection(0, &[2], Some(2)) && rep.selected_positions(0) == [0, 1]);
    rep.commit_selection();
    assert!(rep.set_selection(0, &[2], Some(2)) && rep.selected_positions(0) == [2]);

    // Ranges: extend/contract, from empty, from Escape-cleared range, skip hidden.
    let mut r = abc(false);
    assert!(r.select(0, 0));
    steps(
        &mut r,
        extend,
        &[
            (1, Some(vec![0, 1])),
            (1, Some(vec![0, 1, 2])),
            (-1, Some(vec![0, 1])),
        ],
    );
    steps(
        &mut abc(false),
        extend,
        &[(-1, Some(vec![2])), (-1, Some(vec![1, 2]))],
    );
    let mut cr = abc(true);
    assert_eq!(extend(&mut cr, 1), Some(vec![0, 1]));
    assert_eq!(cr.clear_active_selection(), Some((0, 1)));
    assert_eq!(extend(&mut cr, 1), Some(vec![1]));
    assert_eq!(cr.selection_anchor_position(0), Some(1));
    assert_eq!(extend(&mut cr, 1), Some(vec![1, 2]));

    let mut hid = loaded("/home", hidden_bravo());
    steps(
        &mut hid,
        NavigationState::move_selection,
        &[(1, Some((0, 0))), (1, Some((0, 2))), (-1, Some((0, 0)))],
    );
    assert_eq!(extend(&mut hid, 1), Some(vec![0, 2]));
    hid.set_show_hidden(true);
    assert_eq!(hid.move_selection(-1), Some((0, 1)));

    // Paging, Shift-paging, visual order, empty column.
    let es = (0..12).map(|i| entry(&format!("/home/i-{i:02}"))).collect();
    let mut twelve = loaded("/home", es);
    let pg = [
        (1, Some((0, 0))),
        (1, Some((0, 5))),
        (1, Some((0, 10))),
        (1, Some((0, 11))),
        (-1, Some((0, 6))),
        (-1, Some((0, 1))),
        (-1, Some((0, 0))),
    ];
    steps(&mut twelve, |s, d| s.page_along(d, 5, None), &pg);
    assert!(twelve.select(0, 4));
    let pr =
        |s: &mut NavigationState, d| s.extend_page_selection(d, 5, None).map(|(_, f, p)| (f, p));
    let epg = [
        (1, Some((9, (4..=9).collect()))),
        (1, Some((11, (4..=11).collect()))),
        (-1, Some((6, (4..=6).collect()))),
        (-1, Some((1, (1..=4).collect()))),
    ];
    steps(&mut twelve, pr, &epg);
    assert!(twelve.clear_active_selection().is_some());
    assert_eq!(pr(&mut twelve, 1), Some((6, (1..=6).collect())));

    let v_es = vec![
        named("/home/a.txt", "a.txt"),
        hidden("/home/b.txt", "b.txt"),
        named("/home/c.json", "c.json"),
        named("/home/d.txt", "d.txt"),
    ];
    let mut vis = loaded("/home", v_es);
    assert!(vis.select(0, 0));
    assert_eq!(
        vis.extend_page_selection(1, 1, Some(&[0, 3, 2])),
        Some((0, 3, vec![0, 3]))
    );
    assert!(vis.select(0, 0) && vis.page_along(1, usize::MAX, None) == Some((0, 3)));
    assert_eq!(loaded("/home", vec![]).page_along(1, 4, None), None);

    // Space toggle, select-all excluding arrivals/moves, invert & column isolation.
    let mut sp = abc(true);
    assert_eq!(sp.toggle_cursor_fill(), CursorToggle::Added);
    assert!(!sp.selection_is_load_cursor());
    assert_eq!(sp.page_cursor(1, 1, None), Some((0, 1, false)));
    assert_eq!(sel_names(&sp), ["alpha"]);
    assert_eq!(foc_name(&sp).as_deref(), Some("bravo"));
    assert_eq!(sp.toggle_cursor_fill(), CursorToggle::Added);
    assert_eq!(sp.toggle_cursor_fill(), CursorToggle::Removed);
    assert_eq!(sp.selected_positions(0), [0]);

    let mut sa = abc(false);
    assert_eq!(sa.select_all(0), Some(2));
    sa.apply_batch(RequestId(1), vec![named("/fixture/aardvark", "aardvark")]);
    assert_eq!(sa.selected_count(), 3);
    assert_eq!(sa.selected_positions(0), [1, 2, 3]);
    sa.commit_selection();
    assert!(sa.set_selection(0, &[1, 3], Some(3)));
    let mv = Move {
        from: loc("/fixture/d.tmp"),
        entry: named("/fixture/d", "d"),
    };
    sa.apply_directory_change(0, &loc("/fixture"), mv);
    assert_eq!(sel_names(&sa), ["alpha", "charlie"]);

    let mut mc = abc(true);
    mc.descend(0, loc("/fixture/alpha"), RequestId(2));
    mc.select_first_on_load(1);
    mc.apply_batch(RequestId(2), children("/fixture/alpha", &["one", "two"]));
    mc.focus_column(0);
    assert_eq!(mc.select_visible(0), Some((0, vec![0, 1, 2])));
    assert_eq!(mc.invert_visible(0), Some((0, vec![])));
    assert_eq!(mc.selected_positions(1).len(), 1);
    mc.focus_column(1);
    assert_eq!(mc.select_visible(1), Some((0, vec![0, 1])));
    assert!(mc.selected_positions(0).is_empty() && mc.active_child_position(0) == Some(0));

    let inv_es = vec![
        named("/fixture/a", "a"),
        hidden("/fixture/.s", ".s"),
        named("/fixture/b", "b"),
    ];
    let mut inv = loaded_lc("/fixture", inv_es);
    let (_, pos) = inv.invert_visible(0).expect("ok");
    assert_eq!(sorted_at(&inv, 0, &pos), ["a", "b"]);
    inv.set_show_hidden(true);
    let (_, pos) = inv.invert_visible(0).expect("ok");
    assert_eq!(sorted_at(&inv, 0, &pos), [".s"]);
}

#[test]
fn duplicate_locations_count_each_selected_row() {
    let repeated = |name| named("/fixture/repeated", name);
    let mut state = loaded(
        "/fixture",
        vec![
            named("/fixture/alone", "alone"),
            repeated("beta"),
            repeated("gamma"),
        ],
    );
    let check = |state: &NavigationState, names: &[&str]| {
        assert_eq!(state.selected_count(), names.len());
        assert_eq!(sel_names(state), owned(names));
    };
    assert!(state.select(0, 1));
    check(&state, &["beta", "gamma"]);
    assert_eq!(state.toggle_cursor_fill(), CursorToggle::Removed);
    check(&state, &[]);
    state.select_all(0);
    check(&state, &["alone", "beta", "gamma"]);
    assert_eq!(state.toggle_cursor_fill(), CursorToggle::Removed);
    check(&state, &["alone"]);
    assert_eq!(state.toggle_cursor_fill(), CursorToggle::Added);
    state.apply_batch(
        RequestId(1),
        vec![named("/fixture/new", "new"), repeated("delta")],
    );
    check(&state, &["alone", "beta", "delta", "gamma"]);
    state.reload_column(0, RequestId(2));
    check(&state, &[]);
    state.apply_batch(RequestId(2), vec![repeated("beta")]);
    check(&state, &["beta"]);

    let mut state = loaded("/fixture", vec![repeated("beta"), repeated("gamma")]);
    state.select_all(0);
    assert_eq!(state.toggle_cursor_fill(), CursorToggle::Removed);
    assert_eq!(state.clear_active_selection(), None);
    check(&state, &[]);
    assert!(matches!(state.extend_selection(-1), Some((0, 1, _))));
    check(&state, &["beta", "gamma"]);
}

#[test]
fn fill_tracking_and_visual_selection_lifecycle() {
    let ab = || children("/fixture", &["alpha", "bravo"]);
    for snap in [false, true] {
        let mut s = loaded("/fixture", ab());
        s.commit_selection();
        assert!(s.set_selection(0, &[0, 1], Some(1)));
        let rep = named("/fixture/alpha", "charlie");
        if snap {
            let mut all = ab();
            all.push(rep);
            s.install_snapshot(RequestId(1), all);
        } else {
            s.apply_batch(RequestId(1), vec![rep]);
        }
        for (r, pos) in [(&[0, 1][..], &[0, 1, 2][..]), (&[1], &[1])] {
            s.commit_selection();
            assert!(s.set_selection(0, r, r.last().copied()) && s.selected_positions(0) == pos);
        }
        assert!(s.select(0, 0) && s.selected_positions(0) == [0, 2]);
    }

    // Cached fill matches full scan across listing & visibility mutations.
    let (w, arr) = (loc("/home"), || named("/home/aardvark", "aardvark"));
    for (k, pos, exp) in [
        ("batch", &[2, 4][..], &["bravo", "delta"][..]),
        ("upsert", &[2, 4], &["bravo", "delta"]),
        ("remove", &[0, 2], &["bravo", "delta"]),
        ("move", &[2, 3], &["delta", "echo"]),
        ("sort", &[0, 2], &["delta", "bravo"]),
    ] {
        let mut s = loaded(
            "/home",
            children("/home", &["alpha", "bravo", "charlie", "delta"]),
        );
        assert!(s.set_selection(0, &[1, 3], Some(3)));
        let mv = Move {
            from: loc("/home/bravo"),
            entry: named("/home/echo", "echo"),
        };
        match k {
            "batch" => {
                s.apply_batch(RequestId(1), vec![arr()]);
            }
            "upsert" => {
                s.apply_directory_change(0, &w, Upsert(arr()));
            }
            "remove" => {
                s.apply_directory_change(0, &w, Remove(loc("/home/alpha")));
            }
            "move" => {
                s.apply_directory_change(0, &w, mv);
            }
            _ => {
                s.apply_sort_preferences(0, desc());
            }
        }
        tracked(&s, pos, exp, k);
        assert_eq!(cmd_names(&s, 0), exp);
    }
    let henv = || {
        let mut e = vec![hidden("/home/.env", ".env")];
        e.extend(children("/home", &["alpha", "bravo", "charlie", "delta"]));
        e
    };
    for (k, pos, exp) in [
        ("hide", &[2, 4][..], &["bravo", "delta"][..]),
        ("reload", &[0, 3, 5], &[".env", "bravo", "delta"]),
        ("all", &[0, 1, 2, 3], &[".env", "alpha", "bravo", "delta"]),
    ] {
        let mut s = NavigationState::default();
        s.set_show_hidden(true);
        list(&mut s, "/home", henv());
        assert!(s.set_selection(0, &[0, 2, 4], Some(4)));
        match k {
            "hide" => s.set_show_hidden(false),
            "reload" => {
                s.refresh_column(0, RequestId(2));
                let mut e = henv();
                e.insert(1, arr());
                s.install_snapshot(RequestId(2), e);
            }
            _ => {
                s.select_all(0);
                s.apply_directory_change(0, &w, Remove(loc("/home/charlie")));
            }
        }
        tracked(&s, pos, exp, k);
    }

    // Visual ranges, anchor, grouped select/unset walk, column isolation & termination.
    let mut v = loaded(
        "/fixture",
        children("/fixture", &["a.txt", "b.txt", "c.txt", "d.json", "e.json"]),
    );
    v.select(0, 4);
    let vs = [
        (2, Some(vec![4, 0, 2])),
        (4, Some(vec![4])),
        (3, Some(vec![3, 4])),
        (1, None),
    ];
    steps(
        &mut v,
        |s, f| s.extend_visual_selection(0, f, &[3, 4, 0, 2]),
        &vs,
    );
    let mut anchor = abc(true);
    assert!(anchor.set_selection_anchor(0, 2) && !anchor.set_selection_anchor(0, 9));
    assert_eq!(
        anchor.extend_visual_selection(0, 1, &[0, 1, 2]),
        Some(vec![1, 2])
    );

    let mut vw = five();
    assert!(vw.install_pane_fill(0, &[4], 3));
    assert_eq!(
        vw.start_visual(VisualKind::Select, Some(&GRP))
            .map(|(_, c, _)| c),
        Some(3)
    );
    let walk = |s: &mut NavigationState, p| {
        s.place_cursor(0, p).expect("ok");
        s.refresh_visual(Some(&GRP));
        sfill(s, 0)
    };
    assert_eq!(walk(&mut vw, 1), ["alpha", "bravo", "delta", "echo"]);
    assert_eq!(walk(&mut vw, 4), ["delta", "echo"]);
    vw.place_cursor(0, 1).expect("ok");
    vw.refresh_visual(Some(&GRP));
    assert_eq!(
        vw.toggle_visual_cursor(Some(&GRP)).map(|(_, c, _)| c),
        Some(1)
    );
    assert_eq!(walk(&mut vw, 2), ["alpha", "charlie", "delta", "echo"]);
    assert!(vw.leave_visual() && vw.visual_kind().is_none());
    vw.place_cursor(0, 0).expect("ok");
    vw.start_visual(VisualKind::Unset, Some(&GRP)).expect("ok");
    assert_eq!(walk(&mut vw, 2), ["delta", "echo"]);
    assert_eq!(walk(&mut vw, 4), ["charlie", "delta"]);

    let mut mc = abc(true);
    mc.descend(0, loc("/fixture/alpha"), RequestId(2));
    mc.apply_batch(
        RequestId(2),
        children("/fixture/alpha", &["one", "two", "three"]),
    );
    assert!(mc.select(1, 0) && mc.install_pane_fill(1, &[0, 2], 1));
    mc.focus_column(0);
    mc.start_visual(VisualKind::Select, None).expect("ok");
    mc.page_cursor(1, 1, None);
    mc.refresh_visual(None);
    assert_eq!(sfill(&mc, 0), ["alpha", "bravo"]);
    assert_eq!(sfill(&mc, 1), ["one", "two"]);
    mc.focus_column(1);
    assert_eq!(mc.visual_kind(), None);

    let mut t = loaded("/empty", vec![]);
    assert_eq!(t.start_visual(VisualKind::Select, None), None);
    list(&mut t, "/fixture", children("/fixture", &ABC));
    assert!(t.install_pane_fill(0, &[], 1) && t.start_visual(VisualKind::Select, None).is_some());
    t.reload_column(0, RequestId(3));
    t.apply_batch(RequestId(3), children("/fixture", &["alpha", "charlie"]));
    assert_eq!(t.visual_kind(), None);
    t.place_cursor(0, 1);
    t.start_visual(VisualKind::Unset, None).expect("ok");
    t.navigate(loc("/elsewhere"), RequestId(4));
    assert_eq!(t.visual_kind(), None);
}
