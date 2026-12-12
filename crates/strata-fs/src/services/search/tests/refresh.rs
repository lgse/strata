// SPDX-License-Identifier: MIT

use std::{collections::BTreeSet, fs};

use super::super::*;

fn await_paths(ev: &Receiver<SearchEvent>, root: &Path, exp: &[&str]) {
    let exp: BTreeSet<_> = exp.iter().map(|p| root.join(p)).collect();
    let dl = Instant::now() + Duration::from_secs(5);
    let mut last = None;
    while Instant::now() < dl {
        if let Ok(SearchEvent::Results {
            query,
            items,
            indexing,
            ..
        }) = ev.recv_timeout(Duration::from_millis(100))
        {
            let paths: BTreeSet<_> = items.into_iter().map(|i| i.path).collect();
            if !query.is_empty() && !indexing && paths == exp {
                return;
            }
            last = Some((query, paths));
        }
    }
    panic!("expected {exp:?}, last {last:?}");
}

fn await_done(ev: &Receiver<SearchEvent>) -> (Vec<SearchItem>, bool, SearchCoverage) {
    let dl = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(Instant::now() < dl);
        if let Ok(SearchEvent::Results {
            items,
            indexing: false,
            has_more,
            coverage,
            ..
        }) = ev.recv_timeout(Duration::from_millis(100))
        {
            return (items, has_more, coverage);
        }
    }
}

fn rev(h: &SearchHandle) -> usize {
    h.index
        .state
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .revision
}
fn rescans(h: &SearchHandle) -> usize {
    h.index.refresh_requested.load(Ordering::Acquire)
}
fn open_filter(p: PathBuf, hid: bool, rec: bool) -> (SearchHandle, Receiver<SearchEvent>) {
    index_filter(p, hid, rec, SearchLimits::default())
}

#[test]
fn dropping_one_handle_stops_only_its_worker() {
    let tmp = tempfile::tempdir().expect("ok");
    let root = tmp.path();
    let old = super::fixture_file(root, "old-needle.txt");
    let (first, first_events) = index_tree(root.to_path_buf(), false);
    let (second, second_events) = index_tree(root.to_path_buf(), false);
    let index = first.index.clone();
    assert!(first.shares_index_with(&second));

    first.query("needle");
    second.query("missing");
    await_paths(&first_events, root, &["old-needle.txt"]);
    await_paths(&second_events, root, &[]);
    drop(first);
    super::assert_worker_stopped(&first_events);
    assert!(!index.is_retired());
    second.query("needle");
    await_paths(&second_events, root, &["old-needle.txt"]);

    fs::remove_file(old).expect("ok");
    refresh_search_indexes_for_directory(root);
    await_paths(&second_events, root, &[]);
    drop(second);
    assert!(index.is_retired());
    super::fixture_file(root, "new-needle.txt");
    let (third, third_events) = index_tree(root.to_path_buf(), false);
    assert!(!Arc::ptr_eq(&index, &third.index));
    third.query("needle");
    await_paths(&third_events, root, &["new-needle.txt"]);
}

#[test]
fn continuation_late_batches_renames_and_relocated_roots() {
    let tmp = tempfile::tempdir().expect("ok");
    for i in 0..120 {
        fs::write(tmp.path().join(format!("needle-{i:03}.txt")), "b").expect("ok");
    }
    let last = tmp.path().join("needle-picture-with-long-name.png");
    fs::write(&last, "b").expect("ok");
    let (h, ev) = open_filter(tmp.path().to_path_buf(), false, true);
    h.query("needle");
    let (first, more, _) = await_done(&ev);
    assert!(more && !first.iter().any(|i| i.path == last));
    h.query_candidates("needle", first.len() * 2);
    let (exp, more, _) = await_done(&ev);
    assert!(!more && exp.iter().any(|i| i.path == last) && exp.starts_with(&first));
    h.query("needle");
    assert_eq!(await_done(&ev).0, first);

    // Late batches from superseded walk rejected.
    let lt = tempfile::tempdir().expect("ok");
    let lr = lt.path();
    for n in ["needle.txt", "needle-stale.txt", ".needle-late.txt"] {
        fs::write(lr.join(n), "b").expect("ok");
    }
    let idx = Arc::new(SharedIndex::new());
    let mut old = vec![
        SearchItem::new(lr.join("needle.txt"), lr, false),
        SearchItem::new(lr.join("needle-stale.txt"), lr, false),
    ];
    append_index_items(&idx, &mut old, false, SearchCoverage::default());
    let (lh, le) = start_search_session(idx.clone(), SearchScorer::Name(fuzzy_score_normalized));
    lh.query("needle");
    await_paths(&le, lr, &["needle.txt", "needle-stale.txt"]);
    fs::rename(lr.join("needle.txt"), lr.join("needle-renamed.txt")).expect("ok");
    fs::remove_file(lr.join("needle-stale.txt")).expect("ok");
    let ex = SearchExclusions::default();
    request_index_refresh(
        idx.clone(),
        vec![lr.to_path_buf()],
        false,
        true,
        ex,
        RefreshMode::Restart,
    );
    await_paths(&le, lr, &["needle-renamed.txt"]);
    let mut late = vec![SearchItem::new(lr.join(".needle-late.txt"), lr, false)];
    append_index_items(&idx, &mut late, false, SearchCoverage::default());
    idx.broadcast_change();
    await_paths(&le, lr, &["needle-renamed.txt"]);

    // Rename refresh: shared sessions, exclusions isolation, coalescing, hidden dir toggle.
    let rt = tempfile::tempdir().expect("ok");
    let r = rt.path();
    fs::create_dir(r.join("priv")).expect("ok");
    fs::write(r.join("priv/needle-hidden.txt"), "h").expect("ok");
    fs::write(r.join("needle.txt"), "v").expect("ok");
    let lim = SearchLimits::default();
    let (g, ge) =
        index_trees_with_exclusions(vec![r.to_path_buf()], false, vec!["priv".into()], lim);
    let (f1, fe1) = open_filter(r.to_path_buf(), false, true);
    let (f2, fe2) = open_filter(r.to_path_buf(), false, true);
    assert!(Arc::ptr_eq(&f1.index, &f2.index));
    g.query("needle");
    f1.query("needle");
    f2.query("txt");
    await_paths(&ge, r, &["needle.txt"]);
    await_paths(&fe1, r, &["needle.txt", "priv/needle-hidden.txt"]);
    let lock = REFRESH_TRAVERSAL.lock().unwrap_or_else(|p| p.into_inner());
    for (a, b) in [
        ("needle.txt", "needle-next.txt"),
        ("needle-next.txt", "needle-final.txt"),
    ] {
        fs::rename(r.join(a), r.join(b)).expect("ok");
        refresh_search_indexes_for_rename(&r.join(a), &r.join(b));
    }
    drop(lock);
    await_paths(&ge, r, &["needle-final.txt"]);
    await_paths(&fe1, r, &["needle-final.txt", "priv/needle-hidden.txt"]);
    await_paths(&fe2, r, &["needle-final.txt", "priv/needle-hidden.txt"]);

    let ht = tempfile::tempdir().expect("ok");
    let hr = ht.path();
    fs::create_dir(hr.join(".needle-dir")).expect("ok");
    fs::write(hr.join(".needle-dir/needle.txt"), "b").expect("ok");
    let hid_exp: &[&str] = &[".needle-dir", ".needle-dir/needle.txt"];
    let sess = [false, true].map(|hid| {
        let (h, e) = open_filter(hr.to_path_buf(), hid, true);
        h.query("needle");
        await_paths(&e, hr, if hid { hid_exp } else { &[] });
        (h, e, hid)
    });
    fs::rename(hr.join(".needle-dir"), hr.join("needle-dir")).expect("ok");
    refresh_search_indexes_for_rename(&hr.join(".needle-dir"), &hr.join("needle-dir"));
    for (_, e, _) in &sess {
        await_paths(e, hr, &["needle-dir", "needle-dir/needle.txt"]);
    }
    fs::rename(hr.join("needle-dir"), hr.join(".needle-dir")).expect("ok");
    refresh_search_indexes_for_rename(&hr.join("needle-dir"), &hr.join(".needle-dir"));
    for (_, e, hid) in &sess {
        await_paths(e, hr, if *hid { hid_exp } else { &[] });
    }

    // Relocated multi-root stays shareable and follows child renames.
    let mt = tempfile::tempdir().expect("ok");
    let mr = mt.path();
    fs::create_dir_all(mr.join("old/sub/deep")).expect("ok");
    fs::create_dir(mr.join("stable")).expect("ok");
    for f in [
        "old/sub/needle.txt",
        "old/sub/deep/needle-c.txt",
        "stable/needle-s.txt",
    ] {
        fs::write(mr.join(f), "b").expect("ok");
    }
    let sc = SearchScorer::Name(fuzzy_score_normalized);
    let open_sc = |roots| index_scoped(roots, false, true, sc.clone(), vec![], lim);
    let (h, e) = open_sc(vec![mr.join("old/sub"), mr.join("stable")]);
    h.query("needle");
    await_paths(
        &e,
        mr,
        &[
            "old/sub/needle.txt",
            "old/sub/deep/needle-c.txt",
            "stable/needle-s.txt",
        ],
    );
    fs::rename(mr.join("old"), mr.join("new")).expect("ok");
    refresh_search_indexes_for_rename(&mr.join("old"), &mr.join("new"));
    let moved = [
        "new/sub/needle.txt",
        "new/sub/deep/needle-c.txt",
        "stable/needle-s.txt",
    ];
    await_paths(&e, mr, &moved);
    let (h2, e2) = open_sc(vec![mr.join("new/sub"), mr.join("stable")]);
    assert!(Arc::ptr_eq(&h.index, &h2.index));
    h2.query("needle");
    await_paths(&e2, mr, &moved);
    let (nf, nt) = (
        mr.join("new/sub/needle.txt"),
        mr.join("new/sub/needle-r.txt"),
    );
    fs::rename(&nf, &nt).expect("ok");
    refresh_search_indexes_for_rename(&nf, &nt);
    let ren = [
        "new/sub/needle-r.txt",
        "new/sub/deep/needle-c.txt",
        "stable/needle-s.txt",
    ];
    await_paths(&e, mr, &ren);
    await_paths(&e2, mr, &ren);
}

#[test]
fn external_changes_respect_scope_limits_moves_and_pruned_dirs() {
    let tmp = tempfile::tempdir().expect("ok");
    let r = tmp.path();
    fs::create_dir(r.join("sub")).expect("ok");
    fs::create_dir(r.join("other")).expect("ok");
    let open = |p: PathBuf, rec: bool| {
        let (h, e) = open_filter(p, false, rec);
        h.query("needle");
        await_paths(&e, r, &[]);
        (h, e)
    };
    let (flat, fe) = open(r.to_path_buf(), false);
    let (deep, de) = open(r.to_path_buf(), true);
    let (unrel, _) = open(r.join("other"), true);
    let (un_n, un_r) = (rescans(&unrel), rev(&unrel));

    fs::write(r.join("needle-top.txt"), "b").expect("ok");
    refresh_search_indexes_for_directory(r);
    await_paths(&fe, r, &["needle-top.txt"]);
    await_paths(&de, r, &["needle-top.txt"]);
    let flat_n = rescans(&flat);
    fs::write(r.join("sub/needle-deep.txt"), "b").expect("ok");
    refresh_search_indexes_for_directory(&r.join("sub"));
    await_paths(&de, r, &["needle-top.txt", "sub/needle-deep.txt"]);
    assert_eq!(rescans(&flat), flat_n);
    assert_eq!((rescans(&unrel), rev(&unrel)), (un_n, un_r));
    fs::remove_file(r.join("needle-top.txt")).expect("ok");
    refresh_search_indexes_for_directory(r);
    await_paths(&fe, r, &[]);
    await_paths(&de, r, &["sub/needle-deep.txt"]);
    drop((flat, deep, unrel));

    // Rescan keeps original entry limits.
    let lim = tempfile::tempdir().expect("ok");
    for i in 1..=3 {
        fs::write(lim.path().join(format!("needle-{i}.txt")), "b").expect("ok");
    }
    let caps = SearchLimits {
        max_entries: Some(2),
        ..Default::default()
    };
    let (lh, le) = index_trees_with_exclusions(vec![lim.path().to_path_buf()], false, vec![], caps);
    lh.query("needle");
    let (it, _, cov) = await_done(&le);
    assert!(cov.entry_limit && it.len() == 2);
    let r0 = rev(&lh);
    fs::write(lim.path().join("needle-4.txt"), "b").expect("ok");
    refresh_search_indexes_for_directory(lim.path());
    let dl = Instant::now() + Duration::from_secs(5);
    while rev(&lh) == r0 {
        assert!(Instant::now() < dl);
        std::thread::sleep(Duration::from_millis(20));
    }
    lh.query("needle");
    let (it, _, cov) = await_done(&le);
    assert!(cov.entry_limit && it.len() == 2);
    drop(lh);

    // Rescan during refresh joins; external moves restart only moved root.
    let mv = tempfile::tempdir().expect("ok");
    let mr = mv.path();
    fs::create_dir(mr.join("old")).expect("ok");
    fs::write(mr.join("old/needle.txt"), "b").expect("ok");
    fs::write(mr.join("needle.part"), "b").expect("ok");
    let (parent, pe) = open_filter(mr.to_path_buf(), false, true);
    let (moved, me) = open_filter(mr.join("old"), false, true);
    parent.query("needle");
    moved.query("needle");
    await_paths(&pe, mr, &["needle.part", "old/needle.txt"]);
    await_paths(&me, mr, &["old/needle.txt"]);
    let lock = REFRESH_TRAVERSAL.lock().unwrap_or_else(|p| p.into_inner());
    refresh_search_indexes_for_directory(mr);
    let (pw, mi) = (rescans(&parent), rescans(&moved));
    for (a, b) in [("needle.part", "needle.txt"), ("old", "new")] {
        fs::rename(mr.join(a), mr.join(b)).expect("ok");
        rebase_search_indexes(&mr.join(a), &mr.join(b), RenameScope::Moved);
        refresh_search_indexes_for_directory(mr);
    }
    assert!(rescans(&parent) == pw && rescans(&moved) > mi);
    drop(lock);
    await_paths(&pe, mr, &["needle.txt", "new/needle.txt"]);
    await_paths(&me, mr, &["new/needle.txt"]);

    // Pruned/deep/excluded folders don't trigger rescans, ordinary folders do.
    let pt = tempfile::tempdir().expect("ok");
    let dlim = SearchLimits::default();
    let (ph, pe) = index_trees_with_exclusions(
        vec![pt.path().to_path_buf()],
        false,
        vec!["priv".into()],
        dlim,
    );
    ph.query("needle");
    await_paths(&pe, pt.path(), &[]);
    let deep_p: PathBuf = (0..MAX_INDEX_DEPTH).map(|l| format!("d{l}")).collect();
    for (dir, exp) in [
        (PathBuf::from("target/debug"), false),
        (PathBuf::from(".config/app"), false),
        (deep_p, false),
        (PathBuf::from("priv/notes"), false),
        (PathBuf::from("docs/notes"), true),
    ] {
        let before = rescans(&ph);
        refresh_search_indexes_for_directory(&pt.path().join(&dir));
        assert_eq!(rescans(&ph) > before, exp);
    }
}
