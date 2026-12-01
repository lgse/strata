// SPDX-License-Identifier: MIT

use std::{os::unix::ffi::OsStringExt, sync::Arc};

use super::*;
use crate::services::path_match::Frecency;
use crate::services::search::{
    RESULT_LIMIT, SearchScorer, SharedIndex, append_index_items, insert_match, score_index,
    start_search_session,
};

fn ranked_in(root: &Path, count: usize) -> Vec<SearchItem> {
    (0..count)
        .map(|i| {
            let n = match i % 5 {
                0 => format!("archive/needle-{i:06}.txt"),
                1 => format!("needle-{i:06}"),
                2 => format!("nested/objects-{i:06}.rs"),
                3 => format!("配置/İstanbul-Σ-{i:06}.txt"),
                _ => format!("ordinary-{i:06}"),
            };
            SearchItem::new(root.join(n), root, false)
        })
        .collect()
}

#[test]
fn parallel_heap_incremental_and_ascii_scoring_match_reference() {
    let items = ranked_in(Path::new("/fixture"), 50_003);
    let fuzzy = SearchScorer::Name(fuzzy_score_normalized);
    let filter = SearchScorer::Name(crate::services::search::filter_score_normalized);
    let paths = SearchScorer::Paths {
        frecency: Arc::new(Frecency::within(
            Path::new("/fixture"),
            [(PathBuf::from("/fixture/archive"), 8.0)],
        )),
        folders: None,
    };
    for (q, sc) in [
        ("needle", &fuzzy),
        ("ndobj", &fuzzy),
        ("archive needle", &fuzzy),
        ("配置", &fuzzy),
        ("missing", &fuzzy),
        ("needle*.txt", &filter),
        ("*", &filter),
        ("arch needle", &paths),
        ("needle !archive", &paths),
        ("配置 σ", &paths),
    ] {
        let mut p = sc.prepare(q);
        let mut exp: Vec<_> = items
            .iter()
            .filter_map(|i| p.score(i).map(|s| (s, i.clone())))
            .collect();
        exp.sort_by(|(ls, l), (rs, r)| {
            rs.cmp(ls).then_with(|| {
                (l.search_name(), &l.search_path).cmp(&(r.search_name(), &r.search_path))
            })
        });
        exp.truncate(RESULT_LIMIT);
        assert_eq!(score_index(&items, q, sc.clone()), exp, "{q}");
    }

    let small = ranked_in(Path::new("/fixture"), 301);
    let mut inc = vec![];
    for i in &small {
        if let Some(s) = fuzzy_score_normalized(i, "needle") {
            insert_match(&mut inc, s, i);
        }
    }
    assert_eq!(inc, score_index(&small, "needle", fuzzy));

    let root = Path::new("/fixture");
    for n in [
        std::ffi::OsString::from("İstanbul-Σ.txt"),
        std::ffi::OsString::from_vec(b"bad-\xff.txt".to_vec()),
    ] {
        let i = SearchItem::new(root.join("配置").join(n), root, false);
        assert_eq!(
            i.search_name(),
            crate::services::search::fold_for_search(&i.name)
        );
        assert!(fuzzy_score_normalized(&i, i.search_name()).is_some());
    }

    let ref_score = |hay: &str, ndl: &str| -> Option<i64> {
        let (mut cs, mut prev, mut score) = (hay.char_indices(), None, 1_000_i64);
        for w in ndl.chars() {
            let (pos, _) = cs.find(|(_, c)| *c == w)?;
            score -= pos as i64;
            if prev == Some(pos.wrapping_sub(1)) && pos > 0 {
                score += 80;
            }
            if pos == 0
                || hay[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| matches!(c, '/' | '-' | '_' | ' ' | '.'))
            {
                score += 45;
            }
            prev = Some(pos);
        }
        Some(score)
    };
    for p in ["配置/needle.txt", "aébc/d_é-e.txt", "nested/object.rs", ""] {
        for q in ["ndlt", "abc", "obj", "missing", ""] {
            assert_eq!(fuzzy_subsequence_score(p, q), ref_score(p, q));
        }
    }
}

#[test]
fn priority_pass_explicit_roots_ignore_errors_and_session_lifecycle() {
    let g = tempfile::tempdir().expect("ok");
    for n in ["target", "node_modules", ".cache"] {
        fs::write(g.path().join(n), b"f").expect("ok");
    }
    let (s, e) = index_tree(g.path().to_path_buf(), true);
    for n in ["target", "node_modules", ".cache"] {
        assert!(qnames(&s, &e, n).iter().any(|x| x == n));
    }
    drop(s);
    fs::remove_file(g.path().join("target")).expect("ok");
    fixture_file(&g.path().join("target"), "needle.txt");
    let (s, e) = index_tree(g.path().join("target"), true);
    assert_eq!(qnames(&s, &e, "needle"), ["needle.txt"]);
    drop(s);

    let prio = tempfile::tempdir().expect("ok");
    fixture_file(prio.path(), "needle.txt");
    for i in 0..20 {
        fixture_file(prio.path(), format!("archive/deep/needle-{i}"));
    }
    let (s, e) = budget_tree(prio.path().to_path_buf(), 3, 64, Duration::from_secs(10));
    let (it, cov) = qitems(&s, &e, "needle");
    assert!(cov.entry_limit && it.len() == 1 && it[0].name == "needle.txt");
    drop(s);

    let ig = tempfile::tempdir().expect("ok");
    fs::write(ig.path().join(".ignore"), "[z-a]\n").expect("ok");
    fixture_file(ig.path(), "needle.txt");
    let (s, e) = index_tree(ig.path().to_path_buf(), false);
    let (it, cov) = qitems(&s, &e, "needle");
    assert!(cov.unreadable && it.len() == 1);
    drop(s);

    let life = tempfile::tempdir().expect("ok");
    let lr = life.path().to_path_buf();
    fs::write(lr.join("old-needle.txt"), b"o").expect("ok");
    let (s1, _) = index_tree(lr.clone(), false);
    let (s2, e2) = index_tree(lr.clone(), false);
    let retired = s1.index.clone();
    assert!(Arc::ptr_eq(&retired, &s2.index));
    drop(s1);
    assert!(!retired.is_retired() && qnames(&s2, &e2, "needle").len() == 1);
    drop(s2);
    assert!(retired.is_retired());
    fs::remove_file(lr.join("old-needle.txt")).expect("ok");
    fs::write(lr.join("new-needle.txt"), b"n").expect("ok");
    let (s3, e3) = index_tree(lr, false);
    assert!(!Arc::ptr_eq(&retired, &s3.index) && qnames(&s3, &e3, "needle") == ["new-needle.txt"]);

    let idx = Arc::new(SharedIndex::new());
    let (ss, se) = start_search_session(idx.clone(), SearchScorer::Name(fuzzy_score_normalized));
    ss.query("needle");
    assert!(matches!(
        se.recv_timeout(Duration::from_secs(2)).expect("ok"),
        SearchEvent::Results { indexing: true, .. }
    ));
    let bt = tempfile::tempdir().expect("ok");
    let mut batch = ranked_in(bt.path(), 100);
    for i in &batch {
        fixture_file(
            i.path.parent().expect("ok"),
            i.path.file_name().expect("ok"),
        );
    }
    let exp: Vec<_> = score_index(&batch, "needle", SearchScorer::Name(fuzzy_score_normalized))
        .into_iter()
        .map(|(_, i)| i)
        .collect();
    let cov = SearchCoverage {
        entry_limit: true,
        ..Default::default()
    };
    append_index_items(&idx, &mut batch, false, cov);
    idx.broadcast_change();
    let SearchEvent::Results {
        items,
        indexing,
        coverage,
        ..
    } = se.recv_timeout(Duration::from_secs(2)).expect("ok");
    assert!(!indexing && coverage == cov && items == exp);
    ss.query("   ");
    assert!(
        matches!(se.recv_timeout(Duration::from_secs(2)).expect("ok"), SearchEvent::Results { query, items, indexing: false, .. } if query.is_empty() && items.is_empty())
    );
}
