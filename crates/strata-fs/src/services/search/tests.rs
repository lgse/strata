// SPDX-License-Identifier: MIT

mod mount_lanes;
mod multi_root_and_scope;
mod performance;
mod refresh;

use std::{
    collections::HashSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

use super::{
    PathAdmission, RefusedFolders, SearchCoverage, SearchEvent, SearchHandle, SearchItem,
    SearchLimits, admit_path, fuzzy_score_normalized, fuzzy_subsequence_score, index_folder_paths,
    index_tree, index_trees, index_trees_with_budget, index_trees_with_budget_and_exclusions,
    index_trees_with_exclusions, index_trees_with_scheduler_budget,
};

fn score_path(path: &str, q: &str, root: &Path) -> Option<i64> {
    let q = crate::services::search::fold_for_search(q);
    fuzzy_score_normalized(&SearchItem::new(PathBuf::from(path), root, false), &q)
}
fn fixture_file(root: &Path, rel: impl AsRef<Path>) -> PathBuf {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().expect("ok")).expect("ok");
    fs::write(&p, b"x").expect("ok");
    p
}
fn budget_tree(
    r: PathBuf,
    max: usize,
    depth: usize,
    dt: Duration,
) -> (SearchHandle, Receiver<SearchEvent>) {
    index_trees_with_budget(vec![r], false, max, depth, dt)
}
fn wait_for_results(rx: &Receiver<SearchEvent>) -> Option<SearchEvent> {
    let mut last = None;
    for _ in 0..40 {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(ev) => last = Some(ev),
            Err(_) if last.is_some() => break,
            Err(_) => {}
        }
    }
    last
}
fn qitems(
    s: &SearchHandle,
    rx: &Receiver<SearchEvent>,
    q: &str,
) -> (Vec<SearchItem>, SearchCoverage) {
    s.query(q);
    let SearchEvent::Results {
        items, coverage, ..
    } = wait_for_results(rx).expect("ok");
    (items, coverage)
}
fn qnames(s: &SearchHandle, rx: &Receiver<SearchEvent>, q: &str) -> Vec<String> {
    qitems(s, rx, q).0.into_iter().map(|i| i.name).collect()
}
fn qpaths(s: &SearchHandle, rx: &Receiver<SearchEvent>, q: &str) -> Vec<PathBuf> {
    qitems(s, rx, q).0.into_iter().map(|i| i.path).collect()
}

#[test]
fn scoring_tiers_multibyte_nfc_nfd_and_tie_breaking() {
    let (r, fr) = (Path::new("/home/me"), Path::new("/fixture"));
    let ex = score_path("/home/me/notes", "notes", r).expect("ok");
    let sub = score_path("/home/me/my-notes.txt", "notes", r).expect("ok");
    let fz = score_path("/home/me/nested-object-types.rs", "notes", r).expect("ok");
    assert!(ex > sub && sub > fz);
    assert!(score_path("/home/me/themes/azure/c.toml", "themes/azure", r).is_some());
    assert!(score_path("/home/me/a", "missing", r).is_none());

    let gt = |q, a: &str, b: &str| {
        let sa = score_path(&fr.join(a).to_string_lossy(), q, fr).expect("ok");
        let sb = score_path(&fr.join(b).to_string_lossy(), q, fr).expect("ok");
        assert!(sa > sb, "{q}: {sa} <= {sb}");
    };
    let deep = format!("{}{}duck txt.md", "a/".repeat(63), "x".repeat(200));
    gt("duck txt", &deep, "duck txt archive/notes.md");
    gt(
        "duck txt",
        &format!("{}duck{}.txt", "a/".repeat(63), "x".repeat(92)),
        "duck/notes.txt",
    );
    gt(
        "cat-01",
        "Cats/cat-01-photo.jpg",
        "bucket-cat/file-01-noise.jpg",
    );
    gt(
        "recording.mp4",
        "Videos/archive/recording.mp4",
        "Videos/old-recording.mp4",
    );
    assert!(score_path("/fixture/Cats/cat-02-photo.jpg", "cat-01", fr).is_none());
    assert!(fuzzy_subsequence_score("éa", "éa") > fuzzy_subsequence_score("é_a", "éa"));
    assert!(fuzzy_subsequence_score("配置", "配置") > fuzzy_subsequence_score("配/置", "配置"));

    let (nfc, nfd) = (
        "/fixture/r\u{e9}sum\u{e9}.txt",
        "/fixture/re\u{301}sume\u{301}.txt",
    );
    assert!(score_path(nfc, "re\u{301}sume\u{301}", fr) > score_path(nfc, "sum", fr));
    assert_eq!(
        score_path(nfc, "r\u{e9}sum\u{e9}", fr),
        score_path(nfd, "re\u{301}sume\u{301}", fr)
    );

    let mut ms = vec![];
    for n in ["gamma", "alpha", "delta", "beta"] {
        let item = SearchItem::new(fr.join(n), fr, false);
        super::scoring::insert_match_with_limit(&mut ms, 7, &item, 3);
    }
    let got: Vec<_> = ms.iter().map(|(_, i)| i.name.as_str()).collect();
    assert_eq!(got, ["alpha", "beta", "delta"]);
}

#[test]
fn indexing_ranking_nfc_bounded_matches_and_gone_filtering() {
    let tmp = tempfile::tempdir().expect("ok");
    let root = tmp.path().join("Videos");
    fixture_file(tmp.path(), "recording.mp4");
    for f in [
        "recording.mp4",
        "archive/recording.mp4",
        "archive/deep/recording.mp4",
        "re\u{301}sume\u{301}.txt",
    ] {
        fixture_file(&root, f);
    }
    let (s, e) = index_tree(root.clone(), false);
    let ev = e.recv_timeout(Duration::from_secs(2)).expect("ok");
    assert!(matches!(ev, SearchEvent::Results { query, indexing: false, .. } if query.is_empty()));
    let exp = [
        "recording.mp4",
        "archive/recording.mp4",
        "archive/deep/recording.mp4",
    ]
    .map(|p| root.join(p));
    assert_eq!(qpaths(&s, &e, "recording.mp4"), exp);
    assert_eq!(
        qnames(&s, &e, "r\u{e9}sum\u{e9}"),
        ["re\u{301}sume\u{301}.txt"]
    );
    drop(s);

    // Bounded best matches return first names in order, not walk order.
    let b = tempfile::tempdir().expect("ok");
    fs::write(b.path().join("needle"), b"x").expect("ok");
    for i in (0..120).rev() {
        fs::write(b.path().join(format!("needle-{i:03}")), b"x").expect("ok");
    }
    let (bs, be) = index_tree(b.path().to_path_buf(), false);
    let _ = be.recv_timeout(Duration::from_secs(2)).expect("ok");
    let exp: Vec<String> = std::iter::once("needle".into())
        .chain((0..99).map(|i| format!("needle-{i:03}")))
        .collect();
    assert_eq!(qnames(&bs, &be, "needle"), exp);

    // Only hits proven gone are dropped; dangling links & locked folders stay.
    let g = tempfile::tempdir().expect("ok");
    for p in [
        "needle-kept.txt",
        "needle-gone.txt",
        "locked/needle-locked.txt",
    ] {
        fixture_file(g.path(), p);
    }
    std::os::unix::fs::symlink(g.path().join("nowhere"), g.path().join("needle-dangling"))
        .expect("ok");
    let (gs, ge) = index_tree(g.path().to_path_buf(), false);
    assert_eq!(qnames(&gs, &ge, "needle").len(), 4);
    fs::remove_file(g.path().join("needle-gone.txt")).expect("ok");
    fs::set_permissions(g.path().join("locked"), fs::Permissions::from_mode(0o000)).expect("ok");
    let mut rem = qnames(&gs, &ge, "needl");
    let _ = fs::set_permissions(g.path().join("locked"), fs::Permissions::from_mode(0o755));
    rem.sort();
    assert_eq!(
        rem,
        ["needle-dangling", "needle-kept.txt", "needle-locked.txt"]
    );
}

#[test]
fn dedup_budgets_fences_pruning_and_exclusions() {
    let sec = Duration::from_secs(10);
    let (rep, lat, ov) = (
        PathBuf::from("/f/r"),
        PathBuf::from("/f/l"),
        PathBuf::from("/f/o"),
    );
    let mut seen = HashSet::new();
    assert_eq!(admit_path(&mut seen, &rep, 2), PathAdmission::Unique);
    assert_eq!(admit_path(&mut seen, &rep, 2), PathAdmission::Duplicate);
    assert_eq!(admit_path(&mut seen, &lat, 2), PathAdmission::Unique);
    assert_eq!(admit_path(&mut seen, &ov, 2), PathAdmission::EntryLimit);

    let tmp = tempfile::tempdir().expect("ok");
    for i in 0..5 {
        fixture_file(tmp.path(), format!("file-{i}.txt"));
    }
    fixture_file(tmp.path(), "nested/deep-file.txt");
    let r = tmp.path().to_path_buf();

    let (s, e) = budget_tree(r.clone(), 2, 64, sec);
    let (it, cov) = qitems(&s, &e, "file");
    assert!(cov.entry_limit && it.len() <= 2);
    drop(s);
    let (s, e) = budget_tree(r.clone(), usize::MAX, 64, Duration::from_nanos(1));
    assert!(qitems(&s, &e, "file").1.time_limit);
    drop(s);
    let (s, e) = budget_tree(r.clone(), usize::MAX, 1, sec);
    let (it, cov) = qitems(&s, &e, "file");
    assert!(cov.depth_limit && it.iter().all(|i| i.name != "deep-file.txt") && !it.is_empty());
    drop(s);

    // Limits keying & coverage settings pointer.
    let cap = SearchLimits {
        max_entries: Some(2),
        ..Default::default()
    };
    let uncap = SearchLimits {
        time_budget: None,
        max_entries: None,
    };
    let (l1, le1) = index_trees_with_exclusions(vec![r.clone()], false, vec![], cap);
    let (l2, le2) = index_trees_with_exclusions(vec![r.clone()], false, vec![], uncap);
    let (l3, _) = index_trees_with_exclusions(vec![r], false, vec![], cap);
    assert!(!l1.shares_index_with(&l2) && l1.shares_index_with(&l3));
    assert!(qitems(&l1, &le1, "file").1.entry_limit && qnames(&l2, &le2, "file").len() == 6);
    let ptr = "Raise the limits in Settings → General → Search & filtering.";
    let tl = SearchCoverage {
        time_limit: true,
        ..Default::default()
    };
    let ud = SearchCoverage {
        unreadable: true,
        depth_limit: true,
        ..Default::default()
    };
    assert!(tl.message().ends_with(ptr) && !ud.message().contains(ptr));

    // Unreadable dir & symlinked fenced directory both skip blocked subtree and flag unreadable.
    for fenced in [false, true] {
        let d = tempfile::tempdir().expect("ok");
        let real = d.path().join("real");
        fixture_file(&real, "visible/needle.txt");
        fixture_file(&real, "blocked/needle-blocked.txt");
        std::os::unix::fs::symlink(&real, d.path().join("alias")).expect("ok");
        let op = crate::services::file_activity::begin(Default::default());
        let fence = fenced.then(|| op.fence([real.canonicalize().expect("ok").join("blocked")]));
        if !fenced {
            fs::set_permissions(real.join("blocked"), fs::Permissions::from_mode(0o000))
                .expect("ok");
        }
        let blocked = fenced || fs::read_dir(real.join("blocked")).is_err();
        let root = if fenced {
            d.path().join("alias")
        } else {
            real.clone()
        };
        let (s, e) = budget_tree(root, usize::MAX, 64, sec);
        drop(fence);
        let (it, cov) = qitems(&s, &e, "needle");
        let _ = fs::set_permissions(real.join("blocked"), fs::Permissions::from_mode(0o755));
        assert!(it.iter().any(|i| i.name == "needle.txt"));
        if blocked {
            assert!(!it.iter().any(|i| i.name == "needle-blocked.txt") && cov.unreadable);
        }
    }

    // Tool pruning, .ignore, custom exclusions (name, exact dir, glob metachars), and excluded root capacity.
    let pr = tempfile::tempdir().expect("ok");
    let r = pr.path();
    for p in [
        ".cargo/config-needle.toml",
        ".m2/settings-needle.xml",
        ".cargo/registry/reg-needle",
        "go/pkg/mod/cache/go-needle",
        "py/__pycache__/pyc-needle",
        "proj/priv/lib.py",
        "proj/sub/PRIV/lib.py",
        "proj/[build]/weird.txt",
        "proj/.venv/venv.txt",
        "proj/src/main.py",
        "build/target.txt",
        "nested/build/target.txt",
        "ws/ignored/hid-needle.txt",
        "ws/visible/vis-needle.txt",
    ] {
        fixture_file(r, p);
    }
    fs::write(r.join("ws/.ignore"), "ignored/\n").expect("ok");
    let excls = vec![
        "priv".into(),
        "[build]".into(),
        r.join("build").to_string_lossy().into(),
    ];
    let (s, e) = index_trees_with_budget_and_exclusions(
        vec![r.to_path_buf()],
        true,
        usize::MAX,
        64,
        sec,
        excls,
    );
    let ns: HashSet<_> = qnames(&s, &e, "needle").into_iter().collect();
    for kept in [
        "config-needle.toml",
        "settings-needle.xml",
        "vis-needle.txt",
    ] {
        assert!(ns.contains(kept));
    }
    for drop_n in ["reg-needle", "go-needle", "pyc-needle", "hid-needle.txt"] {
        assert!(!ns.contains(drop_n));
    }
    assert!(qnames(&s, &e, "lib.py").is_empty() && qnames(&s, &e, "weird.txt").is_empty());
    assert!(qnames(&s, &e, "venv.txt").is_empty());
    assert_eq!(
        qpaths(&s, &e, "target.txt"),
        [r.join("nested/build/target.txt")]
    );
    assert!(qnames(&s, &e, "main.py").iter().any(|n| n == "main.py"));

    let ct = tempfile::tempdir().expect("ok");
    let (excl, vis) = (ct.path().join("priv/n"), ct.path().join("vis"));
    fixture_file(&excl, "needle.txt");
    fixture_file(&vis, "needle.txt");
    let tb = super::TraversalBudget {
        max_entries: 1,
        max_depth: 64,
        time_budget: sec,
        initial_directory_batch: 1,
        max_pending_directories: 1,
    };
    let ex = super::SearchExclusions::from_strings(&["priv".into()]);
    let (cs, ce) = super::index_trees_with_scheduler_budget_and_exclusions(
        vec![excl, vis.clone()],
        false,
        tb,
        ex,
    );
    let (cit, ccov) = qitems(&cs, &ce, "needle");
    assert!(!ccov.is_partial() && cit.len() == 1 && cit[0].path == vis.join("needle.txt"));
}

#[test]
fn fair_scheduling_overflow_and_folder_path_search() {
    let sec = Duration::from_secs(10);
    let tmp = tempfile::tempdir().expect("ok");
    let mut exp = vec![];
    for sib in 0..8 {
        let br = tmp.path().join(format!("b-{sib}"));
        for i in 0..80 {
            fixture_file(&br, format!("storage/c-{i:03}.bin"));
        }
        exp.push(fixture_file(
            &br,
            format!("Documents/demo/Cats/wanted-{sib}.jpg"),
        ));
    }
    let (s, e) = budget_tree(tmp.path().to_path_buf(), 120, 64, sec);
    let (it, cov) = qitems(&s, &e, "wanted");
    assert!(cov.entry_limit && exp.iter().all(|t| it.iter().any(|i| &i.path == t)));
    let (ss, se) = index_trees_with_scheduler_budget(
        vec![tmp.path().to_path_buf()],
        false,
        1_000,
        64,
        sec,
        2,
        64,
    );
    let (sit, scov) = qitems(&ss, &se, "wanted");
    assert!(!scov.is_partial() && exp.iter().all(|t| sit.iter().any(|i| &i.path == t)));

    // Pending overflow omits new subtrees but finishes admitted work.
    let ov = tempfile::tempdir().expect("ok");
    for sib in 0..12 {
        fixture_file(ov.path(), format!("b-{sib:02}/queued-{sib:02}.txt"));
    }
    let (s, e) = index_trees_with_scheduler_budget(
        vec![ov.path().to_path_buf()],
        false,
        1_000,
        64,
        sec,
        2,
        3,
    );
    let (it, cov) = qitems(&s, &e, "queued");
    assert!(cov.directory_limit && !cov.entry_limit && !it.is_empty());
    assert_eq!(cov.message(), "Partial search — some folders were omitted");

    // Folder path search: folders only, exact name beats frecency, refused trees skipped before limit.
    let ft = tempfile::tempdir().expect("ok");
    let r = ft.path();
    for f in ["reports/r.txt", "old/reports-old/s.txt", "report.txt"] {
        fixture_file(r, f);
    }
    for f in [
        "Archive",
        "Projects/Archive",
        "Projects/archive-tool",
        "Deep/x/Archive",
    ] {
        fs::create_dir_all(r.join(f)).expect("ok");
    }
    let fhits = |base: &Path, q: &str, vis: &[&str], refused: RefusedFolders| {
        let frec = crate::services::path_match::Frecency::within(
            base,
            vis.iter().map(|f| (base.join(f), 100.0)),
        );
        let (s, e) = index_folder_paths(
            base.to_path_buf(),
            false,
            frec,
            refused,
            SearchLimits::default(),
        );
        qpaths(&s, &e, q)
    };
    let mut rep = fhits(r, "rep", &[], RefusedFolders::default());
    rep.sort();
    assert_eq!(rep, [r.join("old/reports-old"), r.join("reports")]);
    assert_eq!(
        fhits(r, "Archive", &["Projects/archive-tool"], Default::default())[0],
        r.join("Archive")
    );
    assert_eq!(
        fhits(
            r,
            "projects/archive",
            &["Deep/x/Archive"],
            Default::default()
        )[0],
        r.join("Projects/Archive")
    );

    let rt = tempfile::tempdir().expect("ok");
    for i in 0..150 {
        fs::create_dir_all(rt.path().join(format!("photos/p-{i:03}"))).expect("ok");
    }
    let valid: Vec<_> = (0..5)
        .map(|i| rt.path().join(format!("z/old-photos-{i}")))
        .collect();
    for f in &valid {
        fs::create_dir_all(f).expect("ok");
    }
    let refused = RefusedFolders {
        trees: vec![rt.path().join("photos")],
        folder: Some(rt.path().to_path_buf()),
    };
    let mut hits = fhits(rt.path(), "photos", &[], refused);
    hits.sort();
    assert_eq!(hits, valid);
}

#[test]
fn dropping_one_handle_stops_only_its_worker() {
    let tmp = tempfile::tempdir().expect("ok");
    fixture_file(tmp.path(), "needle.txt");
    let root = tmp.path().to_path_buf();
    let (first, first_events) = index_tree(root.clone(), false);
    let (second, second_events) = index_tree(root.clone(), false);
    assert!(first.shares_index_with(&second));
    assert_eq!(qnames(&first, &first_events, "needle"), ["needle.txt"]);
    assert_eq!(qnames(&second, &second_events, "needle"), ["needle.txt"]);

    drop(first);
    // The worker owns the only event sender, so disconnect proves the thread exited.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match first_events.recv_timeout(Duration::from_millis(50)) {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                assert!(Instant::now() < deadline, "query worker kept running");
            }
            Ok(_) => {}
        }
    }
    assert_eq!(qnames(&second, &second_events, "needle"), ["needle.txt"]);
}
