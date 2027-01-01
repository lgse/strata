// SPDX-License-Identifier: MIT

use std::sync::Arc;

use super::*;
use crate::services::search::{
    SearchScorer, SharedIndex, append_index_items, filter_score_normalized, index_filter,
    start_search_session,
};

#[test]
fn multi_root_ranking_dedup_budgets_missing_hidden_limit_and_drop() {
    let tmp = tempfile::tempdir().expect("ok");
    let (home, usb) = (
        tmp.path().join("home"),
        tmp.path().join("run/media/user/USB"),
    );
    let (hm, um, dm) = (
        fixture_file(&home, "needle.txt"),
        fixture_file(&usb, "needle.txt"),
        fixture_file(&usb, "archive/needle.txt"),
    );
    fixture_file(tmp.path(), "outside-needle.txt");
    fixture_file(&home, ".hidden-needle.txt");
    fixture_file(&usb, ".hidden-needle.txt");

    let (s, e) = index_trees(vec![home.clone(), usb.clone()], false);
    let (it, cov) = qitems(&s, &e, "NEEDLE");
    assert!(!cov.is_partial() && it.len() == 3 && it[2].path == dm);
    assert!(it[..2].iter().any(|i| i.path == hm) && it[..2].iter().any(|i| i.path == um));
    drop(s);

    let (sh, eh) = index_trees(vec![home.clone(), usb.clone()], true);
    assert_eq!(qnames(&sh, &eh, "needle").len(), 5);
    drop(sh);

    // Duplicate & nested roots emit each path once; missing root marks unreadable.
    let nested = home.join("USB/nested");
    let (n1, n2) = (
        fixture_file(&home.join("USB"), "dup.txt"),
        fixture_file(&nested, "dup.txt"),
    );
    let (ds, de) = index_trees(
        vec![home.clone(), home.join("USB"), home.clone(), nested],
        false,
    );
    let (dit, dcov) = qitems(&ds, &de, "dup");
    assert!(
        !dcov.is_partial()
            && dit.len() == 2
            && dit.iter().any(|i| i.path == n1)
            && dit.iter().any(|i| i.path == n2)
    );
    drop(ds);

    let (ms, me) = index_trees(vec![tmp.path().join("removed"), home.clone()], false);
    let (mit, mcov) = qitems(&ms, &me, "needle");
    assert!(mcov.unreadable && !mcov.entry_limit && mit.len() == 1 && mit[0].path == hm);
    drop(ms);

    // Shared entry budget, shared result limit, and drop stops worker.
    let fair = tempfile::tempdir().expect("ok");
    let (fh, fu, fb) = (
        fair.path().join("home"),
        fair.path().join("USB"),
        fair.path().join("Backup"),
    );
    for i in 0..80 {
        fixture_file(&fh, format!("needle-{i}.txt"));
        fixture_file(&fu, format!("needle-{i}.txt"));
    }
    let fbm = fixture_file(&fb, "needle.txt");
    let (bs, be) = index_trees_with_budget(
        vec![fh.clone(), fu.clone(), fb],
        false,
        3,
        64,
        Duration::from_secs(10),
    );
    let (bit, bcov) = qitems(&bs, &be, "needle");
    assert!(bcov.entry_limit && bit.len() == 3 && bit.iter().any(|i| i.path == fbm));
    drop(bs);

    let (ls, le) = index_trees(vec![fh.clone(), fu.clone()], false);
    let (lit, lcov) = qitems(&ls, &le, "needle");
    assert!(
        !lcov.is_partial()
            && lit.len() == super::super::RESULT_LIMIT
            && lit.iter().any(|i| i.path.starts_with(&fh))
            && lit.iter().any(|i| i.path.starts_with(&fu))
    );
    drop(ls);
    assert_worker_stopped(&le);
}

#[test]
fn stray_gitignore_hides_files_from_filters_but_not_from_global_search() {
    let tmp = tempfile::tempdir().expect("ok");
    let root = tmp.path();
    for f in [
        "docs/needle.txt",
        "skipped/needle.txt",
        "repo/needle.txt",
        "repo/dist/needle.txt",
    ] {
        fixture_file(root, f);
    }
    fs::write(root.join(".gitignore"), "*\n").expect("ok");
    fs::write(root.join(".ignore"), "skipped/\n").expect("ok");
    fs::create_dir(root.join("repo/.git")).expect("ok");
    fs::write(root.join("repo/.gitignore"), "dist/\n").expect("ok");

    let (s, e) = index_tree(root.to_path_buf(), false);
    let mut found = qpaths(&s, &e, "needle.txt");
    found.sort();
    assert_eq!(
        found,
        [root.join("docs/needle.txt"), root.join("repo/needle.txt")]
    );

    for folder in [root.to_path_buf(), root.join("docs")] {
        let (s, e) = index_filter(folder, false, true, SearchLimits::default());
        assert!(qpaths(&s, &e, "needle.txt").is_empty());
    }
}

#[test]
fn scope_filters_wildcards_typos_multi_word_and_isolation() {
    let tmp = tempfile::tempdir().expect("ok");
    let root = tmp.path();
    for dir in ["needle-folder", "nested/deep", "node_modules"] {
        fs::create_dir_all(root.join(dir)).expect("ok");
    }
    for f in ["needle.txt", ".needle-hidden", "nested/deep/needle.txt"] {
        fixture_file(root, f);
    }
    fs::write(root.join(".ignore"), "needle.txt\n").expect("ok");

    let (local, lev) = index_filter(root.to_path_buf(), false, false, SearchLimits::default());
    assert!(
        qitems(&local, &lev, "node_modules")
            .0
            .iter()
            .any(|i| i.is_directory)
    );
    for hid in [false, true] {
        let (s, e) = index_filter(root.to_path_buf(), hid, false, SearchLimits::default());
        let (it, cov) = qitems(&s, &e, "needle");
        assert!(
            !cov.is_partial()
                && it.iter().all(|i| i.path.parent() == Some(root))
                && it.len() == if hid { 3 } else { 2 }
        );
    }
    fs::remove_file(root.join(".ignore")).expect("ok");
    let (rec, _) = index_filter(root.to_path_buf(), false, true, SearchLimits::default());
    let (glob, _) = index_tree(root.to_path_buf(), false);
    let (glob_again, _) = index_tree(root.to_path_buf(), false);
    assert!(!Arc::ptr_eq(&rec.index, &local.index) && !Arc::ptr_eq(&rec.index, &glob.index));
    assert!(Arc::ptr_eq(&glob.index, &glob_again.index));
    let (sr, se) = index_filter(root.join("nested"), false, true, SearchLimits::default());
    assert_eq!(
        qpaths(&sr, &se, "needle"),
        [root.join("nested/deep/needle.txt")]
    );
    drop((local, rec, glob, glob_again, sr));

    let wf = tempfile::tempdir().expect("ok");
    for f in [
        "clip.MOV",
        "IMG_001.MOV",
        "IMG_001.jpg",
        "clip.MOV.bak",
        ".hidden.MOV",
        "album.MOV/deep.MOV",
        "strata-trash.svg",
        "strata-trahs.svg",
        "strata-search.svg",
        "ducks_in_the_pool.txt",
        "nested/duck txt notes.md",
        "nested/subfolder/notes.txt",
    ] {
        fixture_file(wf.path(), f);
    }
    for rec in [false, true] {
        let (s, e) = index_filter(wf.path().to_path_buf(), false, rec, SearchLimits::default());
        let mut exp: HashSet<_> = ["album.MOV", "clip.MOV", "IMG_001.MOV"]
            .map(|n| wf.path().join(n))
            .into();
        if rec {
            exp.insert(wf.path().join("album.MOV/deep.MOV"));
        }
        assert_eq!(
            qpaths(&s, &e, "*.MOV").into_iter().collect::<HashSet<_>>(),
            exp
        );
        for q in ["trash", "trahs"] {
            let ns = qnames(&s, &e, q);
            assert_eq!(
                ns.iter().position(|n| n == "strata-trahs.svg"),
                Some(if q == "trash" { ns.len() - 1 } else { 0 })
            );
        }
        assert_eq!(
            qnames(&s, &e, "duck txt"),
            if rec {
                vec!["duck txt notes.md", "ducks_in_the_pool.txt"]
            } else {
                vec!["ducks_in_the_pool.txt"]
            }
        );
    }
    let (hs, he) = index_filter(
        wf.path().to_path_buf(),
        true,
        false,
        SearchLimits::default(),
    );
    assert!(qnames(&hs, &he, "*.MOV").iter().any(|n| n == ".hidden.MOV"));
    let (gs, ge) = index_trees_with_exclusions(
        vec![wf.path().to_path_buf()],
        false,
        vec![],
        SearchLimits::default(),
    );
    assert_eq!(
        (
            qnames(&gs, &ge, "duck txt"),
            qnames(&gs, &ge, "subfolder txt")
        ),
        (
            vec!["duck txt notes.md".into(), "ducks_in_the_pool.txt".into()],
            vec!["notes.txt".into()]
        )
    );

    // Session-local wildcard scorer vs global fuzzy scorer on the same SharedIndex.
    let idx = Arc::new(SharedIndex::new());
    let (filt, fe) = start_search_session(idx.clone(), SearchScorer::Name(filter_score_normalized));
    assert!(qnames(&filt, &fe, "*.MOV").is_empty());
    let bt = tempfile::tempdir().expect("ok");
    let mut batch: Vec<_> = ["clip.MOV", "clip.MOV.bak", "*.MOV", "IMG_001.jpg"]
        .into_iter()
        .map(|n| {
            fs::write(bt.path().join(n), b"").expect("ok");
            SearchItem::for_test(bt.path().join(n), false)
        })
        .collect();
    append_index_items(&idx, &mut batch, false, SearchCoverage::default());
    idx.broadcast_change();
    let SearchEvent::Results { items: inc, .. } = wait_for_results(&fe).expect("ok");
    assert!(inc.len() == 2 && qitems(&filt, &fe, "*.MOV").0 == inc);
    let (gs, ge) = start_search_session(idx, SearchScorer::Name(fuzzy_score_normalized));
    assert_eq!(qnames(&gs, &ge, "*.MOV"), ["*.MOV"]);
}
