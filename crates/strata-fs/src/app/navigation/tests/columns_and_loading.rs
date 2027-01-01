// SPDX-License-Identifier: MIT

use super::*;

fn docs(n: &str) -> FileEntry {
    child("/docs", n)
}
fn other(n: &str) -> FileEntry {
    FileEntry {
        kind: EntryKind::Other,
        ..docs(n)
    }
}
fn mixed_docs() -> Vec<FileEntry> {
    vec![other("a"), hidden("/docs/.b", ".b"), docs("c"), docs("d")]
}
fn landed(s: &NavigationState, n: &str) -> (Vec<usize>, Focus) {
    let p = s.columns[0]
        .entries
        .iter()
        .position(|e| e.display_name == n);
    (p.into_iter().collect(), Some((0, p)))
}

#[test]
fn columns_focus_relocation_closing_and_history() {
    let mut s = loaded("/fixture", children("/fixture", &["alpha", "bravo"]));
    s.set_selection(0, &[0, 1], Some(1));
    let local = s.column_preferences(0).expect("ok");
    let defs = ViewPreferences {
        sort_key: SortKey::Size,
        sort_direction: SortDirection::Descending,
        ..local
    };
    s.set_default_preferences(defs);
    assert_eq!(s.column_preferences(0), Some(local));
    assert!(s.descend(0, loc("/fixture/alpha"), RequestId(2)));
    assert_eq!(s.column_preferences(1), Some(defs));
    let path = s.current_path();
    assert!(s.focus_column(0) && s.current_path() == path);
    assert_eq!(fill_focus(&s, 0), (vec![0, 1], Some((0, Some(1)))));
    assert!(s.focus_column(1) && !s.focus_column(2) && s.active_focus() == Some((1, None)));
    assert!(s.select(0, 1) && s.active_child_position(0) == Some(0));
    assert!(s.descend(1, loc("/fixture/alpha/deep"), RequestId(3)));
    assert!(s.descend(0, loc("/fixture/bravo"), RequestId(4)));
    assert_eq!(s.columns.len(), 2);
    assert_eq!(s.columns[1].location, loc("/fixture/bravo"));

    let mut p = loaded("/home", vec![entry("/home/projects")]);
    open_first(&mut p, 0, "/home/projects", 2);
    p.select_first_on_load(1);
    p.apply_batch(RequestId(2), vec![entry("/home/projects/strata")]);
    assert_eq!(p.focus_parent(), Some((0, Some(0))));
    assert_eq!(
        (p.focus_child(), p.focus_child()),
        (Some((1, Some(0))), None)
    );
    assert!(
        p.select(1, 0) && !p.active_selection_contains(0, 0) && p.active_selection_contains(1, 0)
    );
    open_first(&mut p, 1, "/home/projects/strata", 3);
    assert_eq!(p.close_from(1), Some((0, Some(0))));
    assert_eq!(
        (p.columns.len(), p.close_from(0), p.close_deepest()),
        (1, None, None)
    );
    open_first(&mut p, 0, "/home/projects", 4);
    assert_eq!(
        (p.close_deepest(), p.columns.len()),
        (Some((0, Some(0))), 1)
    );

    // Entering an already-loaded cursorless child places a load cursor, not a fill.
    let mut mir = loaded("/home", vec![entry("/home/items")]);
    assert!(mir.descend(0, loc("/home/items"), RequestId(2)));
    assert!(mir.focus_column(0));
    mir.apply_batch(RequestId(2), children("/home/items", &["a", "b", "c"]));
    mir.finish(RequestId(2), false, None, None);
    assert_eq!(mir.focus_child(), Some((1, Some(0))));
    assert!(
        mir.selection_is_load_cursor()
            && mir.selected_positions(1) == [0]
            && mir.filled_entries(1).is_empty()
    );
    assert_eq!(mir.place_cursor(1, 1), Some(true));
    assert!(mir.selected_positions(1).is_empty() && !mir.selection_is_load_cursor());
    assert_eq!(mir.toggle_cursor_fill(), CursorToggle::Added);
    assert_eq!(mir.selected_positions(1), [1]);
    assert_eq!(mir.focus_parent(), Some((0, Some(0))));
    assert_eq!(mir.focus_child(), Some((1, Some(1))));
    assert!(!mir.selection_is_load_cursor() && mir.selected_positions(1) == [1]);

    // Relocating preserves selection/prefs/active depth & rejects stale batches.
    let mut rel = loaded("/home", vec![named("/home/old", "old")]);
    open_first(&mut rel, 0, "/home/old", 2);
    rel.apply_batch(RequestId(2), children("/home/old", &["one", "two"]));
    rel.set_selection(1, &[0, 1], Some(1));
    rel.apply_sort_preferences(1, desc());
    rel.focus_column(0);
    rel.relocate_column(1, loc("/home/renamed"), RequestId(3));
    assert_eq!(rel.active_depth(), Some(0));
    assert_eq!(rel.column_preferences(1), Some(desc()));
    assert!(
        rel.apply_batch(RequestId(2), vec![named("/home/old/stale", "stale")])
            .is_none()
    );
    rel.apply_batch(RequestId(3), children("/home/renamed", &["one", "two"]));
    assert_eq!(rel.selected_positions(1), [0, 1]);
    let anchor = rel.columns[1].selection_anchor.as_ref().expect("ok");
    assert!(anchor.is_within(&loc("/home/renamed")));

    // History: back, forward, skip, go_parent.
    let mut h = NavigationState::default();
    assert!(!h.can_go_back() && !h.can_go_forward() && !h.can_go_parent());
    h.navigate(loc("/"), RequestId(1));
    assert!(!h.can_go_parent());
    h.navigate(loc("/home"), RequestId(2));
    assert!(h.can_go_back() && h.can_go_parent());
    assert!(h.descend(0, loc("/home/projects"), RequestId(3)));
    let back = h.go_back_to(1).expect("ok");
    assert_eq!(back.locations(), &[loc("/home")]);
    h.restore(back, [RequestId(4)]);
    let fwd = h.go_forward().expect("ok");
    assert_eq!(fwd.locations(), [loc("/home"), loc("/home/projects")]);
    h.restore(fwd, [RequestId(5), RequestId(6)]);
    assert_eq!(h.go_parent().expect("ok").locations(), &[loc("/home")]);

    let mut m = NavigationState::default();
    for (i, path) in ["/home", "/home/p", "/tmp", "/var"].into_iter().enumerate() {
        m.navigate(loc(path), RequestId(i as u64 + 1));
    }
    let full = ["/tmp", "/home/p", "/home"].map(loc);
    assert!(m.back_locations() == full && m.go_back_to(0).is_none() && m.go_back_to(4).is_none());
    let sk = m.go_back_to(2).expect("ok");
    m.restore(sk, [RequestId(5)]);
    assert_eq!(m.back_locations(), [loc("/home")]);
    for (req, exp) in [(6, "/tmp"), (7, "/var")] {
        let f = m.go_forward().expect("ok");
        assert_eq!(f.locations(), &[loc(exp)]);
        m.restore(f, [RequestId(req)]);
    }
    assert!(!m.can_go_forward() && m.back_locations() == full);
}

#[test]
fn loading_preferred_grouping_and_reload_invariants() {
    let mut s = NavigationState::default();
    s.navigate(loc("/home"), RequestId(1));
    assert_eq!(s.columns[0].load_state, LoadState::Loading);
    assert_eq!(s.depth_for_request(RequestId(1)), Some(0));
    s.navigate(loc("/empty"), RequestId(2));
    assert!(
        s.apply_batch(RequestId(1), vec![entry("/home/c")])
            .is_none()
    );
    assert_eq!(s.finish(RequestId(2), false, None, None), Some((0, false)));
    assert_eq!(s.columns[0].load_state, LoadState::Empty);
    s.reload_column(0, RequestId(4));
    assert_eq!(s.depth_for_request(RequestId(2)), None);
    assert_eq!(s.depth_for_request(RequestId(4)), Some(0));

    // Preferred location arrival & fallback across snapshot / split-batch modes.
    for split in [false, true] {
        let mut st = NavigationState::default();
        st.navigate(loc("/docs"), RequestId(1));
        st.prefer_location_on_load(0, loc("/docs/b2"));
        if split {
            st.apply_batch(RequestId(1), vec![docs("a1")]);
            assert!(st.selected_positions(0).is_empty());
            st.apply_batch(RequestId(1), vec![docs("b2"), docs("c3")]);
        } else {
            st.install_snapshot(RequestId(1), vec![docs("a1"), docs("b2"), docs("c3")]);
        }
        assert_eq!(st.selected_positions(0), [1]);
        assert_eq!(st.selection_anchor_position(0), Some(1));
    }
    let hid_b = vec![hidden("/docs/.b2", ".b2"), docs("a1"), docs("c3")];
    for (pref, list_e) in [
        ("/docs/b2", vec![docs("a1"), docs("c3")]),
        ("/docs/.b2", hid_b),
    ] {
        let mut st = NavigationState::default();
        st.navigate(loc("/docs"), RequestId(1));
        st.prefer_location_on_load(0, loc(pref));
        st.apply_batch(RequestId(1), list_e.clone());
        assert!(st.selected_positions(0).is_empty());
        st.finish(RequestId(1), false, None, None);
        let first = list_e.iter().position(|e| !e.is_hidden);
        assert_eq!(
            fill_focus(&st, 0),
            (first.into_iter().collect(), Some((0, first)))
        );
        assert!(!st.reveal_pending(0));
        assert!(
            st.take_unresolved_location_reveal(0, RequestId(1))
                .is_none()
        );
    }

    // Type-grouped first visit, batched grouped finish, and cursorless edge motion.
    let def_p = ViewPreferences::default();
    let type_asc = ViewPreferences {
        sort_key: SortKey::Type,
        folders_first: false,
        ..def_p
    };
    let files_only = vec![
        other("a"),
        FileEntry {
            kind: EntryKind::SymbolicLink,
            ..docs("b")
        },
    ];
    for (root, grouped, prefs, es, exp) in [
        (loc("/docs"), false, def_p, mixed_docs(), "a"),
        (loc("/docs"), true, def_p, mixed_docs(), "c"),
        (loc("/docs"), true, def_p, files_only, "b"),
        (loc("/docs"), true, type_asc, mixed_docs(), "a"),
        (Location::uri("recent:///"), true, def_p, mixed_docs(), "a"),
    ] {
        let mut st = NavigationState::with_preferences(prefs);
        st.set_type_grouping(grouped);
        st.navigate(root, RequestId(1));
        st.select_first_on_load(0);
        st.install_snapshot(RequestId(1), es);
        assert_eq!(fill_focus(&st, 0), landed(&st, exp));
    }
    // Hidden entries follow every group in the column but stay inside their own group on screen.
    for (show_hidden, direction, exp) in [
        (true, 1, ".a.json"),
        (true, -1, "z.pdf"),
        (false, 1, "z.pdf"),
        (false, -1, "z.pdf"),
    ] {
        let mut st = NavigationState::with_preferences(ViewPreferences {
            show_hidden,
            hidden_last: true,
            ..type_asc
        });
        st.set_type_grouping(true);
        st.navigate(loc("/docs"), RequestId(1));
        let dotted = FileEntry {
            kind: EntryKind::File,
            ..hidden("/docs/.a.json", ".a.json")
        };
        st.apply_batch(RequestId(1), vec![dotted, file("/docs/z.pdf", "z.pdf")]);
        assert_eq!(col_names(&st, 0), ["z.pdf", ".a.json"]);
        let landed = st.move_selection(direction).map(|(_, p)| p);
        assert_eq!(
            landed.map(|p| st.columns[0].entries[p].display_name.as_str()),
            Some(exp)
        );
    }
    let mut b = NavigationState::default();
    b.set_type_grouping(true);
    b.navigate(loc("/docs"), RequestId(1));
    b.select_first_on_load(0);
    b.apply_batch(RequestId(1), vec![other("a")]);
    assert!(b.selected_positions(0).is_empty());
    b.apply_batch(RequestId(1), vec![docs("c")]);
    assert_eq!(b.finish(RequestId(1), false, None, None), Some((0, true)));
    assert_eq!(fill_focus(&b, 0), landed(&b, "c"));

    for (grouped, ext, dir, exp) in [
        (false, false, 1, "a"),
        (true, false, 1, "c"),
        (true, false, -1, "a"),
        (true, true, 1, "c"),
    ] {
        let mut st = NavigationState::default();
        st.set_type_grouping(grouped);
        st.navigate(loc("/docs"), RequestId(1));
        st.install_snapshot(RequestId(1), mixed_docs());
        let p = if ext {
            st.extend_selection(dir).map(|(_, p, _)| p)
        } else {
            st.move_selection(dir).map(|(_, p)| p)
        };
        assert_eq!(
            p.map(|p| st.columns[0].entries[p].display_name.as_str()),
            Some(exp)
        );
    }

    // Reload: rename/reveal rebase, flag reset, selection/focus restore, neighbor fallback, child deselect.
    let mut r1 = loaded("/home", vec![named("/home/old", "old")]);
    r1.select(0, 0);
    r1.reload_column(0, RequestId(2));
    let mv = DirectoryChange::Move {
        from: loc("/home/old"),
        entry: named("/home/new", "new"),
    };
    r1.apply_directory_change(0, &loc("/home"), mv);
    r1.install_snapshot(RequestId(2), vec![named("/home/new", "new")]);
    assert_eq!(r1.focused_entry().expect("ok").2.location, loc("/home/new"));

    let mut r2 = NavigationState::default();
    r2.navigate(loc("/home/old"), RequestId(1));
    r2.select_locations_on_load(0, vec![loc("/home/old/b"), loc("/home/old/a")]);
    r2.relocate_column(0, loc("/home/new"), RequestId(2));
    r2.install_snapshot(RequestId(2), children("/home/new", &["a", "b"]));
    assert_eq!(r2.selected_positions(0), [0, 1]);
    assert_eq!(
        r2.focused_entry().expect("ok").2.location,
        loc("/home/new/b")
    );

    let mut fl = NavigationState::default();
    fl.navigate(loc("/partial"), RequestId(1));
    assert_eq!(
        fl.finish(RequestId(1), true, None, Some(false)),
        Some((0, false))
    );
    assert!(fl.columns[0].truncated && fl.can_delete_at(0) == Some(false));
    fl.reload_column(0, RequestId(2));
    assert!(!fl.columns[0].truncated && fl.can_delete_at(0).is_none());

    let mut mu = abc(false);
    assert!(mu.set_selection(0, &[0, 1], Some(2)));
    mu.reload_column(0, RequestId(2));
    mu.install_snapshot(RequestId(2), children("/fixture", &ABC));
    assert_eq!(fill_focus(&mu, 0), (vec![0, 1], Some((0, Some(2)))));
    mu.reload_column(0, RequestId(3));
    mu.install_snapshot(RequestId(3), children("/fixture", &["alpha", "bravo"]));
    assert_eq!(fill_focus(&mu, 0), (vec![0, 1], Some((0, Some(0)))));

    for (cur, rem, exp, reloads) in [
        (2, &["alpha", "bravo"][..], Some(1), 1),
        (1, &["alpha", "charlie"], Some(1), 2),
        (0, &[], None, 1),
    ] {
        let mut st = abc(false);
        assert!(st.set_selection(0, &[cur], Some(cur)));
        for k in 0..reloads {
            st.reload_column(0, RequestId(2 + k));
        }
        st.install_snapshot(RequestId(1 + reloads), children("/fixture", rem));
        assert_eq!(fill_focus(&st, 0), (vec![], Some((0, exp))));
    }
    let mut ch = abc(false);
    assert!(
        ch.set_selection(0, &[1], Some(1)) && ch.descend(0, loc("/fixture/bravo"), RequestId(2))
    );
    ch.reload_column(0, RequestId(3));
    ch.install_snapshot(RequestId(3), children("/fixture", &["alpha", "charlie"]));
    assert_eq!(ch.columns[0].selected, None);
}
