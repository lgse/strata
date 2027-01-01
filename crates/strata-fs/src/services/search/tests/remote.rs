// SPDX-License-Identifier: MIT

use super::super::*;
use super::*;

/// A temp tree addressed through a `file://` URI.
fn uri_tree() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().expect("ok");
    fixture_file(tmp.path(), "My File.txt");
    fixture_file(tmp.path(), "sub/inner.txt");
    fixture_file(tmp.path(), ".hidden.txt");
    fixture_file(tmp.path(), "node_modules/needle.js");
    let root = PathBuf::from(format!("file://{}", tmp.path().display()));
    (tmp, root)
}

#[test]
fn uri_root_searches_the_uri_tree_without_home_fallback() {
    let (_tmp, root) = uri_tree();
    let (s, e) = index_tree(root.clone(), false);

    let (items, _) = qitems(&s, &e, "My File");
    assert!(!items.is_empty());
    for item in &items {
        assert!(
            item.path
                .to_string_lossy()
                .starts_with(root.to_string_lossy().as_ref()),
            "{}",
            item.path.display()
        );
    }
    let hit = items
        .iter()
        .find(|item| item.name == "My File.txt")
        .expect("decoded name");
    let location = hit.location();
    assert_eq!(
        location.uri_value(),
        Some(hit.path.to_string_lossy().as_ref()),
        "activation must open the result's own URI"
    );

    // A path fragment matches through the decoded tree, not the encoded URI.
    let (nested, _) = qitems(&s, &e, "sub/inner");
    assert!(nested.iter().any(|item| item.name == "inner.txt"));

    // Hidden files and generated trees stay unindexed, as in local walks.
    assert!(qnames(&s, &e, "hidden").is_empty());
    assert!(qnames(&s, &e, "needle").is_empty());
    drop(s);
}

#[test]
fn unreachable_uri_root_reports_remote_unavailable() {
    let root = PathBuf::from("file:///nonexistent-strata-remote-search-root");
    let (s, e) = index_tree(root, false);
    let (items, coverage) = qitems(&s, &e, "needle");
    assert!(items.is_empty());
    assert!(coverage.remote_unavailable && coverage.is_partial());
    assert!(
        coverage
            .message()
            .contains("remote location could not be searched")
    );
    drop(s);
}

#[test]
fn uri_walk_honors_entry_and_time_budgets() {
    let tmp = tempfile::tempdir().expect("ok");
    for n in 1..=4 {
        fixture_file(tmp.path(), format!("needle-{n}.txt"));
    }
    let root = PathBuf::from(format!("file://{}", tmp.path().display()));

    let (s, e) = budget_tree(root.clone(), 2, 64, Duration::from_secs(10));
    let (items, coverage) = qitems(&s, &e, "needle");
    assert!(coverage.entry_limit && items.len() == 2);
    drop(s);

    let (s, e) = budget_tree(root, usize::MAX, 64, Duration::ZERO);
    let (_, coverage) = qitems(&s, &e, "needle");
    assert!(coverage.time_limit);
    drop(s);
}

#[test]
fn cancelled_uri_walk_publishes_nothing() {
    let tmp = tempfile::tempdir().expect("ok");
    fixture_file(tmp.path(), "needle.txt");
    let root = PathBuf::from(format!("file://{}", tmp.path().display()));

    let index = Arc::new(SharedIndex::new());
    index.release();
    walk::build_index(
        &index,
        vec![root],
        walk::WalkFilters::default(),
        TraversalBudget::standard(),
        SearchExclusions::default(),
    );
    let state = index
        .state
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert!(
        state.items.is_empty(),
        "a walk of a retired index must publish nothing"
    );
}

#[test]
fn uri_walk_lists_a_symlinked_folder_without_entering_it() {
    let tmp = tempfile::tempdir().expect("ok");
    fixture_file(tmp.path(), "needle.txt");
    std::os::unix::fs::symlink(tmp.path(), tmp.path().join("loop")).expect("symlink");
    let root = PathBuf::from(format!("file://{}", tmp.path().display()));
    let (s, e) = index_tree(root, false);

    let (needles, coverage) = qitems(&s, &e, "needle");
    assert_eq!(needles.len(), 1, "the link's target is walked only once");
    assert!(!coverage.is_partial(), "{coverage:?}");
    let (links, _) = qitems(&s, &e, "loop");
    assert!(
        links
            .iter()
            .any(|item| item.name == "loop" && !item.is_directory && item.kind.is_symbolic_link()),
        "{links:?}"
    );
    drop(s);
}
